use crate::{
    platform::client::now,
    server::{
        AppState,
        api::{ApiError, ApiResult},
        jobs::{TaskStatus, history_count, new_history, record_history, require_initialized},
    },
    storage::{self, Layout, LayoutProgress, Store},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) type LayoutAccess = TaskStatus<LayoutProgress>;

pub(crate) fn organize_media(
    state: &Arc<AppState>,
    layout: Layout,
    directory: Option<PathBuf>,
) -> ApiResult<LayoutProgress> {
    state.start_job("xarchive-layout", move |state, root| {
        if let Some(directory) = directory
            && storage::friendly_path(&directory) != root
        {
            return Err(ApiError::conflict("数据目录已改变，请重新确认整理位置"));
        }
        require_initialized(root)?;
        let mut store = Store::open(root)?;
        let started = now();
        let initial = state.layout.begin(LayoutProgress {
            running: true,
            layout,
            stage: "准备整理".into(),
            ..Default::default()
        })?;
        Ok((initial, move |state: &AppState, root: &Path| {
            let mut progress = store.organize_media(layout, &state.layout.cancel, |p| {
                if p.running {
                    state.layout.update(p);
                }
            });
            drop(store);
            let mut history = new_history(
                "layout",
                if layout == Layout::A { "A" } else { "C" },
                started,
            );
            history.outcome = if progress.error.is_some() {
                "incomplete"
            } else if progress.stopped {
                "stopped"
            } else {
                "completed"
            }
            .into();
            history.added = history_count(progress.renamed);
            history.summary = progress
                .error
                .clone()
                .unwrap_or_else(|| progress.stage.clone());
            if let Err(error) = record_history(root, history) {
                progress.error = Some(match progress.error {
                    Some(existing) => format!("{existing}；{error}"),
                    None => error,
                });
            }
            state.layout.update(progress);
        }))
    })
}
