use super::Mode;
use crate::platform::client::now;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QueueItemStatus {
    Queued,
    Running,
    Completed,
    Failed,
    RateLimited,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueueItem {
    pub id: u64,
    pub screen_name: String,
    pub mode: Mode,
    pub status: QueueItemStatus,
    pub enqueued_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct QueueSnapshot {
    pub running: bool,
    pub paused: bool,
    pub pause_reason: Option<String>,
    pub cooldown_until: Option<u64>,
    pub current: Option<QueueItem>,
    pub items: Vec<QueueItem>,
}

/// 已结束条目只保留最近这些条，长会话不会无界占用内存。
const MAX_HISTORY: usize = 200;

/// 调用方可用 Mutex 共享队列，状态转换通过 &mut self 串行执行。
#[derive(Debug, Default)]
pub struct ArchiveQueue {
    next_id: u64,
    paused: bool,
    pause_reason: Option<String>,
    cooldown_until: Option<u64>,
    items: Vec<QueueItem>,
}

impl ArchiveQueue {
    pub fn enqueue(&mut self, accounts: Vec<String>, mode: Mode) -> Vec<QueueItem> {
        let mut active: HashSet<_> = self
            .items
            .iter()
            .filter(|i| matches!(i.status, QueueItemStatus::Queued | QueueItemStatus::Running))
            .map(|i| i.screen_name.to_ascii_lowercase())
            .collect();
        let enqueued_at = now();
        let mut added = Vec::new();
        for screen_name in accounts {
            if !active.insert(screen_name.to_ascii_lowercase()) {
                continue;
            }
            self.next_id += 1;
            let item = QueueItem {
                id: self.next_id,
                screen_name,
                mode,
                status: QueueItemStatus::Queued,
                enqueued_at,
                started_at: None,
                finished_at: None,
                summary: String::new(),
            };
            added.push(item.clone());
            self.items.push(item);
        }
        added
    }

    pub fn cancel_item(&mut self, id: u64) -> bool {
        let Some(item) = self
            .items
            .iter_mut()
            .find(|i| i.id == id && i.status == QueueItemStatus::Queued)
        else {
            return false;
        };
        item.status = QueueItemStatus::Cancelled;
        item.finished_at = Some(now());
        true
    }

    pub fn pause(&mut self, reason: Option<String>) {
        self.paused = true;
        self.pause_reason = reason;
    }

    pub fn resume(&mut self) {
        self.paused = false;
        self.pause_reason = None;
    }

    pub fn clear_finished_and_queued(&mut self) {
        self.items.retain(|i| i.status == QueueItemStatus::Running);
    }

    pub fn next_ready(&mut self, now: u64) -> Option<QueueItem> {
        if self.paused
            || self.cooldown_until.is_some_and(|until| until > now)
            || self.current_index().is_some()
        {
            return None;
        }
        self.cooldown_until = None;
        let item = self
            .items
            .iter_mut()
            .find(|i| i.status == QueueItemStatus::Queued)?;
        item.status = QueueItemStatus::Running;
        item.started_at = Some(now);
        Some(item.clone())
    }

    pub fn finish_current(
        &mut self,
        outcome: &str,
        summary: String,
        reset_at: Option<u64>,
        now: u64,
    ) {
        let Some(index) = self.current_index() else {
            return;
        };
        let item = &mut self.items[index];
        item.status = match outcome {
            "completed" | "updated" | "retried" | "date_range" => QueueItemStatus::Completed,
            "rate_limit" => QueueItemStatus::RateLimited,
            _ => QueueItemStatus::Failed,
        };
        item.summary = summary;
        item.finished_at = Some(now);
        if outcome == "rate_limit" {
            self.cooldown_until = reset_at;
            self.pause(Some("触发限流，已暂停队列".into()));
        }
        if self.items.len() > MAX_HISTORY {
            let excess = self.items.len() - MAX_HISTORY;
            self.items.drain(..excess);
        }
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        let current = self.current_index().map(|index| self.items[index].clone());
        QueueSnapshot {
            running: current.is_some(),
            paused: self.paused,
            pause_reason: self.pause_reason.clone(),
            cooldown_until: self.cooldown_until,
            current,
            items: self.items.clone(),
        }
    }

    fn current_index(&self) -> Option<usize> {
        self.items
            .iter()
            .position(|i| i.status == QueueItemStatus::Running)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enqueue(queue: &mut ArchiveQueue, accounts: &[&str]) -> Vec<QueueItem> {
        queue.enqueue(
            accounts.iter().map(|a| (*a).into()).collect(),
            Mode::Incremental,
        )
    }

    #[test]
    fn batched_enqueue_deduplicates_case_insensitively_and_consumes_in_order() {
        let mut queue = ArchiveQueue::default();
        let added = enqueue(&mut queue, &["First", "FIRST", "second"]);
        assert_eq!(added.len(), 2);
        assert_eq!(
            (added[0].screen_name.as_str(), added[0].mode),
            ("First", Mode::Incremental)
        );
        assert_eq!(added[0].status, QueueItemStatus::Queued);
        let first = queue.next_ready(100).unwrap();
        assert_eq!((first.id, first.started_at), (added[0].id, Some(100)));
        assert_eq!(first.status, QueueItemStatus::Running);
        assert!(queue.snapshot().running);
        assert!(queue.next_ready(101).is_none());
        assert!(enqueue(&mut queue, &["first", "SECOND"]).is_empty());

        queue.finish_current("updated", "增量完成".into(), None, 102);
        let finished = &queue.snapshot().items[0];
        assert_eq!(finished.status, QueueItemStatus::Completed);
        assert_eq!(finished.finished_at, Some(102));
        assert_eq!(finished.summary, "增量完成");
        assert_eq!(queue.next_ready(103).unwrap().id, added[1].id);
        queue.finish_current("incomplete", "未完成".into(), None, 104);
        assert_eq!(queue.snapshot().items[1].status, QueueItemStatus::Failed);
        assert!(queue.next_ready(105).is_none());
        assert!(enqueue(&mut queue, &["first"])[0].id > added[1].id);
    }

    #[test]
    fn cancellation_only_affects_a_queued_item() {
        let mut queue = ArchiveQueue::default();
        let items = enqueue(&mut queue, &["one", "two", "three"]);
        assert!(queue.cancel_item(items[1].id));
        assert!(!queue.cancel_item(items[1].id));
        assert!(!queue.cancel_item(0));
        let cancelled = &queue.snapshot().items[1];
        assert_eq!(cancelled.status, QueueItemStatus::Cancelled);
        assert!(cancelled.finished_at.is_some());
        assert!(cancelled.started_at.is_none());
        assert_eq!(queue.next_ready(1).unwrap().id, items[0].id);
        assert!(!queue.cancel_item(items[0].id));
        queue.finish_current("completed", String::new(), None, 2);
        assert!(!queue.cancel_item(items[0].id));
        assert_eq!(queue.next_ready(3).unwrap().id, items[2].id);
    }

    #[test]
    fn rate_limit_pauses_and_resume_still_respects_cooldown() {
        let mut queue = ArchiveQueue::default();
        let items = enqueue(&mut queue, &["one", "two", "three"]);
        queue.next_ready(10).unwrap();
        queue.finish_current("rate_limit", "请求额度耗尽".into(), Some(30), 20);
        let snapshot = queue.snapshot();
        assert_eq!(snapshot.items[0].status, QueueItemStatus::RateLimited);
        assert_eq!(snapshot.items[0].finished_at, Some(20));
        assert_eq!(snapshot.items[0].summary, "请求额度耗尽");
        assert!(!snapshot.running && snapshot.paused);
        assert!(snapshot.current.is_none());
        assert_eq!(
            snapshot.pause_reason.as_deref(),
            Some("触发限流，已暂停队列")
        );
        assert_eq!(snapshot.cooldown_until, Some(30));
        assert!(queue.next_ready(30).is_none());

        queue.resume();
        assert!(!queue.snapshot().paused);
        assert!(queue.snapshot().pause_reason.is_none());
        assert!(queue.next_ready(29).is_none());
        assert_eq!(queue.next_ready(30).unwrap().id, items[1].id);
        assert!(queue.snapshot().cooldown_until.is_none());
        queue.finish_current("rate_limit", String::new(), None, 31);
        assert!(queue.next_ready(50).is_none());
        queue.resume();
        assert_eq!(queue.next_ready(51).unwrap().id, items[2].id);
    }

    #[test]
    fn finished_history_keeps_only_the_latest_entries() {
        let mut queue = ArchiveQueue::default();
        let total = MAX_HISTORY as u64 + 20;
        for i in 0..total {
            queue.enqueue(vec![format!("user{i}")], Mode::Incremental);
            assert!(queue.next_ready(i).is_some());
            queue.finish_current("completed", String::new(), None, i);
        }
        let snapshot = queue.snapshot();
        assert_eq!(snapshot.items.len(), MAX_HISTORY);
        assert_eq!(snapshot.items[0].screen_name, "user20");
        assert_eq!(
            snapshot.items.last().unwrap().screen_name,
            format!("user{}", total - 1)
        );
    }

    #[test]
    fn manual_pause_and_clear_preserve_the_running_item() {
        fn require_send_sync<T: Send + Sync>() {}
        require_send_sync::<ArchiveQueue>();

        let mut queue = ArchiveQueue::default();
        let items = enqueue(&mut queue, &["one", "two", "three", "four"]);
        queue.pause(Some("手动暂停".into()));
        assert_eq!(queue.snapshot().pause_reason.as_deref(), Some("手动暂停"));
        assert!(queue.next_ready(1).is_none());
        queue.resume();
        queue.next_ready(2).unwrap();
        queue.finish_current("completed", String::new(), None, 3);
        queue.cancel_item(items[1].id);
        let current = queue.next_ready(4).unwrap();
        queue.pause(None);
        queue.clear_finished_and_queued();
        let snapshot = queue.snapshot();
        assert_eq!(snapshot.items.len(), 1);
        assert_eq!(snapshot.items[0].id, current.id);
        assert_eq!(snapshot.current.unwrap().id, current.id);
        assert!(snapshot.running && snapshot.paused);
        queue.finish_current("completed", String::new(), None, 5);
        queue.clear_finished_and_queued();
        assert!(queue.snapshot().items.is_empty());
        assert!(enqueue(&mut queue, &["four"])[0].id > items[3].id);
    }
}
