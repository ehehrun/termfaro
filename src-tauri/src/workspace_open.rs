use crate::{
    session_windows::SessionWindows,
    storage::{self, WorkspaceImportFile},
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, EventTarget, Manager, WebviewWindow};

const MAX_REQUESTS: usize = 8;

#[derive(Default)]
pub(crate) struct Requests(Mutex<Pending>);

#[derive(Default)]
struct Pending {
    paths: VecDeque<PathBuf>,
    claiming: bool,
    overflowed: bool,
}

fn is_backup(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("tto"))
}

pub(crate) fn argument_paths(
    args: impl IntoIterator<Item = PathBuf>,
    cwd: Option<&Path>,
) -> Vec<PathBuf> {
    args.into_iter()
        .skip(1)
        .filter(|path| is_backup(path))
        .filter_map(|path| {
            if path.is_absolute() {
                Some(path)
            } else {
                cwd.map(|directory| directory.join(path))
                    .filter(|path| path.is_absolute())
            }
        })
        .collect()
}

fn wake(app: &AppHandle) {
    if let Err(error) = app.emit_to(
        EventTarget::webview_window("main"),
        "workspace-import-requested",
        (),
    ) {
        eprintln!("Termfaro backup notification: {error}");
    }
}

pub(crate) fn enqueue(app: &AppHandle, paths: impl IntoIterator<Item = PathBuf>) -> bool {
    let requests = app.state::<Requests>();
    let Ok(mut pending) = requests.0.lock() else {
        eprintln!("Termfaro backup request queue is unavailable");
        return false;
    };
    let mut received = false;
    for path in paths
        .into_iter()
        .filter(|path| path.is_absolute() && is_backup(path))
    {
        received = true;
        if pending.paths.len() + usize::from(pending.claiming) == MAX_REQUESTS {
            pending.overflowed = true;
            break;
        }
        pending.paths.push_back(path);
    }
    drop(pending);
    if received {
        wake(app);
    }
    received
}

#[tauri::command]
pub(crate) async fn claim_workspace_import(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<Option<WorkspaceImportFile>, String> {
    if window.label() != "main" {
        return Err("仅主窗口可以导入备份。".into());
    }
    let owner = app.state::<SessionWindows>().owner(window.label())?;
    tauri::async_runtime::spawn_blocking(move || {
        let requests = app.state::<Requests>();
        let path = {
            let mut pending = requests.0.lock().map_err(|error| error.to_string())?;
            if pending.claiming {
                return Ok(None);
            }
            if std::mem::take(&mut pending.overflowed) {
                drop(pending);
                wake(&app);
                return Err("打开的备份文件太多，部分文件未加入导入队列。".into());
            }
            let Some(path) = pending.paths.pop_front() else {
                return Ok(None);
            };
            pending.claiming = true;
            path
        };
        let selected = storage::stage_workspace_import(&path, &owner);
        let mut pending = requests.0.lock().map_err(|error| error.to_string())?;
        pending.claiming = false;
        if !owner.is_alive() {
            pending.paths.push_front(path);
            drop(pending);
            wake(&app);
            return Ok(None);
        }
        if matches!(selected, Ok(None)) {
            pending.paths.push_front(path);
        } else if !pending.paths.is_empty() || pending.overflowed {
            drop(pending);
            wake(&app);
        }
        selected
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_open_uses_the_sender_directory_and_keeps_the_complete_file_name() {
        let cwd = std::env::current_dir().unwrap();
        let absolute = cwd.join("另一个.tto");
        let args = [
            PathBuf::from("ignored.tto"),
            PathBuf::from("--argument"),
            PathBuf::from("子目录/主机 #1.TTO"),
            PathBuf::from("legacy.termato"),
            absolute.clone(),
        ];
        assert_eq!(
            argument_paths(args.clone(), Some(&cwd)),
            [cwd.join("子目录/主机 #1.TTO"), absolute.clone()]
        );
        assert_eq!(argument_paths(args, None), [absolute]);
    }
}
