use super::{AppState, Response, bytes, jobs, lock, open_directory, try_lock};
use crate::{archive, auth, export, layout_commands, licenses, platform, storage};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json as object};
use std::{collections::BTreeMap, io::Read, path::PathBuf, sync::Arc};
use tiny_http::{Method, Request};

const BODY_LIMIT: u64 = 512 * 1024;

#[derive(Debug)]
pub(crate) struct ApiError(pub(super) u16, pub(super) String);

pub(crate) type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub(crate) fn bad(message: impl Into<String>) -> Self {
        Self(400, message.into())
    }
    pub(super) fn forbidden() -> Self {
        Self(403, "本地会话验证失败".into())
    }
    pub(crate) fn missing(message: impl Into<String>) -> Self {
        Self(404, message.into())
    }
    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        Self(409, message.into())
    }
    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self(500, message.into())
    }

    pub(super) fn response(self) -> Response {
        let data = serde_json::to_vec(&object!({ "error": self.1 })).expect("JSON error");
        bytes(self.0, "application/json; charset=utf-8", data)
    }
}

impl From<storage::StorageError> for ApiError {
    fn from(error: storage::StorageError) -> Self {
        let message = error.to_string();
        match error {
            storage::StorageError::Invalid(_) if message.contains("已被其他 XArchive") => {
                Self::conflict(message)
            }
            storage::StorageError::Invalid(_) => Self::bad(message),
            storage::StorageError::Io(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Self::missing(message)
            }
            _ => Self::internal(message),
        }
    }
}

impl From<auth::AuthError> for ApiError {
    fn from(error: auth::AuthError) -> Self {
        use auth::AuthError::*;
        let message = error.to_string();
        match error {
            Busy | BrowserInUse | NotReady | RateLimit => Self::conflict(message),
            Data | Proxy | CredentialsFormat | Authentication => Self::bad(message),
            _ => Self::internal(message),
        }
    }
}

impl From<platform::PlatformError> for ApiError {
    fn from(error: platform::PlatformError) -> Self {
        match error.category {
            platform::Category::InvalidTarget | platform::Category::InterfaceChanged => {
                Self::bad(error.message)
            }
            platform::Category::Busy | platform::Category::RateLimit => {
                Self::conflict(error.message)
            }
            _ => Self::internal(error.message),
        }
    }
}

pub(super) fn json(data: &impl Serialize) -> ApiResult<Response> {
    let serialized =
        serde_json::to_vec(data).map_err(|_| ApiError::internal("无法生成响应数据"))?;
    Ok(bytes(200, "application/json; charset=utf-8", serialized))
}

fn ok() -> ApiResult<Response> {
    json(&object!({ "ok": true }))
}

fn body<T: DeserializeOwned>(request: &mut Request) -> ApiResult<T> {
    let mut data = zeroize::Zeroizing::new(Vec::new());
    request
        .as_reader()
        .take(BODY_LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|_| ApiError::bad("无法读取请求内容"))?;
    if data.len() as u64 > BODY_LIMIT {
        return Err(ApiError::bad("请求内容过长"));
    }
    let data = if data.is_empty() {
        &b"{}"[..]
    } else {
        &data[..]
    };
    serde_json::from_slice(data).map_err(|_| ApiError::bad("请求的 JSON 内容或字段无效"))
}

fn options<T: DeserializeOwned>(request: &mut Request, key: &str) -> ApiResult<T> {
    let mut value: Value = body(request)?;
    let value = options_value(&mut value, key).unwrap_or(value);
    serde_json::from_value(value).map_err(|_| ApiError::bad("请求的任务选项无效"))
}

fn options_value(input: &mut Value, key: &str) -> Option<Value> {
    input.get_mut(key).map(Value::take)
}

struct Query(BTreeMap<String, String>);

impl Query {
    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    }

    fn number<T: std::str::FromStr>(&self, key: &str, default: T) -> ApiResult<T> {
        self.get(key).map_or(Ok(default), |value| {
            value
                .parse()
                .map_err(|_| ApiError::bad(format!("查询参数 {key} 无效")))
        })
    }

    fn page(&self, default_size: u32) -> ApiResult<(u32, u32)> {
        Ok((
            self.number("page", 1_u32)?.max(1),
            self.number("page_size", default_size)?.clamp(1, 200),
        ))
    }
}

#[derive(Default, Deserialize)]
struct PathInput {
    path: Option<PathBuf>,
}

#[derive(Deserialize)]
struct AccountInput {
    #[serde(alias = "name", alias = "screen_name", alias = "target")]
    account: String,
}

#[derive(Deserialize)]
struct TargetInput {
    #[serde(alias = "account", alias = "screen_name")]
    target: String,
}

#[derive(Deserialize)]
struct ArchiveStart {
    #[serde(alias = "account", alias = "screen_name")]
    target: String,
    mode: archive::Mode,
    filter: Option<archive::Filter>,
    #[serde(default)]
    include_timeline: bool,
    #[serde(flatten)]
    preferences: archive::Preferences,
}

#[derive(Deserialize)]
struct QueueInput {
    #[serde(default)]
    accounts: Vec<String>,
    #[serde(default, alias = "target", alias = "screen_name")]
    account: Option<String>,
    mode: Option<archive::Mode>,
}

#[derive(Deserialize)]
struct PreferenceInput {
    key: String,
    value: Value,
}

#[derive(Deserialize)]
struct ScopeInput {
    scope: storage::DeleteScope,
    options: Option<storage::DeleteOptions>,
    #[serde(flatten)]
    fields: storage::DeleteOptions,
}

pub(super) fn dispatch(
    request: &mut Request,
    state: &Arc<AppState>,
    path: &str,
    query: &str,
) -> ApiResult<Response> {
    let query = Query(
        url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect(),
    );
    let method = match request.method() {
        Method::Head => Method::Get,
        method => method.clone(),
    };
    match (&method, path) {
        (Method::Get, "/api/program") => json(&object!({
            "name": "XArchive",
            "version": env!("CARGO_PKG_VERSION"),
            "development": cfg!(debug_assertions),
            "port": state.port,
            "data_initialized": super::database_exists(&state.root()?)?,
        })),
        (Method::Get, "/api/licenses") => {
            let section = licenses::read(query.number("section", 0_usize)?).map_err(|message| {
                if message == "许可章节不存在" {
                    ApiError::missing(message)
                } else {
                    ApiError::internal(message)
                }
            })?;
            json(&section)
        }
        (Method::Post, "/api/shutdown") => {
            state.shutdown();
            ok()
        }
        (Method::Get, "/api/preferences") => preferences(state),
        (Method::Put, "/api/preferences") => save_preference(state, body(request)?),
        (Method::Get, "/api/storage") => json(&storage::status(&state.root()?)?),
        (Method::Post, "/api/storage/init") => {
            let _guard = state.acquire_storage()?;
            let root = state.root()?;
            storage::Store::open(&root)?;
            json(&storage::status(&root)?)
        }
        (Method::Post, "/api/storage/choose") => {
            let path = body::<PathInput>(request)?.path.or_else(|| {
                rfd::FileDialog::new()
                    .set_title("选择数据目录")
                    .pick_folder()
            });
            json(&path.map(|path| state.switch_directory(&path)).transpose()?)
        }
        (Method::Post, "/api/storage/open-media") => {
            #[derive(Deserialize)]
            struct Input {
                account: Option<String>,
            }
            let input: Input = body(request)?;
            let path = state
                .read_store()?
                .media_directory(input.account.as_deref())?;
            open_directory(&path)?;
            ok()
        }
        (Method::Get, "/api/login") => {
            let root = state.root()?;
            json(&try_lock(&state.login, "登录操作正在进行")?.status(&root)?)
        }
        (Method::Post, "/api/login/begin") => {
            let proxy = body::<ProxyInput>(request)?.proxy;
            let _guard = state.acquire_storage()?;
            let root = state.root()?;
            json(&try_lock(&state.login, "登录操作正在进行")?.begin(&root, &proxy)?)
        }
        (Method::Post, "/api/login/confirm") => {
            let _guard = state.acquire_storage()?;
            let root = state.root()?;
            let mut login = try_lock(&state.login, "登录操作正在进行")?;
            let mut session = try_lock(&state.platform_session, "接口操作正在进行")?;
            json(&login.confirm(&root, &mut session)?)
        }
        (Method::Post, "/api/login/cancel") => {
            let _guard = state.acquire_storage()?;
            let root = state.root()?;
            json(&try_lock(&state.login, "登录操作正在进行")?.cancel(&root)?)
        }
        (Method::Post, "/api/login/manual") => manual_login(state, request),
        (Method::Post, "/api/login/clear-profile") => {
            let _guard = state.acquire_storage()?;
            let root = state.root()?;
            try_lock(&state.login, "登录操作正在进行")?.clear_browser_profile(&root)?;
            ok()
        }
        (Method::Get, "/api/network/route") => network_route(state),
        (Method::Post, "/api/network/proxy") => {
            let proxy = body::<ProxyInput>(request)?.proxy;
            let _guard = state.acquire_storage()?;
            auth::save_proxy(&state.root()?, &proxy)?;
            ok()
        }
        (Method::Post, "/api/network/diagnose") => {
            #[derive(Deserialize)]
            struct Input {
                target: String,
                #[serde(default, alias = "includeTimeline")]
                include_timeline: bool,
            }
            let input: Input = body(request)?;
            let report: platform::DiagnosticReport = state.with_platform(|root, session| {
                platform::diagnose(root, session, &input.target, input.include_timeline)
            })?;
            json(&report)
        }
        (Method::Post, "/api/platform/probe") => {
            let input: TargetInput = body(request)?;
            json(
                &state
                    .with_platform(|root, session| platform::probe(root, session, &input.target))?,
            )
        }
        (Method::Post, "/api/platform/refresh") => json(&state.with_platform(platform::refresh)?),
        (Method::Post, "/api/platform/override") => {
            let mut input: Value = body(request)?;
            let patch = options_value(&mut input, "patch")
                .or_else(|| options_value(&mut input, "patch_json"))
                .unwrap_or(input);
            let patch = match patch {
                Value::String(patch) => patch,
                patch => patch.to_string(),
            };
            state.with_platform(|root, _| platform::params::save_override(root, &patch))??;
            ok()
        }
        (Method::Get, "/api/accounts") => json(&storage::list_archived_accounts(&state.root()?)?),
        (Method::Post, "/api/accounts") => {
            let input: AccountInput = body(request)?;
            let fallback = state.fallback_settings()?;
            json(&state.with_store(|store| store.add_account(&input.account, &fallback))?)
        }
        (Method::Get, "/api/media") => {
            let (page, page_size) = query.page(48)?;
            let filter = storage::MediaQuery {
                account: query.get("account").map(str::to_owned),
                media_type: query
                    .get("media_type")
                    .filter(|value| !value.eq_ignore_ascii_case("all"))
                    .map(str::to_owned),
                query: query.get("q").map(str::to_owned),
                date_start: query.get("date_start").map(str::to_owned),
                date_end: query.get("date_end").map(str::to_owned),
                sort: query.get("sort").map(str::to_owned),
                page,
                page_size,
            };
            paged(state, page, page_size, |store| {
                store.query_media_items(&filter)
            })
        }
        (Method::Get, "/api/history") => {
            let (page, page_size) = query.page(50)?;
            paged(state, page, page_size, |store| {
                store.query_run_history(query.get("account"), query.get("kind"), page, page_size)
            })
        }
        (Method::Get, "/api/archive/status") => json(&state.archive.status()?),
        (Method::Post, "/api/archive/start") => {
            let input: ArchiveStart = options(request, "options")?;
            json(&state.start_archive(archive::Options {
                target: input.target,
                mode: input.mode,
                filter: input.filter.unwrap_or(archive::Filter::All),
                include_timeline: input.include_timeline,
                preferences: input.preferences,
            })?)
        }
        (Method::Post, "/api/archive/stop") => {
            state.archive.stop();
            ok()
        }
        (Method::Get, "/api/queue") => json(&lock(&state.queue)?.snapshot()),
        (Method::Post, "/api/queue/enqueue") => {
            let input: QueueInput = body(request)?;
            let accounts = input
                .accounts
                .into_iter()
                .chain(input.account)
                .map(|account| platform::parser::target_name(&account))
                .collect::<Result<Vec<_>, _>>()?;
            if accounts.is_empty() {
                return Err(ApiError::bad("请至少选择一个归档账号"));
            }
            let added = lock(&state.queue)?
                .enqueue(accounts, input.mode.unwrap_or(archive::Mode::Incremental));
            state.wake_queue();
            json(&added)
        }
        (Method::Post, "/api/queue/enqueue-all-incremental") => {
            let directory = lock(&state.directory_lock)?;
            let accounts = storage::list_archived_accounts(&directory.root)?
                .into_iter()
                .filter(|account| !account.user_id.is_empty())
                .map(|account| account.screen_name)
                .collect();
            let added = lock(&state.queue)?.enqueue(accounts, archive::Mode::Incremental);
            state.wake_queue();
            json(&added)
        }
        (Method::Post, "/api/queue/pause") => {
            lock(&state.queue)?.pause(Some("手动暂停".into()));
            state.wake_queue();
            ok()
        }
        (Method::Post, "/api/queue/resume") => {
            lock(&state.queue)?.resume();
            state.wake_queue();
            ok()
        }
        (Method::Post, "/api/queue/clear") => {
            lock(&state.queue)?.clear_finished_and_queued();
            ok()
        }
        (Method::Get, "/api/export/directory") => {
            json(&object!({ "directory": export::commands::get_export_directory(state)? }))
        }
        (Method::Post, "/api/export/choose-directory") => json(&object!({
            "directory": export::commands::choose_export_directory(state, body::<PathInput>(request)?.path)?,
        })),
        (Method::Post, "/api/export/open-directory") => {
            #[derive(Deserialize)]
            struct Input {
                #[serde(alias = "path")]
                directory: Option<PathBuf>,
            }
            export::commands::open_export_directory(state, body::<Input>(request)?.directory)?;
            ok()
        }
        (Method::Get, "/api/export/status") => json(&state.export.status()?),
        (Method::Post, "/api/export/start") => json(&export::commands::start_export(
            state,
            options(request, "options")?,
        )?),
        (Method::Post, "/api/export/stop") => {
            state.export.stop();
            ok()
        }
        (Method::Get, "/api/layout/status") => json(&state.layout.status()?),
        (Method::Post, "/api/layout/organize") => {
            #[derive(Deserialize)]
            struct Input {
                layout: storage::Layout,
                directory: Option<PathBuf>,
            }
            let input: Input = body(request)?;
            json(&layout_commands::organize_media(
                state,
                input.layout,
                input.directory,
            )?)
        }
        (Method::Post, "/api/layout/stop") => {
            state.layout.stop();
            ok()
        }
        (Method::Post, "/api/legacy/choose") => {
            let path = body::<PathInput>(request)?.path.or_else(|| {
                rfd::FileDialog::new()
                    .set_title("选择旧版 SQLite 库的隔离副本")
                    .add_filter("SQLite 数据库", &["db", "sqlite", "sqlite3"])
                    .pick_file()
            });
            let selection = path.map(|path| -> ApiResult<_> {
                let path = std::path::absolute(path).map_err(|_| ApiError::bad("旧库路径无效"))?;
                jobs::validate_legacy_source(&path)?;
                Ok(object!({ "path": storage::friendly_path(&path), "destination": state.root()? }))
            }).transpose()?;
            json(&selection)
        }
        (Method::Get, "/api/legacy/status") => json(&state.import_status()?),
        (Method::Post, "/api/legacy/import") => {
            #[derive(Deserialize)]
            struct Input {
                #[serde(alias = "source")]
                path: PathBuf,
                destination: Option<PathBuf>,
            }
            let input: Input = body(request)?;
            json(&state.start_import(input.path, input.destination)?)
        }
        (Method::Post, "/api/legacy/stop") => {
            state.stop_import();
            ok()
        }
        (Method::Delete, path) if path.starts_with("/api/queue/items/") => {
            let id = path["/api/queue/items/".len()..]
                .parse()
                .map_err(|_| ApiError::bad("队列条目编号无效"))?;
            let mut queue = lock(&state.queue)?;
            if !queue.cancel_item(id) {
                if queue.snapshot().items.iter().any(|item| item.id == id) {
                    return Err(ApiError::conflict("该条目已开始或已结束"));
                }
                return Err(ApiError::missing("队列条目不存在"));
            }
            state.wake_queue();
            ok()
        }
        (_, path) if path.starts_with("/api/accounts/") => account_route(
            request,
            state,
            &method,
            &path["/api/accounts/".len()..],
            &query,
        ),
        _ => Err(ApiError::missing("请求的接口不存在")),
    }
}

fn account_route(
    request: &mut Request,
    state: &AppState,
    method: &Method,
    path: &str,
    query: &Query,
) -> ApiResult<Response> {
    let (account, action) = path
        .split_once('/')
        .ok_or_else(|| ApiError::missing("请求的账号接口不存在"))?;
    if account.contains(['&', '+']) {
        return Err(ApiError::bad("账号名称无效"));
    }
    let encoded = format!("name={account}");
    let account = url::form_urlencoded::parse(encoded.as_bytes())
        .next()
        .map(|(_, value)| value)
        .ok_or_else(|| ApiError::bad("账号名称无效"))?;
    if account.trim() != account || account.contains(['/', '\\', '&']) {
        return Err(ApiError::bad("账号名称无效"));
    }
    match (method, action) {
        (Method::Get, "settings") => {
            let fallback = state.fallback_settings()?;
            json(&state.read_store()?.account_settings(&account, &fallback)?)
        }
        (Method::Put, "settings") => {
            let mut settings: archive::Settings = options(request, "settings")?;
            settings.target = account.into_owned();
            state.with_store(|store| {
                store.save_account_settings(&settings)?;
                if !state.explicit_data && settings.preferences.validate().is_ok() {
                    archive::save_settings(&archive::settings_path()?, &settings)
                        .map_err(storage::StorageError::Invalid)?;
                }
                Ok(())
            })?;
            ok()
        }
        (Method::Get, "data") => json(&state.read_store()?.account_data(&account)?),
        (Method::Post, "delete-preview") => {
            let input: ScopeInput = body(request)?;
            json(&state.with_store(|store| store.preview_account_delete(&account, input.scope))?)
        }
        (Method::Post, "delete") => {
            let input: ScopeInput = body(request)?;
            let options = input.options.unwrap_or(input.fields);
            if options.preview_token.is_none() {
                return Err(ApiError::bad("请先预览账号数据，再确认删除"));
            }
            json(
                &state.with_store(|store| {
                    store.delete_account_data(&account, input.scope, &options)
                })?,
            )
        }
        (Method::Post, "inspect") => {
            let _guard = state.acquire_storage()?;
            json(&state.read_store()?.inspect_account(&account)?)
        }
        (Method::Post, "reset-progress") => {
            state.with_store(|store| store.reset_account_progress(&account))?;
            ok()
        }
        (Method::Get, "failures") => {
            let (page, page_size) = query.page(50)?;
            let status = query.get("status");
            if !matches!(status, None | Some("all" | "pending" | "failed")) {
                return Err(ApiError::bad("失败记录的状态筛选无效"));
            }
            paged(state, page, page_size, |store| {
                store.query_failures(&account, status, page, page_size)
            })
        }
        _ => Err(ApiError::missing("请求的账号接口不存在")),
    }
}

fn paged<T: Serialize>(
    state: &AppState,
    page: u32,
    page_size: u32,
    query: impl FnOnce(&storage::Store) -> storage::Result<storage::PagedResult<T>>,
) -> ApiResult<Response> {
    let result = state
        .read_store_if_initialized()?
        .map(|store| query(&store))
        .transpose()?
        .unwrap_or(storage::PagedResult {
            items: Vec::new(),
            total: 0,
            page,
            page_size,
        });
    json(&result)
}

fn preferences(state: &AppState) -> ApiResult<Response> {
    let values = state
        .read_store_if_initialized()?
        .map(|store| store.get_ui_preferences())
        .transpose()?
        .unwrap_or_default();
    let text = |key: &str| values.get(key).map(String::as_str);
    let page_size = |key, default| {
        text(key)
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|value| (1..=200).contains(value))
            .unwrap_or(default)
    };
    json(&object!({
        "theme": text("theme").unwrap_or("system"),
        "page_size": page_size("page_size", 50),
        "gallery_page_size": page_size("gallery_page_size", 48),
        "selected_account": text("selected_account").unwrap_or(""),
    }))
}

fn save_preference(state: &AppState, input: PreferenceInput) -> ApiResult<Response> {
    let value = match input.key.as_str() {
        "theme" => input
            .value
            .as_str()
            .filter(|v| matches!(*v, "system" | "light" | "dark"))
            .map(str::to_owned),
        "page_size" | "gallery_page_size" => input
            .value
            .as_u64()
            .or_else(|| input.value.as_str()?.parse().ok())
            .filter(|value| (1..=200).contains(value))
            .map(|value| value.to_string()),
        "selected_account" => {
            if input.value.is_null() {
                Some(String::new())
            } else {
                input
                    .value
                    .as_str()
                    .filter(|v| v.is_empty() || platform::parser::target_name(v).is_ok())
                    .map(str::to_owned)
            }
        }
        _ => None,
    }
    .ok_or_else(|| ApiError::bad("界面设置的名称或取值无效"))?;
    let _guard = state.acquire_storage()?;
    let root = state.root()?;
    jobs::require_initialized(&root)?;
    storage::Store::open(&root)?.set_ui_preference(&input.key, &value)?;
    ok()
}

#[derive(Deserialize)]
struct ProxyInput {
    #[serde(default)]
    proxy: String,
}

fn manual_login(state: &AppState, request: &mut Request) -> ApiResult<Response> {
    #[derive(Deserialize)]
    struct Input {
        #[serde(default)]
        proxy: String,
        #[serde(alias = "authToken")]
        auth_token: String,
        ct0: String,
    }
    let input: Input = body(request)?;
    let auth_token = zeroize::Zeroizing::new(input.auth_token);
    let ct0 = zeroize::Zeroizing::new(input.ct0);
    let _guard = state.acquire_storage()?;
    let root = state.root()?;
    let mut login = try_lock(&state.login, "登录操作正在进行")?;
    let mut session = try_lock(&state.platform_session, "接口操作正在进行")?;
    json(&login.manual(&root, &input.proxy, auth_token, ct0, &mut session)?)
}

fn network_route(state: &AppState) -> ApiResult<Response> {
    let proxy = auth::platform_proxy(&state.root()?)?;
    let plan = platform::proxy::ProxyPlan::resolve(&proxy)?;
    let url = url::Url::parse("https://x.com/").expect("static URL");
    let route = if plan.endpoint(&url).is_none() {
        "直连"
    } else if proxy.is_empty() {
        "系统代理"
    } else {
        "代理"
    };
    json(&route)
}
