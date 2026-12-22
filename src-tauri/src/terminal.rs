use crate::{
    askpass::{AuthBridge, AuthKind},
    credentials,
    models::{Host, LocalTerminal, Tunnel, TunnelKind},
    ssh_runtime, storage,
    terminal_events::TerminalEvents,
};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};
use tauri::{ipc::Channel, AppHandle, Manager, State};

const MAX_SESSIONS: usize = 16;
const MAX_PENDING_OUTPUT: usize = 256 * 1024;
const MAX_INPUT: usize = 1024 * 1024;
static USER_CONFIG_DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
pub(crate) const PASSWORD_AUTH_ARGS: [&str; 4] = [
    "-o",
    "PubkeyAuthentication=no",
    "-o",
    "PreferredAuthentications=password,keyboard-interactive",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum SessionRequest {
    Ssh {
        host: Host,
    },
    Local {
        #[serde(default)]
        profile: Option<LocalTerminal>,
    },
    Sftp {
        host: Host,
    },
    Scp {
        host: Host,
        #[serde(rename = "localPath")]
        local_path: String,
        #[serde(rename = "remotePath")]
        remote_path: String,
        direction: TransferDirection,
        recursive: bool,
    },
    Tunnel {
        host: Host,
        tunnel: Tunnel,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum TerminalEvent {
    #[serde(rename = "transferPaused")]
    TransferPaused {
        transfer_id: String,
    },
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[serde(rename = "shellIntegration")]
    ShellIntegration {
        nonce: String,
    },
    #[serde(rename = "shellReady")]
    ShellReady,
    #[serde(rename = "shellReadyError")]
    ShellReadyError {
        message: String,
    },
    #[serde(rename = "logError")]
    LogError {
        message: String,
    },
    #[serde(rename = "idleTimeout")]
    IdleTimeout {
        minutes: u32,
    },
    Output {
        data: Vec<u8>,
    },
    Exit {
        code: u32,
    },
    Error {
        message: String,
    },
    Auth {
        session_id: String,
        prompt_id: String,
        prompt: String,
        kind: AuthKind,
        can_use_credential: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

#[derive(Default)]
struct OutputFlow {
    pending: usize,
    closed: bool,
}

enum IdleDeadline {
    Authenticating,
    Active(Instant),
    Expired,
    Closed,
}

struct SessionIdle {
    minutes: u32,
    timeout: Duration,
    deadline: Mutex<IdleDeadline>,
    changed: tokio::sync::Notify,
}

impl SessionIdle {
    fn new(minutes: u32) -> Self {
        Self {
            minutes,
            timeout: Duration::from_secs(u64::from(minutes) * 60),
            deadline: Mutex::new(IdleDeadline::Authenticating),
            changed: tokio::sync::Notify::new(),
        }
    }

    fn arm(&self) -> Result<(), String> {
        let mut deadline = self.deadline.lock().map_err(|error| error.to_string())?;
        if matches!(*deadline, IdleDeadline::Authenticating) {
            *deadline = IdleDeadline::Active(Instant::now() + self.timeout);
            self.changed.notify_one();
        }
        Ok(())
    }

    fn touch(&self) -> Result<(), String> {
        let mut deadline = self.deadline.lock().map_err(|error| error.to_string())?;
        if matches!(*deadline, IdleDeadline::Active(_)) {
            *deadline = IdleDeadline::Active(Instant::now() + self.timeout);
            self.changed.notify_one();
        }
        Ok(())
    }

    fn cancel(&self) -> Result<(), String> {
        *self.deadline.lock().map_err(|error| error.to_string())? = IdleDeadline::Closed;
        self.changed.notify_one();
        Ok(())
    }

    fn claim_expiration(&self) -> Result<bool, String> {
        let mut deadline = self.deadline.lock().map_err(|error| error.to_string())?;
        let expired = matches!(*deadline, IdleDeadline::Expired);
        if expired {
            *deadline = IdleDeadline::Closed;
        }
        Ok(expired)
    }

    async fn wait(&self) -> Result<bool, String> {
        loop {
            let changed = self.changed.notified();
            let deadline = {
                let mut state = self.deadline.lock().map_err(|error| error.to_string())?;
                match *state {
                    IdleDeadline::Closed => return Ok(false),
                    IdleDeadline::Expired => return Ok(true),
                    IdleDeadline::Authenticating => None,
                    IdleDeadline::Active(deadline) => {
                        if deadline <= Instant::now() {
                            *state = IdleDeadline::Expired;
                            return Ok(true);
                        }
                        Some(deadline)
                    }
                }
            };
            match deadline {
                Some(deadline) => {
                    tokio::select! {
                        _ = tokio::time::sleep_until(deadline.into()) => {},
                        _ = changed => {},
                    }
                }
                None => changed.await,
            }
        }
    }
}

#[derive(Clone)]
struct SessionLog {
    recorder: Arc<crate::connection_logs::Recorder>,
    events: TerminalEvents,
    capture_failed: Arc<std::sync::atomic::AtomicBool>,
}

fn report_log_error(events: &TerminalEvents, error: String) {
    let message = format!("连接记录保存失败：{error}");
    if events
        .send(TerminalEvent::LogError {
            message: message.clone(),
        })
        .is_err()
    {
        eprintln!("Termfaro connection log: {message}");
    }
}

fn checkpoint_session_log(log: SessionLog) {
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = log.recorder.checkpoint() {
            report_log_error(&log.events, error);
        }
    });
}

fn begin_session_log(
    app: &AppHandle,
    directory: Result<Option<PathBuf>, String>,
    original: &Host,
    effective: &Host,
    credential_name: Option<String>,
    session_id: &str,
    events: &TerminalEvents,
) -> Option<SessionLog> {
    let result = directory.and_then(|directory| {
        directory
            .map(|directory| {
                crate::connection_logs::begin(
                    app,
                    &directory,
                    original,
                    effective,
                    credential_name,
                    session_id,
                )
            })
            .transpose()
    });
    match result {
        Ok(Some(recorder)) => Some(SessionLog {
            recorder,
            events: events.clone(),
            capture_failed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }),
        Ok(None) => None,
        Err(error) => {
            report_log_error(events, error);
            None
        }
    }
}

#[derive(Default)]
struct StartingLog {
    log: Option<SessionLog>,
}

#[derive(Default)]
enum SshStartup {
    #[default]
    Disabled,
    Authenticating(String),
    Authenticated(String),
    Sending,
    Finished,
    Closed,
}

#[derive(Default)]
struct SshStartupInput {
    state: Mutex<SshStartup>,
    available: Condvar,
}

impl SshStartupInput {
    fn authenticated(&self) -> Result<(), String> {
        let mut startup = self.state.lock().map_err(|error| error.to_string())?;
        let previous = std::mem::replace(&mut *startup, SshStartup::Finished);
        *startup = match previous {
            SshStartup::Authenticating(input) => SshStartup::Authenticated(input),
            other => other,
        };
        Ok(())
    }

    fn close(&self) -> Result<(), String> {
        let mut startup = self.state.lock().map_err(|error| error.to_string())?;
        *startup = SshStartup::Closed;
        self.available.notify_all();
        Ok(())
    }
}

impl Drop for StartingLog {
    fn drop(&mut self) {
        if let Some(log) = &self.log {
            if let Err(error) = log.recorder.finish(None) {
                report_log_error(&log.events, error);
            }
        }
    }
}

struct Session {
    events: TerminalEvents,
    local: bool,
    log: Option<SessionLog>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    child: Mutex<Option<Box<dyn portable_pty::Child + Send + Sync>>>,
    flow: Mutex<OutputFlow>,
    available: Condvar,
    auth: Option<Arc<AuthBridge>>,
    idle: Option<Arc<SessionIdle>>,
    ssh_startup: Arc<SshStartupInput>,
    private_key_file: Mutex<Option<tempfile::TempPath>>,
    user_config: Mutex<Option<tempfile::TempPath>>,
    #[cfg(unix)]
    gateway: Mutex<Option<crate::jumpserver::GatewayLease>>,
}

impl Session {
    fn input_writer(&self) -> Result<MutexGuard<'_, Option<Box<dyn Write + Send>>>, String> {
        loop {
            let writer = self.writer.lock().map_err(|error| error.to_string())?;
            let mut startup = self
                .ssh_startup
                .state
                .lock()
                .map_err(|error| error.to_string())?;
            if matches!(*startup, SshStartup::Closed) {
                return Err("Session has ended".into());
            }
            if !matches!(*startup, SshStartup::Authenticated(_) | SshStartup::Sending) {
                return Ok(writer);
            }
            drop(writer);
            while matches!(*startup, SshStartup::Authenticated(_) | SshStartup::Sending) {
                startup = self
                    .ssh_startup
                    .available
                    .wait(startup)
                    .map_err(|error| error.to_string())?;
            }
        }
    }

    fn finish_ssh_startup(&self, ready: Result<(), String>) -> Result<bool, String> {
        let input = {
            let mut startup = self
                .ssh_startup
                .state
                .lock()
                .map_err(|error| error.to_string())?;
            if matches!(*startup, SshStartup::Closed | SshStartup::Finished) {
                return Ok(false);
            }
            if let Err(message) = ready {
                *startup = SshStartup::Finished;
                self.ssh_startup.available.notify_all();
                return Err(message);
            }
            match std::mem::replace(&mut *startup, SshStartup::Sending) {
                SshStartup::Disabled => None,
                SshStartup::Authenticated(input) => Some(input),
                SshStartup::Authenticating(_) => {
                    *startup = SshStartup::Finished;
                    self.ssh_startup.available.notify_all();
                    return Err("SSH 尚未完成身份验证，启动命令已取消。".into());
                }
                SshStartup::Sending => return Ok(false),
                SshStartup::Finished | SshStartup::Closed => unreachable!(),
            }
        };
        let result = (|| {
            if let Some(input) = input {
                let mut writer = self.writer.lock().map_err(|error| error.to_string())?;
                if self.is_closed()? || !self.events.owner_alive()? {
                    return Err("会话窗口已关闭，启动命令已取消。".into());
                }
                if let Some(log) = &self.log {
                    match log.recorder.stop_capture() {
                        Ok(true) => checkpoint_session_log(log.clone()),
                        Ok(false) => {}
                        Err(error) => {
                            report_log_error(&log.events, error);
                        }
                    }
                }
                write_input(
                    self,
                    writer.as_mut().ok_or("Session has ended")?.as_mut(),
                    input.as_bytes(),
                )
                .map_err(|error| format!("SSH 启动命令写入失败：{error}"))?;
            }
            Ok(())
        })();
        let mut startup = self
            .ssh_startup
            .state
            .lock()
            .map_err(|error| error.to_string())?;
        if !matches!(*startup, SshStartup::Closed) {
            *startup = SshStartup::Finished;
        }
        self.ssh_startup.available.notify_all();
        result.map(|()| true)
    }

    fn working_directory(&self) -> Result<String, String> {
        if !self.local {
            return Err("只能读取本地终端的工作目录。".into());
        }
        let mut child = self.child.lock().map_err(|error| error.to_string())?;
        let child = child.as_mut().ok_or("终端已经结束，无法读取当前目录。")?;
        if child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Err("终端已经结束，无法读取当前目录。".into());
        }
        #[cfg(unix)]
        let pid = self
            .master
            .lock()
            .map_err(|error| error.to_string())?
            .as_ref()
            .ok_or("终端已经结束，无法读取当前目录。")?
            .process_group_leader()
            .ok_or("无法读取终端前台进程。")? as u32;
        #[cfg(not(unix))]
        let pid = child.process_id().ok_or("无法读取终端进程。")?;
        let directory = crate::process_cwd::process_cwd(pid)?;
        let metadata = std::fs::metadata(&directory)
            .map_err(|error| format!("终端当前工作目录不可用：{error}"))?;
        if !directory.is_absolute() || !metadata.is_dir() {
            return Err("终端当前工作目录不是有效文件夹。".into());
        }
        directory
            .into_os_string()
            .into_string()
            .map_err(|_| "终端当前工作目录不是 UTF-8 路径。".into())
    }

    fn close(&self) -> Result<(), String> {
        self.events.close()?;
        self.close_process()
    }

    fn close_process(&self) -> Result<(), String> {
        let idle_result = self.cancel_idle_timeout();
        let mut flow = self.flow.lock().map_err(|e| e.to_string())?;
        if flow.closed {
            return idle_result;
        }
        flow.closed = true;
        self.available.notify_all();
        drop(flow);
        self.ssh_startup.close()?;
        let kill_result = self
            .child
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|mut child| {
                if let Some(child) = child.as_mut() {
                    if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                        return Ok(());
                    }
                    #[cfg(any(target_os = "macos", target_os = "linux"))]
                    crate::terminal_process::terminate(child.as_mut(), &self.master)?;
                    #[cfg(target_os = "windows")]
                    crate::terminal_process::terminate(child.as_mut())?;
                }
                Ok(())
            });
        // Releasing the last gateway lease closes the mux socket. Reap the
        // channel first so the two shutdown paths don't race each other.
        #[cfg(unix)]
        let gateway_result = self.release_gateway();
        #[cfg(not(unix))]
        let gateway_result = Ok(());
        let auth_result = self.auth.as_ref().map_or(Ok(()), |auth| auth.cancel());
        // Closing ConPTY releases its attached terminal; Unix readers observe closed below.
        let master_result = self
            .master
            .lock()
            .map_err(|e| e.to_string())
            .map(|mut master| {
                master.take();
            });
        let writer_result = self
            .writer
            .lock()
            .map_err(|e| e.to_string())
            .map(|mut writer| {
                writer.take();
            });
        let private_key_result = self
            .private_key_file
            .lock()
            .map_err(|error| error.to_string())
            .and_then(|mut file| match file.take() {
                Some(file) => file.close().map_err(|error| error.to_string()),
                None => Ok(()),
            });
        let config_result = self
            .user_config
            .lock()
            .map_err(|error| error.to_string())
            .and_then(|mut file| match file.take() {
                Some(file) => file.close().map_err(|error| error.to_string()),
                None => Ok(()),
            });
        if let Some(log) = &self.log {
            if let Err(error) = log.recorder.finish(None) {
                report_log_error(&log.events, error);
            }
        }
        auth_result
            .and(kill_result)
            .and(master_result)
            .and(writer_result)
            .and(private_key_result)
            .and(config_result)
            .and(gateway_result)
            .and(idle_result)
    }

    #[cfg(unix)]
    fn arm_idle_timeout(&self) -> Result<(), String> {
        self.idle.as_ref().map_or(Ok(()), |idle| idle.arm())
    }

    fn cancel_idle_timeout(&self) -> Result<(), String> {
        self.idle.as_ref().map_or(Ok(()), |idle| idle.cancel())
    }

    fn touch_activity(&self, owner: &str) -> Result<(), String> {
        if self.is_closed()? || !self.events.owner_alive()? {
            return Ok(());
        }
        {
            let mut child = self.child.lock().map_err(|error| error.to_string())?;
            let Some(child) = child.as_mut() else {
                return Ok(());
            };
            if child
                .try_wait()
                .map_err(|error| error.to_string())?
                .is_some()
            {
                return Ok(());
            }
        }
        self.events.with_owner(owner, true, || {
            self.idle.as_ref().map_or(Ok(()), |idle| idle.touch())
        })
    }

    fn reserve_output(&self, length: usize) -> Result<bool, String> {
        let mut flow = self.flow.lock().map_err(|e| e.to_string())?;
        while flow.pending + length > MAX_PENDING_OUTPUT && !flow.closed {
            flow = self.available.wait(flow).map_err(|e| e.to_string())?;
        }
        if flow.closed {
            return Ok(false);
        }
        flow.pending += length;
        Ok(true)
    }

    fn is_closed(&self) -> Result<bool, String> {
        Ok(self.flow.lock().map_err(|e| e.to_string())?.closed)
    }

    #[cfg(unix)]
    fn release_gateway(&self) -> Result<(), String> {
        // A reconnect must wait even when the reader won the race to release the lease.
        let mut gateway = self.gateway.lock().map_err(|error| error.to_string())?;
        match gateway.take() {
            Some(lease) => lease.release(),
            None => Ok(()),
        }
    }
}

fn start_idle_watch(session: &Arc<Session>) {
    let Some(idle) = session.idle.clone() else {
        return;
    };
    let session = Arc::downgrade(session);
    tauri::async_runtime::spawn(async move {
        let (event, expired) = match idle.wait().await {
            Ok(false) => return,
            Ok(true) => (
                TerminalEvent::IdleTimeout {
                    minutes: idle.minutes,
                },
                true,
            ),
            Err(message) => (
                TerminalEvent::Error {
                    message: format!("无法检查 SSH 闲置时间：{message}"),
                },
                false,
            ),
        };
        tauri::async_runtime::spawn_blocking(move || {
            let Some(session) = session.upgrade() else {
                return;
            };
            let result = (|| {
                if session.is_closed()? {
                    return Ok(());
                }
                let mut child = session.child.lock().map_err(|error| error.to_string())?;
                let Some(handle) = child.as_mut() else {
                    return Ok(());
                };
                if handle
                    .try_wait()
                    .map_err(|error| error.to_string())?
                    .is_some()
                {
                    return Ok(());
                }
                drop(child);
                if expired && !idle.claim_expiration()? {
                    return Ok(());
                }
                let delivered = session.events.send(event);
                // Preserve the channel so stream_process reports the actual child exit code.
                let closed = session.close_process();
                delivered.and(closed)
            })();
            if let Err(error) = result {
                eprintln!("Could not close idle SSH session: {error}");
            }
        })
        .await
        .unwrap_or_else(|error| eprintln!("Idle SSH cleanup task failed: {error}"));
    });
}

#[cfg(unix)]
fn poll_pty(session: &Session, events: i16) -> Result<bool, String> {
    let fd = {
        let master = session.master.lock().map_err(|e| e.to_string())?;
        let master = master.as_ref().ok_or("Session has ended")?;
        master
            .as_raw_fd()
            .ok_or("PTY does not expose a file descriptor")?
    };
    let mut descriptor = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    let result = unsafe { libc::poll(&mut descriptor, 1, 250) };
    if result < 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(error.to_string());
    }
    Ok(result > 0)
}

#[derive(Default)]
pub struct Sessions {
    sessions: Arc<Mutex<HashMap<String, Arc<Session>>>>,
}

impl Sessions {
    pub(crate) fn commit_transfer(
        &self,
        id: &str,
        transfer: &str,
        owner: crate::terminal_events::WindowOwner,
        channel: Channel<TerminalEvent>,
        notify: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let session = self.get(id)?;
        let writer = session.writer.lock().map_err(|error| error.to_string())?;
        if writer.is_none() || session.is_closed()? {
            return Err("会话已经结束。".into());
        }
        session.events.commit(transfer, owner, channel, notify)
    }

    pub(crate) fn prepare_transfer(
        &self,
        id: &str,
        owner: &str,
        transfer: &str,
    ) -> Result<TerminalEvents, String> {
        let session = self.get(id)?;
        if session.is_closed()? {
            return Err("会话已经结束。".into());
        }
        let writer = session.writer.lock().map_err(|error| error.to_string())?;
        if writer.is_none() {
            return Err("会话已经结束。".into());
        }
        if matches!(
            *session
                .ssh_startup
                .state
                .lock()
                .map_err(|error| error.to_string())?,
            SshStartup::Authenticating(_) | SshStartup::Authenticated(_) | SshStartup::Sending
        ) {
            return Err("请等待 SSH 启动命令发送完成后再移动会话。".into());
        }
        session.events.pause(owner, transfer)?;
        Ok(session.events.clone())
    }

    pub(crate) fn close_window(&self, owner: &str) -> Result<(), String> {
        let mut errors = Vec::new();
        let sessions = {
            let mut registry = self.sessions.lock().map_err(|error| error.to_string())?;
            let ids = registry
                .iter()
                .filter_map(|(id, session)| match session.events.close_if_owned(owner) {
                    Ok(true) => Some(id.clone()),
                    Ok(false) => None,
                    Err(error) => {
                        errors.push(error);
                        None
                    }
                })
                .collect::<Vec<_>>();
            ids.into_iter()
                .map(|id| registry.remove(&id).unwrap())
                .collect::<Vec<_>>()
        };
        for session in sessions {
            if let Err(error) = session.close() {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    pub fn close_all(&self) -> Result<(), String> {
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .map_err(|e| e.to_string())?
            .drain()
            .map(|(_, s)| s)
            .collect();
        let mut errors = Vec::new();
        for session in sessions {
            if let Err(error) = session.close() {
                errors.push(error);
            }
        }
        #[cfg(unix)]
        if let Err(error) = crate::jumpserver::close_all() {
            errors.push(error);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    fn get(&self, id: &str) -> Result<Arc<Session>, String> {
        self.sessions
            .lock()
            .map_err(|e| e.to_string())?
            .get(id)
            .cloned()
            .ok_or_else(|| "Session has ended".to_string())
    }
}

impl Drop for Sessions {
    fn drop(&mut self) {
        if let Err(error) = self.close_all() {
            eprintln!("Could not close terminal processes: {error}");
        }
    }
}

pub fn validate_host(host: &Host) -> Result<(), String> {
    host.validate_jumpserver_mode()?;
    host.require_ssh()?;
    host.validate_startup_command()?;
    host.validate_idle_timeout()?;
    if let Some(target) = &host.jumpserver {
        target.validate()?;
    }
    if let Some(theme) = &host.theme {
        theme.validate()?;
    }
    validate_hostname(&host.hostname)?;
    validate_username(&host.username)?;
    if host.port == 0 {
        return Err("SSH port must be between 1 and 65535".into());
    }
    if !host.identity_file.is_empty() {
        if host.identity_file.chars().any(char::is_control) {
            return Err("Identity file path contains a control character".into());
        }
        if !Path::new(&host.identity_file).is_absolute() && !host.identity_file.starts_with("~/") {
            return Err("Choose an absolute identity file path or a path beginning with ~/".into());
        }
        if host.identity_file.contains('%') || host.identity_file.contains("${") {
            return Err(
                "Choose a concrete identity file path without OpenSSH % or ${…} substitutions"
                    .into(),
            );
        }
    }
    if !host.proxy_jump.is_empty() {
        validate_proxy_jump(&host.proxy_jump)?;
    }
    Ok(())
}

fn validate_username(username: &str) -> Result<(), String> {
    if username.is_empty() || username.len() > 256 || username.chars().any(char::is_control) {
        return Err("用户名不能为空、超过 256 字节或包含控制字符。".into());
    }
    Ok(())
}

pub(crate) fn unbracket(hostname: &str) -> &str {
    if hostname.starts_with('[') && hostname.ends_with(']') {
        &hostname[1..hostname.len() - 1]
    } else {
        hostname
    }
}

pub(crate) fn validate_hostname(hostname: &str) -> Result<(), String> {
    if hostname.is_empty() || hostname.len() > 253 || hostname.starts_with('-') {
        return Err("Enter a hostname or IP address".into());
    }
    let address = unbracket(hostname);
    if address.parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    if let Some((ip, scope)) = address.split_once('%') {
        if ip.parse::<std::net::Ipv6Addr>().is_ok()
            && !scope.is_empty()
            && scope
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        {
            return Ok(());
        }
    }
    if hostname
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
    {
        return Ok(());
    }
    Err("Hostname contains unsupported characters; use an ASCII hostname or IP address".into())
}

fn validate_proxy_jump(value: &str) -> Result<(), String> {
    for jump in value.split(',') {
        let endpoint = if let Some((user, endpoint)) = jump.split_once('@') {
            if user.is_empty()
                || user.len() > 256
                || user.starts_with('-')
                || !user
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
            {
                return Err("ProxyJump 用户名包含不支持的语法字符。".into());
            }
            endpoint
        } else {
            jump
        };
        let hostname;
        let port;
        if endpoint.starts_with('[') {
            let end = endpoint
                .find(']')
                .ok_or("ProxyJump IPv6 address needs closing ]")?;
            hostname = &endpoint[..=end];
            let tail = &endpoint[end + 1..];
            port = if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':').ok_or("Invalid ProxyJump port")?)
            };
        } else if let Some((name, number)) = endpoint.split_once(':') {
            hostname = name;
            port = Some(number);
        } else {
            hostname = endpoint;
            port = None;
        }
        validate_hostname(hostname)?;
        if let Some(port) = port {
            if port.parse::<u16>().map_err(|_| "Invalid ProxyJump port")? == 0 {
                return Err("Invalid ProxyJump port".into());
            }
        }
    }
    Ok(())
}

fn bracket_ipv6(hostname: &str) -> String {
    if hostname.contains(':') {
        format!("[{}]", unbracket(hostname))
    } else {
        hostname.into()
    }
}

#[derive(Debug)]
struct CommandSpec {
    program: &'static str,
    args: Vec<String>,
    user_config: tempfile::TempPath,
}

pub(crate) struct ConnectionArgs {
    pub args: Vec<String>,
    pub user_config: tempfile::TempPath,
    pub target: String,
}

pub(crate) fn config_value(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('%', "%%")
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

fn prepare_user_config_directory(directory: &Path) -> Result<PathBuf, String> {
    let path = directory.join("runtime-ssh");
    match std::fs::create_dir(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("无法创建临时 SSH 配置目录：{error}")),
    }
    if !std::fs::symlink_metadata(&path)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_dir()
    {
        return Err("临时 SSH 配置目录必须是本机目录，不能是符号链接。".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    for entry in std::fs::read_dir(&path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("user-config-") {
            std::fs::remove_file(entry.path())
                .map_err(|error| format!("无法清理上次运行的临时 SSH 配置：{error}"))?;
        } else if (name.starts_with("o-") || name.starts_with("j-"))
            && entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
        {
            std::fs::remove_dir_all(entry.path())
                .map_err(|error| format!("无法清理上次运行的系统识别通道：{error}"))?;
        }
    }
    Ok(path)
}

pub fn cleanup_runtime_user_configs(app: &AppHandle) -> Result<(), String> {
    let directory = prepare_user_config_directory(&storage::local_runtime_root(app)?)?;
    USER_CONFIG_DIRECTORY
        .set(directory)
        .map_err(|_| "临时 SSH 配置目录已初始化。".into())
}

pub(crate) fn user_config_directory() -> Result<PathBuf, String> {
    #[cfg(test)]
    let directory = {
        static DIRECTORY: OnceLock<tempfile::TempDir> = OnceLock::new();
        DIRECTORY
            .get_or_init(|| {
                let directory = tempfile::tempdir().unwrap();
                prepare_user_config_directory(directory.path()).unwrap();
                directory
            })
            .path()
            .join("runtime-ssh")
    };
    #[cfg(not(test))]
    let directory = USER_CONFIG_DIRECTORY
        .get()
        .cloned()
        .ok_or("临时 SSH 配置目录尚未初始化。")?;
    Ok(directory)
}

fn username_config(
    host: &Host,
    trust_paths: Option<[PathBuf; 2]>,
) -> Result<(tempfile::TempPath, String), String> {
    let directory = user_config_directory()?;
    let mut config = tempfile::Builder::new()
        .prefix("user-config-")
        .suffix(".conf")
        .tempfile_in(directory)
        .map_err(|error| format!("无法创建临时 SSH 用户名配置：{error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        config
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    let target = format!("termfaro-{}", uuid::Uuid::new_v4());
    // A scoped alias keeps the destination user out of implicit ProxyJump children.
    writeln!(
        config,
        "Host {target}\n  HostName {}\n  User {}",
        config_value(unbracket(&host.hostname)),
        config_value(&host.username)
    )
    .map_err(|error| format!("无法写入临时 SSH 用户名配置：{error}"))?;
    if let Some([first, second]) = trust_paths {
        let literal_path = |path: &std::path::Path| {
            path.to_str()
                .filter(|path| !path.contains("${") && !path.chars().any(char::is_control))
                .map(config_value)
                .ok_or("用户空间 SSH 信任文件路径无法按原文传递。")
        };
        // Host * applies the profile's trust policy to implicit ProxyJump children as well.
        writeln!(
            config,
            "Host *\n  UserKnownHostsFile {} {}\n  GlobalKnownHostsFile none\n  HashKnownHosts yes\n  IdentityAgent none\n  IdentityFile none",
            literal_path(&first)?,
            literal_path(&second)?,
        )
        .map_err(|error| format!("无法写入用户空间 SSH 信任配置：{error}"))?;
    }
    // Win32 OpenSSH uses _wfopen_s, which cannot read a file still open for writing.
    // Retain only the cleanup lease while SSH and its ProxyJump children use it.
    let config = config.into_temp_path();
    // OpenSSH expands User tokens even in quoted configuration. Verify identity
    // before connecting so unsupported expansion never silently changes an account.
    let result = std::process::Command::new(ssh_runtime::program("ssh")?)
        .env("PATH", ssh_runtime::directory()?)
        .env("LC_ALL", "C")
        .args(["-F".as_ref(), config.as_os_str()])
        .args(["-G", "--", &target])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("无法校验 SSH 用户名配置：{error}"))?;
    if !result.status.success() {
        let diagnostic: String = String::from_utf8_lossy(&result.stderr)
            .chars()
            .take(4096)
            .collect();
        return Err(format!(
            "内置 SSH 配置校验失败（{}）：{diagnostic}",
            result.status
        ));
    }
    if !String::from_utf8_lossy(&result.stdout)
        .lines()
        .any(|line| line.strip_prefix("user ") == Some(host.username.as_str()))
    {
        return Err("内置 SSH 无法按原文使用此用户名，请检查其中的 OpenSSH 配置展开语法。".into());
    }
    Ok((config, target))
}

pub(crate) fn connection_args(host: &Host, port_flag: &str) -> Result<ConnectionArgs, String> {
    let (user_config, target) = username_config(host, crate::profiles::trust_paths()?)?;
    let mut args = vec![
        "-F".into(),
        user_config
            .to_str()
            .ok_or("临时 SSH 配置路径需要 UTF-8 编码。")?
            .into(),
    ];
    for option in [
        "StrictHostKeyChecking=ask",
        "ForwardAgent=no",
        "PermitLocalCommand=no",
        "AddKeysToAgent=no",
        "ServerAliveInterval=30",
        "ServerAliveCountMax=3",
        "ConnectTimeout=15",
    ] {
        args.extend(["-o".into(), option.into()]);
    }
    args.extend([port_flag.into(), host.port.to_string()]);
    if !host.identity_file.is_empty() {
        let identity = if let Some(relative) = host.identity_file.strip_prefix("~/") {
            #[cfg(windows)]
            let home = std::env::var_os("USERPROFILE");
            #[cfg(not(windows))]
            let home = std::env::var_os("HOME");
            std::path::PathBuf::from(
                home.ok_or("Cannot resolve ~/; choose an absolute identity file path")?,
            )
            .join(relative)
        } else {
            std::path::PathBuf::from(&host.identity_file)
        };
        let metadata = std::fs::metadata(&identity).map_err(|error| format!("Selected identity file is unavailable: {error}. Choose an accessible private-key file."))?;
        if !metadata.is_file() {
            return Err("Selected identity path is not a file".into());
        }
        let identity = identity
            .to_str()
            .ok_or("Identity path must be valid UTF-8")?;
        args.extend([
            "-i".into(),
            identity.into(),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
        ]);
    }
    if !host.proxy_jump.is_empty() {
        args.extend(["-J".into(), host.proxy_jump.clone()]);
    }
    Ok(ConnectionArgs {
        args,
        user_config,
        target,
    })
}

fn command_spec(request: &SessionRequest) -> Result<Option<CommandSpec>, String> {
    let (program, host, port_flag) = match request {
        SessionRequest::Local { .. } => return Ok(None),
        SessionRequest::Ssh { host } | SessionRequest::Tunnel { host, .. } => ("ssh", host, "-p"),
        SessionRequest::Scp { host, .. } => ("scp", host, "-P"),
        SessionRequest::Sftp { host } => ("sftp", host, "-P"),
    };
    validate_host(host)?;
    let ConnectionArgs {
        mut args,
        user_config,
        target,
    } = connection_args(host, port_flag)?;
    if program == "scp" || program == "sftp" {
        #[cfg(unix)]
        let ssh = "ssh".to_string();
        #[cfg(windows)]
        let ssh = ssh_runtime::program("ssh")?
            .to_str()
            .ok_or("内置 SSH 路径需要 UTF-8 编码。")?
            .to_owned();
        // Unix keeps a bare argv[0] for ProxyJump; Win32 quotes its absolute argv[0].
        args.extend(["-S".into(), ssh]);
    }
    match request {
        // A direct login can itself be a menu-only gateway. Never open a second
        // exec channel on this transport for host metadata.
        SessionRequest::Ssh { .. } => args.extend([
            "-o".into(),
            "ControlMaster=no".into(),
            "-o".into(),
            "ControlPath=none".into(),
            "-tt".into(),
            "--".into(),
            target,
        ]),
        SessionRequest::Sftp { .. } => args.extend(["--".into(), target]),
        SessionRequest::Scp {
            local_path,
            remote_path,
            direction,
            recursive,
            ..
        } => {
            if !Path::new(local_path).is_absolute() || local_path.chars().any(char::is_control) {
                return Err("Choose an absolute local path without control characters".into());
            }
            if remote_path.is_empty() || remote_path.chars().any(char::is_control) {
                return Err("Enter a remote path without control characters".into());
            }
            // -s requires SFTP on OpenSSH 8.7+, and is retained as an ignored flag in 9+.
            // Paths are argv values, never shell-quoted: quoting here would become filename bytes.
            args.push("-s".into());
            if *recursive {
                args.push("-r".into());
            }
            args.push("--".into());
            let remote_path = match direction {
                TransferDirection::Upload => remote_path.clone(),
                TransferDirection::Download => remote_path
                    .chars()
                    .flat_map(|c| {
                        if "\\*?[]".contains(c) {
                            vec!['\\', c]
                        } else {
                            vec![c]
                        }
                    })
                    .collect(),
            };
            let remote = format!("{target}:{remote_path}");
            match direction {
                TransferDirection::Upload => args.extend([local_path.clone(), remote]),
                TransferDirection::Download => args.extend([remote, local_path.clone()]),
            }
        }
        SessionRequest::Tunnel { tunnel, .. } => {
            if tunnel.host_id != host.id {
                return Err("Tunnel belongs to a different host".into());
            }
            if tunnel.listen_port == 0 {
                return Err("Listening port must be between 1 and 65535".into());
            }
            args.extend([
                "-N".into(),
                "-T".into(),
                "-o".into(),
                "ExitOnForwardFailure=yes".into(),
            ]);
            match tunnel.kind {
                TunnelKind::Dynamic => {
                    args.extend(["-D".into(), format!("127.0.0.1:{}", tunnel.listen_port)])
                }
                TunnelKind::Local | TunnelKind::Remote => {
                    validate_hostname(&tunnel.destination_host)?;
                    if tunnel.destination_port == 0 {
                        return Err("Destination port must be between 1 and 65535".into());
                    }
                    let flag = if tunnel.kind == TunnelKind::Local {
                        "-L"
                    } else {
                        "-R"
                    };
                    args.extend([
                        flag.into(),
                        format!(
                            "127.0.0.1:{}:{}:{}",
                            tunnel.listen_port,
                            bracket_ipv6(&tunnel.destination_host),
                            tunnel.destination_port
                        ),
                    ]);
                }
            }
            args.extend(["--".into(), target]);
        }
        SessionRequest::Local { .. } => unreachable!(),
    }
    Ok(Some(CommandSpec {
        program,
        args,
        user_config,
    }))
}

fn local_command(profile: Option<&LocalTerminal>, home: &Path) -> Result<CommandBuilder, String> {
    if let Some(profile) = profile {
        storage::validate_local_terminal(profile)?;
    }
    let directory = match profile {
        Some(profile) if !profile.working_directory.is_empty() => {
            let path = Path::new(&profile.working_directory);
            if let Ok(relative) = path.strip_prefix("~") {
                if relative.components().any(|component| {
                    matches!(
                        component,
                        std::path::Component::Prefix(_) | std::path::Component::RootDir
                    )
                }) {
                    return Err("~ 后请填写用户主目录内的相对路径。".into());
                }
                home.join(relative)
            } else {
                path.to_path_buf()
            }
        }
        _ => home.to_path_buf(),
    };
    if !directory.is_absolute() {
        return Err("本地终端工作目录请使用绝对路径、~ 或 ~/ 开头的路径。".into());
    }
    let metadata = std::fs::metadata(&directory)
        .map_err(|error| format!("本地终端工作目录不可用：{error}"))?;
    if !metadata.is_dir() {
        return Err("本地终端工作目录必须是文件夹。".into());
    }
    let mut command = CommandBuilder::new_default_prog();
    command.cwd(directory);
    #[cfg(windows)]
    if Path::new(&command.get_shell())
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("cmd.exe"))
    {
        // Report cmd's own directory without sending input or changing the visible prompt.
        let mut prompt = std::ffi::OsString::from("$e]9;9;$P$e\\");
        match command.get_env("PROMPT") {
            Some(existing) => prompt.push(existing),
            None => prompt.push("$P$G"),
        }
        command.env("PROMPT", prompt);
    }
    Ok(command)
}

fn startup_input(command: &str) -> String {
    // PTY Enter uses CR on every platform, matching xterm input; stored script text is unchanged.
    let mut input = command.replace("\r\n", "\n").replace(['\r', '\n'], "\r");
    if !input.ends_with('\r') {
        input.push('\r');
    }
    input
}

fn write_input(session: &Session, writer: &mut dyn Write, data: &[u8]) -> Result<(), String> {
    let mut remaining = data;
    while !remaining.is_empty() {
        if session.is_closed()? {
            return Err("Session has ended".into());
        }
        match writer.write(remaining) {
            Ok(0) => return Err("Terminal input stream closed".into()),
            Ok(length) => remaining = &remaining[length..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            #[cfg(unix)]
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                poll_pty(session, libc::POLLOUT)?;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    writer.flush().map_err(|error| error.to_string())
}

fn start_local_commands(
    session: Arc<Session>,
    input: String,
    events: TerminalEvents,
) -> Result<(), String> {
    let (ready, reserved) = std::sync::mpsc::sync_channel(0);
    let worker_session = session.clone();
    let worker = std::thread::Builder::new()
        .name("termfaro-local-startup".into())
        .spawn(move || {
            let result = (|| {
                let mut writer = worker_session
                    .writer
                    .lock()
                    .map_err(|error| error.to_string())?;
                let writer = writer.as_mut().ok_or("Session has ended")?;
                // Reserve input before returning the session ID; the reader already runs so
                // large command output can be acknowledged while startup input is still queued.
                ready.send(()).map_err(|error| error.to_string())?;
                write_input(&worker_session, writer.as_mut(), input.as_bytes())
            })();
            if let Err(error) = result {
                let message = match worker_session.is_closed() {
                    Ok(true) => return,
                    Ok(false) => format!("本地终端启动命令写入失败：{error}"),
                    Err(state_error) => format!("本地终端启动命令写入失败：{error}；{state_error}"),
                };
                let _ = events.send(TerminalEvent::Error { message });
                if let Err(error) = worker_session.close() {
                    eprintln!("Local terminal startup cleanup failed: {error}");
                }
            }
        });
    if let Err(error) = worker {
        session.close()?;
        return Err(format!("无法启动本地终端命令任务：{error}"));
    }
    if let Err(error) = reserved.recv() {
        session.close()?;
        return Err(format!("无法准备本地终端命令输入：{error}"));
    }
    Ok(())
}

#[tauri::command]
pub async fn pick_terminal_directory() -> Result<Option<String>, String> {
    rfd::AsyncFileDialog::new()
        .set_title("选择本地终端工作目录")
        .pick_folder()
        .await
        .map(|directory| {
            directory
                .path()
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| "本地终端工作目录需要 UTF-8 路径。".into())
        })
        .transpose()
}

fn authentication_events(
    id: &str,
    on_event: &TerminalEvents,
) -> impl Fn(crate::askpass::AuthPrompt) -> Result<(), String> + Send + Sync + 'static {
    let session_id = id.to_owned();
    let events = on_event.clone();
    move |prompt| {
        events
            .send(TerminalEvent::Auth {
                session_id: session_id.clone(),
                prompt_id: prompt.prompt_id,
                prompt: prompt.prompt,
                kind: prompt.kind,
                can_use_credential: false,
                error: prompt.error,
            })
            .map_err(|error| error.to_string())
    }
}

fn session_auth(
    app: AppHandle,
    id: &str,
    on_event: &TerminalEvents,
    credential_host: Option<(Host, PathBuf)>,
    enabled: bool,
) -> Result<Option<Arc<AuthBridge>>, String> {
    Ok(if let Some((host, directory)) = credential_host {
        let password_host = host.clone();
        Some(Arc::new(AuthBridge::start_with_password(
            &host,
            move || credentials::saved_password(&app, &password_host, &directory),
            authentication_events(id, on_event),
        )?))
    } else if enabled {
        Some(Arc::new(AuthBridge::start(authentication_events(
            id, on_event,
        ))?))
    } else {
        None
    })
}

#[cfg(unix)]
fn password_identity(password: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(b"password\0");
    digest.update(password);
    digest.finalize().into()
}

#[cfg(unix)]
fn gateway_key(
    directory: PathBuf,
    original: &Host,
    effective: &Host,
    password: Option<&[u8]>,
) -> Result<crate::jumpserver::GatewayKey, String> {
    use sha2::{Digest, Sha256};
    use std::os::unix::ffi::OsStrExt;
    let identity_digest = if let Some(password) = password {
        password_identity(password)
    } else {
        let mut identity = Sha256::new();
        if !effective.identity_file.is_empty() {
            identity.update(b"key\0");
            identity.update(original.identity_file.as_bytes());
            identity.update([0]);
            let path = if let Some(relative) = effective.identity_file.strip_prefix("~/") {
                PathBuf::from(std::env::var_os("HOME").ok_or("无法读取用户目录。")?).join(relative)
            } else {
                PathBuf::from(&effective.identity_file)
            };
            let mut bytes = zeroize::Zeroizing::new(Vec::new());
            std::fs::File::open(path)
                .map_err(|error| format!("无法校验网关私钥：{error}"))?
                .take(65537)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("无法校验网关私钥：{error}"))?;
            if bytes.len() > 65536 {
                return Err("网关私钥不能超过 64 KiB。".into());
            }
            identity.update(&*bytes);
        } else {
            identity.update(b"account-default\0");
            for name in ["HOME", "SSH_AUTH_SOCK"] {
                if let Some(value) = std::env::var_os(name) {
                    identity.update(value.as_bytes());
                }
                identity.update([0]);
            }
        }
        identity.finalize().into()
    };
    let trust_args = crate::profiles::trust_paths()?
        .into_iter()
        .flatten()
        .map(|path| {
            path.into_os_string()
                .into_string()
                .map_err(|_| "用户空间 SSH 信任文件路径需要 UTF-8 编码。".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(crate::jumpserver::GatewayKey {
        directory,
        hostname: effective.hostname.clone(),
        port: effective.port,
        username: effective.username.clone(),
        credential_id: original.credential_id.clone(),
        identity_digest,
        proxy_jump: effective.proxy_jump.clone(),
        trust_args,
    })
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn start_jumpserver_session(
    app: AppHandle,
    all_sessions: Arc<Mutex<HashMap<String, Arc<Session>>>>,
    id: String,
    host: &Host,
    key: crate::jumpserver::GatewayKey,
    credential_host: Option<(Host, PathBuf)>,
    private_key_file: Option<tempfile::TempPath>,
    on_event: TerminalEvents,
    mut starting_log: StartingLog,
) -> Result<String, String> {
    validate_host(host)?;
    let directory = key.directory.clone();
    let expected_password = key.identity_digest;
    let (lease, create) = crate::jumpserver::pool().reserve(key, &id)?;
    let gateway = lease.gateway.clone();
    let auth = if create {
        let events = authentication_events(&id, &on_event);
        let bridge = if let Some((password_host, directory)) = credential_host {
            let auth_app = app.clone();
            let identity_host = password_host.clone();
            let password_gateway = Arc::downgrade(&gateway);
            AuthBridge::start_with_password(
                &password_host,
                move || {
                    let password =
                        credentials::saved_password(&auth_app, &identity_host, &directory);
                    let verified = password.and_then(|password| {
                        if password_identity(password.as_bytes()) != expected_password {
                            return Err("认证期间网关凭据已变化，请重新打开连接。".into());
                        }
                        Ok(password)
                    });
                    if let Err(error) = &verified {
                        let gateway = password_gateway
                            .upgrade()
                            .ok_or("JumpServer 网关已关闭。")?;
                        if let Err(cleanup) = gateway.stop(error, false) {
                            return Err(format!("{error}；{cleanup}"));
                        }
                    }
                    verified
                },
                events,
            )?
        } else {
            AuthBridge::start(events)?
        };
        Some(Arc::new(bridge))
    } else {
        None
    };
    let master = if create {
        let connection = connection_args(host, "-p")?;
        let mut command = std::process::Command::new(ssh_runtime::program("ssh")?);
        command.env("PATH", ssh_runtime::directory()?).args([
            "-o",
            "ControlMaster=yes",
            "-o",
            &gateway.control_option()?,
            "-o",
            "ControlPersist=no",
        ]);
        if host.credential_id.is_some() && host.identity_file.is_empty() {
            command.args(PASSWORD_AUTH_ARGS);
        }
        command
            .args(connection.args)
            .args(["-N", "-T", "--", &connection.target]);
        auth.as_ref().unwrap().configure(&mut command)?;
        Some((command, connection.user_config, private_key_file))
    } else {
        None
    };
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 28,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| error.to_string())?;
    let fd = pair
        .master
        .as_raw_fd()
        .ok_or("PTY does not expose a file descriptor")?;
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| error.to_string())?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| error.to_string())?;
    let session = Arc::new(Session {
        events: on_event.clone(),
        local: false,
        log: starting_log.log.clone(),
        master: Mutex::new(Some(pair.master)),
        writer: Mutex::new(None),
        child: Mutex::new(None),
        flow: Mutex::new(OutputFlow::default()),
        available: Condvar::new(),
        auth,
        idle: host
            .idle_timeout_minutes()
            .map(|minutes| Arc::new(SessionIdle::new(minutes))),
        ssh_startup: Arc::new(SshStartupInput::default()),
        private_key_file: Mutex::new(None),
        user_config: Mutex::new(None),
        gateway: Mutex::new(Some(lease)),
    });
    {
        let mut sessions = all_sessions.lock().map_err(|error| error.to_string())?;
        if sessions.len() >= MAX_SESSIONS {
            return Err(format!("At most {MAX_SESSIONS} sessions can run at once"));
        }
        if !on_event.owner_alive()? {
            return Err("会话窗口已关闭。".into());
        }
        sessions.insert(id.clone(), session.clone());
    }
    starting_log.log.take();
    start_idle_watch(&session);
    let worker_session = session.clone();
    let worker_id = id.clone();
    let registry = all_sessions.clone();
    let worker = std::thread::Builder::new()
        .name("jumpserver-channel".into())
        .spawn(move || {
            let result = (|| {
                storage::authorize_session_start(&app, Some(&directory))?;
                if let Some((command, config, key)) = master {
                    let master_gateway = gateway.clone();
                    let master_auth = worker_session.auth.as_ref().unwrap().clone();
                    std::thread::Builder::new()
                        .name("jumpserver-gateway".into())
                        .spawn(move || {
                            if let Err(error) =
                                master_gateway.run(command, master_auth, key, config)
                            {
                                eprintln!("Termfaro JumpServer gateway: {error}");
                            }
                        })
                        .map_err(|error| format!("无法启动 JumpServer 网关任务：{error}"))?;
                }
                gateway.wait_ready(&worker_id)?;
                storage::authorize_session_start(&app, Some(&directory))?;
                gateway.check()?;
                let mut command = CommandBuilder::new("ssh");
                command.env("PATH", ssh_runtime::directory()?);
                command.env("TERM", "xterm-256color");
                command.env("COLORTERM", "truecolor");
                command.env("TERM_PROGRAM", "Termfaro");
                command.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
                command.env("SSH_ASKPASS_REQUIRE", "never");
                command.args(gateway.channel_args()?);
                let mut child = worker_session
                    .child
                    .lock()
                    .map_err(|error| error.to_string())?;
                if worker_session.is_closed()? || !on_event.owner_alive()? {
                    return Err("会话窗口已关闭。".into());
                }
                *child = Some(
                    pair.slave
                        .spawn_command(command)
                        .map_err(|error| format!("无法打开 JumpServer 独立会话通道：{error}"))?,
                );
                *worker_session
                    .writer
                    .lock()
                    .map_err(|error| error.to_string())? = Some(writer);
                drop(child);
                drop(pair.slave);
                worker_session.arm_idle_timeout()?;
                if let Some(log) = &worker_session.log {
                    match log.recorder.authenticated() {
                        Ok(()) => checkpoint_session_log(log.clone()),
                        Err(error) => report_log_error(&log.events, error),
                    }
                }
                stream_process(reader, &worker_session, &on_event);
                Ok::<(), String>(())
            })();
            if let Err(message) = result {
                if !matches!(worker_session.is_closed(), Ok(true)) {
                    let _ = worker_session.events.send(TerminalEvent::Error { message });
                }
                if let Err(error) = worker_session.close() {
                    eprintln!("Termfaro JumpServer channel cleanup: {error}");
                }
            }
            match registry.lock() {
                Ok(mut sessions) => {
                    sessions.remove(&worker_id);
                }
                Err(error) => eprintln!("Could not remove ended JumpServer session: {error}"),
            }
        });
    if let Err(error) = worker {
        session.close()?;
        all_sessions
            .lock()
            .map_err(|error| error.to_string())?
            .remove(&id);
        return Err(format!("无法启动 JumpServer 会话任务：{error}"));
    }
    Ok(id)
}

#[tauri::command]
// Preserve the existing named IPC arguments instead of wrapping connection fields.
#[allow(clippy::too_many_arguments)]
pub async fn start_session(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    mut request: SessionRequest,
    expected_directory: Option<PathBuf>,
    track_shell: Option<bool>,
    managed_auth: Option<bool>,
    on_event: Channel<TerminalEvent>,
) -> Result<String, String> {
    let windows = app
        .state::<crate::session_windows::SessionWindows>()
        .inner()
        .clone();
    let label = window.label().to_owned();
    windows.check_input(&label)?;
    let owner = windows.owner(&label)?;
    let on_event = TerminalEvents::new(owner, on_event);
    let all_sessions = state.sessions.clone();
    tauri::async_runtime::spawn_blocking(move || {
        windows.check_input(&label)?;
        storage::authorize_session_start(&app, expected_directory.as_deref())?;
        let interactive_ssh = matches!(request, SessionRequest::Ssh { .. });
        if let SessionRequest::Ssh { host } = &request {
            host.validate_jumpserver_mode()?;
            host.validate_startup_command()?;
            if host.jumpserver_menu == Some(true) {
                #[cfg(not(unix))]
                return Err("此平台的内置 OpenSSH 不支持 JumpServer 网关连接复用。".into());
                #[cfg(unix)]
                if managed_auth == Some(true) {
                    return Err(
                        "JumpServer 交互菜单需要手动选择资产，暂不支持自动运行片段。".into(),
                    );
                }
            }
        }
        let track_shell = track_shell == Some(true) || interactive_ssh;
        let managed_auth = managed_auth == Some(true);
        if (track_shell || managed_auth) && !matches!(request, SessionRequest::Ssh { .. }) {
            return Err("SSH 就绪监听和认证界面仅适用于 SSH 会话。".into());
        }
        let mut credential_host = None;
        let mut private_key_file = None;
        #[cfg(unix)]
        let mut menu_key = None;
        let id = uuid::Uuid::new_v4().to_string();
        let mut starting_log = StartingLog::default();
        match &mut request {
            SessionRequest::Local { .. } => {}
            SessionRequest::Ssh { host }
            | SessionRequest::Sftp { host }
            | SessionRequest::Scp { host, .. }
            | SessionRequest::Tunnel { host, .. } => {
                if host.jumpserver_menu == Some(true) && !interactive_ssh {
                    return Err("JumpServer 交互菜单仅支持交互式 SSH 会话。".into());
                }
                let original = host.clone();
                let resolved_host =
                    match credentials::resolve_host(&app, host, expected_directory.as_deref()) {
                        Ok(resolved) => resolved,
                        Err(error) => {
                            if interactive_ssh {
                                starting_log.log = begin_session_log(
                                    &app,
                                    credentials::connection_log_directory(
                                        &app,
                                        expected_directory.as_deref(),
                                    ),
                                    &original,
                                    &original,
                                    None,
                                    &id,
                                    &on_event,
                                );
                            }
                            return Err(error);
                        }
                    };
                let credentials::ResolvedHost {
                    host: resolved,
                    password,
                    credential_directory,
                    private_key_file: key_file,
                    credential_name,
                    origin_directory,
                } = resolved_host;
                #[cfg(unix)]
                if resolved.jumpserver_menu == Some(true) {
                    let directory = origin_directory
                        .as_ref()
                        .map_err(Clone::clone)?
                        .as_ref()
                        .ok_or("请先打开已解锁的本地工作区。")?
                        .clone();
                    menu_key = Some(gateway_key(
                        directory,
                        &original,
                        &resolved,
                        password.as_ref().map(|value| value.as_bytes()),
                    )?);
                }
                if interactive_ssh {
                    starting_log.log = begin_session_log(
                        &app,
                        origin_directory,
                        &original,
                        &resolved,
                        credential_name,
                        &id,
                        &on_event,
                    );
                }
                drop(password);
                if let Some(directory) = credential_directory {
                    credential_host = Some((resolved.clone(), directory));
                }
                *host = resolved;
                private_key_file = key_file;
            }
        }
        #[cfg(unix)]
        if let Some(key) = menu_key {
            let SessionRequest::Ssh { host } = &request else {
                unreachable!()
            };
            return start_jumpserver_session(
                app,
                all_sessions,
                id,
                host,
                key,
                credential_host,
                private_key_file,
                on_event,
                starting_log,
            );
        }
        let spec = command_spec(&request)?;
        let local = match &request {
            SessionRequest::Local { profile } => {
                let home = app.path().home_dir().map_err(|error| error.to_string())?;
                let command = local_command(profile.as_ref(), &home)?;
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                let command = {
                    let mut command = command;
                    #[cfg(debug_assertions)]
                    let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources");
                    #[cfg(not(debug_assertions))]
                    let resources = app
                        .path()
                        .resource_dir()
                        .map_err(|error| error.to_string())?;
                    if let Some(nonce) =
                        crate::shell_integration::configure(&mut command, &resources)?
                    {
                        on_event
                            .send(TerminalEvent::ShellIntegration { nonce })
                            .map_err(|error| error.to_string())?;
                    }
                    command
                };
                Some(command)
            }
            _ => None,
        };
        let startup = match &request {
            SessionRequest::Local {
                profile: Some(profile),
            } if !profile.startup_command.is_empty() => {
                Some(startup_input(&profile.startup_command))
            }
            _ => None,
        };
        let mut sessions = all_sessions.lock().map_err(|e| e.to_string())?;
        if sessions.len() >= MAX_SESSIONS {
            return Err(format!("At most {MAX_SESSIONS} sessions can run at once"));
        }
        let has_password = credential_host.is_some();
        let auth = session_auth(
            app.clone(),
            &id,
            &on_event,
            credential_host,
            track_shell || managed_auth,
        )?;
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 28,
                cols: 100,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            let fd = pair
                .master
                .as_raw_fd()
                .ok_or("PTY does not expose a file descriptor")?;
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        let (mut command, user_config) = if let Some(spec) = spec {
            let bundled = ssh_runtime::program(spec.program)?;
            #[cfg(unix)]
            let mut command = {
                let _ = bundled;
                // Keeping argv[0] as "ssh" makes ProxyJump work in app paths with spaces.
                CommandBuilder::new(spec.program)
            };
            #[cfg(windows)]
            let mut command = CommandBuilder::new(bundled);
            command.env("PATH", ssh_runtime::directory()?);
            if track_shell {
                command.args([
                    "-o",
                    "PermitLocalCommand=yes",
                    "-o",
                    &format!("LocalCommand={}", crate::ssh_ready::local_command()),
                ]);
            }
            if has_password {
                command.args(PASSWORD_AUTH_ARGS);
            }
            command.args(spec.args);
            (command, Some(spec.user_config))
        } else {
            (local.unwrap(), None)
        };
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "Termfaro");
        command.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        // Unbound credentials keep OpenSSH's native PTY authentication flow.
        command.env("SSH_ASKPASS_REQUIRE", "never");
        if let Some(auth) = &auth {
            if has_password || managed_auth {
                auth.configure_pty(&mut command)?;
            } else {
                auth.configure_control_pty(&mut command)?;
            }
        }
        let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let session = Arc::new(Session {
            events: on_event.clone(),
            local: matches!(request, SessionRequest::Local { .. }),
            log: starting_log.log.clone(),
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            child: Mutex::new(None),
            flow: Mutex::new(OutputFlow::default()),
            available: Condvar::new(),
            auth,
            idle: match &request {
                SessionRequest::Ssh { host } => host
                    .idle_timeout_minutes()
                    .map(|minutes| Arc::new(SessionIdle::new(minutes))),
                _ => None,
            },
            ssh_startup: Arc::new(SshStartupInput {
                state: Mutex::new(match &request {
                    SessionRequest::Ssh { host } => match &host.startup_command {
                        Some(command) if !command.is_empty() => {
                            SshStartup::Authenticating(startup_input(command))
                        }
                        _ => SshStartup::Disabled,
                    },
                    _ => SshStartup::Disabled,
                }),
                available: Condvar::new(),
            }),
            private_key_file: Mutex::new(private_key_file),
            user_config: Mutex::new(user_config),
            #[cfg(unix)]
            gateway: Mutex::new(None),
        });
        if track_shell {
            let authenticated_startup = session.ssh_startup.clone();
            let authenticated_events = session.events.clone();
            let authenticated_idle = session.idle.clone();
            let auth_log = session.log.clone();
            let ready_session = Arc::downgrade(&session);
            session.auth.as_ref().unwrap().track_shell(
                !has_password && !managed_auth,
                move || {
                    if let Err(message) = authenticated_startup.authenticated() {
                        let _ =
                            authenticated_events.send(TerminalEvent::ShellReadyError { message });
                    }
                    if let Some(idle) = &authenticated_idle {
                        if let Err(message) = idle.arm() {
                            let _ = authenticated_events.send(TerminalEvent::Error { message });
                        }
                    }
                    if let Some(log) = &auth_log {
                        match log.recorder.authenticated() {
                            Ok(()) => checkpoint_session_log(log.clone()),
                            Err(error) => report_log_error(&log.events, error),
                        }
                    }
                },
                move |result| {
                    // The session owns AuthBridge; finish outside its worker to avoid self-join
                    // when a closing window releases the last session reference.
                    let ready_session = ready_session.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let Some(session) = ready_session.upgrade() else {
                            return;
                        };
                        let event = match session.finish_ssh_startup(result) {
                            Ok(true) => TerminalEvent::ShellReady,
                            Ok(false) => return,
                            Err(message) => TerminalEvent::ShellReadyError { message },
                        };
                        if let Err(error) = session.events.send(event) {
                            eprintln!("Could not deliver SSH startup state: {error}");
                            if let Err(error) = session.close() {
                                eprintln!("SSH startup cleanup failed: {error}");
                            }
                        }
                    });
                    Ok(())
                },
            )?;
        }
        let mut child_handle = session.child.lock().map_err(|error| error.to_string())?;
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| format!("无法启动终端或 Termfaro 内置 SSH 组件：{e}"))?;
        *child_handle = Some(child);
        drop(child_handle);
        starting_log.log.take();
        drop(pair.slave);
        if !on_event.owner_alive()? {
            session.close()?;
            return Err("会话窗口已关闭。".into());
        }
        sessions.insert(id.clone(), session.clone());
        drop(sessions);
        start_idle_watch(&session);
        let all_sessions = all_sessions.clone();
        let thread_id = id.clone();
        let reader_session = session.clone();
        let reader_events = on_event.clone();
        std::thread::spawn(move || {
            stream_process(reader, &reader_session, &reader_events);
            match all_sessions.lock() {
                Ok(mut sessions) => {
                    sessions.remove(&thread_id);
                }
                Err(error) => eprintln!("Could not remove ended terminal session: {error}"),
            }
        });
        if let Some(startup) = startup {
            start_local_commands(session, startup, on_event)?;
        }
        Ok(id)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn stream_process(mut reader: Box<dyn Read + Send>, session: &Session, on_event: &TerminalEvents) {
    let mut buffer = [0u8; 8192];
    loop {
        match session.is_closed() {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => {
                let _ = on_event.send(TerminalEvent::Error { message: error });
                if let Err(error) = session.close() {
                    eprintln!("Terminal cleanup failed: {error}");
                }
                break;
            }
        }
        #[cfg(unix)]
        match poll_pty(session, libc::POLLIN) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => {
                match session.is_closed() {
                    Ok(true) => {}
                    Ok(false) => {
                        let _ = on_event.send(TerminalEvent::Error { message: error });
                        if let Err(error) = session.close() {
                            eprintln!("Terminal cleanup failed: {error}");
                        }
                    }
                    Err(state_error) => {
                        let _ = on_event.send(TerminalEvent::Error {
                            message: format!("{error}; {state_error}"),
                        });
                        if let Err(error) = session.close() {
                            eprintln!("Terminal cleanup failed: {error}");
                        }
                    }
                }
                break;
            }
        }
        if matches!(session.is_closed(), Ok(true)) {
            break;
        }
        let length = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(length) => length,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
            // Linux PTYs signal EOF using EIO after their slave has closed.
            #[cfg(target_os = "linux")]
            Err(error) if error.raw_os_error() == Some(5) => break,
            Err(error) => {
                let _ = on_event.send(TerminalEvent::Error {
                    message: format!("Terminal read failed: {error}"),
                });
                if let Err(error) = session.close() {
                    eprintln!("Terminal cleanup failed: {error}");
                }
                break;
            }
        };
        match session.reserve_output(length) {
            Ok(true) => {}
            Ok(false) => break,
            Err(error) => {
                let _ = on_event.send(TerminalEvent::Error { message: error });
                if let Err(error) = session.close() {
                    eprintln!("Terminal cleanup failed: {error}");
                }
                break;
            }
        }
        if let Some(log) = &session.log {
            if !log
                .capture_failed
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                if let Err(error) = log.recorder.capture(&buffer[..length]) {
                    log.capture_failed
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    report_log_error(&log.events, error);
                }
            }
        }
        if on_event
            .send(TerminalEvent::Output {
                data: buffer[..length].to_vec(),
            })
            .is_err()
        {
            if let Err(error) = session.close() {
                eprintln!("Terminal cleanup failed: {error}");
            }
            break;
        }
    }
    if let Err(message) = session.cancel_idle_timeout() {
        let _ = on_event.send(TerminalEvent::Error { message });
    }
    loop {
        let status = session
            .child
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|mut handle| {
                let child = handle
                    .as_mut()
                    .ok_or("Terminal process handle is missing")?;
                let status = child.try_wait().map_err(|e| e.to_string())?;
                if status.is_some() {
                    handle.take();
                }
                Ok(status)
            });
        match status {
            Ok(Some(status)) => {
                if let Some(log) = &session.log {
                    if let Err(error) = log.recorder.finish(Some(status.exit_code())) {
                        report_log_error(&log.events, error);
                    }
                }
                if let Err(error) = on_event.send(TerminalEvent::Exit {
                    code: status.exit_code(),
                }) {
                    eprintln!("Could not deliver terminal exit: {error}");
                }
                break;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(error) => {
                let _ = on_event.send(TerminalEvent::Error {
                    message: format!("Could not reap terminal process: {error}"),
                });
                if let Err(error) = session.close() {
                    eprintln!("Terminal cleanup failed: {error}");
                }
                break;
            }
        }
    }
    if let Some(log) = &session.log {
        if let Err(error) = log.recorder.finish(None) {
            report_log_error(&log.events, error);
        }
    }
    if let Err(error) = session.ssh_startup.close() {
        eprintln!("Could not release SSH startup input: {error}");
    }
    #[cfg(unix)]
    if let Err(message) = session.release_gateway() {
        let _ = on_event.send(TerminalEvent::Error { message });
    }
    if let Some(auth) = &session.auth {
        if let Err(error) = auth.cancel() {
            eprintln!("Terminal authentication cleanup failed: {error}");
        }
    }
    match session.private_key_file.lock() {
        Ok(mut file) => {
            if let Some(file) = file.take() {
                if let Err(error) = file.close() {
                    let _ = on_event.send(TerminalEvent::Error {
                        message: format!("Could not remove the temporary SSH private key: {error}"),
                    });
                }
            }
        }
        Err(error) => {
            let _ = on_event.send(TerminalEvent::Error {
                message: format!("Could not release the temporary SSH private key: {error}"),
            });
        }
    }
    match session.user_config.lock() {
        Ok(mut file) => {
            if let Some(file) = file.take() {
                if let Err(error) = file.close() {
                    let _ = on_event.send(TerminalEvent::Error {
                        message: format!(
                            "Could not remove the temporary SSH user configuration: {error}"
                        ),
                    });
                }
            }
        }
        Err(error) => {
            let _ = on_event.send(TerminalEvent::Error {
                message: format!("Could not release the temporary SSH user configuration: {error}"),
            });
        }
    }
}

#[tauri::command]
pub async fn answer_session_auth(
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    id: String,
    prompt_id: String,
    answer: Option<String>,
    use_credential: bool,
) -> Result<(), String> {
    window
        .app_handle()
        .state::<crate::session_windows::SessionWindows>()
        .check_input(window.label())?;
    if use_credential {
        return Err("已配置的密码由连接自动使用；额外认证请手动回答。".into());
    }
    let session = state.get(&id)?;
    session.events.authorize(window.label(), false)?;
    let access = window
        .app_handle()
        .state::<crate::session_windows::SessionWindows>()
        .inner()
        .clone();
    let owner = window.label().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        access.check_input(&owner)?;
        let auth = session
            .auth
            .as_ref()
            .ok_or("此终端没有待处理的应用认证。")?;
        let cancelled = answer.is_none();
        auth.answer(&prompt_id, answer)?;
        session.events.authentication_answered(&prompt_id)?;
        if cancelled {
            session.close()?;
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn local_session_directory(
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    id: String,
) -> Result<String, String> {
    let session = state.get(&id)?;
    session.events.authorize(window.label(), false)?;
    tauri::async_runtime::spawn_blocking(move || session.working_directory())
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn touch_session_activity(
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    id: String,
) -> Result<(), String> {
    window
        .app_handle()
        .state::<crate::session_windows::SessionWindows>()
        .check_input(window.label())?;
    let session = state
        .sessions
        .lock()
        .map_err(|error| error.to_string())?
        .get(&id)
        .cloned();
    match session {
        Some(session) => session.touch_activity(window.label()),
        None => Ok(()),
    }
}

#[tauri::command]
pub async fn write_session(
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    id: String,
    data: String,
) -> Result<(), String> {
    window
        .app_handle()
        .state::<crate::session_windows::SessionWindows>()
        .check_input(window.label())?;
    if data.len() > MAX_INPUT {
        return Err("Terminal input exceeds 1 MiB".into());
    }
    let session = state.get(&id)?;
    let owner = window.label().to_owned();
    let access = window
        .app_handle()
        .state::<crate::session_windows::SessionWindows>()
        .inner()
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (result, frozen) = {
            let mut writer = session.input_writer()?;
            session.events.authorize(&owner, true)?;
            access.check_input(&owner)?;
            let writer = writer.as_mut().ok_or("Session has ended")?;
            let frozen = if data.is_empty() {
                false
            } else if let Some(log) = &session.log {
                // Authentication input can include commands queued for after login.
                match log.recorder.stop_capture() {
                    Ok(frozen) => frozen,
                    Err(error) => {
                        report_log_error(&log.events, error);
                        false
                    }
                }
            } else {
                false
            };
            (
                write_input(&session, writer.as_mut(), data.as_bytes()),
                frozen,
            )
        };
        if frozen {
            let log = session.log.as_ref().unwrap();
            checkpoint_session_log(log.clone());
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn resize_session(
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    if cols == 0 || rows == 0 || cols > 1000 || rows > 1000 {
        return Err("Invalid terminal dimensions".into());
    }
    let session = state.get(&id)?;
    let master = session.master.lock().map_err(|e| e.to_string())?;
    session.events.with_owner(window.label(), true, || {
        master
            .as_ref()
            .ok_or("Session has ended")?
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| error.to_string())
    })
}

#[tauri::command]
pub async fn ack_session(
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    id: String,
    bytes: usize,
) -> Result<(), String> {
    let session = state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .get(&id)
        .cloned();
    // xterm callbacks may finish after a process exits and removes its session.
    if let Some(session) = session {
        session.events.acknowledge(window.label(), bytes)?;
        let mut flow = session.flow.lock().map_err(|e| e.to_string())?;
        if bytes > flow.pending {
            return Err("Invalid terminal output acknowledgement".into());
        }
        flow.pending -= bytes;
        session.available.notify_one();
    }
    Ok(())
}

#[tauri::command]
pub async fn close_session(
    window: tauri::WebviewWindow,
    state: State<'_, Sessions>,
    id: String,
) -> Result<(), String> {
    let session = {
        let mut registry = state.sessions.lock().map_err(|error| error.to_string())?;
        if let Some(session) = registry.get(&id) {
            if !session.events.close_if_owned(window.label())? {
                return Err("此会话已不属于当前窗口。".into());
            }
        }
        registry.remove(&id)
    };
    if let Some(session) = session {
        tauri::async_runtime::spawn_blocking(move || session.close())
            .await
            .map_err(|e| e.to_string())??;
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[path = "jumpserver_transport_tests.rs"]
mod jumpserver_transport_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn gateway_identity_uses_effective_account_and_secret_without_random_lease_paths() {
        let directory = tempfile::tempdir().unwrap();
        let mut original = host();
        original.jumpserver_menu = Some(true);
        original.credential_id = Some("bound-key".into());
        let first_file = directory.path().join("first-key");
        let second_file = directory.path().join("second-key");
        std::fs::write(&first_file, b"same stored key material").unwrap();
        std::fs::write(&second_file, b"same stored key material").unwrap();
        let mut effective = original.clone();
        effective.username = "actual#account".into();
        effective.identity_file = first_file.to_str().unwrap().into();
        let first = gateway_key(directory.path().into(), &original, &effective, None).unwrap();
        effective.identity_file = second_file.to_str().unwrap().into();
        original.id = "another-profile-with-the-same-connection".into();
        original.name = "another display name".into();
        assert_eq!(
            first,
            gateway_key(directory.path().into(), &original, &effective, None).unwrap()
        );
        std::fs::write(&second_file, b"changed stored key material").unwrap();
        assert_ne!(
            first,
            gateway_key(directory.path().into(), &original, &effective, None).unwrap()
        );
        effective.identity_file.clear();
        let password_key = gateway_key(
            directory.path().into(),
            &original,
            &effective,
            Some(b"saved-password"),
        )
        .unwrap();
        assert_eq!(
            password_key.identity_digest,
            password_identity(b"saved-password")
        );
        assert_ne!(
            password_key,
            gateway_key(
                directory.path().into(),
                &original,
                &effective,
                Some(b"changed-password")
            )
            .unwrap()
        );
        effective.username = "other-account".into();
        assert_ne!(
            password_key,
            gateway_key(
                directory.path().into(),
                &original,
                &effective,
                Some(b"saved-password")
            )
            .unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn window_transfer_keeps_the_same_pty_and_reassigns_output_and_close_ownership() {
        use crate::terminal_events::WindowOwner;
        use std::sync::mpsc;
        use std::time::Duration;
        struct Cleanup {
            session: Arc<Session>,
            worker: Option<std::thread::JoinHandle<()>>,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                self.session.close().unwrap();
                if let Some(worker) = self.worker.take() {
                    worker.join().unwrap();
                }
            }
        }
        fn channel() -> (Channel<TerminalEvent>, mpsc::Receiver<Vec<u8>>) {
            let (send, receive) = mpsc::channel();
            let channel = Channel::new(move |body| {
                let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                    panic!("Expected JSON");
                };
                let event: serde_json::Value = serde_json::from_str(&body).unwrap();
                if event["type"] == "output" {
                    send.send(serde_json::from_value(event["data"].clone()).unwrap())
                        .unwrap();
                }
                Ok(())
            });
            (channel, receive)
        }
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let fd = pair.master.as_raw_fd().unwrap();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
            0
        );
        let reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "stty raw -echo; printf READY; exec cat"]);
        let child = pair.slave.spawn_command(command).unwrap();
        let pid = child.process_id();
        drop(pair.slave);
        let (source, old_output) = channel();
        let source_owner = WindowOwner::new("main".into());
        let events = TerminalEvents::new(source_owner.clone(), source);
        let session = Arc::new(Session {
            events: events.clone(),
            local: true,
            log: None,
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            child: Mutex::new(Some(child)),
            flow: Mutex::new(OutputFlow::default()),
            available: Condvar::new(),
            auth: None,
            idle: None,
            ssh_startup: Arc::new(SshStartupInput::default()),
            private_key_file: Mutex::new(None),
            user_config: Mutex::new(None),
            #[cfg(unix)]
            gateway: Mutex::new(None),
        });
        let worker_session = session.clone();
        let worker_events = events.clone();
        let worker =
            std::thread::spawn(move || stream_process(reader, &worker_session, &worker_events));
        let _cleanup = Cleanup {
            session: session.clone(),
            worker: Some(worker),
        };
        let registry = Sessions {
            sessions: Arc::new(Mutex::new(HashMap::from([(
                "original-id".into(),
                session.clone(),
            )]))),
        };
        let mut ready = Vec::new();
        while ready.len() < 5 {
            let bytes = old_output.recv_timeout(Duration::from_secs(2)).unwrap();
            ready.extend_from_slice(&bytes);
            events.acknowledge("main", bytes.len()).unwrap();
            let mut flow = session.flow.lock().unwrap();
            flow.pending -= bytes.len();
            session.available.notify_all();
        }
        assert_eq!(ready, b"READY");
        registry
            .prepare_transfer("original-id", "main", "transfer")
            .unwrap();
        assert!(events.authorize("session-target", true).is_err());
        let (target, new_output) = channel();
        registry
            .commit_transfer(
                "original-id",
                "transfer",
                WindowOwner::new("session-target".into()),
                target,
                || Ok(()),
            )
            .unwrap();
        assert!(Arc::ptr_eq(&registry.get("original-id").unwrap(), &session));
        assert_eq!(
            session.child.lock().unwrap().as_ref().unwrap().process_id(),
            pid
        );
        assert!(!events.close_if_owned("main").unwrap());
        source_owner.close();
        registry.close_window("main").unwrap();
        assert!(!session.is_closed().unwrap());
        events.authorize("session-target", true).unwrap();
        write_input(
            &session,
            session.writer.lock().unwrap().as_mut().unwrap().as_mut(),
            b"original-process",
        )
        .unwrap();
        let mut received = Vec::new();
        while received.len() < b"original-process".len() {
            let bytes = new_output.recv_timeout(Duration::from_secs(2)).unwrap();
            received.extend_from_slice(&bytes);
            events.acknowledge("session-target", bytes.len()).unwrap();
            let mut flow = session.flow.lock().unwrap();
            flow.pending -= bytes.len();
            session.available.notify_all();
        }
        assert_eq!(received, b"original-process");
        assert!(old_output.try_recv().is_err());
        assert!(events.authorize("main", true).is_err());
        registry.close_window("session-target").unwrap();
        assert!(session.is_closed().unwrap());
        assert!(registry.sessions.lock().unwrap().is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn stale_system_probe_directories_are_cleaned_without_following_links() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = prepare_user_config_directory(directory.path()).unwrap();
        let stale = runtime.join("o-stale");
        std::fs::create_dir(&stale).unwrap();
        std::fs::write(stale.join("leftover"), b"owned fixture").unwrap();
        let preserved = runtime.join("unrelated-file");
        std::fs::write(&preserved, b"preserved").unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("outside"), b"not ours").unwrap();
        std::os::unix::fs::symlink(outside.path(), runtime.join("o-symlink")).unwrap();
        prepare_user_config_directory(directory.path()).unwrap();
        assert!(!stale.exists());
        assert_eq!(std::fs::read(preserved).unwrap(), b"preserved");
        assert!(outside.path().join("outside").exists());
        assert!(std::fs::symlink_metadata(runtime.join("o-symlink"))
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn only_direct_ssh_without_an_icon_allows_system_detection() {
        use crate::{
            host_os::HostIcon,
            models::{HostProtocol, JumpServerTarget},
        };

        assert!(host().can_detect_system());
        for excluded in [
            Host {
                jumpserver_menu: Some(true),
                ..host()
            },
            Host {
                jumpserver: Some(JumpServerTarget {
                    asset: "target".into(),
                    username: "login".into(),
                }),
                ..host()
            },
            Host {
                proxy_jump: "user@gateway:22".into(),
                ..host()
            },
            Host {
                protocol: HostProtocol::Telnet,
                ..host()
            },
            Host {
                protocol: HostProtocol::Vnc,
                ..host()
            },
            Host {
                icon: Some(HostIcon::Linux),
                ..host()
            },
            Host {
                detected_icon: Some(HostIcon::Ubuntu),
                ..host()
            },
        ] {
            assert!(!excluded.can_detect_system());
        }
    }

    fn host() -> Host {
        Host {
            protocol: Default::default(),
            id: "test".into(),
            name: "Test".into(),
            hostname: "example.com".into(),
            port: 22,
            username: "deploy".into(),
            group: "".into(),
            tags: vec![],
            identity_file: "".into(),
            credential_id: None,
            jumpserver: None,
            jumpserver_menu: None,
            proxy_jump: "".into(),
            note: "".into(),
            startup_command: None,
            idle_timeout_minutes: None,
            favorite: false,
            created_at: None,
            last_used_at: None,
            icon: None,
            detected_icon: None,
            theme: None,
        }
    }

    #[cfg(unix)]
    struct StartupPty {
        session: Arc<Session>,
        reader: Box<dyn Read + Send>,
        owner: crate::terminal_events::WindowOwner,
        stream: Option<std::thread::JoinHandle<()>>,
    }

    #[cfg(unix)]
    impl StartupPty {
        fn new(input: &str, authenticate: bool) -> Self {
            Self::with_command(
                input,
                if authenticate {
                    "printf AUTH_READY; IFS= read -r answer; test \"$answer\" = password-only || exit 81; stty raw -echo; printf AUTH_DONE; exec cat"
                } else {
                    "stty raw -echo; printf PTY_READY; exec cat"
                },
            )
        }

        fn with_command(input: &str, script: &str) -> Self {
            let mut command = CommandBuilder::new("/bin/sh");
            command.args(["-c", script]);
            Self::spawn(input, command)
        }

        fn spawn(input: &str, command: CommandBuilder) -> Self {
            let pair = native_pty_system().openpty(PtySize::default()).unwrap();
            let fd = pair.master.as_raw_fd().unwrap();
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            assert!(flags >= 0);
            assert_eq!(
                unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
                0
            );
            let reader = pair.master.try_clone_reader().unwrap();
            let writer = pair.master.take_writer().unwrap();
            let child = pair.slave.spawn_command(command).unwrap();
            drop(pair.slave);
            let owner = crate::terminal_events::WindowOwner::new("main".into());
            let events = TerminalEvents::new(owner.clone(), Channel::new(|_| Ok(())));
            Self {
                session: Arc::new(Session {
                    events,
                    local: false,
                    log: None,
                    master: Mutex::new(Some(pair.master)),
                    writer: Mutex::new(Some(writer)),
                    child: Mutex::new(Some(child)),
                    flow: Mutex::new(OutputFlow::default()),
                    available: Condvar::new(),
                    auth: None,
                    idle: None,
                    ssh_startup: Arc::new(SshStartupInput {
                        state: Mutex::new(SshStartup::Authenticating(startup_input(input))),
                        available: Condvar::new(),
                    }),
                    private_key_file: Mutex::new(None),
                    user_config: Mutex::new(None),
                    #[cfg(unix)]
                    gateway: Mutex::new(None),
                }),
                reader,
                owner,
                stream: None,
            }
        }

        fn stream_with_idle_timeout(
            &mut self,
            timeout: Option<Duration>,
        ) -> std::sync::mpsc::Receiver<serde_json::Value> {
            let (sender, receiver) = std::sync::mpsc::channel();
            let session = Arc::get_mut(&mut self.session).unwrap();
            session.events = TerminalEvents::testing(Channel::new(move |body| {
                let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                    panic!("Expected terminal JSON");
                };
                sender
                    .send(serde_json::from_str(&body).unwrap())
                    .map_err(|error| std::io::Error::other(error.to_string()).into())
            }));
            session.idle = timeout.map(|timeout| {
                Arc::new(SessionIdle {
                    timeout,
                    ..SessionIdle::new(30)
                })
            });
            let reader = std::mem::replace(&mut self.reader, Box::new(std::io::empty()));
            let session = self.session.clone();
            self.stream = Some(std::thread::spawn(move || {
                stream_process(reader, &session, &session.events);
            }));
            start_idle_watch(&self.session);
            receiver
        }

        fn read_until(&mut self, marker: &[u8]) -> Vec<u8> {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            let mut received = Vec::new();
            let mut buffer = [0; 4096];
            while !received
                .windows(marker.len())
                .any(|window| window == marker)
            {
                assert!(std::time::Instant::now() < deadline, "PTY output timeout");
                if !poll_pty(&self.session, libc::POLLIN).unwrap() {
                    continue;
                }
                match self.reader.read(&mut buffer) {
                    Ok(0) => panic!("PTY ended before expected output"),
                    Ok(length) => received.extend_from_slice(&buffer[..length]),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(error) => panic!("PTY read failed: {error}"),
                }
            }
            received
        }

        fn write(&self, input: &[u8]) -> Result<(), String> {
            let mut writer = self.session.input_writer()?;
            self.session.events.authorize("main", true)?;
            write_input(
                &self.session,
                writer.as_mut().ok_or("Session has ended")?.as_mut(),
                input,
            )
        }
    }

    #[cfg(unix)]
    impl Drop for StartupPty {
        fn drop(&mut self) {
            self.session.close().unwrap();
            if let Some(stream) = self.stream.take() {
                stream.join().unwrap();
            }
        }
    }

    #[cfg(unix)]
    fn idle_event(
        events: &std::sync::mpsc::Receiver<serde_json::Value>,
        kind: &str,
    ) -> serde_json::Value {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let event = events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("SSH idle event timeout");
            if event["type"] == kind {
                return event;
            }
            assert_eq!(
                event["type"], "output",
                "Unexpected terminal event: {event}"
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn ssh_idle_timeout_terminates_real_pty_and_preserves_actual_exit() {
        let mut pty = StartupPty::new("", false);
        pty.read_until(b"PTY_READY");
        let events = pty.stream_with_idle_timeout(Some(Duration::from_millis(120)));
        pty.session.arm_idle_timeout().unwrap();
        let notice = idle_event(&events, "idleTimeout");
        assert_eq!(notice["minutes"], 30);
        let exit = idle_event(&events, "exit");
        assert_eq!(
            exit["code"],
            portable_pty::ExitStatus::with_signal("Killed").exit_code()
        );
        assert!(pty.session.is_closed().unwrap());
        assert!(pty.session.child.lock().unwrap().is_none());
        pty.session.touch_activity("main").unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(180)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
    }

    #[test]
    #[cfg(unix)]
    fn ssh_idle_timeout_counts_explicit_activity_but_not_real_pty_output_or_automatic_input() {
        let mut pty = StartupPty::new("", false);
        pty.read_until(b"PTY_READY");
        let timeout = Duration::from_millis(800);
        let events = pty.stream_with_idle_timeout(Some(timeout));
        pty.session.arm_idle_timeout().unwrap();
        std::thread::sleep(Duration::from_millis(450));
        pty.session.touch_activity("main").unwrap();
        assert!(pty.session.touch_activity("wrong-window").is_err());
        std::thread::sleep(Duration::from_millis(450));
        assert!(pty
            .session
            .child
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none());
        let touched = Instant::now();
        for _ in 0..3 {
            write_input(
                &pty.session,
                pty.session
                    .writer
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .as_mut(),
                b"automatic-terminal-reply",
            )
            .unwrap();
            let output = idle_event(&events, "output");
            assert!(!output["data"].as_array().unwrap().is_empty());
            std::thread::sleep(Duration::from_millis(20));
        }
        idle_event(&events, "idleTimeout");
        assert!(touched.elapsed() < timeout);
        idle_event(&events, "exit");
    }

    #[test]
    #[cfg(unix)]
    fn ssh_idle_timeout_does_not_run_during_authentication_and_cancels_with_pty() {
        let mut pty = StartupPty::new("", true);
        pty.read_until(b"AUTH_READY");
        let events = pty.stream_with_idle_timeout(Some(Duration::from_millis(100)));
        pty.session.touch_activity("main").unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(220)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(pty
            .session
            .child
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none());
        pty.session.close().unwrap();
        assert!(matches!(
            *pty.session.idle.as_ref().unwrap().deadline.lock().unwrap(),
            IdleDeadline::Closed
        ));
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(180)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
    }

    #[test]
    #[cfg(unix)]
    fn ssh_idle_timeout_isolated_from_other_pty_and_default_policy() {
        let mut first = StartupPty::new("", false);
        first.read_until(b"PTY_READY");
        let first_events = first.stream_with_idle_timeout(Some(Duration::from_millis(100)));
        let mut second = StartupPty::new("", false);
        second.read_until(b"PTY_READY");
        let second_events = second.stream_with_idle_timeout(
            host()
                .idle_timeout_minutes()
                .map(|_| Duration::from_millis(100)),
        );
        assert!(second.session.idle.is_none());
        first.session.arm_idle_timeout().unwrap();
        second.session.arm_idle_timeout().unwrap();
        idle_event(&first_events, "idleTimeout");
        idle_event(&first_events, "exit");
        assert!(second
            .session
            .child
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none());
        write_input(
            &second.session,
            second
                .session
                .writer
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .as_mut(),
            b"second-channel-still-live",
        )
        .unwrap();
        let output = idle_event(&second_events, "output");
        let bytes = output["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|byte| byte.as_u64().unwrap() as u8)
            .collect::<Vec<_>>();
        assert_eq!(bytes, b"second-channel-still-live");
    }

    #[test]
    #[cfg(unix)]
    fn ssh_idle_timeout_cancels_after_real_pty_process_failure() {
        let mut pty = StartupPty::new("", false);
        pty.read_until(b"PTY_READY");
        let events = pty.stream_with_idle_timeout(Some(Duration::from_millis(200)));
        pty.session.arm_idle_timeout().unwrap();
        let pid = pty
            .session
            .child
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .process_id()
            .unwrap();
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
        idle_event(&events, "exit");
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(350)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
    }

    #[test]
    #[cfg(unix)]
    fn ssh_idle_timeout_keeps_native_deadline_and_reassigns_owner_on_window_transfer() {
        use crate::terminal_events::WindowOwner;
        let mut pty = StartupPty::new("", false);
        pty.read_until(b"PTY_READY");
        let old_events = pty.stream_with_idle_timeout(Some(Duration::from_millis(400)));
        *pty.session.ssh_startup.state.lock().unwrap() = SshStartup::Disabled;
        pty.session.arm_idle_timeout().unwrap();
        let deadline = match *pty.session.idle.as_ref().unwrap().deadline.lock().unwrap() {
            IdleDeadline::Active(deadline) => deadline,
            _ => panic!("Expected armed SSH idle deadline"),
        };
        let registry = Sessions {
            sessions: Arc::new(Mutex::new(HashMap::from([(
                "moving-session".into(),
                pty.session.clone(),
            )]))),
        };
        registry
            .prepare_transfer("moving-session", "main", "moving")
            .unwrap();
        assert_eq!(
            old_events.recv_timeout(Duration::from_secs(1)).unwrap()["type"],
            "transferPaused"
        );
        let (sender, new_events) = std::sync::mpsc::channel();
        registry
            .commit_transfer(
                "moving-session",
                "moving",
                WindowOwner::new("detached-window".into()),
                Channel::new(move |body| {
                    let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                        panic!("Expected terminal JSON");
                    };
                    sender
                        .send(serde_json::from_str(&body).unwrap())
                        .map_err(|error| std::io::Error::other(error.to_string()).into())
                }),
                || Ok(()),
            )
            .unwrap();
        assert!(matches!(
            *pty.session.idle.as_ref().unwrap().deadline.lock().unwrap(),
            IdleDeadline::Active(current) if current == deadline
        ));
        assert!(pty.session.touch_activity("main").is_err());
        registry.close_window("main").unwrap();
        assert!(!pty.session.is_closed().unwrap());
        idle_event(&new_events, "idleTimeout");
        idle_event(&new_events, "exit");
        assert!(old_events.try_recv().is_err());
    }

    #[test]
    #[cfg(unix)]
    fn ssh_idle_timeout_armed_session_close_cancels_pending_deadline() {
        let mut pty = StartupPty::new("", false);
        pty.read_until(b"PTY_READY");
        let events = pty.stream_with_idle_timeout(Some(Duration::from_millis(100)));
        pty.session.arm_idle_timeout().unwrap();
        pty.session.close().unwrap();
        pty.session.arm_idle_timeout().unwrap();
        pty.session.touch_activity("main").unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_millis(250)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
    }

    #[test]
    fn ssh_idle_timeout_cancel_wins_before_expired_shutdown_claim() {
        let idle = SessionIdle {
            timeout: Duration::ZERO,
            ..SessionIdle::new(30)
        };
        idle.arm().unwrap();
        assert!(tauri::async_runtime::block_on(idle.wait()).unwrap());
        idle.cancel().unwrap();
        assert!(!idle.claim_expiration().unwrap());
    }

    #[test]
    #[cfg(unix)]
    fn ssh_idle_activity_releases_owner_binding_before_waiting_for_real_child() {
        let mut pty = StartupPty::new("", false);
        pty.read_until(b"PTY_READY");
        let child = pty.session.child.lock().unwrap();
        let (started, waiting) = std::sync::mpsc::channel();
        let activity_session = pty.session.clone();
        let activity = std::thread::spawn(move || {
            started.send(()).unwrap();
            activity_session.touch_activity("main")
        });
        waiting.recv_timeout(Duration::from_secs(1)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let (resized, completed) = std::sync::mpsc::channel();
        let resize_session = pty.session.clone();
        let resize = std::thread::spawn(move || {
            let master = resize_session.master.lock().unwrap();
            let result = resize_session.events.with_owner("main", true, || {
                master
                    .as_ref()
                    .unwrap()
                    .resize(PtySize {
                        cols: 120,
                        rows: 30,
                        pixel_width: 0,
                        pixel_height: 0,
                    })
                    .map_err(|error| error.to_string())
            });
            resized.send(result).unwrap();
        });
        let result = completed.recv_timeout(Duration::from_secs(1));
        drop(child);
        activity.join().unwrap().unwrap();
        resize.join().unwrap();
        result
            .expect("Activity held owner binding while waiting for the child handle")
            .unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn snippet_input_preserves_password_bytes_and_one_enter_without_terminal_echo() {
        let mut pty = StartupPty::with_command(
            "",
            r#"stty -echo icanon icrnl -inlcr -igncr; printf PASSWORD_READY; IFS= read -r answer || exit 81; test "$answer" = '  Mock!AbC#2026$%-\漢字  ' || exit 82; printf PASSWORD_ACCEPTED; IFS= read -r following || exit 83; test "$following" = AFTER_PASSWORD || exit 84; printf NEXT_LINE_ACCEPTED; exec sleep 30"#,
        );
        *pty.session.ssh_startup.state.lock().unwrap() = SshStartup::Finished;
        assert_eq!(pty.read_until(b"PASSWORD_READY"), b"PASSWORD_READY");

        pty.write("  Mock!AbC#2026$%-\\漢字  \r".as_bytes())
            .unwrap();
        assert_eq!(pty.read_until(b"PASSWORD_ACCEPTED"), b"PASSWORD_ACCEPTED");

        // A second CR from the first write would already have satisfied this read with an empty line.
        pty.write(b"AFTER_PASSWORD\r").unwrap();
        assert_eq!(pty.read_until(b"NEXT_LINE_ACCEPTED"), b"NEXT_LINE_ACCEPTED");
    }

    #[test]
    #[cfg(unix)]
    fn ssh_startup_preserves_pty_auth_then_precedes_queued_input_exactly_once() {
        use std::time::Duration;
        let mut pty = StartupPty::new("cd '/srv/project dir'\r\nprintf ready", true);
        assert_eq!(pty.read_until(b"AUTH_READY"), b"AUTH_READY");
        pty.write(b"password-only\r").unwrap();
        let auth = pty.read_until(b"AUTH_DONE");
        assert!(!auth.windows(2).any(|window| window == b"cd"));
        pty.session.ssh_startup.authenticated().unwrap();
        let (waiting, started) = std::sync::mpsc::channel();
        let (done, completed) = std::sync::mpsc::channel();
        let queued = pty.session.clone();
        let worker = std::thread::spawn(move || {
            waiting.send(()).unwrap();
            let result = (|| {
                let mut writer = queued.input_writer()?;
                queued.events.authorize("main", true)?;
                write_input(
                    &queued,
                    writer.as_mut().ok_or("Session has ended")?.as_mut(),
                    b"USER-AFTER\r",
                )
            })();
            done.send(result).unwrap();
        });
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(matches!(
            completed.recv_timeout(Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(pty.session.finish_ssh_startup(Ok(())).unwrap());
        completed
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        worker.join().unwrap();
        assert_eq!(
            pty.read_until(b"USER-AFTER\r"),
            b"cd '/srv/project dir'\rprintf ready\rUSER-AFTER\r"
        );
        assert!(!pty.session.finish_ssh_startup(Ok(())).unwrap());
        pty.session.ssh_startup.authenticated().unwrap();
        assert!(!pty.session.finish_ssh_startup(Ok(())).unwrap());
        pty.write(b"INTERACTIVE\r").unwrap();
        assert_eq!(pty.read_until(b"INTERACTIVE\r"), b"INTERACTIVE\r");
    }

    #[test]
    #[cfg(unix)]
    fn ssh_startup_ready_failure_sends_no_command_and_releases_manual_input() {
        let mut pty = StartupPty::new("must-not-run", false);
        pty.read_until(b"PTY_READY");
        pty.session.ssh_startup.authenticated().unwrap();
        assert_eq!(
            pty.session
                .finish_ssh_startup(Err("raw mode rejected".into()))
                .unwrap_err(),
            "raw mode rejected"
        );
        assert!(!pty.session.finish_ssh_startup(Ok(())).unwrap());
        pty.write(b"MANUAL\r").unwrap();
        assert_eq!(pty.read_until(b"MANUAL\r"), b"MANUAL\r");
    }

    #[test]
    #[cfg(unix)]
    fn ssh_startup_rejects_ready_before_authentication_without_writing() {
        let mut pty = StartupPty::new("must-not-run", false);
        pty.read_until(b"PTY_READY");
        assert!(pty.session.finish_ssh_startup(Ok(())).is_err());
        pty.write(b"MANUAL\r").unwrap();
        assert_eq!(pty.read_until(b"MANUAL\r"), b"MANUAL\r");
    }

    #[test]
    #[cfg(unix)]
    fn ssh_startup_close_wakes_waiting_input_and_ignores_late_ready() {
        use std::time::Duration;
        let mut pty = StartupPty::new("must-not-run", false);
        pty.read_until(b"PTY_READY");
        pty.session.ssh_startup.authenticated().unwrap();
        let queued = pty.session.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            sender.send(queued.input_writer().map(|_| ())).unwrap();
        });
        assert!(matches!(
            receiver.recv_timeout(Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        pty.owner.close();
        pty.session.close().unwrap();
        assert!(receiver
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .is_err());
        worker.join().unwrap();
        assert!(!pty.session.finish_ssh_startup(Ok(())).unwrap());
        assert!(pty.session.master.lock().unwrap().is_none());
        assert!(pty.session.writer.lock().unwrap().is_none());
        assert!(pty
            .session
            .child
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_some());
    }

    #[test]
    #[cfg(unix)]
    fn ssh_startup_owner_teardown_prevents_pending_auto_input() {
        let mut pty = StartupPty::new("must-not-run", false);
        pty.read_until(b"PTY_READY");
        pty.session.ssh_startup.authenticated().unwrap();
        pty.owner.close();
        assert!(pty.session.finish_ssh_startup(Ok(())).is_err());
        let mut buffer = [0; 32];
        assert_eq!(
            pty.reader.read(&mut buffer).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    #[cfg(unix)]
    fn ssh_startup_pending_input_cannot_pause_a_session_transfer() {
        let mut pty = StartupPty::new("once-only", false);
        pty.read_until(b"PTY_READY");
        let registry = Sessions {
            sessions: Arc::new(Mutex::new(HashMap::from([(
                "startup-id".into(),
                pty.session.clone(),
            )]))),
        };
        for phase in [
            SshStartup::Authenticating("once-only\r".into()),
            SshStartup::Authenticated("once-only\r".into()),
            SshStartup::Sending,
        ] {
            *pty.session.ssh_startup.state.lock().unwrap() = phase;
            assert!(registry
                .prepare_transfer("startup-id", "main", "pending-transfer")
                .is_err());
            assert!(!pty.session.is_closed().unwrap());
            pty.session.events.authorize("main", false).unwrap();
            assert!(Arc::ptr_eq(
                &registry.get("startup-id").unwrap(),
                &pty.session
            ));
        }
        for phase in [SshStartup::Disabled, SshStartup::Finished] {
            *pty.session.ssh_startup.state.lock().unwrap() = phase;
            registry
                .prepare_transfer("startup-id", "main", "finished-transfer")
                .unwrap();
            pty.session.events.cancel("finished-transfer").unwrap();
            pty.session.events.authorize("main", false).unwrap();
            assert!(!pty.session.is_closed().unwrap());
        }
        pty.write(b"STILL-INTERACTIVE\r").unwrap();
        assert_eq!(
            pty.read_until(b"STILL-INTERACTIVE\r"),
            b"STILL-INTERACTIVE\r"
        );
    }

    #[test]
    fn ssh_startup_does_not_enter_ssh_sftp_or_tunnel_process_arguments() {
        let mut h = host();
        h.startup_command = Some("cd '/srv/project dir' && pwd".into());
        let expected = serde_json::to_vec(&h).unwrap();
        let requests = [
            SessionRequest::Ssh { host: h.clone() },
            SessionRequest::Sftp { host: h.clone() },
            SessionRequest::Tunnel {
                host: h.clone(),
                tunnel: Tunnel {
                    id: "forward".into(),
                    name: "Forward".into(),
                    host_id: h.id.clone(),
                    kind: TunnelKind::Dynamic,
                    listen_port: 1080,
                    destination_host: String::new(),
                    destination_port: 0,
                },
            },
        ];
        for request in requests {
            let spec = command_spec(&request).unwrap().unwrap();
            assert!(!spec
                .args
                .iter()
                .any(|argument| argument.contains("project dir") || argument.contains("&& pwd")));
        }
        assert_eq!(serde_json::to_vec(&h).unwrap(), expected);
    }

    #[test]
    fn rejects_host_user_and_jump_injection() {
        for value in [
            "-oProxyCommand=evil",
            "example.com;touch /tmp/x",
            "$(id)",
            "host\nHost *",
            "user@host",
            "host:22",
        ] {
            let mut h = host();
            h.hostname = value.into();
            assert!(validate_host(&h).is_err(), "{value}");
        }
        for value in [
            "",
            "name\nProxyCommand=evil",
            "name\rvalue",
            "name\0value",
            "name\tvalue",
        ] {
            let mut h = host();
            h.username = value.into();
            assert!(validate_host(&h).is_err(), "{value}");
        }
        for value in [
            "-x",
            "jump;id",
            "jump:0",
            "user@jump -oProxyCommand=evil",
            "a@@host",
            "a:b:c",
            "$(id)@jump",
            "a;whoami@jump",
            "-bad@jump",
            "name\nProxyCommand=evil@jump",
        ] {
            assert!(validate_proxy_jump(value).is_err(), "{value}");
        }
    }

    #[test]
    fn preserves_ipv6_and_valid_jump_chain() {
        for value in ["::1", "[2001:db8::1]", "fe80::1%en0"] {
            let mut h = host();
            h.hostname = value.into();
            assert!(validate_host(&h).is_ok());
        }
        assert!(validate_proxy_jump("deploy@jump.example.com:2222,root@[::1]:22").is_ok());
        let mut h = host();
        h.hostname = "[::1]".into();
        let ssh = command_spec(&SessionRequest::Ssh { host: h })
            .unwrap()
            .unwrap();
        assert!(std::fs::read_to_string(&ssh.user_config)
            .unwrap()
            .contains("HostName \"::1\""));
        assert_eq!(ssh.args[0], "-F");
        assert_eq!(Path::new(&ssh.args[1]), &*ssh.user_config);
        assert!(ssh.args.contains(&"StrictHostKeyChecking=ask".into()));
        assert!(ssh.args.contains(&"ForwardAgent=no".into()));
    }

    #[test]
    fn profile_trust_policy_applies_to_destination_and_jump_hosts() {
        let directory = tempfile::tempdir().unwrap();
        let trust = directory.path().join("separate profile trust");
        let first = trust.join("known_hosts");
        let second = trust.join("known_hosts2");
        let (config, alias) =
            username_config(&host(), Some([first.clone(), second.clone()])).unwrap();
        for target in [alias.as_str(), "jump.example.test"] {
            let output = std::process::Command::new(ssh_runtime::program("ssh").unwrap())
                .env("PATH", ssh_runtime::directory().unwrap())
                .args(["-F".as_ref(), config.as_os_str()])
                .args(["-G", "--", target])
                .output()
                .unwrap();
            assert!(output.status.success(), "{:?}", output.stderr);
            let output = String::from_utf8(output.stdout).unwrap();
            let known_hosts = format!(
                "userknownhostsfile {} {}",
                first.display(),
                second.display(),
            );
            for line in [
                "globalknownhostsfile none",
                "hashknownhosts yes",
                "identityagent none",
                "identityfile none",
                &known_hosts,
            ] {
                assert!(output.lines().any(|value| value == line), "{line}");
            }
        }
    }

    #[test]
    fn bundled_ssh_receives_literal_account_names_from_its_private_configuration() {
        for username in [
            "管理员",
            "alice@example.com",
            r"DOMAIN\alice",
            "Alice Smith",
            "O'Connor",
            "name\"quoted",
            "name+service",
            "dev#ops-01",
            "alice%realm",
            "$(id)",
            "-leading",
            "login#用户@root@10.0.0.12",
        ] {
            let mut h = host();
            h.username = username.into();
            validate_host(&h).unwrap();
            let spec = command_spec(&SessionRequest::Ssh { host: h })
                .unwrap()
                .unwrap();
            assert!(spec.user_config.exists());
            assert_eq!(
                spec.user_config.parent().unwrap().file_name().unwrap(),
                "runtime-ssh"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    spec.user_config.metadata().unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
            assert!(!spec.args.iter().any(|value| value.starts_with("User=")));
            let output = std::process::Command::new(ssh_runtime::program("ssh").unwrap())
                .env("PATH", ssh_runtime::directory().unwrap())
                .env("LC_ALL", "C")
                .args(["-F".as_ref(), spec.user_config.as_os_str()])
                .args(["-G", "--", spec.args.last().unwrap()])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{username}: {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8(output.stdout)
                    .unwrap()
                    .lines()
                    .any(|line| line.strip_prefix("user ") == Some(username)),
                "{username}"
            );
        }
        let mut h = host();
        h.username = "literal${HOME}".into();
        assert!(username_config(&h, None).is_err());
    }

    #[test]
    fn username_config_reports_client_failure_without_mislabeling_literal_identity() {
        let variable = format!("TERMFARO_TEST_MISSING_{}", uuid::Uuid::new_v4().simple());
        let mut h = host();
        h.username = format!("literal${{{variable}}}");
        let error = username_config(&h, None).unwrap_err();
        assert!(error.starts_with("内置 SSH 配置校验失败（"), "{error}");
        assert!(error.contains(&variable), "{error}");
    }

    #[test]
    #[cfg(windows)]
    fn username_config_allows_windows_readers_that_deny_write_sharing() {
        use std::os::windows::fs::OpenOptionsExt;

        let (config, _) = username_config(&host(), None).unwrap();
        let path = config.to_path_buf();
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x0000_0001) // FILE_SHARE_READ, matching _wfopen_s("r").
            .open(&config)
            .unwrap();
        drop(reader);
        assert!(path.exists());
        config.close().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn startup_removes_only_abandoned_user_configs_from_the_local_runtime_directory() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = prepare_user_config_directory(directory.path()).unwrap();
        let stale = runtime.join("user-config-abandoned.conf");
        std::fs::write(&stale, b"Host termfaro-abandoned\n  User deploy\n").unwrap();
        let unrelated = runtime.join("unrelated");
        std::fs::write(&unrelated, b"retain").unwrap();
        prepare_user_config_directory(directory.path()).unwrap();
        assert!(!stale.exists());
        assert!(unrelated.exists());
        assert!(!directory
            .path()
            .join(crate::storage_files::WORKSPACE)
            .exists());
        assert!(!directory
            .path()
            .join(crate::storage_files::CREDENTIALS)
            .exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(runtime).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn startup_refuses_a_redirected_user_config_directory() {
        let directory = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let file = outside.path().join("user-config-not-ours.conf");
        std::fs::write(&file, b"retain").unwrap();
        std::os::unix::fs::symlink(outside.path(), directory.path().join("runtime-ssh")).unwrap();
        assert!(prepare_user_config_directory(directory.path()).is_err());
        assert!(file.exists());
    }

    #[test]
    fn destination_username_is_scoped_away_from_proxy_jump_hosts() {
        let mut h = host();
        h.hostname = "127.0.0.1".into();
        h.username = "destination account".into();
        let (config, _) = username_config(&h, None).unwrap();
        let output = std::process::Command::new(ssh_runtime::program("ssh").unwrap())
            .env("PATH", ssh_runtime::directory().unwrap())
            .args(["-F".as_ref(), config.as_os_str()])
            .args(["-G", "--", "127.0.0.1"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(!String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .any(|line| line == "user destination account"));
    }

    #[test]
    fn scp_uses_sftp_and_literal_argv_paths() {
        let mut h = host();
        h.hostname = "2001:db8::1".into();
        let local = if cfg!(windows) {
            r"C:\Temp\report final.txt"
        } else {
            "/tmp/report final.txt"
        };
        let spec = command_spec(&SessionRequest::Scp {
            host: h.clone(),
            local_path: local.into(),
            remote_path: "/srv/a;$(whoami) final.txt".into(),
            direction: TransferDirection::Upload,
            recursive: false,
        })
        .unwrap()
        .unwrap();
        assert_eq!(spec.program, "scp");
        assert!(spec.args.contains(&"-s".into()));
        assert!(!spec.args.contains(&"-O".into()));
        assert_eq!(spec.args[spec.args.len() - 2], local);
        assert!(spec
            .args
            .last()
            .unwrap()
            .ends_with(":/srv/a;$(whoami) final.txt"));
        assert!(std::fs::read_to_string(&spec.user_config)
            .unwrap()
            .contains("HostName \"2001:db8::1\""));
        let spec = command_spec(&SessionRequest::Scp {
            host: h,
            local_path: local.into(),
            remote_path: "/srv/[draft]*?.txt".into(),
            direction: TransferDirection::Download,
            recursive: false,
        })
        .unwrap()
        .unwrap();
        assert!(spec.args[spec.args.len() - 2].ends_with(":/srv/\\[draft\\]\\*\\?.txt"));
    }

    #[test]
    fn forwarding_only_binds_loopback_and_checks_host() {
        let tunnel = Tunnel {
            id: "t".into(),
            name: "db".into(),
            host_id: "test".into(),
            kind: TunnelKind::Local,
            listen_port: 5433,
            destination_host: "::1".into(),
            destination_port: 5432,
        };
        let spec = command_spec(&SessionRequest::Tunnel {
            host: host(),
            tunnel: tunnel.clone(),
        })
        .unwrap()
        .unwrap();
        assert!(spec.args.contains(&"127.0.0.1:5433:[::1]:5432".into()));
        let mut other = tunnel;
        other.host_id = "different".into();
        assert!(command_spec(&SessionRequest::Tunnel {
            host: host(),
            tunnel: other
        })
        .is_err());
    }

    #[test]
    fn explicit_identity_must_exist_and_have_no_substitutions() {
        let directory = tempfile::tempdir().unwrap();
        let mut h = host();
        h.identity_file = directory
            .path()
            .join("missing key")
            .to_str()
            .unwrap()
            .into();
        assert!(command_spec(&SessionRequest::Ssh { host: h.clone() })
            .unwrap_err()
            .contains("unavailable"));
        h.identity_file = directory.path().to_str().unwrap().into();
        assert!(command_spec(&SessionRequest::Ssh { host: h.clone() })
            .unwrap_err()
            .contains("not a file"));
        let path = directory.path().join("key with spaces");
        std::fs::write(&path, b"test fixture; metadata only").unwrap();
        h.identity_file = path.to_str().unwrap().into();
        let spec = command_spec(&SessionRequest::Ssh { host: h.clone() })
            .unwrap()
            .unwrap();
        assert!(spec.args.contains(&h.identity_file));
        for path in ["~/.ssh/%h", "~/.ssh/${IDENTITY}"] {
            h.identity_file = path.into();
            assert!(validate_host(&h).is_err());
        }
    }

    #[test]
    #[cfg(unix)]
    #[ignore = "Run scripts/transport-smoke.mjs with a disposable local sshd"]
    fn reconnect_live_last_gateway_channel_reaps_before_reopening() {
        let (directory, host, key) = jumpserver_transport_tests::fixture();
        let gateways = crate::jumpserver::Gateways::default();
        for _ in 0..3 {
            let (lease, created) = gateways.reserve(key.clone(), "same-pane").unwrap();
            assert!(created);
            let gateway = lease.gateway.clone();
            let control_path = gateway.control_path();
            let worker =
                jumpserver_transport_tests::start_gateway(gateway.clone(), &host, &directory);
            gateway.wait_ready(lease.id()).unwrap();
            let mut command = CommandBuilder::new("ssh");
            command.env("PATH", ssh_runtime::directory().unwrap());
            command.env("TERM", "xterm-256color");
            command.args(gateway.channel_args().unwrap());
            let mut pty = StartupPty::spawn("", command);
            *pty.session.gateway.lock().unwrap() = Some(lease);
            pty.write(b"stty -echo; printf '%s%s' TERMFARO_ CONNECTED\r")
                .unwrap();
            pty.read_until(b"TERMFARO_CONNECTED");
            let _events = pty.stream_with_idle_timeout(None);
            gateway.check().unwrap();
            pty.session.close().unwrap();
            assert!(!control_path.exists());
            worker.join().unwrap().unwrap();
        }
    }

    #[test]
    #[cfg(unix)]
    #[ignore = "Run scripts/transport-smoke.mjs with a disposable local sshd"]
    fn loopback_ssh_scp_roundtrip() {
        let directory = std::path::PathBuf::from(
            std::env::var_os("TERMFARO_TEST_FIXTURE").expect("Use scripts/transport-smoke.mjs"),
        );
        let mut h = host();
        h.hostname = "127.0.0.1".into();
        h.port = std::env::var("TERMFARO_TEST_PORT")
            .unwrap()
            .parse()
            .unwrap();
        h.username = std::env::var("TERMFARO_TEST_USER").unwrap();
        h.identity_file = directory.join("client_key").to_str().unwrap().into();
        let run = |request: SessionRequest, remote_command: Option<&str>| {
            let spec = command_spec(&request).unwrap().unwrap();
            use std::os::unix::process::CommandExt;
            let mut command =
                std::process::Command::new(ssh_runtime::program(spec.program).unwrap());
            command.arg0(spec.program);
            command.env("PATH", ssh_runtime::directory().unwrap());
            command.args([
                "-o",
                &format!(
                    "UserKnownHostsFile=\"{}\"",
                    directory
                        .join("known_hosts")
                        .to_str()
                        .unwrap()
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"")
                ),
                "-o",
                "GlobalKnownHostsFile=none",
                "-o",
                "IdentityAgent=none",
                "-o",
                "BatchMode=yes",
            ]);
            command.args(spec.args);
            if let Some(remote_command) = remote_command {
                command.arg(remote_command);
            }
            let result = command.stdin(std::process::Stdio::null()).output().unwrap();
            assert!(
                result.status.success(),
                "transport failed: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            result.stdout
        };
        let output = run(
            SessionRequest::Ssh { host: h.clone() },
            Some("printf termfaro-loopback-ssh"),
        );
        assert_eq!(String::from_utf8(output).unwrap(), "termfaro-loopback-ssh");
        // A plain SSH host can serve a menu. Use a fresh PTY on reconnect and
        // require a response generated by the remote shell, not terminal echo.
        for target in ["101", "202"] {
            let spec = command_spec(&SessionRequest::Ssh { host: h.clone() })
                .unwrap()
                .unwrap();
            assert!(spec.args.contains(&"ControlMaster=no".into()));
            assert!(spec.args.contains(&"ControlPath=none".into()));
            let mut command = CommandBuilder::new(spec.program);
            command.env("PATH", ssh_runtime::directory().unwrap());
            command.env("TERM", "xterm-256color");
            command.args([
                "-o",
                "BatchMode=yes",
                "-o",
                "IdentityAgent=none",
                "-o",
                "GlobalKnownHostsFile=none",
                "-o",
                &format!(
                    "UserKnownHostsFile={}",
                    config_value(directory.join("known_hosts").to_str().unwrap())
                ),
            ]);
            command.args(spec.args);
            command.arg("stty -echo; printf 'TARGET_ID>'; IFS= read -r id; printf 'CONNECTED[%s]' \"$id\"; IFS= read -r line; printf 'REPLY[%s]' \"$line\"; exec cat");
            let mut pty = StartupPty::spawn("", command);
            pty.read_until(b"TARGET_ID>");
            pty.write(format!("{target}\r").as_bytes()).unwrap();
            pty.read_until(format!("CONNECTED[{target}]").as_bytes());
            pty.write(b"hello\r").unwrap();
            pty.read_until(b"REPLY[hello]");
            pty.session.close().unwrap();
            assert!(pty
                .session
                .child
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .try_wait()
                .unwrap()
                .is_some());
        }
        let payload: Vec<u8> = (0..65536).map(|index| (index % 251) as u8).collect();
        let source = directory.join("source [raw]*? 'quote' $(printf local).bin");
        let remote = directory.join("remote [draft]*? 'quote' $(printf injected).bin");
        let downloaded = directory.join("downloaded.bin");
        std::fs::write(&source, &payload).unwrap();
        run(
            SessionRequest::Scp {
                host: h.clone(),
                local_path: source.to_str().unwrap().into(),
                remote_path: remote.to_str().unwrap().into(),
                direction: TransferDirection::Upload,
                recursive: false,
            },
            None,
        );
        assert_eq!(std::fs::read(&remote).unwrap(), payload);
        run(
            SessionRequest::Scp {
                host: h,
                local_path: downloaded.to_str().unwrap().into(),
                remote_path: remote.to_str().unwrap().into(),
                direction: TransferDirection::Download,
                recursive: false,
            },
            None,
        );
        assert_eq!(std::fs::read(downloaded).unwrap(), payload);
        assert_eq!(
            std::fs::read_dir(&directory)
                .unwrap()
                .filter(|entry| entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("remote "))
                .count(),
            1
        );
    }

    #[test]
    #[cfg(unix)]
    fn real_pty_outputs_utf8_and_reaps_process() {
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "printf 'termfaro-终端'; exit 7"]);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let mut output = Vec::new();
        let mut buffer = [0u8; 128];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => output.extend_from_slice(&buffer[..n]),
                Err(error) if error.raw_os_error() == Some(5) => break,
                Err(error) => panic!("{error}"),
            }
        }
        assert_eq!(String::from_utf8(output).unwrap(), "termfaro-终端");
        assert_eq!(child.wait().unwrap().exit_code(), 7);
    }

    #[test]
    #[cfg(unix)]
    fn rapid_pty_input_preserves_every_byte_across_output_backpressure() {
        use std::time::{Duration, Instant};

        struct Workers {
            session: Arc<Session>,
            reader: Option<std::thread::JoinHandle<()>>,
            writer: Option<std::thread::JoinHandle<Result<(), String>>>,
        }
        impl Drop for Workers {
            fn drop(&mut self) {
                if let Err(error) = self.session.close() {
                    eprintln!("Rapid-input fixture cleanup failed: {error}");
                }
                if let Some(writer) = self.writer.take() {
                    match writer.join() {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => eprintln!("Rapid-input fixture writer stopped: {error}"),
                        Err(error) => eprintln!("Rapid-input fixture writer panicked: {error:?}"),
                    }
                }
                if let Some(reader) = self.reader.take() {
                    if let Err(error) = reader.join() {
                        eprintln!("Rapid-input fixture reader panicked: {error:?}");
                    }
                }
            }
        }

        let payload = "az09_漢字🙂\r\n".repeat(20_000);
        assert!(payload.len() > MAX_PENDING_OUTPUT);
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let fd = pair.master.as_raw_fd().unwrap();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        assert!(flags >= 0);
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
            0
        );
        let reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let home = tempfile::tempdir().unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.env_clear();
        command.env("HOME", home.path());
        command.env("PATH", "/usr/bin:/bin");
        command.env("TERM", "xterm-256color");
        command.cwd(home.path());
        command.args([
            "-c",
            &format!(
                "stty raw -echo; printf TERMFARO_READY; exec dd bs=1 count={} 2>/dev/null",
                payload.len()
            ),
        ]);
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let session = Arc::new(Session {
            events: TerminalEvents::silent(),
            log: None,
            local: true,
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            child: Mutex::new(Some(child)),
            flow: Mutex::new(OutputFlow::default()),
            available: Condvar::new(),
            auth: None,
            idle: None,
            ssh_startup: Arc::new(SshStartupInput::default()),
            private_key_file: Mutex::new(None),
            user_config: Mutex::new(None),
            #[cfg(unix)]
            gateway: Mutex::new(None),
        });
        let (sender, events) = std::sync::mpsc::channel();
        let channel = Channel::<TerminalEvent>::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                panic!("Expected terminal JSON");
            };
            sender
                .send(serde_json::from_str::<serde_json::Value>(&body).unwrap())
                .map_err(|error| std::io::Error::other(error.to_string()).into())
        });
        let reader_session = session.clone();
        let mut workers = Workers {
            session: session.clone(),
            reader: Some(std::thread::spawn(move || {
                stream_process(reader, &reader_session, &TerminalEvents::testing(channel))
            })),
            writer: None,
        };
        let acknowledge = |bytes| {
            let mut flow = session.flow.lock().unwrap();
            assert!(bytes <= flow.pending);
            flow.pending -= bytes;
            session.available.notify_one();
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        let next_event = || {
            events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("Rapid-input PTY fixture timed out")
        };
        let mut ready = Vec::new();
        while ready.len() < b"TERMFARO_READY".len() {
            let event = next_event();
            assert_eq!(event["type"], "output", "{event}");
            let bytes: Vec<u8> = serde_json::from_value(event["data"].clone()).unwrap();
            acknowledge(bytes.len());
            ready.extend(bytes);
        }
        assert_eq!(ready, b"TERMFARO_READY");

        let writer_session = session.clone();
        let input = payload.clone();
        workers.writer = Some(std::thread::spawn(move || {
            let mut encoded = [0; 4];
            for character in input.chars() {
                let mut writer = writer_session
                    .writer
                    .lock()
                    .map_err(|error| error.to_string())?;
                write_input(
                    &writer_session,
                    writer.as_mut().ok_or("Session has ended")?.as_mut(),
                    character.encode_utf8(&mut encoded).as_bytes(),
                )?;
            }
            Ok(())
        }));
        let mut output = Vec::with_capacity(payload.len());
        let mut held_bytes = 0;
        let mut released = false;
        let mut maximum_pending = 0;
        loop {
            let event = next_event();
            if event["type"] == "exit" {
                assert_eq!(event["code"], 0, "{event}");
                break;
            }
            assert_eq!(event["type"], "output", "{event}");
            let bytes: Vec<u8> = serde_json::from_value(event["data"].clone()).unwrap();
            let pending = session.flow.lock().unwrap().pending;
            assert!(pending <= MAX_PENDING_OUTPUT);
            maximum_pending = maximum_pending.max(pending);
            output.extend_from_slice(&bytes);
            if released {
                acknowledge(bytes.len());
            } else {
                held_bytes += bytes.len();
                // Hold ACKs until the reader reaches within one read of its real 256 KiB bound.
                if held_bytes >= MAX_PENDING_OUTPUT - 8192 {
                    acknowledge(held_bytes);
                    held_bytes = 0;
                    released = true;
                }
            }
        }
        assert!(released);
        assert!(maximum_pending >= MAX_PENDING_OUTPUT - 8192);
        assert_eq!(output, payload.as_bytes());
        workers.writer.take().unwrap().join().unwrap().unwrap();
        workers.reader.take().unwrap().join().unwrap();
        assert!(session.child.lock().unwrap().is_none());
    }

    #[test]
    fn local_profile_keeps_legacy_request_and_rejects_unavailable_working_directories() {
        let legacy: SessionRequest = serde_json::from_str(r#"{"kind":"local"}"#).unwrap();
        assert!(matches!(legacy, SessionRequest::Local { profile: None }));
        let temporary = tempfile::tempdir().unwrap();
        let home = temporary.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let mut profile = LocalTerminal {
            id: "local-one".into(),
            name: "Project".into(),
            group: String::new(),
            working_directory: String::new(),
            startup_command: "printf 'unchanged'\r\nprintf '\tvalue'".into(),
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: None,
        };
        assert_eq!(
            local_command(Some(&profile), &home).unwrap().get_cwd(),
            Some(&home.as_os_str().to_owned())
        );
        assert_eq!(
            local_command(None, &home).unwrap().get_cwd(),
            Some(&home.as_os_str().to_owned())
        );
        for path in [
            temporary.path().join("missing"),
            temporary.path().join("file"),
        ] {
            if path.ends_with("file") {
                std::fs::write(&path, b"preserved").unwrap();
            }
            profile.working_directory = path.to_str().unwrap().into();
            assert!(local_command(Some(&profile), &home).is_err());
        }
        profile.working_directory = "relative/path".into();
        assert!(local_command(Some(&profile), &home).is_err());
        assert_eq!(
            std::fs::read(temporary.path().join("file")).unwrap(),
            b"preserved"
        );
        assert!(!temporary.path().join("missing").exists());
        assert_eq!(
            profile.startup_command,
            "printf 'unchanged'\r\nprintf '\tvalue'"
        );
    }

    #[test]
    fn local_profile_expands_home_shorthand_without_rewriting_or_evaluating_paths() {
        let temporary = tempfile::tempdir().unwrap();
        let home = temporary.path().join("fixture home");
        let project = home.join("AiApp").join("项目 dir # $(literal)");
        let literal_variable = home.join("$HOME");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir(&literal_variable).unwrap();
        std::fs::write(home.join("file"), b"preserved").unwrap();
        let mut profile = LocalTerminal {
            id: "local-home".into(),
            name: "Project".into(),
            group: String::new(),
            working_directory: String::new(),
            startup_command: "printf 'unchanged'\r\n".into(),
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: None,
        };
        for (path, expected) in [
            ("", &home),
            ("~", &home),
            ("~/", &home),
            ("~/AiApp/项目 dir # $(literal)", &project),
            ("~//AiApp/项目 dir # $(literal)", &project),
            ("~/$HOME", &literal_variable),
        ] {
            profile.working_directory = path.into();
            let original = serde_json::to_vec(&profile).unwrap();
            assert_eq!(
                local_command(Some(&profile), &home)
                    .unwrap()
                    .get_cwd()
                    .map(Path::new),
                Some(expected.as_path()),
                "{path}"
            );
            assert_eq!(serde_json::to_vec(&profile).unwrap(), original);
        }
        for path in ["~/missing", "~/file", "~other/AiApp", "$HOME/AiApp"] {
            profile.working_directory = path.into();
            assert!(local_command(Some(&profile), &home).is_err(), "{path}");
        }
        #[cfg(windows)]
        {
            profile.working_directory = r"~\AiApp\项目 dir # $(literal)".into();
            assert_eq!(
                local_command(Some(&profile), &home).unwrap().get_cwd(),
                Some(&project.as_os_str().to_owned())
            );
            for path in ["~/C:/outside", "~/C:outside", r"~\C:\outside"] {
                profile.working_directory = path.into();
                assert!(local_command(Some(&profile), &home).is_err(), "{path}");
            }
        }
        assert!(!home.join("missing").exists());
        assert_eq!(std::fs::read(home.join("file")).unwrap(), b"preserved");
    }

    #[test]
    #[cfg(unix)]
    fn configured_local_pty_queues_startup_after_slow_shell_init_and_remains_interactive() {
        use std::time::{Duration, Instant};
        struct CloseSession(Arc<Session>);
        impl Drop for CloseSession {
            fn drop(&mut self) {
                self.0.close().unwrap();
            }
        }
        for shell in ["/bin/zsh", "/bin/bash"] {
            if !Path::new(shell).is_file() {
                continue;
            }
            let temporary = tempfile::tempdir().unwrap();
            let home = temporary.path().join("fixture home");
            let directory = home.join("AiApp").join("project dir $(literal)");
            std::fs::create_dir(&home).unwrap();
            std::fs::create_dir_all(&directory).unwrap();
            let init = "/bin/sleep 0.2\nPS1='termfaro-test> '\n";
            std::fs::write(home.join(".zshrc"), init).unwrap();
            std::fs::write(home.join(".bash_profile"), init).unwrap();
            let profile = LocalTerminal {
                id: "local-profile".into(),
                name: "Local project".into(),
                group: "development".into(),
                working_directory: "~/AiApp/project dir $(literal)".into(),
                startup_command: "TERMFARO_LOCAL_VALUE='retained 终端'\r\npwd > startup-path\nprintf '%s' \"$TERMFARO_LOCAL_VALUE\" > startup-value\nprintf 'done' > startup-ready".into(),
                favorite: false,
                created_at: None,
                last_used_at: None,
                theme: Some(storage::AppTheme::Nord),
            };
            let original = serde_json::to_vec(&profile).unwrap();
            let mut command = local_command(Some(&profile), &home).unwrap();
            command.env("SHELL", shell);
            command.env("HOME", &home);
            command.env("ZDOTDIR", &home);
            command.env("TERM", "xterm-256color");
            let pair = native_pty_system().openpty(PtySize::default()).unwrap();
            let fd = pair.master.as_raw_fd().unwrap();
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            assert!(flags >= 0);
            assert_eq!(
                unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
                0
            );
            let reader = pair.master.try_clone_reader().unwrap();
            let writer = pair.master.take_writer().unwrap();
            let child = pair.slave.spawn_command(command).unwrap();
            drop(pair.slave);
            let session = Arc::new(Session {
                events: TerminalEvents::silent(),
                log: None,
                local: true,
                master: Mutex::new(Some(pair.master)),
                writer: Mutex::new(Some(writer)),
                child: Mutex::new(Some(child)),
                flow: Mutex::new(OutputFlow::default()),
                available: Condvar::new(),
                auth: None,
                idle: None,
                ssh_startup: Arc::new(SshStartupInput::default()),
                private_key_file: Mutex::new(None),
                user_config: Mutex::new(None),
                #[cfg(unix)]
                gateway: Mutex::new(None),
            });
            let cleanup = CloseSession(session.clone());
            let (sender, events) = std::sync::mpsc::channel();
            let channel = Channel::<TerminalEvent>::new(move |body| {
                let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                    panic!("Expected terminal JSON");
                };
                sender
                    .send(serde_json::from_str::<serde_json::Value>(&body).unwrap())
                    .map_err(|error| std::io::Error::other(error.to_string()).into())
            });
            let reader_session = session.clone();
            let reader_events = channel.clone();
            let reader_worker = std::thread::spawn(move || {
                stream_process(
                    reader,
                    &reader_session,
                    &TerminalEvents::testing(reader_events),
                )
            });
            start_local_commands(
                session.clone(),
                startup_input(&profile.startup_command),
                TerminalEvents::testing(channel),
            )
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !directory.join("startup-ready").exists() {
                assert!(
                    Instant::now() < deadline,
                    "{shell} did not execute queued startup commands"
                );
                if let Ok(event) = events.recv_timeout(Duration::from_millis(100)) {
                    assert_ne!(event["type"], "error", "{event}");
                }
            }
            assert_eq!(
                std::fs::read_to_string(directory.join("startup-value")).unwrap(),
                "retained 终端"
            );
            assert_eq!(
                Path::new(&session.working_directory().unwrap()),
                directory.canonicalize().unwrap()
            );
            let observed = std::fs::read_to_string(directory.join("startup-path")).unwrap();
            assert_eq!(
                std::fs::canonicalize(observed.trim_end()).unwrap(),
                directory.canonicalize().unwrap()
            );
            let next_directory = directory.join("next location");
            std::fs::create_dir(&next_directory).unwrap();
            {
                let mut writer = session.writer.lock().unwrap();
                write_input(
                    &session,
                    writer.as_mut().unwrap().as_mut(),
                    b"cd 'next location'\rprintf ready > cwd-ready\r",
                )
                .unwrap();
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while !next_directory.join("cwd-ready").exists() {
                assert!(
                    Instant::now() < deadline,
                    "{shell} did not change directory"
                );
                if let Ok(event) = events.recv_timeout(Duration::from_millis(100)) {
                    assert_ne!(event["type"], "error", "{event}");
                }
            }
            assert_eq!(
                Path::new(&session.working_directory().unwrap()),
                next_directory.canonicalize().unwrap()
            );
            {
                let mut writer = session.writer.lock().unwrap();
                write_input(
                    &session,
                    writer.as_mut().unwrap().as_mut(),
                    b"printf '%s' \"$TERMFARO_LOCAL_VALUE\" > after-startup\rexit 7\r",
                )
                .unwrap();
            }
            loop {
                let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
                assert_ne!(event["type"], "error", "{event}");
                if event["type"] == "exit" {
                    assert_eq!(event["code"], 7);
                    break;
                }
            }
            reader_worker.join().unwrap();
            assert_eq!(
                std::fs::read_to_string(next_directory.join("after-startup")).unwrap(),
                "retained 终端"
            );
            assert_eq!(serde_json::to_vec(&profile).unwrap(), original);
            assert!(session.child.lock().unwrap().is_none());
            assert!(session.working_directory().is_err());
            drop(cleanup);
            assert!(session.writer.lock().unwrap().is_none());
        }
    }

    #[test]
    #[cfg(unix)]
    fn closing_pty_stops_hup_ignoring_processes_and_reader() {
        let private_key_file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let private_key_path = private_key_file.to_path_buf();
        let user_config = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let user_config_path = user_config.to_path_buf();
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let fd = pair.master.as_raw_fd().unwrap();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        assert!(flags >= 0);
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
            0
        );
        let reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "trap '' HUP; sleep 5 & printf ready; wait"]);
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let session = Arc::new(Session {
            events: TerminalEvents::silent(),
            log: None,
            local: true,
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            child: Mutex::new(Some(child)),
            flow: Mutex::new(OutputFlow::default()),
            available: Condvar::new(),
            auth: None,
            idle: None,
            ssh_startup: Arc::new(SshStartupInput::default()),
            private_key_file: Mutex::new(Some(private_key_file)),
            user_config: Mutex::new(Some(user_config)),
            #[cfg(unix)]
            gateway: Mutex::new(None),
        });
        let (sender, receiver) = std::sync::mpsc::channel();
        let channel = Channel::<TerminalEvent>::new(move |message| {
            sender.send(message).unwrap();
            Ok(())
        });
        let worker_session = session.clone();
        let worker = std::thread::spawn(move || {
            stream_process(reader, &worker_session, &TerminalEvents::testing(channel))
        });
        let first = receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let tauri::ipc::InvokeResponseBody::Json(first) = first else {
            panic!("Expected JSON terminal event");
        };
        let event: serde_json::Value = serde_json::from_str(&first).unwrap();
        assert_eq!(event["type"], "output", "first terminal event: {first}");
        assert!(private_key_path.exists());
        assert!(user_config_path.exists());
        session.close().unwrap();
        assert!(!private_key_path.exists());
        assert!(!user_config_path.exists());
        let exit = receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let tauri::ipc::InvokeResponseBody::Json(exit) = exit else {
            panic!("Expected JSON terminal event");
        };
        let event: serde_json::Value = serde_json::from_str(&exit).unwrap();
        assert_eq!(event["type"], "exit");
        worker.join().unwrap();
        assert!(session.child.lock().unwrap().is_none());
        assert!(session.master.lock().unwrap().is_none());
        assert!(session.writer.lock().unwrap().is_none());
    }

    #[test]
    #[cfg(unix)]
    fn ended_pty_removes_private_key_while_session_is_still_retained() {
        let private_key_file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let private_key_path = private_key_file.to_path_buf();
        let user_config = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let user_config_path = user_config.to_path_buf();
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "printf done; exit 7"]);
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let session = Session {
            events: TerminalEvents::silent(),
            log: None,
            local: false,
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            child: Mutex::new(Some(child)),
            flow: Mutex::new(OutputFlow::default()),
            available: Condvar::new(),
            auth: None,
            idle: None,
            ssh_startup: Arc::new(SshStartupInput::default()),
            private_key_file: Mutex::new(Some(private_key_file)),
            user_config: Mutex::new(Some(user_config)),
            #[cfg(unix)]
            gateway: Mutex::new(None),
        };
        let channel = Channel::<TerminalEvent>::new(|_| Ok(()));
        assert_eq!(
            session.working_directory().unwrap_err(),
            "只能读取本地终端的工作目录。"
        );
        stream_process(reader, &session, &TerminalEvents::testing(channel));
        assert!(!private_key_path.exists());
        assert!(!user_config_path.exists());
        assert!(session.private_key_file.lock().unwrap().is_none());
        assert!(session.child.lock().unwrap().is_none());
    }
}
