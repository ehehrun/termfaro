use crate::{
    askpass::{AuthBridge, AuthKind, AuthPrompt},
    credentials,
    models::Host,
    ssh_runtime, terminal,
};
use bytes::BytesMut;
use futures_util::{StreamExt, TryStreamExt};
use openssh_sftp_client::{
    error::SftpErrorKind,
    file::OpenOptions,
    fs::{Fs, ReadDir},
    metadata::MetaData,
    Error as SftpError, Sftp, SftpOptions,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant, UNIX_EPOCH},
};
use tauri::{ipc::Channel, AppHandle, State};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    process::{Child, Command},
    sync::{MappedMutexGuard, Mutex as AsyncMutex, MutexGuard},
    task::JoinHandle,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

mod local_names;
mod reveal;

const MAX_CONNECTIONS: usize = 8;
const MAX_ENTRIES: usize = 10_000;
const MAX_PATH_BYTES: usize = 32_768;
const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;
const CHUNK: usize = 512 * 1024;
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const SYSTEM_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FileKind {
    File,
    Directory,
    Symlink,
    Other,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FileEntry {
    pub name: String,
    pub path: String,
    pub kind: FileKind,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DirectoryListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FileEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum FileEvent {
    #[serde(rename = "hostSystem")]
    HostSystem { icon: crate::host_os::HostIcon },
    #[serde(rename = "hostSystemError")]
    HostSystemError { message: String },
    Auth {
        prompt_id: String,
        prompt: String,
        kind: AuthKind,
        can_use_credential: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    Progress {
        transfer_id: String,
        path: String,
        transferred: u64,
        total: u64,
    },
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    Upload,
    Download,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "lowercase")]
pub(crate) enum TransferOutcome {
    Completed,
    Cancelled,
    Conflict { paths: Vec<String> },
}

struct ActiveTransfer {
    id: String,
    cancel: CancellationToken,
}

struct FileConnection {
    sftp: AsyncMutex<Option<Sftp>>,
    child: AsyncMutex<Option<Child>>,
    auth: Arc<AuthBridge>,
    credential_host: Option<(Host, PathBuf)>,
    private_key_file: Mutex<Option<tempfile::TempPath>>,
    user_config: Mutex<Option<tempfile::TempPath>>,
    closed: CancellationToken,
    transfer: Mutex<Option<ActiveTransfer>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_task: Mutex<Option<JoinHandle<()>>>,
    system_task: AsyncMutex<Option<JoinHandle<()>>>,
    events: Channel<FileEvent>,
}

#[derive(Default)]
pub(crate) struct Files {
    connections: Mutex<HashMap<String, Arc<FileConnection>>>,
}

impl Files {
    fn get(&self, id: &str) -> Result<Arc<FileConnection>, String> {
        self.connections
            .lock()
            .map_err(|e| e.to_string())?
            .get(id)
            .cloned()
            .ok_or_else(|| "File connection is closed".into())
    }

    pub(crate) async fn close_all(&self) -> Result<(), String> {
        let connections: Vec<_> = self
            .connections
            .lock()
            .map_err(|e| e.to_string())?
            .drain()
            .map(|(_, connection)| connection)
            .collect();
        let mut errors = Vec::new();
        for connection in connections {
            if let Err(error) = connection.close().await {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    async fn connect(
        &self,
        id: String,
        host: Host,
        events: Channel<FileEvent>,
        credential_host: Option<(Host, PathBuf)>,
        private_key_file: Option<tempfile::TempPath>,
        auth: AuthBridge,
    ) -> Result<DirectoryListing, String> {
        check_id(&id)?;
        terminal::validate_host(&host)?;
        let connection = Arc::new(FileConnection {
            sftp: AsyncMutex::new(None),
            child: AsyncMutex::new(None),
            auth: Arc::new(auth),
            credential_host,
            private_key_file: Mutex::new(private_key_file),
            user_config: Mutex::new(None),
            closed: CancellationToken::new(),
            transfer: Mutex::new(None),
            stderr: Arc::new(Mutex::new(Vec::new())),
            stderr_task: Mutex::new(None),
            system_task: AsyncMutex::new(None),
            events,
        });
        {
            let mut connections = self.connections.lock().map_err(|e| e.to_string())?;
            if connections.contains_key(&id) {
                return Err("File connection ID is already in use".into());
            }
            if connections.len() >= MAX_CONNECTIONS {
                return Err(format!(
                    "At most {MAX_CONNECTIONS} file connections can be open"
                ));
            }
            connections.insert(id.clone(), connection.clone());
        }
        let result = open_connection(&connection, host).await;
        if let Err(error) = result {
            self.connections
                .lock()
                .map_err(|e| e.to_string())?
                .remove(&id);
            let message = connection.with_stderr(error)?;
            return match connection.close().await {
                Ok(()) => Err(message),
                Err(cleanup) => Err(format!("{message}; cleanup: {cleanup}")),
            };
        }
        result
    }

    async fn disconnect(&self, id: &str) -> Result<(), String> {
        let connection = self
            .connections
            .lock()
            .map_err(|e| e.to_string())?
            .remove(id);
        if let Some(connection) = connection {
            connection.close().await?;
        }
        Ok(())
    }

    async fn connection_alive(&self, id: &str) -> Result<bool, String> {
        let connection = self
            .connections
            .lock()
            .map_err(|e| e.to_string())?
            .get(id)
            .cloned();
        let Some(connection) = connection else {
            return Ok(false);
        };
        // A busy SFTP client belongs to another operation. Never retire it underneath that operation.
        let Ok(mut slot) = connection.sftp.try_lock() else {
            return Ok(true);
        };
        let Some(sftp) = slot.as_ref() else {
            return Ok(false);
        };
        if connection.ssh_running().await? {
            // An SFTP status (even permission denied) proves the server answered.
            match timeout(Duration::from_secs(5), sftp.fs().canonicalize(".")).await {
                Ok(Ok(_) | Err(SftpError::SftpError(..))) => return Ok(true),
                Err(_)
                | Ok(Err(
                    SftpError::BackgroundTaskFailure(_)
                    | SftpError::IOError(_)
                    | SftpError::AwaitableError(_),
                )) => {}
                Ok(Err(error)) => return Err(error.to_string()),
            }
        }
        // The channel cannot complete a graceful close. Disconnect still reaps SSH
        // and removes the authentication and temporary key resources.
        slot.take();
        Ok(false)
    }
}

fn send_auth_prompt(events: &Channel<FileEvent>, prompt: AuthPrompt) -> Result<(), String> {
    events
        .send(FileEvent::Auth {
            prompt_id: prompt.prompt_id,
            prompt: prompt.prompt,
            kind: prompt.kind,
            can_use_credential: false,
            error: prompt.error,
        })
        .map_err(|error| error.to_string())
}

impl FileConnection {
    fn try_sftp(&self) -> Result<MappedMutexGuard<'_, Sftp>, String> {
        if self.closed.is_cancelled() {
            return Err("File connection is closed".into());
        }
        let slot = self
            .sftp
            .try_lock()
            .map_err(|_| "File connection is busy")?;
        MutexGuard::try_map(slot, Option::as_mut)
            .map_err(|_| "File connection is still authenticating".into())
    }

    fn with_stderr(&self, message: String) -> Result<String, String> {
        let stderr = self.stderr.lock().map_err(|e| e.to_string())?;
        if stderr.is_empty() {
            Ok(message)
        } else {
            Ok(format!(
                "{message}\n{}",
                String::from_utf8_lossy(&stderr).trim()
            ))
        }
    }

    async fn ssh_running(&self) -> Result<bool, String> {
        match self.child.lock().await.as_mut() {
            Some(child) => Ok(child.try_wait().map_err(|e| e.to_string())?.is_none()),
            None => Ok(false),
        }
    }

    async fn kill_child(&self) -> Result<(), String> {
        let mut slot = self.child.lock().await;
        if let Some(child) = slot.as_mut() {
            if child.try_wait().map_err(|e| e.to_string())?.is_none() {
                #[cfg(unix)]
                if let Some(pid) = child.id() {
                    if unsafe { libc::kill(-(pid as i32), libc::SIGKILL) } != 0 {
                        let error = std::io::Error::last_os_error();
                        if !matches!(error.raw_os_error(), Some(libc::ESRCH | libc::EPERM)) {
                            return Err(error.to_string());
                        }
                    }
                }
                #[cfg(not(unix))]
                child.start_kill().map_err(|e| e.to_string())?;
                timeout(Duration::from_secs(3), child.wait())
                    .await
                    .map_err(|_| "Timed out reaping the SSH process")?
                    .map_err(|e| e.to_string())?;
            }
        }
        slot.take();
        Ok(())
    }

    async fn close(&self) -> Result<(), String> {
        self.closed.cancel();
        let auth_result = self.auth.cancel();
        let mut errors = Vec::new();
        if let Err(error) = auth_result {
            errors.push(error);
        }
        if let Some(mut task) = self.system_task.lock().await.take() {
            match timeout(Duration::from_secs(1), &mut task).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => errors.push(format!("Host system task failed: {error}")),
                Err(_) => {
                    task.abort();
                    if let Err(error) = task.await {
                        if !error.is_cancelled() {
                            errors.push(format!("Host system task failed: {error}"));
                        }
                    }
                }
            }
        }
        // Let the active transfer close and remove its stage before shutting down transport.
        match timeout(Duration::from_secs(3), self.sftp.lock()).await {
            Ok(mut slot) => {
                if let Some(sftp) = slot.take() {
                    // A host switch can close an expired connection before the next file operation.
                    match self.ssh_running().await {
                        Ok(false) => {}
                        Err(error) => errors.push(error),
                        Ok(true) => match timeout(Duration::from_secs(2), sftp.close()).await {
                            Ok(Ok(())) => {}
                            Ok(Err(error)) => errors.push(error.to_string()),
                            Err(_) => errors.push("SFTP shutdown timed out".into()),
                        },
                    }
                }
            }
            Err(_) => errors
                .push("An active file operation did not finish cleanup before disconnect".into()),
        }
        if let Err(error) = self.kill_child().await {
            errors.push(error);
        }
        match self.private_key_file.lock() {
            Ok(mut file) => {
                if let Some(file) = file.take() {
                    if let Err(error) = file.close() {
                        errors.push(format!(
                            "Could not remove the temporary SSH private key: {error}"
                        ));
                    }
                }
            }
            Err(error) => errors.push(error.to_string()),
        }
        match self.user_config.lock() {
            Ok(mut file) => {
                if let Some(file) = file.take() {
                    if let Err(error) = file.close() {
                        errors.push(format!(
                            "Could not remove the temporary SSH user configuration: {error}"
                        ));
                    }
                }
            }
            Err(error) => errors.push(error.to_string()),
        }
        let task = self.stderr_task.lock().map_err(|e| e.to_string())?.take();
        if let Some(mut task) = task {
            match timeout(Duration::from_secs(1), &mut task).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => errors.push(format!("SSH stderr task failed: {error}")),
                Err(_) => {
                    task.abort();
                    match task.await {
                        Ok(()) => {}
                        Err(error) if error.is_cancelled() => {}
                        Err(error) => errors.push(format!("SSH stderr task failed: {error}")),
                    }
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

async fn open_connection(
    connection: &FileConnection,
    host: Host,
) -> Result<DirectoryListing, String> {
    let identify_system = host.can_detect_system();
    let terminal::ConnectionArgs {
        args,
        user_config,
        target,
    } = tokio::task::spawn_blocking(move || terminal::connection_args(&host, "-p"))
        .await
        .map_err(|e| e.to_string())??;
    *connection
        .user_config
        .lock()
        .map_err(|error| error.to_string())? = Some(user_config);
    if connection.closed.is_cancelled() {
        return Err("File connection was cancelled".into());
    }
    let mut command = Command::new(ssh_runtime::program("ssh")?);
    command.env("PATH", ssh_runtime::directory()?);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().arg0("ssh");
    }
    if connection.credential_host.is_some() {
        command.args(terminal::PASSWORD_AUTH_ARGS);
    }
    #[cfg(test)]
    if let Some(fixture) = std::env::var_os("TERMFARO_TEST_FIXTURE") {
        command.args([
            "-o".to_string(),
            format!(
                "UserKnownHostsFile=\"{}\"",
                PathBuf::from(fixture)
                    .join("known_hosts")
                    .to_str()
                    .ok_or("Fixture path must be UTF-8")?
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
            ),
            "-o".into(),
            "GlobalKnownHostsFile=none".into(),
            "-o".into(),
            "IdentityAgent=none".into(),
        ]);
    }
    command
        .args(args)
        .args(["-T", "-s", "--", &target, "sftp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    connection.auth.configure(command.as_std_mut())?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.as_std_mut().creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start bundled OpenSSH: {e}"))?;
    let stdin = child.stdin.take().ok_or("SSH stdin was not piped")?;
    let stdout = child.stdout.take().ok_or("SSH stdout was not piped")?;
    let mut stderr = child.stderr.take().ok_or("SSH stderr was not piped")?;
    {
        let mut slot = connection.child.lock().await;
        if connection.closed.is_cancelled() {
            child.kill().await.map_err(|e| e.to_string())?;
            return Err("File connection was cancelled".into());
        }
        *slot = Some(child);
    }
    let stderr_buffer = connection.stderr.clone();
    *connection.stderr_task.lock().map_err(|e| e.to_string())? = Some(tokio::spawn(async move {
        let mut buffer = [0u8; 2048];
        loop {
            match stderr.read(&mut buffer).await {
                Ok(0) => break,
                Ok(count) => match stderr_buffer.lock() {
                    Ok(mut output) => {
                        output.extend_from_slice(&buffer[..count]);
                        if output.len() > 16 * 1024 {
                            let excess = output.len() - 16 * 1024;
                            output.drain(..excess);
                        }
                    }
                    Err(error) => {
                        eprintln!("Could not retain SSH error output: {error}");
                        break;
                    }
                },
                Err(error) => {
                    eprintln!("Could not read SSH error output: {error}");
                    break;
                }
            }
        }
    }));
    let mut slot = connection.sftp.lock().await;
    let options = SftpOptions::new()
        .max_pending_requests(std::num::NonZeroU16::new(8).expect("nonzero constant"));
    let sftp = tokio::select! {
        biased;
        _ = connection.closed.cancelled() => return Err("File connection was cancelled".into()),
        _ = connection.auth.cancelled() => return Err("SSH authentication was cancelled".into()),
        result = timeout(Duration::from_secs(180), Sftp::new(stdin, stdout, options)) => result.map_err(|_| "SSH authentication or SFTP greeting timed out")?.map_err(|e| e.to_string())?,
    };
    if connection.auth.is_cancelled() {
        return Err("SSH authentication was cancelled".into());
    }
    connection.auth.cancel()?;
    let listing = remote_listing(&sftp, ".").await?;
    if connection.closed.is_cancelled() {
        return Err("File connection was cancelled".into());
    }
    let probe_options = identify_system.then(|| sftp.options());
    *slot = Some(sftp);
    drop(slot);
    if let Some(options) = probe_options {
        let closed = connection.closed.clone();
        let events = connection.events.clone();
        *connection.system_task.lock().await = Some(tokio::spawn(async move {
            probe_host_system(options, closed, events).await;
        }));
    }
    Ok(listing)
}

async fn read_system_file(
    options: &mut OpenOptions,
    path: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>, String> {
    let mut file = match options.read(true).open(path).await {
        Ok(file) => file,
        Err(SftpError::SftpError(SftpErrorKind::NoSuchFile, _)) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let result = async {
        let mut bytes = Vec::new();
        loop {
            // SFTP allows short DATA replies; resume at the bytes actually received.
            file.seek(std::io::SeekFrom::Start(bytes.len() as u64))
                .await
                .map_err(|error| error.to_string())?;
            let remaining = limit + 1 - bytes.len();
            let Some(data) = file
                .read(remaining as u32, BytesMut::with_capacity(remaining))
                .await
                .map_err(|error| error.to_string())?
            else {
                return Ok(Some(bytes));
            };
            if data.is_empty() {
                return Err("SFTP system file read returned no data before EOF".into());
            }
            bytes.extend_from_slice(&data);
            if bytes.len() > limit {
                return Err(format!("Remote system metadata exceeds {limit} bytes"));
            }
        }
    }
    .await;
    cleanup_result(
        result,
        file.close().await.map_err(|error| error.to_string()),
    )
}

async fn detect_sftp_system(
    mut options: OpenOptions,
) -> Result<Option<crate::host_os::HostIcon>, String> {
    let release = match read_system_file(&mut options, "/etc/os-release", 16 * 1024).await? {
        Some(bytes) => bytes,
        None => match read_system_file(&mut options, "/usr/lib/os-release", 16 * 1024).await? {
            Some(bytes) => bytes,
            None => return Ok(None),
        },
    };
    let issue =
        if crate::host_os::parse_os_release(&release)? == Some(crate::host_os::HostIcon::Debian) {
            read_system_file(&mut options, "/etc/rpi-issue", 1024).await?
        } else {
            None
        };
    crate::host_os::parse_system_files(&release, issue.as_deref())
}

async fn probe_host_system(
    options: OpenOptions,
    closed: CancellationToken,
    events: Channel<FileEvent>,
) {
    let result = tokio::select! {
        biased;
        _ = closed.cancelled() => return,
        result = timeout(SYSTEM_PROBE_TIMEOUT, detect_sftp_system(options)) => {
            result.unwrap_or_else(|_| Err("Host system identification timed out".into()))
        }
    };
    if closed.is_cancelled() {
        return;
    }
    let event = match result {
        Ok(Some(icon)) => FileEvent::HostSystem { icon },
        Ok(None) => return,
        Err(message) => FileEvent::HostSystemError { message },
    };
    if let Err(error) = events.send(event) {
        eprintln!("Could not report host system identification: {error}");
    }
}

fn check_id(value: &str) -> Result<(), String> {
    uuid::Uuid::parse_str(value)
        .map(|_| ())
        .map_err(|_| "File session and transfer IDs must be UUIDs".into())
}
fn path_text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "This filename is not valid UTF-8; Termfaro will not rename it".into())
}
fn check_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES || path.contains('\0') {
        Err("Path is empty, too long, or contains NUL".into())
    } else {
        Ok(())
    }
}
fn check_remote_path(path: &str) -> Result<(), String> {
    check_path(path)?;
    if !path.starts_with('/') || path.split('/').any(|part| part == "." || part == "..") {
        return Err(
            "Remote file operations require an absolute POSIX path without . or .. components"
                .into(),
        );
    }
    Ok(())
}
fn remote_join(parent: &str, name: &str) -> Result<String, String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err("Invalid remote filename".into());
    }
    let result = if parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    };
    check_path(&result)?;
    Ok(result)
}
fn remote_parent(path: &str) -> Option<String> {
    let path = path.trim_end_matches('/');
    path.rfind('/').map(|index| {
        if index == 0 {
            "/".into()
        } else {
            path[..index].into()
        }
    })
}
fn remote_name(path: &str) -> Result<&str, String> {
    path.rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "The remote filesystem root cannot be transferred".into())
}

fn remote_kind(metadata: MetaData) -> FileKind {
    match metadata.file_type() {
        Some(kind) if kind.is_file() => FileKind::File,
        Some(kind) if kind.is_dir() => FileKind::Directory,
        Some(kind) if kind.is_symlink() => FileKind::Symlink,
        _ => FileKind::Other,
    }
}
fn local_kind(metadata: &std::fs::Metadata) -> FileKind {
    let kind = metadata.file_type();
    if kind.is_symlink() {
        FileKind::Symlink
    } else if kind.is_file() {
        FileKind::File
    } else if kind.is_dir() {
        FileKind::Directory
    } else {
        FileKind::Other
    }
}
async fn sftp_op<T>(future: impl Future<Output = Result<T, SftpError>>) -> Result<T, SftpError> {
    timeout(RPC_TIMEOUT, future).await.map_err(|_| {
        SftpError::IOError(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "SFTP request timed out",
        ))
    })?
}
async fn remote_metadata(fs: &mut Fs, path: &str) -> Result<Option<MetaData>, String> {
    match sftp_op(fs.symlink_metadata(path)).await {
        Ok(metadata) => Ok(Some(metadata)),
        Err(SftpError::SftpError(SftpErrorKind::NoSuchFile, _)) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
fn remote_entry(path: String, name: String, metadata: MetaData) -> FileEntry {
    FileEntry {
        name,
        path,
        kind: remote_kind(metadata),
        size: metadata.len(),
        modified: metadata.modified().map(|time| time.into_raw() as u64),
    }
}
async fn remote_entries(sftp: &Sftp, path: &str) -> Result<Vec<FileEntry>, String> {
    let mut fs = sftp.fs();
    let directory = sftp_op(fs.open_dir(path))
        .await
        .map_err(|e| e.to_string())?
        .read_dir();
    tokio::pin!(directory);
    let mut entries = Vec::new();
    let mut bytes = 0usize;
    while let Some(entry) = sftp_op(async { directory.next().await.transpose() })
        .await
        .map_err(|e| e.to_string())?
    {
        let name = path_text(entry.filename())?;
        if name == "." || name == ".." {
            continue;
        }
        let full = remote_join(path, &name)?;
        bytes += full.len() + name.len();
        if entries.len() >= MAX_ENTRIES || bytes > MAX_MANIFEST_BYTES {
            return Err("Directory exceeds the file-browser entry or size limit".into());
        }
        entries.push(remote_entry(full, name, entry.metadata()));
    }
    Ok(entries)
}
async fn remote_listing(sftp: &Sftp, path: &str) -> Result<DirectoryListing, String> {
    let mut fs = sftp.fs();
    let path = path_text(
        &sftp_op(fs.canonicalize(path))
            .await
            .map_err(|e| e.to_string())?,
    )?;
    check_remote_path(&path)?;
    Ok(DirectoryListing {
        parent: remote_parent(&path),
        entries: remote_entries(sftp, &path).await?,
        path,
    })
}

async fn local_entry(path: &Path) -> Result<FileEntry, String> {
    let metadata = fs::symlink_metadata(path)
        .await
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let modified = match metadata.modified() {
        Ok(time) => time
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_secs()),
        Err(_) => None,
    };
    Ok(FileEntry {
        name: path_text(Path::new(
            path.file_name()
                .ok_or("Filesystem root cannot be selected for transfer")?,
        ))?,
        path: path_text(path)?,
        kind: local_kind(&metadata),
        size: if metadata.is_file() {
            Some(metadata.len())
        } else {
            None
        },
        modified,
    })
}

#[tauri::command]
pub(crate) async fn list_local_files(path: Option<String>) -> Result<DirectoryListing, String> {
    let path = match path {
        Some(path) => {
            check_path(&path)?;
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err("Local paths must be absolute".into());
            }
            path
        }
        None => {
            #[cfg(windows)]
            let home = std::env::var_os("USERPROFILE");
            #[cfg(not(windows))]
            let home = std::env::var_os("HOME");
            PathBuf::from(
                home.ok_or("Home directory is unavailable; enter an absolute local path")?,
            )
        }
    };
    let path = fs::canonicalize(path).await.map_err(|e| e.to_string())?;
    let mut directory = fs::read_dir(&path).await.map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    let mut bytes = 0usize;
    while let Some(entry) = directory.next_entry().await.map_err(|e| e.to_string())? {
        let entry = local_entry(&entry.path()).await?;
        bytes += entry.path.len() + entry.name.len();
        if entries.len() >= MAX_ENTRIES || bytes > MAX_MANIFEST_BYTES {
            return Err("Directory exceeds the file-browser entry or size limit".into());
        }
        entries.push(entry);
    }
    Ok(DirectoryListing {
        path: path_text(&path)?,
        parent: path.parent().map(path_text).transpose()?,
        entries,
    })
}

#[tauri::command]
pub(crate) async fn reveal_local_entry(app: AppHandle, path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        crate::profiles::require_unlocked(&app)?;
        reveal::local_entry(&path)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn connect_files(
    app: AppHandle,
    state: State<'_, Files>,
    id: String,
    host: Host,
    expected_directory: Option<PathBuf>,
    on_event: Channel<FileEvent>,
) -> Result<DirectoryListing, String> {
    host.validate_jumpserver_mode()?;
    if host.jumpserver_menu == Some(true) {
        return Err("JumpServer 交互菜单不支持 SFTP，请使用资产直连。".into());
    }
    let resolved = tokio::task::spawn_blocking({
        let host = host.clone();
        let app = app.clone();
        move || {
            crate::storage::authorize_session_start(&app, expected_directory.as_deref())?;
            credentials::resolve_host(&app, &host, expected_directory.as_deref())
        }
    })
    .await
    .map_err(|error| error.to_string())??;
    let credentials::ResolvedHost {
        host: resolved,
        password,
        credential_directory,
        private_key_file,
        ..
    } = resolved;
    let credential_host = credential_directory.map(|directory| (resolved.clone(), directory));
    drop(password);
    let auth_events = on_event.clone();
    let on_prompt = move |prompt| send_auth_prompt(&auth_events, prompt);
    let auth = if let Some((host, directory)) = credential_host.clone() {
        let password_host = host.clone();
        AuthBridge::start_with_password(
            &host,
            move || credentials::saved_password(&app, &password_host, &directory),
            on_prompt,
        )?
    } else {
        AuthBridge::start(on_prompt)?
    };
    state
        .connect(
            id,
            resolved,
            on_event,
            credential_host,
            private_key_file,
            auth,
        )
        .await
}
#[tauri::command]
pub(crate) async fn disconnect_files(state: State<'_, Files>, id: String) -> Result<(), String> {
    state.disconnect(&id).await
}
#[tauri::command]
pub(crate) async fn file_connection_alive(
    state: State<'_, Files>,
    id: String,
) -> Result<bool, String> {
    state.connection_alive(&id).await
}
#[tauri::command]
pub(crate) async fn list_remote_files(
    state: State<'_, Files>,
    id: String,
    path: String,
) -> Result<DirectoryListing, String> {
    check_path(&path)?;
    let connection = state.get(&id)?;
    let sftp = connection.try_sftp()?;
    remote_listing(&sftp, &path).await
}

#[tauri::command]
pub(crate) async fn create_file_directory(
    app: AppHandle,
    state: State<'_, Files>,
    id: Option<String>,
    path: String,
    name: String,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || crate::profiles::require_unlocked(&app))
        .await
        .map_err(|error| error.to_string())??;
    state.create_directory(id.as_deref(), &path, &name).await
}

#[tauri::command]
pub(crate) async fn delete_file_entry(
    app: AppHandle,
    state: State<'_, Files>,
    id: Option<String>,
    path: String,
    recursive: bool,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || crate::profiles::require_unlocked(&app))
        .await
        .map_err(|error| error.to_string())??;
    state.delete_entry(id.as_deref(), &path, recursive).await
}
#[tauri::command]
pub(crate) async fn answer_file_auth(
    state: State<'_, Files>,
    id: String,
    prompt_id: String,
    answer: Option<String>,
    use_credential: bool,
) -> Result<(), String> {
    if use_credential {
        return Err("已配置的密码由连接自动使用；额外认证请手动回答。".into());
    }
    let connection = state.get(&id)?;
    let cancelled = answer.is_none();
    connection.auth.answer(&prompt_id, answer)?;
    if cancelled {
        connection.closed.cancel();
        connection.kill_child().await?;
    }
    Ok(())
}

struct PlannedEntry {
    source: String,
    target: String,
    kind: FileKind,
    size: Option<u64>,
}
struct Plan {
    entries: Vec<PlannedEntry>,
    total: u64,
}

#[cfg(any(windows, test))]
fn validate_windows_name(name: &str) -> Result<(), String> {
    let reserved = name.split('.').next().unwrap().to_ascii_uppercase();
    let device = reserved
        .strip_prefix("COM")
        .or_else(|| reserved.strip_prefix("LPT"));
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
        || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&reserved.as_str())
        || matches!(
            device,
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    {
        return Err(format!(
            "The filename {name:?} cannot be represented on Windows; it will not be renamed"
        ));
    }
    Ok(())
}
fn local_join(parent: &str, name: &str) -> Result<String, String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err("Invalid filename".into());
    }
    #[cfg(windows)]
    validate_windows_name(name)?;
    path_text(&Path::new(parent).join(name))
}

fn check_local_operation_path(path: &str) -> Result<&Path, String> {
    check_path(path)?;
    let local = Path::new(path);
    if !local.is_absolute()
        || path
            .split(std::path::is_separator)
            .any(|part| part == "." || part == "..")
    {
        return Err(
            "Local file operations require an absolute path without . or .. components".into(),
        );
    }
    Ok(local)
}

async fn check_local_ancestors(path: &Path) -> Result<(), String> {
    let parent = match path.parent() {
        Some(parent) => parent,
        None if path.is_absolute() => return Ok(()),
        None => return Err("Path has no parent".into()),
    };
    let ancestors: Vec<_> = parent.ancestors().collect();
    for path in ancestors.into_iter().rev() {
        match fs::symlink_metadata(path).await {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!(
                    "Symbolic-link traversal is not allowed: {}",
                    path.display()
                ))
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(format!("Not a directory: {}", path.display()))
            }
            Ok(_) => {}
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    Ok(())
}
async fn check_remote_ancestors(fs: &mut Fs, path: &str) -> Result<(), String> {
    let parent = match remote_parent(path) {
        Some(parent) => parent,
        None if path == "/" => return Ok(()),
        None => return Err("Remote path has no parent".into()),
    };
    let mut prefix = String::new();
    for part in parent.split('/').filter(|part| !part.is_empty()) {
        prefix.push('/');
        prefix.push_str(part);
        let metadata = remote_metadata(fs, &prefix)
            .await?
            .ok_or_else(|| format!("Remote parent does not exist: {prefix}"))?;
        if remote_kind(metadata) != FileKind::Directory {
            return Err(format!(
                "Symbolic-link or non-directory traversal is not allowed: {prefix}"
            ));
        }
    }
    Ok(())
}

async fn check_remote_delete_directory(fs: &mut Fs, path: &str) -> Result<(), String> {
    let canonical = sftp_op(fs.canonicalize(path))
        .await
        .map_err(|error| format!("{path}: {error}"))?;
    // Recheck paths used by SFTP mutations in case a directory was redirected
    // after its handle was opened. SFTP removes names relative to paths, not handles.
    if canonical.as_os_str() != std::ffi::OsStr::new(path) {
        return Err(format!(
            "Remote directory path changed during deletion: {path}"
        ));
    }
    Ok(())
}

async fn open_remote_delete_directory(
    fs: &mut Fs,
    path: &str,
) -> Result<Pin<Box<ReadDir>>, String> {
    check_remote_delete_directory(fs, path).await?;
    let directory = sftp_op(fs.open_dir(path))
        .await
        .map_err(|error| format!("{path}: {error}"))?;
    Ok(Box::pin(directory.read_dir()))
}

async fn delete_remote_directory(fs: &mut Fs, path: &str) -> Result<(), String> {
    let mut path = path.to_owned();
    let mut directories = vec![(path.len(), open_remote_delete_directory(fs, &path).await?)];
    while let Some((_, entries)) = directories.last_mut() {
        let entry = sftp_op(async { entries.next().await.transpose() })
            .await
            .map_err(|error| format!("{path}: {error}"))?;
        let Some(entry) = entry else {
            directories.pop();
            check_remote_delete_directory(fs, &path).await?;
            sftp_op(fs.remove_dir(&path))
                .await
                .map_err(|error| format!("{path}: {error}"))?;
            if let Some((parent_len, _)) = directories.last() {
                path.truncate(*parent_len);
            }
            continue;
        };
        let name = path_text(entry.filename()).map_err(|error| format!("{path}: {error}"))?;
        if name == "." || name == ".." {
            continue;
        }
        let child = remote_join(&path, &name).map_err(|error| format!("{path}: {error}"))?;
        // Directory entries can have incomplete attributes or change type.
        // Only a fresh LSTAT may authorize descending into a directory.
        if entry.file_type().is_none_or(|kind| kind.is_dir()) {
            let metadata = remote_metadata(fs, &child)
                .await
                .map_err(|error| format!("{child}: {error}"))?
                .ok_or_else(|| format!("Remote entry does not exist: {child}"))?;
            if remote_kind(metadata) == FileKind::Directory {
                let entries = open_remote_delete_directory(fs, &child).await?;
                path = child;
                directories.push((path.len(), entries));
                continue;
            }
        }
        check_remote_delete_directory(fs, &path).await?;
        sftp_op(fs.remove_file(&child))
            .await
            .map_err(|error| format!("{child}: {error}"))?;
    }
    Ok(())
}

async fn build_plan(
    sftp: &Sftp,
    direction: Direction,
    paths: Vec<String>,
    mut destination: String,
    cancel: &CancellationToken,
) -> Result<Option<Plan>, String> {
    if paths.is_empty() || paths.len() > MAX_ENTRIES {
        return Err(format!("Select between 1 and {MAX_ENTRIES} source entries"));
    }
    let mut remote_fs = sftp.fs();
    let mut stack = Vec::new();
    match direction {
        Direction::Upload => {
            check_remote_path(&destination)?;
            check_remote_ancestors(&mut remote_fs, &destination).await?;
            if remote_kind(
                remote_metadata(&mut remote_fs, &destination)
                    .await?
                    .ok_or("Remote destination does not exist")?,
            ) != FileKind::Directory
            {
                return Err("Remote destination must be a directory without symbolic links".into());
            }
            for source in paths {
                check_path(&source)?;
                let path = Path::new(&source);
                if !path.is_absolute() {
                    return Err("Local source must be absolute".into());
                }
                let parent = fs::canonicalize(
                    path.parent()
                        .ok_or("Filesystem root cannot be selected for transfer")?,
                )
                .await
                .map_err(|e| e.to_string())?;
                let path = parent.join(
                    path.file_name()
                        .ok_or("Filesystem root cannot be selected for transfer")?,
                );
                check_local_ancestors(&path).await?;
                let entry = local_entry(&path).await?;
                let target = remote_join(&destination, &entry.name)?;
                stack.push((entry, target, 0usize));
            }
        }
        Direction::Download => {
            check_path(&destination)?;
            let path = Path::new(&destination);
            if !path.is_absolute() {
                return Err("Local destination must be absolute".into());
            }
            let metadata = fs::symlink_metadata(path)
                .await
                .map_err(|e| e.to_string())?;
            if local_kind(&metadata) != FileKind::Directory {
                return Err("Local destination must be a directory without symbolic links".into());
            }
            destination = path_text(&fs::canonicalize(path).await.map_err(|e| e.to_string())?)?;
            for source in paths {
                check_remote_path(&source)?;
                check_remote_ancestors(&mut remote_fs, &source).await?;
                let metadata = remote_metadata(&mut remote_fs, &source)
                    .await?
                    .ok_or("Remote source does not exist")?;
                let name = remote_name(&source)?.to_string();
                let target = local_join(&destination, &name)?;
                stack.push((remote_entry(source, name, metadata), target, 0usize));
            }
        }
    }
    let mut entries = Vec::new();
    let mut targets = HashSet::new();
    let mut total = 0u64;
    let mut bytes = 0usize;
    while let Some((entry, target, depth)) = stack.pop() {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if depth > 64 || entries.len() >= MAX_ENTRIES {
            return Err("Transfer exceeds 64 directory levels or 10,000 entries".into());
        }
        bytes += entry.path.len() + target.len();
        if bytes > MAX_MANIFEST_BYTES {
            return Err("Transfer manifest exceeds 8 MiB".into());
        }
        if !targets.insert(target.clone()) {
            return Err(format!(
                "Selected sources map to the same destination: {target}"
            ));
        }
        match entry.kind {
            FileKind::Symlink => {
                return Err(format!(
                    "Symbolic links are not transferred: {}",
                    entry.path
                ))
            }
            FileKind::Other => {
                return Err(format!(
                    "Only regular files and directories can be transferred: {}",
                    entry.path
                ))
            }
            FileKind::File => {
                total = total
                    .checked_add(
                        entry
                            .size
                            .ok_or_else(|| format!("Server omitted file size: {}", entry.path))?,
                    )
                    .ok_or("Transfer size overflow")?;
            }
            FileKind::Directory => {
                let children = match direction {
                    Direction::Upload => {
                        let mut directory =
                            fs::read_dir(&entry.path).await.map_err(|e| e.to_string())?;
                        let mut children = Vec::new();
                        while let Some(child) =
                            directory.next_entry().await.map_err(|e| e.to_string())?
                        {
                            if children.len() >= MAX_ENTRIES {
                                return Err("Directory exceeds 10,000 entries".into());
                            }
                            children.push(local_entry(&child.path()).await?);
                        }
                        children
                    }
                    Direction::Download => remote_entries(sftp, &entry.path).await?,
                };
                for child in children.into_iter().rev() {
                    let child_target = match direction {
                        Direction::Upload => remote_join(&target, &child.name)?,
                        Direction::Download => local_join(&target, &child.name)?,
                    };
                    stack.push((child, child_target, depth + 1));
                }
            }
        }
        entries.push(PlannedEntry {
            source: entry.path,
            target,
            kind: entry.kind,
            size: entry.size,
        });
    }
    Ok(Some(Plan { entries, total }))
}

async fn conflicts(
    sftp: &Sftp,
    direction: Direction,
    plan: &Plan,
    overwrite: bool,
) -> Result<Vec<String>, String> {
    let mut fs = sftp.fs();
    let mut conflicts = Vec::new();
    for entry in &plan.entries {
        let existing = match direction {
            Direction::Upload => remote_metadata(&mut fs, &entry.target)
                .await?
                .map(remote_kind),
            Direction::Download => match tokio::fs::symlink_metadata(&entry.target).await {
                Ok(metadata) => Some(local_kind(&metadata)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.to_string()),
            },
        };
        match existing {
            None => {}
            Some(FileKind::Symlink) => {
                return Err(format!(
                    "Symbolic-link destination is not allowed: {}",
                    entry.target
                ))
            }
            Some(kind) if kind != entry.kind => {
                return Err(format!(
                    "Source and destination types differ: {}",
                    entry.target
                ))
            }
            Some(FileKind::File) if !overwrite => conflicts.push(entry.target.clone()),
            Some(FileKind::File | FileKind::Directory) => {}
            Some(_) => return Err(format!("Unsupported destination type: {}", entry.target)),
        }
    }
    Ok(conflicts)
}

struct Progress<'a> {
    events: &'a Channel<FileEvent>,
    id: &'a str,
    transferred: u64,
    total: u64,
    last: Instant,
    last_transferred: u64,
}
impl Progress<'_> {
    fn send(&mut self, path: &str, force: bool) -> Result<(), String> {
        if force
            || (self.last_transferred == 0 && self.transferred > 0)
            || self.last.elapsed() >= Duration::from_millis(100)
        {
            self.events
                .send(FileEvent::Progress {
                    transfer_id: self.id.into(),
                    path: path.into(),
                    transferred: self.transferred,
                    total: self.total,
                })
                .map_err(|e| e.to_string())?;
            self.last = Instant::now();
            self.last_transferred = self.transferred;
        }
        Ok(())
    }
}

async fn remove_remote_stage(sftp: &Sftp, path: &str) -> Result<(), String> {
    let mut fs = sftp.fs();
    match sftp_op(fs.remove_file(path)).await {
        Ok(()) | Err(SftpError::SftpError(SftpErrorKind::NoSuchFile, _)) => Ok(()),
        Err(error) => Err(format!(
            "Could not remove temporary remote file {path}: {error}"
        )),
    }
}
async fn remove_local_stage(stage: tempfile::NamedTempFile) -> Result<(), String> {
    tokio::task::spawn_blocking(move || stage.close())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Could not remove temporary local file: {e}"))
}
fn cleanup_result<T>(result: Result<T, String>, cleanup: Result<(), String>) -> Result<T, String> {
    match (result, cleanup) {
        (result, Ok(())) => result,
        (Ok(_), Err(error)) => Err(error),
        (Err(error), Err(cleanup)) => Err(format!("{error}; {cleanup}")),
    }
}

async fn upload_file(
    sftp: &Sftp,
    entry: &PlannedEntry,
    overwrite: bool,
    cancel: &CancellationToken,
    progress: &mut Progress<'_>,
) -> Result<bool, String> {
    let source_path = Path::new(&entry.source);
    check_local_ancestors(source_path).await?;
    if local_entry(source_path).await?.kind != FileKind::File {
        return Err(format!(
            "Source is no longer a regular file: {}",
            entry.source
        ));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW);
    #[cfg(windows)]
    options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    let source = options.open(source_path).await.map_err(|e| e.to_string())?;
    let source_monitor = source.try_clone().await.map_err(|e| e.to_string())?;
    let source_metadata = source.metadata().await.map_err(|e| e.to_string())?;
    let expected = entry.size.ok_or("Source file size is missing")?;
    if local_kind(&source_metadata) != FileKind::File || source_metadata.len() != expected {
        return Err(format!(
            "Source changed during transfer preparation: {}",
            entry.source
        ));
    }
    let mut remote_fs = sftp.fs();
    check_remote_ancestors(&mut remote_fs, &entry.target).await?;
    let stage = remote_join(
        &remote_parent(&entry.target).ok_or("Remote destination has no parent")?,
        &format!(".termfaro-{}.part", uuid::Uuid::new_v4()),
    )?;
    let mut target = sftp_op(sftp.options().write(true).create_new(true).open(&stage))
        .await
        .map_err(|e| e.to_string())?;
    let copy_result = async {
        use openssh_sftp_client::metadata::{Permissions, RawPermissions};
        #[cfg(unix)] let mode = { use std::os::unix::fs::PermissionsExt; source_metadata.permissions().mode() & 0o777 };
        #[cfg(not(unix))] let mode = 0o600;
        sftp_op(target.set_permissions(Permissions::from_raw(RawPermissions::from_bits_truncate(mode)))).await.map_err(|e| e.to_string())?;
        let chunks = futures_util::stream::try_unfold((source, 0u64), |(mut source, offset)| async move {
            let mut buffer = vec![0u8; CHUNK];
            let count = source.read(&mut buffer).await.map_err(|e| e.to_string())?;
            if count == 0 { return Ok::<_, String>(None); }
            let next = offset.checked_add(count as u64).ok_or("File size overflow")?;
            if next > expected { return Err("Source grew during transfer".into()); }
            buffer.truncate(count);
            Ok(Some(((offset, buffer), (source, next))))
        }).map_ok(|(offset, buffer)| {
            let mut target = target.clone();
            async move {
                target.seek(std::io::SeekFrom::Start(offset)).await.map_err(|e| e.to_string())?;
                sftp_op(target.write_all(&buffer)).await.map_err(|e| e.to_string())?;
                Ok::<usize, String>(buffer.len())
            }
        }).try_buffered(4);
        tokio::pin!(chunks);
        let mut copied = 0u64;
        loop {
            let count = tokio::select! { biased; _ = cancel.cancelled() => return Ok(false), count = chunks.try_next() => count? };
            let Some(count) = count else { break; };
            copied += count as u64;
            progress.transferred += count as u64;
            progress.send(&entry.source, false)?;
        }
        if copied != expected || source_monitor.metadata().await.map_err(|e| e.to_string())?.len() != expected { return Err(format!("Source changed during transfer: {}", entry.source)); }
        Ok(!cancel.is_cancelled())
    }.await;
    let close_result = sftp_op(target.close()).await.map_err(|e| e.to_string());
    let mut result = cleanup_result(copy_result, close_result);
    if cancel.is_cancelled() && matches!(result, Ok(true)) {
        result = Ok(false);
    }
    match result {
        Ok(true) => {
            let result = async {
                check_remote_ancestors(&mut remote_fs, &entry.target).await?;
                if let Some(metadata) = remote_metadata(&mut remote_fs, &entry.target).await? {
                    if remote_kind(metadata) != FileKind::File { return Err(format!("Destination became a symlink or non-file: {}", entry.target)); }
                }
                if overwrite {
                    sftp_op(remote_fs.rename(&stage, &entry.target)).await.map_err(|e| format!("Atomic replacement failed for {}: {e}", entry.target))?;
                } else {
                    sftp_op(remote_fs.hard_link(&stage, &entry.target)).await.map_err(|e| format!("No-clobber commit failed for {} (destination may have appeared): {e}", entry.target))?;
                    remove_remote_stage(sftp, &stage).await?;
                }
                Ok(true)
            }.await;
            if result.is_err() {
                cleanup_result(result, remove_remote_stage(sftp, &stage).await)
            } else {
                result
            }
        }
        result => cleanup_result(result, remove_remote_stage(sftp, &stage).await),
    }
}

async fn download_file(
    sftp: &Sftp,
    entry: &PlannedEntry,
    overwrite: bool,
    cancel: &CancellationToken,
    progress: &mut Progress<'_>,
) -> Result<bool, String> {
    let mut remote_fs = sftp.fs();
    check_remote_ancestors(&mut remote_fs, &entry.source).await?;
    if remote_kind(
        remote_metadata(&mut remote_fs, &entry.source)
            .await?
            .ok_or("Remote source disappeared")?,
    ) != FileKind::File
    {
        return Err(format!(
            "Source is no longer a regular file: {}",
            entry.source
        ));
    }
    let mut source = sftp_op(sftp.open(&entry.source))
        .await
        .map_err(|e| e.to_string())?;
    let expected = entry.size.ok_or("Remote file size is missing")?;
    let source_metadata = sftp_op(source.metadata())
        .await
        .map_err(|e| e.to_string())?;
    if remote_kind(source_metadata) != FileKind::File || source_metadata.len() != Some(expected) {
        return Err(format!(
            "Remote source changed during transfer preparation: {}",
            entry.source
        ));
    }
    let target_path = Path::new(&entry.target);
    check_local_ancestors(target_path).await?;
    let parent = target_path
        .parent()
        .ok_or("Local destination has no parent")?
        .to_path_buf();
    let stage = tokio::task::spawn_blocking(move || {
        tempfile::Builder::new()
            .prefix(".termfaro-")
            .suffix(".part")
            .tempfile_in(parent)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let mut target = fs::File::from_std(stage.as_file().try_clone().map_err(|e| e.to_string())?);
    let copy_result = async {
        let mut copied = 0u64;
        {
        let reads = futures_util::stream::iter((0..expected).step_by(CHUNK)).map(|offset| {
            let mut source = source.clone();
            async move {
                source.seek(std::io::SeekFrom::Start(offset)).await.map_err(|e| e.to_string())?;
                let length = (expected - offset).min(CHUNK as u64) as usize;
                sftp_op(source.read_all(length, BytesMut::with_capacity(length))).await.map_err(|e| e.to_string())
            }
        }).buffered(4);
        tokio::pin!(reads);
        loop {
            let buffer = tokio::select! { biased; _ = cancel.cancelled() => return Ok(false), buffer = reads.next() => buffer };
            let Some(buffer) = buffer else { break; };
            let buffer = buffer?;
            copied = copied.checked_add(buffer.len() as u64).ok_or("File size overflow")?;
            if copied > expected { return Err(format!("Remote source grew during transfer: {}", entry.source)); }
            target.write_all(&buffer).await.map_err(|e| e.to_string())?;
            progress.transferred += buffer.len() as u64;
            progress.send(&entry.source, false)?;
        }
        }
        if copied != expected || sftp_op(source.metadata()).await.map_err(|e| e.to_string())?.len() != Some(expected) { return Err(format!("Remote source changed during transfer: {}", entry.source)); }
        #[cfg(unix)]
        if let Some(permissions) = source_metadata.permissions() {
            use std::os::unix::fs::PermissionsExt;
            target.set_permissions(std::fs::Permissions::from_mode(permissions.as_raw().bits() & 0o777)).await.map_err(|e| e.to_string())?;
        }
        target.sync_all().await.map_err(|e| e.to_string())?;
        Ok(!cancel.is_cancelled())
    }.await;
    drop(target);
    let close_result = sftp_op(source.close()).await.map_err(|e| e.to_string());
    let mut result = cleanup_result(copy_result, close_result);
    if cancel.is_cancelled() && matches!(result, Ok(true)) {
        result = Ok(false);
    }
    match result {
        Ok(true) => {
            let validation = async {
                check_local_ancestors(target_path).await?;
                match fs::symlink_metadata(target_path).await {
                    Ok(metadata) if local_kind(&metadata) != FileKind::File => Err(format!(
                        "Destination became a symlink or non-file: {}",
                        entry.target
                    )),
                    Ok(_) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error.to_string()),
                }
            }
            .await;
            if let Err(error) = validation {
                return cleanup_result(Err(error), remove_local_stage(stage).await);
            }
            let destination = target_path.to_path_buf();
            let committed = tokio::task::spawn_blocking(move || {
                if overwrite {
                    stage.persist(destination)
                } else {
                    stage.persist_noclobber(destination)
                }
            })
            .await
            .map_err(|e| e.to_string())?;
            match committed {
                Ok(file) => {
                    drop(file);
                    Ok(true)
                }
                Err(error) => cleanup_result(
                    Err(format!("Atomic local commit failed: {}", error.error)),
                    remove_local_stage(error.file).await,
                ),
            }
        }
        result => cleanup_result(result, remove_local_stage(stage).await),
    }
}

async fn run_transfer(
    connection: &FileConnection,
    sftp: &Sftp,
    transfer_id: &str,
    direction: Direction,
    plan: Plan,
    overwrite: bool,
    cancel: &CancellationToken,
) -> Result<TransferOutcome, String> {
    if cancel.is_cancelled() {
        return Ok(TransferOutcome::Cancelled);
    }
    let existing = conflicts(sftp, direction, &plan, overwrite).await?;
    if !existing.is_empty() {
        return Ok(TransferOutcome::Conflict { paths: existing });
    }
    if direction == Direction::Upload
        && plan
            .entries
            .iter()
            .any(|entry| entry.kind == FileKind::File)
    {
        if !overwrite && !sftp.support_hardlink() {
            return Err(
                "This SFTP server does not support atomic no-clobber uploads (hardlink extension)"
                    .into(),
            );
        }
        if overwrite && !sftp.support_posix_rename() {
            return Err(
                "This SFTP server does not support atomic replacement (posix-rename extension)"
                    .into(),
            );
        }
    }
    let mut progress = Progress {
        events: &connection.events,
        id: transfer_id,
        transferred: 0,
        total: plan.total,
        last: Instant::now(),
        last_transferred: 0,
    };
    let mut created_directories = Vec::<String>::new();
    let mut committed = Vec::<String>::new();
    let result = async {
        for entry in &plan.entries {
            if cancel.is_cancelled() {
                return Ok(TransferOutcome::Cancelled);
            }
            progress.send(&entry.source, true)?;
            if entry.kind == FileKind::Directory {
                let created = match direction {
                    Direction::Upload => {
                        let mut fs = sftp.fs();
                        check_remote_ancestors(&mut fs, &entry.target).await?;
                        match remote_metadata(&mut fs, &entry.target).await? {
                            Some(metadata) if remote_kind(metadata) == FileKind::Directory => false,
                            Some(_) => {
                                return Err(format!(
                                    "Directory destination changed: {}",
                                    entry.target
                                ))
                            }
                            None => {
                                sftp_op(fs.create_dir(&entry.target))
                                    .await
                                    .map_err(|e| e.to_string())?;
                                true
                            }
                        }
                    }
                    Direction::Download => {
                        check_local_ancestors(Path::new(&entry.target)).await?;
                        match fs::symlink_metadata(&entry.target).await {
                            Ok(metadata) if local_kind(&metadata) == FileKind::Directory => false,
                            Ok(_) => {
                                return Err(format!(
                                    "Directory destination changed: {}",
                                    entry.target
                                ))
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                fs::create_dir(&entry.target)
                                    .await
                                    .map_err(|e| e.to_string())?;
                                true
                            }
                            Err(error) => return Err(error.to_string()),
                        }
                    }
                };
                if created {
                    created_directories.push(entry.target.clone());
                }
            } else {
                let completed = match direction {
                    Direction::Upload => {
                        upload_file(sftp, entry, overwrite, cancel, &mut progress).await?
                    }
                    Direction::Download => {
                        download_file(sftp, entry, overwrite, cancel, &mut progress).await?
                    }
                };
                if !completed {
                    return Ok(TransferOutcome::Cancelled);
                }
                committed.push(entry.target.clone());
            }
        }
        progress.send("", true)?;
        Ok(TransferOutcome::Completed)
    }
    .await;
    if !matches!(result, Ok(TransferOutcome::Completed)) {
        let mut cleanup_errors = Vec::new();
        for directory in created_directories.into_iter().rev() {
            let contains_completed = committed.iter().any(|path| match direction {
                Direction::Upload => path.starts_with(&format!("{directory}/")),
                Direction::Download => Path::new(path).starts_with(&directory),
            });
            if contains_completed {
                continue;
            }
            let removed = match direction {
                Direction::Upload => sftp_op(sftp.fs().remove_dir(&directory))
                    .await
                    .map_err(|e| e.to_string()),
                Direction::Download => fs::remove_dir(&directory).await.map_err(|e| e.to_string()),
            };
            if let Err(error) = removed {
                cleanup_errors.push(format!(
                    "Could not remove new empty directory {directory}: {error}"
                ));
            }
        }
        let cleanup = if cleanup_errors.is_empty() {
            Ok(())
        } else {
            Err(cleanup_errors.join("; "))
        };
        cleanup_result(result, cleanup)
    } else {
        result
    }
}

impl Files {
    async fn create_directory(
        &self,
        id: Option<&str>,
        path: &str,
        name: &str,
    ) -> Result<(), String> {
        if let Some(id) = id {
            check_remote_path(path)?;
            let target = remote_join(path, name)?;
            let connection = self.get(id)?;
            let sftp = connection.try_sftp()?;
            let mut fs = sftp.fs();
            tokio::select! {
                biased;
                _ = connection.closed.cancelled() => Err("File connection is closed".into()),
                result = async {
                    check_remote_ancestors(&mut fs, &target).await?;
                    sftp_op(fs.create_dir(&target)).await.map_err(|error| format!("{target}: {error}"))
                } => result,
            }
        } else {
            check_local_operation_path(path)?;
            let target = local_join(path, name)?;
            check_path(&target)?;
            let directory = Path::new(&target);
            check_local_ancestors(directory).await?;
            fs::create_dir(directory)
                .await
                .map_err(|error| format!("{target}: {error}"))
        }
    }

    async fn delete_entry(
        &self,
        id: Option<&str>,
        path: &str,
        recursive: bool,
    ) -> Result<(), String> {
        if let Some(id) = id {
            check_remote_path(path)?;
            if path.ends_with('/') {
                return Err(
                    "Select a remote entry to delete, not a directory path ending in /".into(),
                );
            }
            let connection = self.get(id)?;
            let sftp = connection.try_sftp()?;
            let mut fs = sftp.fs();
            tokio::select! {
                biased;
                _ = connection.closed.cancelled() => Err("File connection is closed".into()),
                result = async {
                    check_remote_ancestors(&mut fs, path).await?;
                    let metadata = remote_metadata(&mut fs, path)
                        .await?
                        .ok_or_else(|| format!("Remote entry does not exist: {path}"))?;
                    if (remote_kind(metadata) == FileKind::Directory) != recursive {
                        return Err(format!("Remote entry changed type before deletion: {path}"));
                    }
                    if recursive {
                        delete_remote_directory(&mut fs, path).await
                    } else {
                        sftp_op(fs.remove_file(path)).await.map_err(|error| format!("{path}: {error}"))
                    }
                } => result,
            }
        } else {
            let target = check_local_operation_path(path)?;
            if target.file_name().is_none() || path.ends_with(std::path::is_separator) {
                return Err("Select a local entry to delete".into());
            }
            check_local_ancestors(target).await?;
            let metadata = fs::symlink_metadata(target)
                .await
                .map_err(|error| format!("{path}: {error}"))?;
            if metadata.is_dir() != recursive {
                return Err(format!(
                    "Local entry type changed; reselect it before deleting: {path}"
                ));
            }
            #[cfg(windows)]
            let directory_link = {
                use std::os::windows::fs::FileTypeExt;
                metadata.file_type().is_symlink_dir()
            };
            #[cfg(not(windows))]
            let directory_link = false;
            let result = if recursive {
                fs::remove_dir_all(target).await
            } else if directory_link {
                fs::remove_dir(target).await
            } else {
                fs::remove_file(target).await
            };
            result.map_err(|error| format!("{path}: {error}"))
        }
    }

    async fn transfer(
        &self,
        id: &str,
        transfer_id: String,
        direction: Direction,
        paths: Vec<String>,
        destination: String,
        overwrite: bool,
    ) -> Result<TransferOutcome, String> {
        check_id(&transfer_id)?;
        let connection = self.get(id)?;
        let sftp = connection.try_sftp()?;
        let cancel = connection.closed.child_token();
        *connection.transfer.lock().map_err(|e| e.to_string())? = Some(ActiveTransfer {
            id: transfer_id.clone(),
            cancel: cancel.clone(),
        });
        let result = async {
            let Some(plan) = build_plan(&sftp, direction, paths, destination, &cancel).await?
            else {
                return Ok(TransferOutcome::Cancelled);
            };
            let plan = if direction == Direction::Download {
                let Some(plan) = local_names::check(plan, cancel.clone()).await? else {
                    return Ok(TransferOutcome::Cancelled);
                };
                plan
            } else {
                plan
            };
            run_transfer(
                &connection,
                &sftp,
                &transfer_id,
                direction,
                plan,
                overwrite,
                &cancel,
            )
            .await
        }
        .await;
        connection
            .transfer
            .lock()
            .map_err(|e| e.to_string())?
            .take();
        result
    }
}

#[tauri::command]
pub(crate) async fn transfer_files(
    state: State<'_, Files>,
    id: String,
    transfer_id: String,
    direction: Direction,
    paths: Vec<String>,
    destination: String,
    overwrite: bool,
) -> Result<TransferOutcome, String> {
    state
        .transfer(&id, transfer_id, direction, paths, destination, overwrite)
        .await
}
#[tauri::command]
pub(crate) async fn cancel_file_transfer(
    state: State<'_, Files>,
    id: String,
    transfer_id: String,
) -> Result<(), String> {
    let connection = state.get(&id)?;
    let transfer = connection.transfer.lock().map_err(|e| e.to_string())?;
    if let Some(active) = transfer.as_ref() {
        if active.id != transfer_id {
            return Err("A different file transfer is active".into());
        }
        active.cancel.cancel();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::sync::atomic::{AtomicBool, Ordering};

    struct SystemFileFixture {
        sftp: Sftp,
        server: JoinHandle<Vec<String>>,
    }

    async fn system_file_fixture(
        files: Vec<(&'static str, Vec<u8>)>,
        denied: Option<&'static str>,
    ) -> SystemFileFixture {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(async move {
            fn string(bytes: &mut &[u8]) -> Vec<u8> {
                let len = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
                let result = bytes[4..4 + len].to_vec();
                *bytes = &bytes[4 + len..];
                result
            }
            fn append_string(packet: &mut Vec<u8>, bytes: &[u8]) {
                packet.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
                packet.extend_from_slice(bytes);
            }
            let mut opened = Vec::new();
            let mut handles = HashMap::<Vec<u8>, Vec<u8>>::new();
            loop {
                let length = match server.read_u32().await {
                    Ok(length) => length,
                    Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
                    Err(error) => panic!("SFTP fixture frame failed: {error}"),
                };
                let mut packet = vec![0; length as usize];
                server.read_exact(&mut packet).await.unwrap();
                let kind = packet[0];
                let mut packet = &packet[1..];
                if kind == 1 {
                    assert_eq!(packet, 3u32.to_be_bytes());
                    server.write_u32(5).await.unwrap();
                    server.write_all(&[2, 0, 0, 0, 3]).await.unwrap();
                    continue;
                }
                let id = packet[..4].to_vec();
                packet = &packet[4..];
                let mut response = Vec::new();
                let status = match kind {
                    3 => {
                        let path = String::from_utf8(string(&mut packet)).unwrap();
                        assert_eq!(u32::from_be_bytes(packet[..4].try_into().unwrap()), 1);
                        opened.push(path.clone());
                        if denied == Some(path.as_str()) {
                            Some(3u32)
                        } else if let Some((_, contents)) =
                            files.iter().find(|(name, _)| *name == path)
                        {
                            let handle = opened.len().to_string().into_bytes();
                            handles.insert(handle.clone(), contents.clone());
                            response.push(102);
                            response.extend_from_slice(&id);
                            append_string(&mut response, &handle);
                            None
                        } else {
                            Some(2)
                        }
                    }
                    5 => {
                        let handle = string(&mut packet);
                        let offset = u64::from_be_bytes(packet[..8].try_into().unwrap()) as usize;
                        let count = u32::from_be_bytes(packet[8..12].try_into().unwrap()) as usize;
                        let data = &handles[&handle];
                        if offset >= data.len() {
                            Some(1)
                        } else {
                            let end = (offset + count.min(3)).min(data.len());
                            response.push(103);
                            response.extend_from_slice(&id);
                            append_string(&mut response, &data[offset..end]);
                            None
                        }
                    }
                    4 => {
                        handles.remove(&string(&mut packet)).unwrap();
                        Some(0)
                    }
                    _ => panic!("Unexpected SFTP system-probe request: {kind}"),
                };
                if let Some(status) = status {
                    response.push(101);
                    response.extend_from_slice(&id);
                    response.extend_from_slice(&status.to_be_bytes());
                    append_string(&mut response, b"fixture status");
                    append_string(&mut response, b"");
                }
                server.write_u32(response.len() as u32).await.unwrap();
                server.write_all(&response).await.unwrap();
            }
            assert!(handles.is_empty(), "SFTP probe leaked remote file handles");
            opened
        });
        let (reader, writer) = tokio::io::split(client);
        let sftp = Sftp::new(writer, reader, SftpOptions::new()).await.unwrap();
        SystemFileFixture { sftp, server }
    }

    #[tokio::test]
    async fn system_probe_reads_real_sftp_short_replies_and_closes_its_handle() {
        let fixture =
            system_file_fixture(vec![("/etc/os-release", b"ID=ubuntu\n".to_vec())], None).await;
        assert_eq!(
            detect_sftp_system(fixture.sftp.options()).await.unwrap(),
            Some(crate::host_os::HostIcon::Ubuntu)
        );
        fixture.sftp.close().await.unwrap();
        assert_eq!(fixture.server.await.unwrap(), ["/etc/os-release"]);
    }

    #[tokio::test]
    async fn system_probe_uses_vendor_alternate_only_when_primary_is_missing() {
        let fixture = system_file_fixture(
            vec![
                ("/usr/lib/os-release", b"ID=debian\n".to_vec()),
                (
                    "/etc/rpi-issue",
                    b"Raspberry Pi reference 2026-10-31\n".to_vec(),
                ),
            ],
            None,
        )
        .await;
        assert_eq!(
            detect_sftp_system(fixture.sftp.options()).await.unwrap(),
            Some(crate::host_os::HostIcon::RaspberryPi)
        );
        fixture.sftp.close().await.unwrap();
        assert_eq!(
            fixture.server.await.unwrap(),
            ["/etc/os-release", "/usr/lib/os-release", "/etc/rpi-issue"]
        );

        let fixture = system_file_fixture(
            vec![("/usr/lib/os-release", b"ID=ubuntu\n".to_vec())],
            Some("/etc/os-release"),
        )
        .await;
        assert!(detect_sftp_system(fixture.sftp.options()).await.is_err());
        fixture.sftp.close().await.unwrap();
        assert_eq!(fixture.server.await.unwrap(), ["/etc/os-release"]);
    }

    #[tokio::test]
    async fn system_probe_metadata_failure_does_not_close_the_authenticated_sftp_transport() {
        for content in [vec![b'x'; 16 * 1024 + 1], b"ID=\"invalid\n".to_vec()] {
            let fixture = system_file_fixture(
                vec![
                    ("/etc/os-release", content),
                    ("/still-usable", b"ok\n".to_vec()),
                ],
                None,
            )
            .await;
            let events = Arc::new(Mutex::new(Vec::new()));
            let received = events.clone();
            let channel = Channel::new(move |body| {
                let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                    panic!("Expected JSON")
                };
                received
                    .lock()
                    .unwrap()
                    .push(serde_json::from_str::<serde_json::Value>(&body).unwrap());
                Ok(())
            });
            probe_host_system(fixture.sftp.options(), CancellationToken::new(), channel).await;
            assert_eq!(events.lock().unwrap().len(), 1);
            assert_eq!(events.lock().unwrap()[0]["type"], "hostSystemError");
            assert_eq!(
                read_system_file(&mut fixture.sftp.options(), "/still-usable", 16)
                    .await
                    .unwrap(),
                Some(b"ok\n".to_vec())
            );
            fixture.sftp.close().await.unwrap();
            assert_eq!(
                fixture.server.await.unwrap(),
                ["/etc/os-release", "/still-usable"]
            );
        }
    }

    #[test]
    fn remote_names_remain_posix_and_windows_downloads_fail_without_renaming() {
        assert_eq!(
            remote_join("/srv", "a\\b 'quote' [*]?;$(x)").unwrap(),
            "/srv/a\\b 'quote' [*]?;$(x)"
        );
        for name in ["", ".", "..", "a/b", "a\0b"] {
            assert!(remote_join("/srv", name).is_err());
        }
        for name in [
            "",
            "../secret",
            r"..\secret",
            r"C:\secret",
            "x:stream",
            "CON",
            "con.txt",
            "NUL",
            "LPT1.log",
            "COM9",
            "COM¹.log",
            "LPT²",
            "LPT³.txt",
            "name.",
            "name ",
            "*.txt",
            "a?b",
        ] {
            assert!(validate_windows_name(name).is_err(), "{name}");
        }
        assert!(validate_windows_name("报告 final.txt").is_ok());
        assert!(check_remote_path("/srv/../secret").is_err());
        assert!(check_remote_path("relative").is_err());
    }

    #[tokio::test]
    async fn local_listing_uses_real_metadata_and_keeps_exact_names() {
        let directory = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(directory.path()).unwrap();
        let filename = "报告 ' [brackets];$.bin";
        std::fs::write(root.join(filename), b"\x00binary").unwrap();
        std::fs::create_dir(root.join("nested")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("missing"), root.join("broken-link")).unwrap();
        let listing = list_local_files(Some(path_text(&root).unwrap()))
            .await
            .unwrap();
        let file = listing
            .entries
            .iter()
            .find(|entry| entry.name == filename)
            .unwrap();
        assert_eq!(file.kind, FileKind::File);
        assert_eq!(file.size, Some(7));
        assert_eq!(file.path, path_text(&root.join(&file.name)).unwrap());
        #[cfg(unix)]
        assert_eq!(
            listing
                .entries
                .iter()
                .find(|entry| entry.name == "broken-link")
                .unwrap()
                .kind,
            FileKind::Symlink
        );
        #[cfg(unix)]
        check_local_ancestors(Path::new("/")).await.unwrap();
    }

    #[tokio::test]
    async fn local_folder_creation_and_recursive_deletion_preserve_exact_names() {
        let directory = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(directory.path()).unwrap();
        let root_text = path_text(&root).unwrap();
        let files = Files::default();
        let name = "报告 ' [new];$";
        let folder = root.join(name);
        let folder_text = path_text(&folder).unwrap();
        files
            .create_directory(None, &root_text, name)
            .await
            .unwrap();
        assert!(files
            .create_directory(None, &root_text, name)
            .await
            .is_err());
        assert!(files
            .create_directory(None, &root_text, "missing/child")
            .await
            .is_err());
        assert!(!root.join("missing").exists());
        assert!(files
            .delete_entry(None, &format!("{folder_text}/."), true)
            .await
            .is_err());
        let nested = folder.join("nested folder");
        std::fs::create_dir(&nested).unwrap();
        let child = nested.join(".data [exact]");
        std::fs::write(&child, b"keep until confirmed").unwrap();
        assert!(files.delete_entry(None, &folder_text, false).await.is_err());
        assert_eq!(std::fs::read(&child).unwrap(), b"keep until confirmed");
        files.delete_entry(None, &folder_text, true).await.unwrap();
        assert!(!folder.exists());
        std::fs::write(&folder, b"new entry").unwrap();
        assert!(files.delete_entry(None, &folder_text, true).await.is_err());
        assert_eq!(std::fs::read(&folder).unwrap(), b"new entry");
        files.delete_entry(None, &folder_text, false).await.unwrap();
        assert!(!folder.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn local_delete_unlinks_symlinks_without_following_them() {
        let directory = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(directory.path()).unwrap();
        let files = Files::default();
        let target = root.join("target");
        let link = root.join("link");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("data"), b"keep").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let link_text = path_text(&link).unwrap();
        assert!(files
            .delete_entry(None, &format!("{link_text}/"), false)
            .await
            .is_err());
        assert!(files
            .delete_entry(None, &format!("{link_text}/data"), false)
            .await
            .is_err());
        assert!(files
            .create_directory(None, &link_text, "new")
            .await
            .is_err());
        assert!(files.delete_entry(None, "/", true).await.is_err());
        files.delete_entry(None, &link_text, false).await.unwrap();
        assert!(!link.exists());
        assert!(!target.join("new").exists());
        assert_eq!(std::fs::read(target.join("data")).unwrap(), b"keep");
        std::os::unix::fs::symlink(root.join("missing"), &link).unwrap();
        files.delete_entry(None, &link_text, false).await.unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());

        let folder = root.join("recursive");
        let nested = folder.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::os::unix::fs::symlink(&target, nested.join("outside")).unwrap();
        std::fs::write(nested.join("local"), b"remove").unwrap();
        files
            .delete_entry(None, &path_text(&folder).unwrap(), true)
            .await
            .unwrap();
        assert!(!folder.exists());
        assert_eq!(std::fs::read(target.join("data")).unwrap(), b"keep");
    }

    #[cfg(unix)]
    fn fixture_host(encrypted: bool) -> (PathBuf, Host) {
        let fixture = PathBuf::from(
            std::env::var_os("TERMFARO_TEST_FIXTURE").expect("Run scripts/transport-smoke.mjs"),
        );
        let key = if encrypted {
            PathBuf::from(
                std::env::var_os("TERMFARO_TEST_ENCRYPTED_KEY")
                    .expect("Encrypted fixture key is required"),
            )
        } else {
            fixture.join("client_key")
        };
        (
            fixture,
            Host {
                protocol: Default::default(),
                id: uuid::Uuid::new_v4().to_string(),
                name: "Fixture".into(),
                hostname: "127.0.0.1".into(),
                port: std::env::var("TERMFARO_TEST_PORT")
                    .unwrap()
                    .parse()
                    .unwrap(),
                username: std::env::var("TERMFARO_TEST_USER").unwrap(),
                group: String::new(),
                tags: vec![],
                identity_file: path_text(&key).unwrap(),
                credential_id: None,
                jumpserver: None,
                jumpserver_menu: None,
                proxy_jump: String::new(),
                note: String::new(),
                startup_command: None,
                idle_timeout_minutes: None,
                favorite: false,
                created_at: None,
                last_used_at: None,
                icon: None,
                detected_icon: None,
                theme: None,
            },
        )
    }

    #[cfg(unix)]
    fn event_json(body: tauri::ipc::InvokeResponseBody) -> serde_json::Value {
        match body {
            tauri::ipc::InvokeResponseBody::Json(json) => serde_json::from_str(&json).unwrap(),
            _ => panic!("File events must be JSON"),
        }
    }

    #[cfg(unix)]
    fn no_stages(path: &Path) {
        for entry in std::fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            assert!(
                !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".termfaro-"),
                "Staging file leaked at {}",
                entry.path().display()
            );
            if entry.file_type().unwrap().is_dir() {
                no_stages(&entry.path());
            }
        }
    }

    #[tokio::test]
    #[cfg(unix)]
    #[ignore = "Run scripts/transport-smoke.mjs against its disposable loopback sshd"]
    async fn loopback_file_browser_roundtrip() {
        let (fixture, mut host) = fixture_host(false);
        let private_key_file = tempfile::NamedTempFile::new_in(&fixture)
            .unwrap()
            .into_temp_path();
        let private_key_path = private_key_file.to_path_buf();
        std::fs::copy(&host.identity_file, &private_key_path).unwrap();
        host.identity_file = path_text(&private_key_path).unwrap();
        let files = Arc::new(Files::default());
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_events = cancel.clone();
        let files_events = files.clone();
        let id_events = id.clone();
        let events = Channel::new(move |body| {
            let event = event_json(body);
            assert_ne!(
                event["type"], "auth",
                "Unencrypted known-host fixture must not prompt"
            );
            if event["type"] == "progress"
                && event["transferred"].as_u64().unwrap() > 0
                && cancel_events.load(Ordering::SeqCst)
            {
                let connection = files_events.get(&id_events).unwrap();
                if let Some(active) = connection.transfer.lock().unwrap().as_ref() {
                    active.cancel.cancel();
                };
            }
            Ok(())
        });
        let auth_events = events.clone();
        let auth = AuthBridge::start(move |prompt| send_auth_prompt(&auth_events, prompt)).unwrap();
        let listing = files
            .connect(id.clone(), host, events, None, Some(private_key_file), auth)
            .await
            .unwrap();
        assert!(private_key_path.exists());
        assert_eq!(listing.path, path_text(&fixture).unwrap());
        let connection = files.get(&id).unwrap();
        assert!(
            connection.auth.is_cancelled(),
            "Authentication worker must end after handshake"
        );
        {
            let slot = connection.sftp.lock().await;
            let sftp = slot.as_ref().unwrap();
            assert_eq!(remote_listing(sftp, "./").await.unwrap().path, listing.path);
            check_remote_ancestors(&mut sftp.fs(), "/").await.unwrap();
        }
        let source = fixture.join("browser-source");
        let remote = fixture.join("browser-remote");
        let restore = fixture.join("browser-restore");
        std::fs::create_dir_all(source.join("project dir/嵌套")).unwrap();
        std::fs::create_dir(&remote).unwrap();
        std::fs::create_dir(&restore).unwrap();
        let remote_text = path_text(&remote).unwrap();
        let folder_name = "新建 ' [*]?;\\literal";
        let folder = remote.join(folder_name);
        let folder_text = path_text(&folder).unwrap();
        files
            .create_directory(Some(&id), &remote_text, folder_name)
            .await
            .unwrap();
        assert!(files
            .create_directory(Some(&id), &remote_text, folder_name)
            .await
            .is_err());
        assert!(files
            .create_directory(Some(&id), &remote_text, "missing/child")
            .await
            .is_err());
        let child = folder.join("keep");
        std::fs::write(&child, b"keep").unwrap();
        assert!(files
            .delete_entry(Some(&id), &folder_text, false)
            .await
            .is_err());
        assert!(files
            .delete_entry(Some(&id), &path_text(&child).unwrap(), true)
            .await
            .is_err());
        let link = remote.join("directory link");
        let link_text = path_text(&link).unwrap();
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        assert!(files
            .delete_entry(Some(&id), &format!("{link_text}/keep"), false)
            .await
            .is_err());
        assert!(files
            .delete_entry(Some(&id), &format!("{link_text}/"), true)
            .await
            .is_err());
        assert!(files.delete_entry(Some(&id), "/", true).await.is_err());
        assert!(files
            .delete_entry(Some(&id), &link_text, true)
            .await
            .is_err());
        files
            .delete_entry(Some(&id), &link_text, false)
            .await
            .unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert_eq!(std::fs::read(&child).unwrap(), b"keep");
        let outside = remote.join("outside directory");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("keep"), b"outside").unwrap();
        let nested = folder.join(".隐藏 [*]/child");
        std::fs::create_dir_all(&nested).unwrap();
        std::os::unix::fs::symlink(&outside, nested.join("outside link")).unwrap();
        std::os::unix::fs::symlink(&folder, nested.join("parent link")).unwrap();
        for index in 0..130 {
            std::fs::write(nested.join(format!("{index}.txt")), b"nested").unwrap();
        }
        files
            .delete_entry(Some(&id), &folder_text, true)
            .await
            .unwrap();
        assert!(!folder.exists());
        assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"outside");
        let filename = "binary 'quote' [*]?;$(printf literal).bin";
        let payload: Vec<u8> = (0..4 * 1024 * 1024)
            .map(|index| (index % 251) as u8)
            .collect();
        std::fs::write(source.join("project dir/嵌套").join(filename), &payload).unwrap();
        std::fs::write(
            source.join("project dir").join(r"back\slash.txt"),
            b"literal backslash",
        )
        .unwrap();
        let upload = files
            .transfer(
                &id,
                uuid::Uuid::new_v4().to_string(),
                Direction::Upload,
                vec![path_text(&source.join("project dir")).unwrap()],
                path_text(&remote).unwrap(),
                false,
            )
            .await
            .unwrap();
        assert_eq!(upload, TransferOutcome::Completed);
        assert_eq!(
            std::fs::read(remote.join("project dir/嵌套").join(filename)).unwrap(),
            payload
        );
        let download = files
            .transfer(
                &id,
                uuid::Uuid::new_v4().to_string(),
                Direction::Download,
                vec![path_text(&remote.join("project dir")).unwrap()],
                path_text(&restore).unwrap(),
                false,
            )
            .await
            .unwrap();
        assert_eq!(download, TransferOutcome::Completed);
        assert_eq!(
            std::fs::read(restore.join("project dir/嵌套").join(filename)).unwrap(),
            payload
        );
        assert_eq!(
            std::fs::read(restore.join("project dir").join(r"back\slash.txt")).unwrap(),
            b"literal backslash"
        );
        std::fs::write(
            source.join("project dir/嵌套").join(filename),
            b"replacement",
        )
        .unwrap();
        let conflict = files
            .transfer(
                &id,
                uuid::Uuid::new_v4().to_string(),
                Direction::Upload,
                vec![path_text(&source.join("project dir")).unwrap()],
                path_text(&remote).unwrap(),
                false,
            )
            .await
            .unwrap();
        assert!(matches!(conflict, TransferOutcome::Conflict { paths } if paths.len() == 2));
        assert_eq!(
            std::fs::read(remote.join("project dir/嵌套").join(filename)).unwrap(),
            payload
        );
        assert_eq!(
            files
                .transfer(
                    &id,
                    uuid::Uuid::new_v4().to_string(),
                    Direction::Upload,
                    vec![path_text(&source.join("project dir")).unwrap()],
                    path_text(&remote).unwrap(),
                    true
                )
                .await
                .unwrap(),
            TransferOutcome::Completed
        );
        assert_eq!(
            std::fs::read(remote.join("project dir/嵌套").join(filename)).unwrap(),
            b"replacement"
        );

        // A nested symlink aborts the complete manifest before any target directory is created.
        std::fs::create_dir(source.join("unsafe-tree")).unwrap();
        std::os::unix::fs::symlink(source.join("project dir"), source.join("unsafe-tree/link"))
            .unwrap();
        assert!(files
            .transfer(
                &id,
                uuid::Uuid::new_v4().to_string(),
                Direction::Upload,
                vec![path_text(&source.join("unsafe-tree")).unwrap()],
                path_text(&remote).unwrap(),
                false
            )
            .await
            .unwrap_err()
            .contains("Symbolic links"));
        assert!(!remote.join("unsafe-tree").exists());
        std::os::unix::fs::symlink(remote.join("project dir"), remote.join("remote-link")).unwrap();
        assert!(files
            .transfer(
                &id,
                uuid::Uuid::new_v4().to_string(),
                Direction::Download,
                vec![path_text(&remote.join("remote-link")).unwrap()],
                path_text(&restore).unwrap(),
                false
            )
            .await
            .unwrap_err()
            .contains("Symbolic links"));
        assert!(files
            .transfer(
                &id,
                uuid::Uuid::new_v4().to_string(),
                Direction::Upload,
                vec![path_text(&source.join("project dir")).unwrap()],
                path_text(&remote.join("remote-link")).unwrap(),
                false
            )
            .await
            .unwrap_err()
            .contains("without symbolic links"));

        let cancel_source = source.join("cancel.bin");
        std::fs::File::create(&cancel_source)
            .unwrap()
            .set_len(8 * 1024 * 1024)
            .unwrap();
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(
            files
                .transfer(
                    &id,
                    uuid::Uuid::new_v4().to_string(),
                    Direction::Upload,
                    vec![path_text(&cancel_source).unwrap()],
                    path_text(&remote).unwrap(),
                    false
                )
                .await
                .unwrap(),
            TransferOutcome::Cancelled
        );
        assert!(!remote.join("cancel.bin").exists());
        no_stages(&remote);
        cancel.store(false, Ordering::SeqCst);
        std::fs::copy(&cancel_source, remote.join("cancel.bin")).unwrap();
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(
            files
                .transfer(
                    &id,
                    uuid::Uuid::new_v4().to_string(),
                    Direction::Download,
                    vec![path_text(&remote.join("cancel.bin")).unwrap()],
                    path_text(&restore).unwrap(),
                    false
                )
                .await
                .unwrap(),
            TransferOutcome::Cancelled
        );
        assert!(!restore.join("cancel.bin").exists());
        no_stages(&restore);
        files.disconnect(&id).await.unwrap();
        assert!(!private_key_path.exists());
        assert!(connection.child.lock().await.is_none());
        assert!(connection.sftp.lock().await.is_none());
        assert!(files.get(&id).is_err());
    }

    #[tokio::test]
    #[cfg(unix)]
    #[ignore = "Run scripts/transport-smoke.mjs with a disposable local sshd"]
    async fn loopback_file_connection_distinguishes_missing_paths_timeout_and_exit() {
        let files = Files::default();
        let (fixture, host) = fixture_host(false);
        let folder = tempfile::tempdir_in(&fixture).unwrap();
        let path = path_text(folder.path()).unwrap();
        for attempt in 0..4 {
            let id = uuid::Uuid::new_v4().to_string();
            let auth = AuthBridge::start(|_| Err("Unexpected auth prompt".into())).unwrap();
            files
                .connect(
                    id.clone(),
                    host.clone(),
                    Channel::new(|_| Ok(())),
                    None,
                    None,
                    auth,
                )
                .await
                .unwrap();
            let connection = files.get(&id).unwrap();
            {
                let sftp = connection.try_sftp().unwrap();
                assert_eq!(remote_listing(&sftp, &path).await.unwrap().path, path);
                assert!(remote_listing(&sftp, &format!("{path}/missing"))
                    .await
                    .is_err());
            }
            assert!(files.connection_alive(&id).await.unwrap());
            match attempt {
                0 => {
                    let pid = connection
                        .child
                        .lock()
                        .await
                        .as_ref()
                        .unwrap()
                        .id()
                        .unwrap();
                    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGSTOP) }, 0);
                    assert!(!files.connection_alive(&id).await.unwrap());
                }
                1 | 2 => {
                    connection
                        .child
                        .lock()
                        .await
                        .as_mut()
                        .unwrap()
                        .kill()
                        .await
                        .unwrap();
                    // Also cover switching away directly after SSH exited, without a probe.
                    if attempt == 1 {
                        assert!(!files.connection_alive(&id).await.unwrap());
                    }
                }
                _ => {}
            }
            files.disconnect(&id).await.unwrap();
            assert!(connection.child.lock().await.is_none());
            assert!(!files.connection_alive(&id).await.unwrap());
        }
    }

    #[tokio::test]
    #[cfg(unix)]
    #[ignore = "Requires disposable sshd and built TERMFARO_TEST_ASKPASS_EXE"]
    async fn loopback_file_auth() {
        let (fixture, host) = fixture_host(true);
        std::fs::write(fixture.join("known_hosts"), b"").unwrap();
        let files = Arc::new(Files::default());
        let id = uuid::Uuid::new_v4().to_string();
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let prompts_events = prompts.clone();
        let files_events = files.clone();
        let id_events = id.clone();
        let events = Channel::new(move |body| {
            let event = event_json(body);
            if event["type"] == "auth" {
                let kind = event["kind"].as_str().unwrap().to_string();
                let answer = match kind.as_str() {
                    "confirm" => "yes".to_string(),
                    "secret" => std::env::var("TERMFARO_TEST_PASSPHRASE").unwrap(),
                    _ => panic!("Unexpected SSH challenge"),
                };
                prompts_events.lock().unwrap().push(kind);
                files_events
                    .get(&id_events)
                    .unwrap()
                    .auth
                    .answer(event["promptId"].as_str().unwrap(), Some(answer))
                    .unwrap();
            }
            Ok(())
        });
        let auth_events = events.clone();
        let auth = AuthBridge::start(move |prompt| send_auth_prompt(&auth_events, prompt)).unwrap();
        files
            .connect(id.clone(), host, events, None, None, auth)
            .await
            .unwrap();
        let prompts = prompts.lock().unwrap().clone();
        assert!(prompts.iter().any(|kind| kind == "confirm"));
        assert!(prompts.iter().any(|kind| kind == "secret"));
        files.disconnect(&id).await.unwrap();
    }
}
