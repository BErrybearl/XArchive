pub(crate) mod api;
mod assets;
mod instance;
pub(crate) mod jobs;
mod media;
mod security;
#[cfg(test)]
mod tests;

use crate::{StorageAccess, archive, auth, export, layout_commands, legacy, platform, storage};
use api::{ApiError, ApiResult};
use instance::{Instance, Marker};
use std::{
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use tiny_http::{Header, Method, Request, Server};

const PORTS: std::ops::RangeInclusive<u16> = 8765..=8864;
const TICK: Duration = Duration::from_millis(150);
const WORKERS: usize = 8;
/// 队列空闲时等待用户操作的时长；入队、恢复等操作会立即唤醒。
const QUEUE_IDLE: Duration = Duration::from_secs(2);
/// 主循环检查退出信号的间隔，不再与请求线程共享短轮询。
const SHUTDOWN_CHECK: Duration = Duration::from_millis(250);

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) port: Option<u16>,
    pub(crate) no_open: bool,
    pub(crate) data: Option<PathBuf>,
}

struct Directory {
    marker: Option<Marker>,
    lock: storage::DirectoryLock,
    root: PathBuf,
}

pub(crate) struct AppState {
    directory_lock: Mutex<Directory>,
    /// 只读连接按数据目录复用；切换目录时清空。
    read_store: Mutex<Option<(PathBuf, storage::Store)>>,
    queue_signal: Mutex<()>,
    queue_wake: Condvar,
    storage_lock: StorageAccess,
    pub(crate) archive: jobs::TaskStatus<archive::Progress>,
    queue: Mutex<archive::queue::ArchiveQueue>,
    pub(crate) export: export::ExportAccess,
    pub(crate) layout: layout_commands::LayoutAccess,
    import: jobs::TaskStatus<jobs::ImportStatus>,
    platform_session: Mutex<platform::Session>,
    login: Mutex<auth::LoginManager>,
    shutdown_flag: AtomicBool,
    port: u16,
    token: String,
    instance_proof: String,
    explicit_data: bool,
    workers: Mutex<Vec<thread::JoinHandle<()>>>,
}

impl AppState {
    fn new(
        root: PathBuf,
        lock: storage::DirectoryLock,
        port: u16,
        explicit_data: bool,
    ) -> Result<Self, String> {
        let root = canonical_root(&root).map_err(|e| e.to_string())?;
        initialize_existing(&root).map_err(|e| e.to_string())?;
        let token = security::new_token()?;
        let marker =
            Marker::write(&root, &Instance::new(port, &token)).map_err(|e| e.to_string())?;
        let instance_proof = instance::proof_for(&token);
        let mut login = auth::LoginManager::default();
        login.retry_cleanup(&root);
        Ok(Self {
            directory_lock: Mutex::new(Directory {
                marker: Some(marker),
                lock,
                root,
            }),
            read_store: Mutex::new(None),
            queue_signal: Mutex::new(()),
            queue_wake: Condvar::new(),
            storage_lock: StorageAccess(Mutex::new(())),
            archive: Default::default(),
            queue: Default::default(),
            export: Default::default(),
            layout: Default::default(),
            import: Default::default(),
            platform_session: Default::default(),
            login: Mutex::new(login),
            shutdown_flag: AtomicBool::new(false),
            port,
            token,
            instance_proof,
            explicit_data,
            workers: Default::default(),
        })
    }

    pub(crate) fn root(&self) -> ApiResult<PathBuf> {
        Ok(lock(&self.directory_lock)?.root.clone())
    }

    pub(crate) fn acquire_storage(&self) -> ApiResult<MutexGuard<'_, ()>> {
        let guard = self
            .storage_lock
            .try_acquire()
            .map_err(ApiError::conflict)?;
        if self.is_stopping() {
            return Err(ApiError::conflict("本地服务正在退出"));
        }
        Ok(guard)
    }

    fn login_idle(&self) -> ApiResult<()> {
        if try_lock(&self.login, "登录操作正在进行")?.is_pending() {
            return Err(ApiError::conflict(auth::AuthError::Busy.to_string()));
        }
        Ok(())
    }

    fn is_stopping(&self) -> bool {
        self.shutdown_flag.load(Ordering::Acquire)
    }

    fn shutdown(&self) {
        self.shutdown_flag.store(true, Ordering::Release);
        self.wake_queue();
        self.cancel_jobs();
        let mut queue = lock_recover(&self.queue);
        queue.pause(Some("本地服务正在退出".into()));
        queue.clear_finished_and_queued();
    }

    fn cancel_jobs(&self) {
        self.archive.stop();
        self.export.stop();
        self.layout.stop();
        self.import.stop();
    }

    fn read_store(&self) -> ApiResult<ReadStore<'_>> {
        self.read_store_if_initialized()?
            .ok_or_else(|| ApiError::missing("数据目录尚未初始化"))
    }

    /// 媒体与查询请求共用同一个只读连接，避免每个请求重新打开并校验数据库。
    fn read_store_if_initialized(&self) -> ApiResult<Option<ReadStore<'_>>> {
        let cache = self.cached_read_store()?;
        Ok(cache.is_some().then_some(ReadStore(cache)))
    }

    fn cached_read_store(&self) -> ApiResult<MutexGuard<'_, Option<(PathBuf, storage::Store)>>> {
        let root = self.root()?;
        let mut cache = lock(&self.read_store)?;
        if let Some((cached, _)) = cache.as_ref()
            && *cached == root
        {
            return Ok(cache);
        }
        *cache = if database_exists(&root)? {
            let store = storage::Store::open_readonly(&root)?;
            Some((root, store))
        } else {
            None
        };
        Ok(cache)
    }

    /// 入队、恢复或退出时唤醒队列调度，避免定时空转。
    pub(crate) fn wake_queue(&self) {
        self.queue_wake.notify_all();
    }

    fn wait_queue(&self, timeout: Duration) {
        let guard = lock_recover(&self.queue_signal);
        let _ = self.queue_wake.wait_timeout(guard, timeout);
    }

    fn with_store<T>(
        &self,
        action: impl FnOnce(&mut storage::Store) -> storage::Result<T>,
    ) -> ApiResult<T> {
        let _guard = self.acquire_storage()?;
        let root = self.root()?;
        let mut store = storage::Store::open(&root)?;
        Ok(action(&mut store)?)
    }

    fn fallback_settings(&self) -> ApiResult<archive::Settings> {
        if self.explicit_data {
            return Ok(archive::Settings::default());
        }
        archive::load_settings(&archive::settings_path()?).map_err(ApiError::internal)
    }

    pub(crate) fn export_settings_path(&self, root: &Path) -> storage::Result<PathBuf> {
        if self.explicit_data {
            Ok(root.join("export-directory.json"))
        } else {
            Ok(storage::default_root()?.with_file_name("export-directory.json"))
        }
    }

    fn switch_directory(&self, path: &Path) -> ApiResult<storage::StorageStatus> {
        let _guard = self.acquire_storage()?;
        self.login_idle()?;
        let root = canonical_root(path)?;
        legacy::validate_destination(&root)?;
        let mut directory = lock(&self.directory_lock)?;
        if directory.root == root {
            return Ok(storage::status(&root)?);
        }
        let mut queue = lock(&self.queue)?;
        if queue
            .snapshot()
            .items
            .iter()
            .any(|item| item.status == archive::queue::QueueItemStatus::Queued)
        {
            return Err(ApiError::conflict(
                "请先清空待执行的归档任务，再切换数据目录",
            ));
        }
        let instance = Instance::new(self.port, &self.token);
        let Directory {
            lock: directory_lock,
            marker,
            ..
        } = &mut *directory;
        let (status, new_marker) = directory_lock
            .switch(&root, || {
                initialize_existing(&root)?;
                let new_marker = Marker::write(&root, &instance)?;
                // 先完成目标目录的状态校验，失败时保留原目录标记与路径。
                let status = if self.explicit_data {
                    storage::status(&root)?
                } else {
                    storage::select_location(&root)?
                };
                Ok((status, new_marker))
            })
            .map_err(ApiError::from)?;
        // 校验通过后一次性更新标记与数据目录路径。
        *marker = Some(new_marker);
        directory.root = root;
        *lock(&self.read_store)? = None;
        *queue = Default::default();
        *lock(&self.platform_session)? = Default::default();
        lock(&self.login)?.retry_cleanup(&directory.root);
        self.archive.clear();
        self.export.clear();
        self.layout.clear();
        self.import.clear();
        Ok(status)
    }

    pub(crate) fn start_job<T, F>(
        self: &Arc<Self>,
        name: &'static str,
        prepare: impl FnOnce(&Self, &Path) -> ApiResult<(T, F)> + Send + 'static,
    ) -> ApiResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Self, &Path) + Send + 'static,
    {
        let mut workers = lock(&self.workers)?;
        workers.retain(|worker| !worker.is_finished());
        let (ready, result) = std::sync::mpsc::sync_channel(1);
        let state = Arc::clone(self);
        let worker = thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let setup = || {
                    let guard = state.acquire_storage()?;
                    state.login_idle()?;
                    let root = state.root()?;
                    let (initial, run) = prepare(&state, &root)?;
                    Ok((guard, root, initial, run))
                };
                match setup() {
                    Ok((_guard, root, initial, run)) => {
                        if state.is_stopping() {
                            state.cancel_jobs();
                        }
                        let _ = ready.send(Ok(initial));
                        // 后台任务 panic 也要收尾，避免界面一直显示进行中。
                        let panicked =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                run(&state, &root)
                            }));
                        if panicked.is_err() {
                            state.reset_after_panic();
                        }
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
            })
            .map_err(|_| ApiError::internal("无法启动后台任务"))?;
        workers.push(worker);
        drop(workers);
        result
            .recv()
            .map_err(|_| ApiError::internal("后台任务未能启动"))?
    }
}

/// 后台任务 panic 后锁会带毒；恢复内部状态比让服务永久不可用更安全。
pub(crate) fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> ApiResult<MutexGuard<'_, T>> {
    Ok(lock_recover(mutex))
}

fn try_lock<'a, T>(mutex: &'a Mutex<T>, message: &str) -> ApiResult<MutexGuard<'a, T>> {
    match mutex.try_lock() {
        Ok(guard) => Ok(guard),
        Err(std::sync::TryLockError::Poisoned(error)) => Ok(error.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => Err(ApiError::conflict(message)),
    }
}

fn canonical_root(path: &Path) -> storage::Result<PathBuf> {
    storage::check_path(path)?;
    let root = storage::friendly_path(&path.canonicalize()?);
    if !root.is_dir() {
        return Err(storage::StorageError::Invalid(
            "请选择有效的数据目录".into(),
        ));
    }
    Ok(root)
}

fn database_exists(root: &Path) -> storage::Result<bool> {
    let path = root.join("archive.sqlite3");
    storage::check_path(&path)?;
    Ok(path.try_exists()?)
}

fn initialize_existing(root: &Path) -> storage::Result<()> {
    if database_exists(root)? {
        storage::Store::open(root)?;
    }
    Ok(())
}

pub(crate) fn open_directory(path: &Path) -> ApiResult<()> {
    storage::check_path(path)?;
    if !path.is_dir() {
        return Err(ApiError::missing("目录不存在"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer.exe")
            .arg(storage::friendly_path(path))
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|_| ApiError::internal("无法打开目录"))?;
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        })
        .arg(path)
        .spawn()
        .map_err(|_| ApiError::internal("无法打开目录"))?;
    }
    Ok(())
}

fn bind(port: Option<u16>) -> Result<Server, String> {
    let automatic = port.is_none();
    for port in port.map_or(PORTS, |port| port..=port) {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
            Ok(listener) => {
                return Server::from_listener(listener, None)
                    .map_err(|e| format!("无法启动本地 HTTP 服务：{e}"));
            }
            Err(e)
                if automatic
                    && (e.kind() == std::io::ErrorKind::AddrInUse
                        || (cfg!(windows) && e.raw_os_error() == Some(10013))) => {}
            Err(e) => return Err(format!("无法监听本机端口 {port}：{e}")),
        }
    }
    Err("本机端口 8765–8864 均不可用".into())
}

pub(crate) fn serve(options: Options) -> Result<(), String> {
    let explicit_data = options.data.is_some();
    let root = match options.data {
        Some(path) => std::path::absolute(path).map_err(|e| e.to_string())?,
        None => storage::configured_root().map_err(|e| e.to_string())?,
    };
    legacy::validate_destination(&root).map_err(|e| e.to_string())?;
    let open_existing = |existing: Instance| {
        if options.no_open {
            Ok(())
        } else {
            instance::open_browser(&existing.url)
        }
    };
    if let Some(existing) = Instance::probe(&root) {
        return open_existing(existing);
    }
    let directory = match storage::DirectoryLock::acquire(&root) {
        Ok(directory) => directory,
        Err(error) => {
            // 另一个进程可能已拿到锁，正准备写入实例信息。
            for _ in 0..6 {
                thread::sleep(TICK);
                if let Some(existing) = Instance::probe(&root) {
                    return open_existing(existing);
                }
            }
            return Err(error.to_string());
        }
    };
    let server = bind(options.port)?;
    let port = server.server_addr().to_ip().expect("TCP listener").port();
    let state = Arc::new(AppState::new(root, directory, port, explicit_data)?);
    let url = Instance::new(port, &state.token).url;
    let _interrupt = instance::ConsoleInterrupt::install();
    serve_bound(server, state, || {
        if !options.no_open {
            instance::open_browser(&url)?;
        }
        Ok(())
    })
}

fn serve_bound(
    server: Server,
    state: Arc<AppState>,
    on_ready: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let result = thread::scope(|scope| {
        scope.spawn(|| state.schedule_queue());
        // 阻塞等待请求，不再让每个请求线程按短间隔空转唤醒。
        for _ in 0..WORKERS {
            scope.spawn(|| {
                let mut consecutive_errors = 0;
                while !state.is_stopping() {
                    match server.recv() {
                        Ok(request) => {
                            consecutive_errors = 0;
                            respond(request, &state);
                        }
                        Err(_) => {
                            consecutive_errors += 1;
                            if consecutive_errors >= 3 {
                                state.shutdown();
                            }
                        }
                    }
                }
            });
        }
        let ready = on_ready().inspect_err(|_| state.shutdown());
        while !state.is_stopping() {
            if instance::ConsoleInterrupt::requested() {
                state.shutdown();
                break;
            }
            thread::sleep(SHUTDOWN_CHECK);
        }
        // recv() 是阻塞的，退出时逐个唤醒等待中的请求线程。
        for _ in 0..WORKERS {
            server.unblock();
        }
        ready
    });
    for worker in lock_recover(&state.workers).drain(..) {
        let _ = worker.join();
    }
    if let Ok(root) = state.root() {
        let _ = lock_recover(&state.login).cancel(&root);
    }
    lock_recover(&state.directory_lock).marker.take();
    result
}

/// 持有缓存锁的只读句柄；同一时刻只有一个读请求使用连接（每次查询都是毫秒级）。
struct ReadStore<'a>(MutexGuard<'a, Option<(PathBuf, storage::Store)>>);

impl std::ops::Deref for ReadStore<'_> {
    type Target = storage::Store;

    fn deref(&self) -> &storage::Store {
        &self.0.as_ref().expect("cached read store is initialized").1
    }
}

type Response = tiny_http::Response<Box<dyn std::io::Read + Send>>;

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid HTTP header")
}

fn bytes(status: u16, mime: &str, data: Vec<u8>) -> Response {
    tiny_http::Response::from_data(data)
        .with_status_code(status)
        .with_header(header("Content-Type", mime))
        .boxed()
}

/// 内嵌静态资源直接借用常量字节，响应期间不复制整份文件。
fn static_bytes(status: u16, mime: &str, data: &'static [u8]) -> Response {
    tiny_http::Response::new(
        tiny_http::StatusCode(status),
        vec![header("Content-Type", mime)],
        data,
        Some(data.len()),
        None,
    )
    .with_chunked_threshold(usize::MAX)
    .boxed()
}

fn respond(mut request: Request, state: &Arc<AppState>) {
    let url = request.url().to_owned();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let response = route(&mut request, state, path, query)
        .unwrap_or_else(ApiError::response)
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("X-Frame-Options", "DENY"));
    let _ = request.respond(response);
}

fn route(
    request: &mut Request,
    state: &Arc<AppState>,
    path: &str,
    query: &str,
) -> ApiResult<Response> {
    if security::loopback_host(request, state.port).is_none() {
        return Err(ApiError::forbidden());
    }
    if path == "/api/ping" && matches!(request.method(), Method::Get | Method::Head) {
        return Ok(api::json(&instance::Ping {
            ok: true,
            data_dir: state.root()?.to_string_lossy().into_owned(),
        })?
        .with_header(header("X-XArchive-Instance", &state.instance_proof)));
    }
    if path.starts_with("/api/") || path.starts_with("/media-file/") {
        if !security::authorized(request, state.port, &state.token) {
            return Err(ApiError::forbidden());
        }
        if let Some(id) = path.strip_prefix("/media-file/")
            && matches!(request.method(), Method::Get | Method::Head)
        {
            return media::serve(state, request, id);
        }
        return api::dispatch(request, state, path, query);
    }
    assets::serve(request, path, query, state.port, &state.token)
        .ok_or_else(|| ApiError::missing("请求的资源不存在"))
}
