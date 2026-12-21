use crate::{crypto, models::Workspace, storage};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};
use tauri::Manager;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CloudProvider {
    Icloud,
    Google,
    Onedrive,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudSyncFolders {
    pub icloud: String,
    pub google: String,
    pub onedrive: String,
}

impl CloudSyncFolders {
    pub(crate) fn validate(&self) -> Result<(), String> {
        for folder in [&self.icloud, &self.google, &self.onedrive] {
            if folder.is_empty() {
                continue;
            }
            if folder.len() > 32768 || folder.contains('\0') || !Path::new(folder).is_absolute() {
                return Err("同步文件夹需要有效的绝对路径。".into());
            }
        }
        Ok(())
    }

    fn get(&self, provider: CloudProvider) -> &str {
        match provider {
            CloudProvider::Icloud => &self.icloud,
            CloudProvider::Google => &self.google,
            CloudProvider::Onedrive => &self.onedrive,
        }
    }

    pub(crate) fn set(&mut self, provider: CloudProvider, folder: String) {
        *match provider {
            CloudProvider::Icloud => &mut self.icloud,
            CloudProvider::Google => &mut self.google,
            CloudProvider::Onedrive => &mut self.onedrive,
        } = folder;
    }
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudSnapshot {
    pub id: String,
    pub name: String,
    pub modified_at: u64,
    pub size: u64,
}

fn check_directory(current: &Path, expected: &str) -> Result<(), String> {
    if current != Path::new(expected) {
        return Err("数据目录已切换，请重新打开云同步。".into());
    }
    Ok(())
}

fn configured_folder(
    app: &tauri::AppHandle,
    provider: CloudProvider,
    expected: &str,
) -> Result<String, String> {
    storage::with_unlocked_storage(app, |directory, key| {
        check_directory(directory, expected)?;
        storage::require_cloud_sync_enabled(directory, key)?;
        let folders = storage::cloud_sync_folders(directory, key)?;
        let folder = folders.get(provider);
        if folder.is_empty() {
            return Err("请先选择本地同步文件夹。".into());
        }
        Ok(folder.to_owned())
    })
}

fn check_folder_scope(
    app: &tauri::AppHandle,
    provider: CloudProvider,
    expected: &str,
    folder: &str,
    password_envelope: Option<&crypto::KeyEnvelope>,
) -> Result<(), String> {
    storage::with_unlocked_storage(app, |directory, key| {
        check_folder_scope_at(
            directory,
            key,
            provider,
            expected,
            folder,
            password_envelope,
        )
    })
}

fn check_folder_scope_at(
    directory: &Path,
    key: &[u8; 32],
    provider: CloudProvider,
    expected: &str,
    folder: &str,
    password_envelope: Option<&crypto::KeyEnvelope>,
) -> Result<(), String> {
    check_directory(directory, expected)?;
    storage::require_cloud_sync_enabled(directory, key)?;
    if storage::cloud_sync_folders(directory, key)?.get(provider) != folder {
        return Err("同步文件夹已更改，请重新操作。".into());
    }
    if let Some(envelope) = password_envelope {
        if &storage::cloud_sync_app_password_envelope(directory)? != envelope {
            return Err("应用主密码已更改，请重新输入。".into());
        }
    }
    Ok(())
}

fn check_password(
    app: &tauri::AppHandle,
    password: &str,
    use_app_password: bool,
    expected: &str,
) -> Result<Option<crypto::KeyEnvelope>, String> {
    crypto::validate_sync_password(password)?;
    let envelope = storage::with_unlocked_storage(app, |directory, key| {
        check_directory(directory, expected)?;
        storage::require_cloud_sync_enabled(directory, key)?;
        if use_app_password {
            storage::cloud_sync_app_password_envelope(directory).map(Some)
        } else {
            Ok(None)
        }
    })?;
    if let Some(envelope) = &envelope {
        // Derive outside the storage lock; compare with the current store before authorizing export.
        let unlocked = crypto::open_profile_key(envelope, password)?;
        storage::with_unlocked_storage(app, |directory, key| {
            check_directory(directory, expected)?;
            storage::require_cloud_sync_enabled(directory, key)?;
            if &storage::cloud_sync_app_password_envelope(directory)? != envelope
                || unlocked.as_ref() != key
            {
                return Err("应用主密码已更改，请重新输入。".into());
            }
            Ok(())
        })?;
    }
    Ok(envelope)
}

fn protected_directories(app: &tauri::AppHandle, data: &Path) -> Result<Vec<PathBuf>, String> {
    let keys = crate::device_keys::directory(app)?;
    Ok(vec![
        data.to_path_buf(),
        keys.parent()
            .ok_or("本机密钥目录没有父路径。")?
            .to_path_buf(),
        app.path()
            .app_data_dir()
            .map_err(|error| error.to_string())?,
        app.path()
            .app_local_data_dir()
            .map_err(|error| error.to_string())?,
    ])
}

fn snapshot_id(id: &str) -> Result<(), String> {
    let stem = id.strip_suffix(".tto").ok_or("快照文件名无效。")?;
    let parsed = uuid::Uuid::parse_str(stem).map_err(|_| "快照文件名无效。")?;
    if parsed.to_string() != stem {
        return Err("快照文件名必须是原始 UUID.tto。".into());
    }
    Ok(())
}

fn folder_path(path: &Path, protected: &[PathBuf]) -> Result<PathBuf, String> {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err("同步文件夹需要有效的绝对路径。".into());
    }
    if !fs::symlink_metadata(path)
        .map_err(|error| format!("同步文件夹不可用：{error}"))?
        .file_type()
        .is_dir()
    {
        return Err("同步文件夹必须是普通文件夹，不能是符号链接。".into());
    }
    let canonical = fs::canonicalize(path).map_err(|error| error.to_string())?;
    for protected in protected {
        let protected = crate::device_keys::resolved_path(protected)?;
        if canonical.starts_with(&protected) || protected.starts_with(&canonical) {
            return Err("同步文件夹必须与本地数据和安全目录分开。".into());
        }
    }
    Ok(canonical)
}

struct Folder {
    path: PathBuf,
    handle: File,
}

impl Folder {
    fn open(path: &Path, protected: &[PathBuf]) -> Result<Self, String> {
        let path = folder_path(path, protected)?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0220_0000).share_mode(3); // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        }
        let handle = options.open(&path).map_err(|error| error.to_string())?;
        if !handle
            .metadata()
            .map_err(|error| error.to_string())?
            .is_dir()
        {
            return Err("同步文件夹不是普通文件夹。".into());
        }
        reject_link_handle(&handle)?;
        let folder = Self { path, handle };
        folder.check_identity()?;
        Ok(folder)
    }

    fn check_identity(&self) -> Result<(), String> {
        let current = fs::symlink_metadata(&self.path).map_err(|error| error.to_string())?;
        if !current.file_type().is_dir() {
            return Err("同步文件夹已被替换，请重新选择。".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let opened = self.handle.metadata().map_err(|error| error.to_string())?;
            if current.dev() != opened.dev() || current.ino() != opened.ino() {
                return Err("同步文件夹已被替换，请重新选择。".into());
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let current = OpenOptions::new()
                .read(true)
                .custom_flags(0x0220_0000)
                .share_mode(3)
                .open(&self.path)
                .map_err(|error| error.to_string())?;
            reject_link_handle(&current)?;
            if windows_file_id(&current)? != windows_file_id(&self.handle)? {
                return Err("同步文件夹已被替换，请重新选择。".into());
            }
        }
        Ok(())
    }

    fn open_snapshot(&self, id: &str) -> Result<File, String> {
        snapshot_id(id)?;
        self.check_identity()?;
        #[cfg(unix)]
        let file = {
            use std::os::fd::{AsRawFd, FromRawFd};
            let name = std::ffi::CString::new(id).map_err(|error| error.to_string())?;
            let descriptor = unsafe {
                libc::openat(
                    self.handle.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            if descriptor < 0 {
                return Err(format!("无法读取快照：{}", std::io::Error::last_os_error()));
            }
            unsafe { File::from_raw_fd(descriptor) }
        };
        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::OpenOptionsExt;
            OpenOptions::new()
                .read(true)
                .custom_flags(0x0020_0000)
                .open(self.path.join(id))
                .map_err(|error| error.to_string())?
        };
        reject_link_handle(&file)?;
        let metadata = file.metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() {
            return Err("快照必须是普通文件，不能是符号链接或设备。".into());
        }
        if metadata.len() > crypto::MAX_ARCHIVE_BYTES as u64 {
            return Err("快照文件不能超过 12 MiB。".into());
        }
        self.check_identity()?;
        Ok(file)
    }

    fn read_snapshot(&self, id: &str) -> Result<Vec<u8>, String> {
        let file = self.open_snapshot(id)?;
        let mut bytes = Vec::new();
        file.take(crypto::MAX_ARCHIVE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("无法读取快照：{error}"))?;
        if bytes.len() > crypto::MAX_ARCHIVE_BYTES {
            return Err("快照文件不能超过 12 MiB。".into());
        }
        self.check_identity()?;
        Ok(bytes)
    }

    fn list(&self) -> Result<Vec<CloudSnapshot>, String> {
        self.check_identity()?;
        let mut snapshots = Vec::new();
        for entry in fs::read_dir(&self.path).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if snapshot_id(&name).is_err() {
                continue;
            }
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if !kind.is_file() {
                continue;
            }
            let metadata = fs::symlink_metadata(entry.path()).map_err(|error| error.to_string())?;
            if !metadata.file_type().is_file() {
                return Err("快照在读取期间已被替换。".into());
            }
            if metadata.len() > crypto::MAX_ARCHIVE_BYTES as u64 {
                return Err("快照文件不能超过 12 MiB。".into());
            }
            snapshots.push(snapshot_metadata(&name, &metadata)?);
        }
        self.check_identity()?;
        snapshots.sort_by_key(|snapshot| std::cmp::Reverse(snapshot.modified_at));
        Ok(snapshots)
    }
}

#[cfg(not(windows))]
fn reject_link_handle(_: &File) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
fn reject_link_handle(file: &File) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_TAG_INFO,
    };
    let mut info = FILE_ATTRIBUTE_TAG_INFO {
        FileAttributes: 0,
        ReparseTag: 0,
    };
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // Cloud placeholders are reparse points too; only name-surrogate links redirect a pathname.
    if info.ReparseTag & 0x2000_0000 != 0 {
        return Err("同步文件夹或快照不能是符号链接或目录联接。".into());
    }
    Ok(())
}

#[cfg(windows)]
fn windows_file_id(file: &File) -> Result<(u32, u32, u32), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

fn snapshot_metadata(id: &str, metadata: &fs::Metadata) -> Result<CloudSnapshot, String> {
    let modified = metadata
        .modified()
        .map_err(|error| error.to_string())?
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?;
    Ok(CloudSnapshot {
        id: id.into(),
        name: id.into(),
        modified_at: u64::try_from(modified.as_millis()).map_err(|error| error.to_string())?,
        size: metadata.len(),
    })
}

#[tauri::command]
pub async fn load_cloud_sync_enabled(
    app: tauri::AppHandle,
    expected_directory: String,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            check_directory(directory, &expected_directory)?;
            storage::cloud_sync_enabled(directory, key)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn set_cloud_sync_enabled(
    app: tauri::AppHandle,
    enabled: bool,
    expected_directory: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            check_directory(directory, &expected_directory)?;
            storage::set_cloud_sync_enabled_file(directory, key, enabled)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn load_cloud_sync_folders(
    app: tauri::AppHandle,
    expected_directory: String,
) -> Result<CloudSyncFolders, String> {
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            check_directory(directory, &expected_directory)?;
            storage::require_cloud_sync_enabled(directory, key)?;
            storage::cloud_sync_folders(directory, key)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn pick_cloud_sync_folder(
    app: tauri::AppHandle,
    provider: CloudProvider,
    expected_directory: String,
) -> Result<Option<String>, String> {
    let expected = expected_directory.clone();
    let owner = app.clone();
    let original = tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&owner, |directory, key| {
            check_directory(directory, &expected)?;
            storage::require_cloud_sync_enabled(directory, key)?;
            Ok(storage::cloud_sync_folders(directory, key)?
                .get(provider)
                .to_owned())
        })
    })
    .await
    .map_err(|error| error.to_string())??;
    let Some(selected) = rfd::AsyncFileDialog::new()
        .set_title("选择本地同步文件夹")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    let selected = selected
        .path()
        .to_str()
        .ok_or("同步文件夹需要 UTF-8 路径。")?
        .to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            storage::require_cloud_sync_scope(directory, key, Path::new(&expected_directory))
        })?;
        let protected = protected_directories(&app, Path::new(&expected_directory))?;
        let folder = Folder::open(Path::new(&selected), &protected)?;
        folder.check_identity()?;
        storage::with_unlocked_storage(&app, |directory, key| {
            check_directory(directory, &expected_directory)?;
            storage::require_cloud_sync_enabled(directory, key)?;
            if storage::cloud_sync_folders(directory, key)?.get(provider) != original {
                return Err("同步文件夹已更改，请重新选择。".into());
            }
            storage::set_cloud_sync_folder(directory, key, provider, selected.clone())
        })?;
        Ok(Some(selected))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn check_cloud_sync_password(
    app: tauri::AppHandle,
    password: String,
    use_app_password: bool,
    expected_directory: String,
) -> Result<(), String> {
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        check_password(&app, &password, use_app_password, &expected_directory).map(|_| ())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn list_cloud_sync_snapshots(
    app: tauri::AppHandle,
    provider: CloudProvider,
    expected_directory: String,
) -> Result<Vec<CloudSnapshot>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let selected = configured_folder(&app, provider, &expected_directory)?;
        let folder = Folder::open(
            Path::new(&selected),
            &protected_directories(&app, Path::new(&expected_directory))?,
        )?;
        let snapshots = folder.list()?;
        check_folder_scope(&app, provider, &expected_directory, &selected, None)?;
        Ok(snapshots)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn save_cloud_sync_snapshot(
    app: tauri::AppHandle,
    provider: CloudProvider,
    password: String,
    use_app_password: bool,
    expected_directory: String,
) -> Result<CloudSnapshot, String> {
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        let envelope = check_password(&app, &password, use_app_password, &expected_directory)?;
        let (selected, workspace) = storage::with_unlocked_storage(&app, |directory, key| {
            check_directory(directory, &expected_directory)?;
            storage::require_cloud_sync_enabled(directory, key)?;
            let selected = storage::cloud_sync_folders(directory, key)?
                .get(provider)
                .to_owned();
            if selected.is_empty() {
                return Err("请先选择本地同步文件夹。".into());
            }
            Ok((selected, storage::read_workspace_readonly(directory, key)?))
        })?;
        let folder = Folder::open(
            Path::new(&selected),
            &protected_directories(&app, Path::new(&expected_directory))?,
        )?;
        let archive = crypto::seal_sync_archive(&storage::workspace_bytes(&workspace)?, &password)?;
        let bytes = serde_json::to_vec(&archive).map_err(|error| error.to_string())?;
        let id = format!("{}.tto", uuid::Uuid::new_v4());
        check_folder_scope(
            &app,
            provider,
            &expected_directory,
            &selected,
            envelope.as_ref(),
        )?;
        let snapshot = write_snapshot(&folder, &id, &bytes, |temporary, id| {
            storage::with_unlocked_storage(&app, |directory, key| {
                check_folder_scope_at(
                    directory,
                    key,
                    provider,
                    &expected_directory,
                    &selected,
                    envelope.as_ref(),
                )?;
                temporary.publish(id)
            })
        })?;
        check_folder_scope(
            &app,
            provider,
            &expected_directory,
            &selected,
            envelope.as_ref(),
        )
        .map_err(|error| format!("快照已保存到本地同步文件夹，但操作上下文发生变化：{error}"))?;
        Ok(snapshot)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn read_cloud_sync_snapshot(
    app: tauri::AppHandle,
    provider: CloudProvider,
    id: String,
    password: String,
    expected_directory: String,
) -> Result<Workspace, String> {
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        crypto::validate_sync_password(&password)?;
        snapshot_id(&id)?;
        let selected = configured_folder(&app, provider, &expected_directory)?;
        let folder = Folder::open(
            Path::new(&selected),
            &protected_directories(&app, Path::new(&expected_directory))?,
        )?;
        let bytes = folder.read_snapshot(&id)?;
        check_folder_scope(&app, provider, &expected_directory, &selected, None)?;
        let archive = crypto::read_import_archive(&bytes)?;
        let workspace = storage::workspace_from_bytes(&crypto::open_archive(&archive, &password)?)?;
        check_folder_scope(&app, provider, &expected_directory, &selected, None)?;
        Ok(workspace)
    })
    .await
    .map_err(|error| error.to_string())?
}

struct PendingSnapshot<'a> {
    folder: &'a Folder,
    #[cfg(unix)]
    name: std::ffi::CString,
    #[cfg(unix)]
    file: Option<File>,
    #[cfg(windows)]
    temporary: Option<tempfile::NamedTempFile>,
}

impl<'a> PendingSnapshot<'a> {
    fn create(folder: &'a Folder) -> Result<Self, String> {
        folder.check_identity()?;
        #[cfg(unix)]
        {
            use std::os::fd::{AsRawFd, FromRawFd};
            let name = std::ffi::CString::new(format!(".{}.tmp", uuid::Uuid::new_v4()))
                .map_err(|error| error.to_string())?;
            let descriptor = unsafe {
                libc::openat(
                    folder.handle.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600,
                )
            };
            if descriptor < 0 {
                return Err(format!(
                    "无法建立快照临时文件：{}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(Self {
                folder,
                name,
                file: Some(unsafe { File::from_raw_fd(descriptor) }),
            })
        }
        #[cfg(windows)]
        {
            let temporary =
                tempfile::NamedTempFile::new_in(&folder.path).map_err(|error| error.to_string())?;
            folder.check_identity()?;
            Ok(Self {
                folder,
                temporary: Some(temporary),
            })
        }
    }

    fn file(&self) -> &File {
        #[cfg(unix)]
        return self.file.as_ref().unwrap();
        #[cfg(windows)]
        return self.temporary.as_ref().unwrap().as_file();
    }

    #[cfg(unix)]
    fn check_name_identity(&self, name: &std::ffi::CStr) -> Result<(), String> {
        use std::os::{
            fd::{AsRawFd, FromRawFd},
            unix::fs::MetadataExt,
        };
        let descriptor = unsafe {
            libc::openat(
                self.folder.handle.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if descriptor < 0 {
            return Err(format!(
                "快照临时文件已更改：{}",
                std::io::Error::last_os_error()
            ));
        }
        let named = unsafe { File::from_raw_fd(descriptor) }
            .metadata()
            .map_err(|error| error.to_string())?;
        let opened = self.file().metadata().map_err(|error| error.to_string())?;
        if !named.is_file() || named.dev() != opened.dev() || named.ino() != opened.ino() {
            return Err("快照临时文件已被替换。".into());
        }
        Ok(())
    }

    fn publish(mut self, id: &str) -> Result<File, String> {
        snapshot_id(id)?;
        self.folder.check_identity()?;
        #[cfg(unix)]
        let file = {
            use std::os::fd::AsRawFd;
            let destination = std::ffi::CString::new(id).map_err(|error| error.to_string())?;
            let descriptor = self.folder.handle.as_raw_fd();
            self.check_name_identity(&self.name)?;
            #[cfg(target_os = "macos")]
            let result = unsafe {
                libc::renameatx_np(
                    descriptor,
                    self.name.as_ptr(),
                    descriptor,
                    destination.as_ptr(),
                    libc::RENAME_EXCL,
                )
            };
            #[cfg(not(target_os = "macos"))]
            let result = unsafe {
                libc::renameat2(
                    descriptor,
                    self.name.as_ptr(),
                    descriptor,
                    destination.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            };
            if result != 0 {
                return Err(format!(
                    "无法保存新快照：{}",
                    std::io::Error::last_os_error()
                ));
            }
            self.check_name_identity(&destination)
                .map_err(|error| format!("快照发布后文件身份发生变化：{error}"))?;
            self.file.take().unwrap()
        };
        #[cfg(windows)]
        let file = self
            .temporary
            .take()
            .unwrap()
            .persist_noclobber(self.folder.path.join(id))
            .map_err(|error| format!("无法保存新快照：{}", error.error))?;
        self.folder
            .check_identity()
            .map_err(|error| format!("快照已写入原同步文件夹，但文件夹位置发生变化：{error}"))?;
        Ok(file)
    }
}

#[cfg(unix)]
impl Drop for PendingSnapshot<'_> {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        if self.file.is_some() && self.check_name_identity(&self.name).is_ok() {
            unsafe {
                libc::unlinkat(self.folder.handle.as_raw_fd(), self.name.as_ptr(), 0);
            }
        }
    }
}

fn write_snapshot(
    folder: &Folder,
    id: &str,
    bytes: &[u8],
    publish: impl FnOnce(PendingSnapshot<'_>, &str) -> Result<File, String>,
) -> Result<CloudSnapshot, String> {
    snapshot_id(id)?;
    if bytes.len() > crypto::MAX_ARCHIVE_BYTES {
        return Err("快照文件不能超过 12 MiB。".into());
    }
    folder.check_identity()?;
    let temporary = PendingSnapshot::create(folder)?;
    let mut output = temporary.file();
    output.write_all(bytes).map_err(|error| error.to_string())?;
    output.sync_all().map_err(|error| error.to_string())?;
    folder.check_identity()?;
    let saved = publish(temporary, id)?;
    folder
        .check_identity()
        .map_err(|error| format!("快照已保存到原同步文件夹，但文件夹位置发生变化：{error}"))?;
    #[cfg(unix)]
    folder
        .handle
        .sync_all()
        .map_err(|error| format!("快照已保存，但无法同步文件夹：{error}"))?;
    snapshot_metadata(id, &saved.metadata().map_err(|error| error.to_string())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn persist(temporary: PendingSnapshot<'_>, id: &str) -> Result<File, String> {
        temporary.publish(id)
    }

    #[test]
    fn disabling_cloud_sync_rejects_pending_publication_without_removing_configuration() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let selected = root.path().join("cloud");
        fs::create_dir(&data).unwrap();
        fs::create_dir(&selected).unwrap();
        let key = crypto::random_key();
        let expected = data.to_str().unwrap();
        let configured = selected.to_str().unwrap();
        storage::set_cloud_sync_folder(&data, &key, CloudProvider::Icloud, configured.into())
            .unwrap();
        assert!(check_folder_scope_at(
            &data,
            &key,
            CloudProvider::Icloud,
            expected,
            configured,
            None
        )
        .unwrap_err()
        .contains("尚未开启"));
        storage::set_cloud_sync_enabled_file(&data, &key, true).unwrap();
        let folder = Folder::open(&selected, std::slice::from_ref(&data)).unwrap();
        let id = format!("{}.tto", uuid::Uuid::new_v4());
        let error = write_snapshot(
            &folder,
            &id,
            b"pending encrypted archive",
            |temporary, id| {
                storage::set_cloud_sync_enabled_file(&data, &key, false)?;
                check_folder_scope_at(
                    &data,
                    &key,
                    CloudProvider::Icloud,
                    expected,
                    configured,
                    None,
                )?;
                temporary.publish(id)
            },
        )
        .unwrap_err();
        assert!(error.contains("尚未开启"));
        assert_eq!(fs::read_dir(&selected).unwrap().count(), 0);
        assert_eq!(
            storage::cloud_sync_folders(&data, &key).unwrap().icloud,
            configured
        );
        storage::set_cloud_sync_enabled_file(&data, &key, true).unwrap();
        check_folder_scope_at(
            &data,
            &key,
            CloudProvider::Icloud,
            expected,
            configured,
            None,
        )
        .unwrap();
    }

    #[test]
    fn snapshot_names_accept_only_canonical_uuid_tto() {
        let name = format!("{}.tto", uuid::Uuid::new_v4());
        snapshot_id(&name).unwrap();
        for invalid in [
            "../secret.tto".to_owned(),
            format!("sub/{name}"),
            format!("/{name}"),
            name.to_uppercase(),
            name.replace(".tto", ".enc"),
            "notes.tto".into(),
        ] {
            assert!(snapshot_id(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn folder_selection_rejects_data_security_ancestors_and_missing_folders() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let security = root.path().join("security");
        let cloud = root.path().join("cloud");
        for path in [&data, &security, &cloud] {
            fs::create_dir(path).unwrap();
        }
        let protected = vec![data.clone(), security.clone()];
        Folder::open(&cloud, &protected).unwrap();
        for invalid in [&data, &security, root.path(), &cloud.join("missing")] {
            assert!(Folder::open(invalid, &protected).is_err());
        }
        #[cfg(unix)]
        {
            let link = root.path().join("cloud-link");
            std::os::unix::fs::symlink(&cloud, &link).unwrap();
            assert!(Folder::open(&link, &protected).is_err());
        }
    }

    #[test]
    fn snapshot_read_is_bounded_rejects_links_fifos_and_does_not_recurse() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(root.path(), &[]).unwrap();
        let valid = format!("{}.tto", uuid::Uuid::new_v4());
        fs::write(root.path().join(&valid), b"complete snapshot").unwrap();
        fs::write(root.path().join("notes.txt"), b"not a snapshot").unwrap();
        let nested = root.path().join(format!("{}.tto", uuid::Uuid::new_v4()));
        fs::create_dir(&nested).unwrap();
        fs::write(
            nested.join(format!("{}.tto", uuid::Uuid::new_v4())),
            b"nested",
        )
        .unwrap();
        assert_eq!(folder.list().unwrap().len(), 1);
        assert_eq!(folder.read_snapshot(&valid).unwrap(), b"complete snapshot");
        #[cfg(unix)]
        {
            let link = format!("{}.tto", uuid::Uuid::new_v4());
            std::os::unix::fs::symlink(root.path().join(&valid), root.path().join(&link)).unwrap();
            assert!(folder.read_snapshot(&link).is_err());
            let fifo = format!("{}.tto", uuid::Uuid::new_v4());
            let fifo_path =
                std::ffi::CString::new(root.path().join(&fifo).to_str().unwrap()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(fifo_path.as_ptr(), 0o600) }, 0);
            assert!(folder.read_snapshot(&fifo).is_err());
            assert_eq!(folder.list().unwrap().len(), 1);
        }
        let large = format!("{}.tto", uuid::Uuid::new_v4());
        File::create(root.path().join(&large))
            .unwrap()
            .set_len(crypto::MAX_ARCHIVE_BYTES as u64 + 1)
            .unwrap();
        assert!(folder.read_snapshot(&large).unwrap_err().contains("12 MiB"));
        assert!(folder.list().unwrap_err().contains("12 MiB"));
    }

    #[test]
    fn parallel_immutable_publishing_never_overwrites_or_leaves_partial_snapshots() {
        let root = tempfile::tempdir().unwrap();
        let name = format!("{}.tto", uuid::Uuid::new_v4());
        let mut workers = Vec::new();
        for byte in 0..8_u8 {
            let path = root.path().to_owned();
            let name = name.clone();
            workers.push(std::thread::spawn(move || {
                let folder = Folder::open(&path, &[]).unwrap();
                write_snapshot(&folder, &name, &vec![byte; 16384], persist)
            }));
        }
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        let bytes = fs::read(root.path().join(&name)).unwrap();
        assert_eq!(bytes.len(), 16384);
        assert!(bytes.iter().all(|byte| *byte == bytes[0]));
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        let folder = Folder::open(root.path(), &[]).unwrap();
        assert!(write_snapshot(&folder, &name, b"replacement", persist).is_err());
        assert_eq!(fs::read(root.path().join(&name)).unwrap(), bytes);
    }

    #[test]
    fn invalidated_publish_cleans_temp_and_never_creates_a_visible_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(root.path(), &[]).unwrap();
        let name = format!("{}.tto", uuid::Uuid::new_v4());
        let error = write_snapshot(&folder, &name, b"ciphertext", |_, _| {
            Err("scope changed".into())
        })
        .unwrap_err();
        assert_eq!(error, "scope changed");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn replacing_the_folder_in_the_publish_window_never_writes_the_replacement_or_reports_success()
    {
        for replace_before_commit in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let cloud = root.path().join("cloud");
            let moved = root.path().join("original-cloud");
            let replacement = root.path().join("replacement");
            fs::create_dir(&cloud).unwrap();
            fs::create_dir(&replacement).unwrap();
            let folder = Folder::open(&cloud, &[]).unwrap();
            let name = format!("{}.tto", uuid::Uuid::new_v4());
            let result = write_snapshot(&folder, &name, b"bounded ciphertext", |temporary, id| {
                if replace_before_commit {
                    fs::rename(&cloud, &moved).unwrap();
                    std::os::unix::fs::symlink(&replacement, &cloud).unwrap();
                    temporary.publish(id)
                } else {
                    let saved = temporary.publish(id)?;
                    fs::rename(&cloud, &moved).unwrap();
                    std::os::unix::fs::symlink(&replacement, &cloud).unwrap();
                    Ok(saved)
                }
            });
            assert!(result.is_err());
            assert_eq!(fs::read_dir(&replacement).unwrap().count(), 0);
            if replace_before_commit {
                assert_eq!(fs::read_dir(&moved).unwrap().count(), 0);
            } else {
                assert!(result.unwrap_err().contains("快照已保存"));
                assert_eq!(fs::read(moved.join(&name)).unwrap(), b"bounded ciphertext");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn replaced_temporary_file_is_not_published_or_removed_as_our_file() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(root.path(), &[]).unwrap();
        let name = format!("{}.tto", uuid::Uuid::new_v4());
        let mut changed = PathBuf::new();
        let result = write_snapshot(&folder, &name, b"our ciphertext", |temporary, id| {
            changed = root.path().join(temporary.name.to_str().unwrap());
            fs::remove_file(&changed).unwrap();
            fs::write(&changed, b"external replacement").unwrap();
            temporary.publish(id)
        });
        assert!(result.unwrap_err().contains("替换"));
        assert!(!root.path().join(name).exists());
        assert_eq!(fs::read(changed).unwrap(), b"external replacement");
    }

    #[test]
    fn snapshots_use_portable_password_archives_and_reject_corruption_and_local_envelopes() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(root.path(), &[]).unwrap();
        let name = format!("{}.tto", uuid::Uuid::new_v4());
        let workspace = Workspace::default();
        let password = "Cloud8Aa";
        let archive =
            crypto::seal_sync_archive(&storage::workspace_bytes(&workspace).unwrap(), password)
                .unwrap();
        write_snapshot(
            &folder,
            &name,
            &serde_json::to_vec(&archive).unwrap(),
            persist,
        )
        .unwrap();
        let bytes = folder.read_snapshot(&name).unwrap();
        let archive = crypto::read_import_archive(&bytes).unwrap();
        assert_eq!(
            storage::workspace_from_bytes(&crypto::open_archive(&archive, password).unwrap())
                .unwrap(),
            workspace
        );
        assert!(crypto::open_archive(&archive, "Wrong8Aa").is_err());
        let mut damaged: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        damaged["ciphertext"] = serde_json::json!("AAAAAAAAAAAAAAAAAAAAAA==");
        let damaged = crypto::read_import_archive(&serde_json::to_vec(&damaged).unwrap()).unwrap();
        assert!(crypto::open_archive(&damaged, password).is_err());
        let local = crypto::seal_local(b"private device data", &crypto::random_key()).unwrap();
        assert!(crypto::read_import_archive(&local)
            .err()
            .unwrap()
            .contains("本地数据文件"));
    }

    #[test]
    fn replaced_folder_cannot_be_used_after_selection() {
        let root = tempfile::tempdir().unwrap();
        let cloud = root.path().join("cloud");
        let moved = root.path().join("old-cloud");
        fs::create_dir(&cloud).unwrap();
        let folder = Folder::open(&cloud, &[]).unwrap();
        #[cfg(unix)]
        {
            fs::rename(&cloud, &moved).unwrap();
            fs::create_dir(&cloud).unwrap();
            assert!(folder.list().is_err());
            let name = format!("{}.tto", uuid::Uuid::new_v4());
            assert!(write_snapshot(&folder, &name, b"ciphertext", persist).is_err());
            assert_eq!(fs::read_dir(&cloud).unwrap().count(), 0);
        }
        #[cfg(windows)]
        {
            assert!(fs::rename(&cloud, &moved).is_err());
            drop(folder);
            fs::rename(&cloud, &moved).unwrap();
        }
    }
}
