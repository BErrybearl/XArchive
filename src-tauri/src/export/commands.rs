use super::*;
use crate::server::{
    AppState,
    api::{ApiError, ApiResult},
    jobs::{TaskStatus, history_count, new_history, record_history, require_initialized},
    open_directory,
};
use std::sync::Arc;

pub(crate) type ExportAccess = TaskStatus<Progress>;

#[cfg(test)]
pub(super) fn with_storage_lock<T>(
    access: &crate::StorageAccess,
    task: impl FnOnce() -> std::result::Result<T, String>,
) -> std::result::Result<T, String> {
    let _guard = access.try_acquire()?;
    task()
}

fn remembered(path: &Path) -> Result<Option<PathBuf>> {
    storage::check_path(path)?;
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(storage::friendly_path(
        &serde_json::from_slice::<PathBuf>(&fs::read(path)?)
            .map_err(|_| invalid("导出目录设置格式无效"))?,
    )))
}

fn remember(path: &Path, directory: &Path) -> Result<()> {
    storage::check_path(path)?;
    fs::create_dir_all(path.parent().ok_or_else(|| invalid("无法定位导出设置"))?)?;
    atomic_write(
        path,
        &serde_json::to_vec(&storage::friendly_path(directory))
            .map_err(|_| invalid("无法保存导出目录"))?,
    )
}

pub(crate) fn get_export_directory(state: &AppState) -> ApiResult<Option<String>> {
    let root = state.root()?;
    Ok(remembered(&state.export_settings_path(&root)?)?
        .map(|path| path.to_string_lossy().into_owned()))
}

pub(crate) fn choose_export_directory(
    state: &AppState,
    path: Option<PathBuf>,
) -> ApiResult<Option<String>> {
    let root = state.root()?;
    let path = match path {
        Some(path) => Some(path),
        None => {
            let mut dialog = rfd::FileDialog::new().set_title("选择导出目录");
            if let Some(path) = remembered(&state.export_settings_path(&root)?)? {
                storage::check_path(&path)?;
                if path.is_dir() {
                    dialog = dialog.set_directory(path);
                }
            }
            dialog.pick_folder()
        }
    };
    let Some(path) = path else { return Ok(None) };
    let _guard = state.acquire_storage()?;
    if state.root()? != root {
        return Err(ApiError::conflict("数据目录已改变，请重新选择导出目录"));
    }
    let path = validate_output(&root, &path)?;
    remember(&state.export_settings_path(&root)?, &path)?;
    Ok(Some(
        storage::friendly_path(&path).to_string_lossy().into_owned(),
    ))
}

pub(crate) fn open_export_directory(state: &AppState, directory: Option<PathBuf>) -> ApiResult<()> {
    let root = state.root()?;
    let remembered = remembered(&state.export_settings_path(&root)?)?;
    let path = directory
        .or_else(|| remembered.clone())
        .ok_or_else(|| ApiError::bad("请先选择导出目录"))?;
    let resolved = paths::resolved(&path)?;
    let status = state.export.status()?;
    let allowed = remembered
        .iter()
        .map(PathBuf::as_path)
        .chain(
            status
                .accounts
                .iter()
                .map(|result| Path::new(&result.directory)),
        )
        .any(|allowed| paths::resolved(allowed).is_ok_and(|path| path == resolved));
    if !allowed {
        return Err(ApiError::bad("请选择导出目录或使用本次导出结果中的位置"));
    }
    let path = validate_output(&root, &path)?;
    open_directory(&path)
}

pub(crate) fn start_export(state: &Arc<AppState>, options: Options) -> ApiResult<Progress> {
    options.validate()?;
    state.start_job("xarchive-export", move |state, root| {
        require_initialized(root)?;
        let path = state.export_settings_path(root)?;
        let output = match &options.output_directory {
            Some(directory) => directory.clone(),
            None => remembered(&path)?.ok_or_else(|| ApiError::bad("请先选择导出目录"))?,
        };
        let output = validate_output(root, &output)?;
        remember(&path, &output)?;
        let initial = state.export.begin(Progress {
            running: true,
            stage: "准备导出".into(),
            started_at: now(),
            ..Default::default()
        })?;
        Ok((initial, move |state: &AppState, root: &Path| {
            let mut progress = run(root, &output, &options, &state.export.cancel, |p| {
                if p.running {
                    state.export.update(p);
                }
            });
            let mode = match options.mode {
                Mode::Full => "full",
                Mode::Incremental => "incremental",
            };
            let mut entry = new_history("export", mode, progress.started_at);
            entry.target_user_id = options.account;
            entry.outcome.clone_from(&progress.outcome);
            entry.added = history_count(progress.copied);
            entry.skipped = history_count(progress.skipped);
            entry.failed = history_count(progress.issues.len() as u64);
            entry.bytes = history_count(progress.bytes);
            entry.summary = progress
                .error
                .clone()
                .or_else(|| progress.logs.back().cloned())
                .unwrap_or_else(|| progress.stage.clone());
            if let Err(error) = record_history(root, entry) {
                progress.logs.push_back(error);
            }
            state.export.update(progress);
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembered_directory_roundtrip_without_global_settings() {
        let d = super::super::tests::fixture_directory();
        let file = d.path().join("settings/export-directory.json");
        assert!(remembered(&file).unwrap().is_none());
        remember(&file, d.path()).unwrap();
        assert_eq!(remembered(&file).unwrap().as_deref(), Some(d.path()));
        let canonical = d.path().canonicalize().unwrap();
        remember(&file, &canonical).unwrap();
        let saved: PathBuf = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved, storage::friendly_path(&canonical));
        assert!(!saved.to_string_lossy().starts_with(r"\\?\"));
    }
}
