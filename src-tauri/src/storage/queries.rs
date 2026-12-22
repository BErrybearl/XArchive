use super::{Result, Store, invalid, media_path, sql_unsigned};
use rusqlite::{Connection, OptionalExtension, Row, ToSql, params, params_from_iter};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct PagedResult<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct FailureRow {
    pub tweet_id: String,
    pub kind: String,
    pub attempts: u32,
    pub reason: String,
    pub terminal: bool,
}

#[derive(Debug, Clone)]
pub struct NewRunHistory {
    pub target_user_id: Option<String>,
    pub screen_name: String,
    pub kind: String,
    pub mode: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub outcome: String,
    pub pages: i64,
    pub added: i64,
    pub reused: i64,
    pub skipped: i64,
    pub pending: i64,
    pub failed: i64,
    pub bytes: i64,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunHistoryRow {
    pub run_id: i64,
    pub target_user_id: Option<String>,
    pub screen_name: String,
    pub kind: String,
    pub mode: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub outcome: String,
    pub pages: i64,
    pub added: i64,
    pub reused: i64,
    pub skipped: i64,
    pub pending: i64,
    pub failed: i64,
    pub bytes: i64,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MediaQuery {
    pub account: Option<String>,
    pub media_type: Option<String>,
    pub query: Option<String>,
    pub date_start: Option<String>,
    pub date_end: Option<String>,
    pub sort: Option<String>,
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaItemRow {
    pub entity_id: i64,
    pub target_screen_name: String,
    pub author_screen_name: String,
    pub author_display_name: String,
    pub tweet_id: String,
    pub tweet_text: String,
    pub published_at: Option<String>,
    pub media_type: String,
    pub mime_type: String,
    pub byte_length: i64,
    pub original_filename: String,
    pub relative_path: String,
}

struct Page {
    number: u32,
    size: u32,
}

impl Page {
    fn new(number: u32, size: u32) -> Self {
        Self {
            number: number.max(1),
            size: size.clamp(1, 200),
        }
    }

    fn result<T>(&self, total: u64, items: Vec<T>) -> PagedResult<T> {
        PagedResult {
            items,
            total,
            page: self.number,
            page_size: self.size,
        }
    }

    fn query<T>(
        &self,
        db: &Connection,
        from: &str,
        columns: &str,
        order: &str,
        bindings: &[&dyn ToSql],
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<PagedResult<T>> {
        // 总数和本页使用同一个读快照，避免归档进行中两次查询看到不同数据。
        let tx = db.unchecked_transaction()?;
        let total = sql_unsigned(tx.query_row(
            &format!("SELECT count(*) {from}"),
            params_from_iter(bindings),
            |r| r.get(0),
        )?)?;
        let offset = i64::from(self.number - 1) * i64::from(self.size);
        let items = if offset as u64 >= total {
            Vec::new()
        } else {
            let mut q = tx.prepare(&format!(
                "SELECT {columns} {from} ORDER BY {order} LIMIT ? OFFSET ?"
            ))?;
            let parameters = bindings
                .iter()
                .copied()
                .chain([&self.size as &dyn ToSql, &offset]);
            q.query_map(params_from_iter(parameters), read)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.commit()?;
        Ok(self.result(total, items))
    }
}

// X 原始日期使用英文月份和 +0000，旧库也可能包含 ISO 日期。仅在 SQL 中归一化，
// 并将原始发布时间返回给调用方。
const MEDIA_DATE: &str = "coalesce(julianday(t.published_at), CASE
    WHEN substr(t.published_at,-10,5)='+0000' THEN julianday(
        substr(t.published_at,-4) || '-' ||
        CASE substr(t.published_at,5,3)
            WHEN 'Jan' THEN '01' WHEN 'Feb' THEN '02' WHEN 'Mar' THEN '03'
            WHEN 'Apr' THEN '04' WHEN 'May' THEN '05' WHEN 'Jun' THEN '06'
            WHEN 'Jul' THEN '07' WHEN 'Aug' THEN '08' WHEN 'Sep' THEN '09'
            WHEN 'Oct' THEN '10' WHEN 'Nov' THEN '11' WHEN 'Dec' THEN '12'
        END || '-' || printf('%02d',cast(substr(t.published_at,9,2) AS INTEGER))
        || 'T' || substr(t.published_at,-19,8) || 'Z')
    END)";

fn screen_name(account: &str) -> &str {
    let account = account.trim();
    account.strip_prefix('@').unwrap_or(account)
}

impl Store {
    fn query_schema_version(&self) -> Result<i64> {
        Ok(self
            .connection
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    pub fn query_failures(
        &self,
        account: &str,
        status_filter: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Result<PagedResult<FailureRow>> {
        let page = Page::new(page, page_size);
        let account = screen_name(account);
        let mut from = String::from(
            "FROM archive_retries
             WHERE target_user_id IN (
                 SELECT user_id FROM users WHERE user_id=?1 OR screen_name=?1 COLLATE NOCASE
             )",
        );
        let mut bindings: Vec<&dyn ToSql> = vec![&account];
        match status_filter {
            None | Some("all") => {}
            Some("pending" | "failed") => {
                from.push_str(" AND status=?2");
                bindings.push(&status_filter);
            }
            _ => return Err(invalid("失败记录的状态筛选无效")),
        }
        if self.query_schema_version()? < 2 {
            return Ok(page.result(0, Vec::new()));
        }
        page.query(
            &self.connection,
            &from,
            "tweet_id, media_type, attempts, reason, status='failed'",
            "tweet_id, media_key, target_user_id",
            &bindings,
            |r| {
                Ok(FailureRow {
                    tweet_id: r.get(0)?,
                    kind: r.get(1)?,
                    attempts: r.get(2)?,
                    reason: r.get(3)?,
                    terminal: r.get(4)?,
                })
            },
        )
    }

    pub fn record_run_history(&self, entry: &NewRunHistory) -> Result<i64> {
        Ok(self.connection.query_row(
            "INSERT INTO run_history (
                 target_user_id, screen_name, kind, mode, started_at, finished_at, outcome,
                 pages, added, reused, skipped, pending, failed, bytes, summary
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15) RETURNING run_id",
            params![
                entry.target_user_id,
                entry.screen_name,
                entry.kind,
                entry.mode,
                entry.started_at,
                entry.finished_at,
                entry.outcome,
                entry.pages,
                entry.added,
                entry.reused,
                entry.skipped,
                entry.pending,
                entry.failed,
                entry.bytes,
                entry.summary
            ],
            |r| r.get(0),
        )?)
    }

    pub fn query_run_history(
        &self,
        account: Option<&str>,
        kind: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> Result<PagedResult<RunHistoryRow>> {
        let page = Page::new(page, page_size);
        if self.query_schema_version()? < 7 {
            return Ok(page.result(0, Vec::new()));
        }
        let mut from = String::from("FROM run_history WHERE 1");
        let mut bindings: Vec<&dyn ToSql> = Vec::new();
        let account = account.map(screen_name);
        if account.is_some() {
            from.push_str(
                " AND (target_user_id IN (SELECT user_id FROM users WHERE screen_name=?1 COLLATE NOCASE)
                  OR (target_user_id IS NULL AND screen_name=?1 COLLATE NOCASE))",
            );
            bindings.push(&account);
        }
        if kind.is_some() {
            from.push_str(" AND kind=?");
            bindings.push(&kind);
        }
        page.query(
            &self.connection,
            &from,
            "run_id, target_user_id, screen_name, kind, mode, started_at, finished_at,
             outcome, pages, added, reused, skipped, pending, failed, bytes, summary",
            "finished_at DESC, run_id DESC",
            &bindings,
            |r| {
                Ok(RunHistoryRow {
                    run_id: r.get(0)?,
                    target_user_id: r.get(1)?,
                    screen_name: r.get(2)?,
                    kind: r.get(3)?,
                    mode: r.get(4)?,
                    started_at: r.get(5)?,
                    finished_at: r.get(6)?,
                    outcome: r.get(7)?,
                    pages: r.get(8)?,
                    added: r.get(9)?,
                    reused: r.get(10)?,
                    skipped: r.get(11)?,
                    pending: r.get(12)?,
                    failed: r.get(13)?,
                    bytes: r.get(14)?,
                    summary: r.get(15)?,
                })
            },
        )
    }

    pub fn query_media_items(&self, filter: &MediaQuery) -> Result<PagedResult<MediaItemRow>> {
        let page = Page::new(filter.page, filter.page_size);
        let mut from = String::from(
            "FROM media_sources s
             JOIN media_entities e ON e.entity_id=s.entity_id
             JOIN tweets t ON t.tweet_id=s.tweet_id
             JOIN users target ON target.user_id=s.target_user_id
             JOIN users author ON author.user_id=t.author_user_id
             WHERE 1",
        );
        let mut bindings: Vec<&dyn ToSql> = Vec::new();
        let account = filter.account.as_deref().map(screen_name);
        if account.is_some() {
            // 直接限制来源的账号 ID，使 SQLite 可以使用按账号和类型建立的索引。
            from.push_str(" AND s.target_user_id IN (SELECT user_id FROM users WHERE screen_name=? COLLATE NOCASE)");
            bindings.push(&account);
        }
        if filter.media_type.is_some() {
            from.push_str(" AND s.media_type=?");
            bindings.push(&filter.media_type);
        }
        let pattern = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                format!(
                    "%{}%",
                    s.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            });
        if pattern.is_some() {
            from.push_str(r" AND (t.text LIKE ? ESCAPE '\' OR s.original_filename LIKE ? ESCAPE '\' OR t.tweet_id LIKE ? ESCAPE '\')");
            bindings.extend([&pattern as &dyn ToSql; 3]);
        }
        if filter.date_start.is_some() {
            from.push_str(&format!(" AND {MEDIA_DATE} >= julianday(?)"));
            bindings.push(&filter.date_start);
        }
        if let Some(end) = &filter.date_end {
            if end.len() == 10 {
                from.push_str(&format!(" AND {MEDIA_DATE} < julianday(?, '+1 day')"));
            } else {
                from.push_str(&format!(" AND {MEDIA_DATE} <= julianday(?)"));
            }
            bindings.push(end);
        }
        let direction = if filter.sort.as_deref() == Some("oldest") {
            "ASC"
        } else {
            "DESC"
        };
        page.query(
            &self.connection,
            &from,
            "e.entity_id, target.screen_name, author.screen_name,
             coalesce(author.display_name,author.screen_name), s.tweet_id, coalesce(t.text,''),
             t.published_at, s.media_type, e.mime_type, e.byte_length, s.original_filename, e.relative_path",
            &format!("{MEDIA_DATE} {direction}, t.tweet_id {direction}, s.source_id {direction}"),
            &bindings,
            |r| {
                Ok(MediaItemRow {
                    entity_id: r.get(0)?,
                    target_screen_name: r.get(1)?,
                    author_screen_name: r.get(2)?,
                    author_display_name: r.get(3)?,
                    tweet_id: r.get(4)?,
                    tweet_text: r.get(5)?,
                    published_at: r.get(6)?,
                    media_type: r.get(7)?,
                    mime_type: r.get(8)?,
                    byte_length: r.get(9)?,
                    original_filename: r.get(10)?,
                    relative_path: r.get(11)?,
                })
            },
        )
    }

    pub fn media_file_for_entity(&self, entity_id: i64) -> Result<Option<(PathBuf, String, u64)>> {
        let entry: Option<(String, String)> = self
            .connection
            .query_row(
                "SELECT relative_path, mime_type FROM media_entities WHERE entity_id=?1",
                [entity_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((relative, mime)) = entry else {
            return Ok(None);
        };
        let path = media_path(&std::path::absolute(self.root())?, &relative)?;
        match fs::metadata(&path) {
            // Range 与 Content-Length 必须以磁盘上的实际字节数为准；索引长度只用于完整性校验。
            Ok(info) if info.is_file() => Ok(Some((path, mime, info.len()))),
            Ok(_) => Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn get_ui_preferences(&self) -> Result<BTreeMap<String, String>> {
        if self.query_schema_version()? < 7 {
            return Ok(BTreeMap::new());
        }
        let mut q = self
            .connection
            .prepare("SELECT key, value FROM ui_preferences")?;
        let values = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(values)
    }

    pub fn set_ui_preference(&self, key: &str, value: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO ui_preferences (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}
