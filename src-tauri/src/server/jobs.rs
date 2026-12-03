use super::{
    AppState, QUEUE_IDLE,
    api::{ApiError, ApiResult},
    database_exists, lock_recover, try_lock,
};
use crate::{
    archive, auth, legacy,
    platform::{self, client::now},
    storage::{self, NewRunHistory, Store},
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(crate) struct TaskStatus<T> {
    pub(crate) cancel: AtomicBool,
    progress: Mutex<T>,
}

impl<T: Clone + Default> TaskStatus<T> {
    pub(crate) fn status(&self) -> ApiResult<T> {
        Ok(lock_recover(&self.progress).clone())
    }

    pub(crate) fn begin(&self, progress: T) -> ApiResult<T> {
        let mut current = lock_recover(&self.progress);
        self.cancel.store(false, Ordering::Relaxed);
        *current = progress.clone();
        Ok(progress)
    }

    pub(crate) fn update(&self, progress: T) {
        *lock_recover(&self.progress) = progress;
    }

    pub(crate) fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(crate) fn clear(&self) {
        self.update(T::default());
    }
}

impl AppState {
    pub(super) fn start_archive(
        self: &Arc<Self>,
        options: archive::Options,
    ) -> ApiResult<archive::Progress> {
        options.validate().map_err(ApiError::bad)?;
        let account = platform::parser::target_name(&options.target).map_err(ApiError::from)?;
        self.start_job("xarchive-archive", move |state, root| {
            require_initialized(root)?;
            let initial = state.archive.begin(archive_start(account.clone()))?;
            Ok((initial, move |state: &AppState, root: &Path| {
                state.run_archive(root, &account, &options);
            }))
        })
    }

    fn run_archive(
        &self,
        root: &Path,
        account: &str,
        options: &archive::Options,
    ) -> archive::Progress {
        let mode = match options.mode {
            archive::Mode::Full => "full",
            archive::Mode::Incremental => "incremental",
            archive::Mode::Retry => "retry",
        };
        let mut history = new_history("archive", mode, now());
        history.screen_name = account.into();
        let mut progress = {
            let mut session = lock_recover(&self.platform_session);
            archive::run(root, &mut session, options, &self.archive.cancel, |p| {
                if p.running {
                    self.archive.update(p);
                }
            })
        };
        progress.running = false;
        if let Some(target) = &progress.target {
            if !target.screen_name.is_empty() {
                history.screen_name = target.screen_name.clone();
            }
            if !target.user_id.is_empty() {
                history.target_user_id = Some(target.user_id.clone());
            }
        }
        history.started_at = progress.started_at as i64;
        history.finished_at = progress.finished_at.unwrap_or_else(now) as i64;
        history.outcome.clone_from(&progress.outcome);
        history.pages = history_count(progress.pages);
        history.added = history_count(progress.added);
        history.reused = history_count(progress.reused);
        history.skipped = history_count(progress.skipped);
        history.pending = history_count(progress.pending);
        history.failed = history_count(progress.failed);
        history.bytes = history_count(progress.bytes);
        history.summary.clone_from(&progress.summary);
        if let Err(error) = record_history(root, history) {
            progress.summary.push_str(&format!("；{error}"));
        }
        self.archive.update(progress.clone());
        progress
    }

    pub(super) fn schedule_queue(&self) {
        while !self.is_stopping() {
            self.run_next();
            // 入队、恢复与退出都会唤醒；超时只作为兜底。
            self.wait_queue(QUEUE_IDLE);
        }
    }

    fn run_next(&self) {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run_next_inner())).is_err()
        {
            self.settle_panicked_item();
        }
    }

    /// 队列条目执行中 panic 后强制结算，避免条目永久停在执行中。
    fn settle_panicked_item(&self) {
        let current = lock_recover(&self.queue).snapshot().current;
        let Some(item) = current else {
            self.reset_after_panic();
            return;
        };
        let root = self.root().ok();
        let summary = "归档任务异常终止，已结算队列条目".to_owned();
        if let Some(root) = &root {
            let mut history = new_history(
                "archive",
                mode_key(item.mode),
                item.started_at.unwrap_or_else(now),
            );
            history.screen_name = item.screen_name.clone();
            history.outcome = "incomplete".into();
            history.summary = summary.clone();
            let _ = record_history(root, history);
        }
        lock_recover(&self.queue).finish_current("incomplete", summary, None, now());
        let mut progress = lock_recover(&self.archive.progress).clone();
        progress.running = false;
        progress.outcome = "incomplete".into();
        progress.summary = "归档任务异常终止".into();
        progress.finished_at = Some(now());
        self.archive.update(progress);
    }

    /// 后台任务 panic 后清理运行态，界面不再显示永久进行中。
    pub(super) fn reset_after_panic(&self) {
        self.cancel_jobs();
        self.archive.clear();
        self.export.clear();
        self.layout.clear();
        self.import.clear();
    }

    fn run_next_inner(&self) {
        // 持有存储锁后才将条目标记为执行中，避免和手动任务抢占。
        let Ok(_storage) = self.acquire_storage() else {
            return;
        };
        if self.login_idle().is_err() {
            return;
        }
        let Ok(root) = self.root() else { return };
        let item = (!self.is_stopping())
            .then(|| lock_recover(&self.queue).next_ready(now()))
            .flatten();
        let Some(item) = item else { return };
        let result = (|| {
            let settings = Store::open(&root)?
                .account_settings(&item.screen_name, &self.fallback_settings()?)?;
            let options = archive::Options {
                target: settings.target,
                include_timeline: settings.include_timeline,
                preferences: settings.preferences,
                mode: item.mode,
                filter: archive::Filter::All,
            };
            options.validate().map_err(ApiError::bad)?;
            self.archive
                .begin(archive_start(item.screen_name.clone()))?;
            if self.is_stopping() {
                self.archive.stop();
            }
            Ok(self.run_archive(&root, &item.screen_name, &options))
        })();
        let (outcome, summary, reset_at) = match result {
            Ok(progress) => {
                let reset_at = progress.error.as_ref().and_then(|e| e.reset_at);
                (progress.outcome, progress.summary, reset_at)
            }
            Err(ApiError(_, message)) => {
                let mut history = new_history(
                    "archive",
                    mode_key(item.mode),
                    item.started_at.unwrap_or_else(now),
                );
                history.screen_name = item.screen_name;
                history.outcome = "incomplete".into();
                history.summary = message.clone();
                let summary = match record_history(&root, history) {
                    Ok(()) => message,
                    Err(error) => format!("{message}；{error}"),
                };
                ("incomplete".into(), summary, None)
            }
        };
        lock_recover(&self.queue).finish_current(&outcome, summary, reset_at, now());
    }

    pub(super) fn import_status(&self) -> ApiResult<ImportStatus> {
        self.import.status()
    }

    pub(super) fn stop_import(&self) {
        self.import.stop();
    }

    pub(super) fn start_import(
        self: &Arc<Self>,
        path: PathBuf,
        destination: Option<PathBuf>,
    ) -> ApiResult<ImportStatus> {
        validate_legacy_source(&path)?;
        self.start_job("xarchive-import", move |state, root| {
            if let Some(destination) = destination
                && super::canonical_root(&destination)? != root
            {
                return Err(ApiError::conflict(
                    "数据位置已改变，请重新选择旧库并确认导入位置",
                ));
            }
            let started = now();
            let initial = state.import.begin(ImportStatus {
                progress: legacy::Progress {
                    running: true,
                    stage: "准备导入".into(),
                    ..Default::default()
                },
                report: None,
            })?;
            Ok((initial, move |state: &AppState, root: &Path| {
                let mut current = legacy::Progress {
                    running: true,
                    stage: "准备导入".into(),
                    ..Default::default()
                };
                let result = legacy::import(root, &path, &state.import.cancel, |p| {
                    current = legacy::Progress { running: true, ..p };
                    state.import.update(ImportStatus {
                        progress: current.clone(),
                        report: None,
                    });
                });
                let mut report = result.unwrap_or_else(|error| legacy::Report {
                    destination: root.to_string_lossy().into_owned(),
                    error: Some(error.to_string()),
                    ..Default::default()
                });
                let mut history = new_history("import", "legacy", started);
                history.outcome = if report.stopped {
                    "stopped"
                } else if report.passed {
                    "completed"
                } else {
                    "incomplete"
                }
                .into();
                current.running = false;
                current.stage = match history.outcome.as_str() {
                    "stopped" => "已停止",
                    "completed" => "旧库导入核对通过",
                    _ => "旧库导入核对未通过",
                }
                .into();
                history.added = history_count(report.counts.imported_media);
                history.pending = history_count(report.pending.len() as u64);
                history.failed =
                    history_count((report.mismatches.len() + report.missing.len()) as u64);
                history.summary = report
                    .error
                    .clone()
                    .unwrap_or_else(|| current.stage.clone());
                if let Err(error) = record_history(root, history) {
                    report.notices.push(error);
                }
                state.import.update(ImportStatus {
                    progress: current,
                    report: Some(report),
                });
            }))
        })
    }

    pub(super) fn with_platform<T>(
        &self,
        action: impl FnOnce(&Path, &mut platform::Session) -> T,
    ) -> ApiResult<T> {
        let _guard = self.acquire_storage()?;
        self.login_idle()?;
        let root = self.root()?;
        let mut session = try_lock(&self.platform_session, "接口操作正在进行")?;
        Ok(action(&root, &mut session))
    }
}

fn mode_key(mode: archive::Mode) -> &'static str {
    match mode {
        archive::Mode::Full => "full",
        archive::Mode::Incremental => "incremental",
        archive::Mode::Retry => "retry",
    }
}

fn archive_start(account: String) -> archive::Progress {
    archive::Progress {
        running: true,
        stage: "准备归档".into(),
        started_at: now(),
        target: Some(auth::Account {
            user_id: String::new(),
            screen_name: account,
            display_name: String::new(),
        }),
        ..Default::default()
    }
}

#[derive(Clone, Default, Serialize)]
pub(super) struct ImportStatus {
    progress: legacy::Progress,
    report: Option<legacy::Report>,
}

pub(super) fn validate_legacy_source(path: &Path) -> ApiResult<()> {
    storage::check_path(path)?;
    if !path.is_file() {
        return Err(ApiError::bad("请选择本机旧版 SQLite 库文件"));
    }
    Ok(())
}

pub(crate) fn require_initialized(root: &Path) -> ApiResult<()> {
    if !database_exists(root)? {
        return Err(ApiError::conflict("请先初始化数据目录"));
    }
    Ok(())
}

pub(crate) fn new_history(kind: &str, mode: &str, started_at: u64) -> NewRunHistory {
    NewRunHistory {
        target_user_id: None,
        screen_name: String::new(),
        kind: kind.into(),
        mode: mode.into(),
        started_at: started_at as i64,
        finished_at: now() as i64,
        outcome: String::new(),
        pages: 0,
        added: 0,
        reused: 0,
        skipped: 0,
        pending: 0,
        failed: 0,
        bytes: 0,
        summary: String::new(),
    }
}

pub(crate) fn history_count(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

pub(crate) fn record_history(root: &Path, mut entry: NewRunHistory) -> Result<(), String> {
    let mut write = || -> storage::Result<()> {
        let store = Store::open(root)?;
        if let Some(id) = &entry.target_user_id {
            let found = store.connection().query_row(
                "SELECT screen_name FROM users WHERE user_id=?1",
                [id],
                |row| row.get::<_, String>(0),
            );
            match found {
                Ok(screen_name) if entry.screen_name.is_empty() => entry.screen_name = screen_name,
                Ok(_) => {}
                Err(rusqlite::Error::QueryReturnedNoRows) => entry.target_user_id = None,
                Err(error) => return Err(error.into()),
            }
        }
        store.record_run_history(&entry)?;
        Ok(())
    };
    match write() {
        Ok(()) => Ok(()),
        Err(error) => Err(format!("无法保存运行历史：{error}")),
    }
}
