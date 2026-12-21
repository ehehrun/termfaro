use crate::{askpass::AuthBridge, ssh_runtime, terminal};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    os::unix::{ffi::OsStrExt, fs::FileTypeExt, fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Condvar, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};

const AUTH_TIMEOUT: Duration = Duration::from_secs(180);
const CHECK_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_DIAGNOSTIC: usize = 8192;
static GATEWAYS: OnceLock<Gateways> = OnceLock::new();

pub(crate) fn pool() -> &'static Gateways {
    GATEWAYS.get_or_init(Gateways::default)
}

pub(crate) fn invalidate_directory(directory: &Path) -> Result<(), String> {
    match GATEWAYS.get() {
        Some(gateways) => gateways.invalidate_directory(directory),
        None => Ok(()),
    }
}

pub(crate) fn close_all() -> Result<(), String> {
    match GATEWAYS.get() {
        Some(gateways) => gateways.close_all(),
        None => Ok(()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct GatewayKey {
    pub directory: PathBuf,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub credential_id: Option<String>,
    pub identity_digest: [u8; 32],
    pub proxy_jump: String,
    pub trust_args: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Gateways {
    entries: Mutex<HashMap<GatewayKey, Weak<Gateway>>>,
}

impl Gateways {
    pub fn reserve(&self, key: GatewayKey, id: &str) -> Result<(GatewayLease, bool), String> {
        let mut entries = self.entries.lock().map_err(|error| error.to_string())?;
        entries.retain(|_, gateway| gateway.strong_count() != 0);
        if let Some(gateway) = entries.get(&key).and_then(Weak::upgrade) {
            let mut state = gateway.state.lock().map_err(|error| error.to_string())?;
            if state.reusable && matches!(state.phase, Phase::Starting | Phase::Ready) {
                if !state.users.insert(id.to_owned()) {
                    return Err("JumpServer 会话已登记，不能重复打开同一通道。".into());
                }
                drop(state);
                return Ok((GatewayLease::new(gateway, id), false));
            }
        }
        let gateway = Arc::new(Gateway::new(id)?);
        entries.insert(key, Arc::downgrade(&gateway));
        Ok((GatewayLease::new(gateway, id), true))
    }

    pub fn invalidate_directory(&self, directory: &Path) -> Result<(), String> {
        let gateways = {
            let mut entries = self.entries.lock().map_err(|error| error.to_string())?;
            let gateways = entries
                .iter()
                .filter(|(key, _)| key.directory == directory)
                .filter_map(|(_, gateway)| gateway.upgrade())
                .collect::<Vec<_>>();
            entries.retain(|key, _| key.directory != directory);
            gateways
        };
        let mut errors = Vec::new();
        for gateway in gateways {
            let pending = {
                let mut state = gateway.state.lock().map_err(|error| error.to_string())?;
                state.reusable = false;
                matches!(state.phase, Phase::Starting)
            };
            if pending {
                if let Err(error) =
                    gateway.stop("数据目录已切换，JumpServer 网关认证已取消。", false)
                {
                    errors.push(error);
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }

    pub fn close_all(&self) -> Result<(), String> {
        let gateways = self
            .entries
            .lock()
            .map_err(|error| error.to_string())?
            .drain()
            .filter_map(|(_, gateway)| gateway.upgrade())
            .collect::<Vec<_>>();
        let mut errors = Vec::new();
        for gateway in gateways {
            if let Err(error) = gateway.stop("JumpServer 网关连接已关闭。", true) {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }
}

enum Phase {
    Starting,
    Ready,
    Failed(String),
    Closed,
}

struct GatewayState {
    phase: Phase,
    reusable: bool,
    users: HashSet<String>,
    started: bool,
    running: bool,
    pid: Option<i32>,
    termination_sent: bool,
    auth: Option<Arc<AuthBridge>>,
}

pub(crate) struct Gateway {
    owner: String,
    path: PathBuf,
    directory: Mutex<Option<tempfile::TempDir>>,
    state: Mutex<GatewayState>,
    available: Condvar,
}

pub(crate) struct GatewayLease {
    pub gateway: Arc<Gateway>,
    id: String,
    active: bool,
}

impl GatewayLease {
    fn new(gateway: Arc<Gateway>, id: &str) -> Self {
        Self {
            gateway,
            id: id.to_owned(),
            active: true,
        }
    }

    #[cfg(test)]
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn release(mut self) -> Result<(), String> {
        self.active = false;
        self.gateway.release_user(&self.id, true)
    }
}

impl Drop for GatewayLease {
    fn drop(&mut self) {
        if self.active {
            if let Err(error) = self.gateway.release_user(&self.id, false) {
                eprintln!("Termfaro JumpServer lease cleanup: {error}");
            }
        }
    }
}

impl Gateway {
    fn new(owner: &str) -> Result<Self, String> {
        let directory = tempfile::Builder::new()
            .prefix("j-")
            .tempdir_in(terminal::user_config_directory()?)
            .map_err(|error| format!("无法创建 JumpServer 网关临时目录：{error}"))?;
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
        let path = directory.path().join("s");
        if path.as_os_str().as_bytes().len() >= 104 {
            return Err("本机 SSH 运行目录过长，无法创建 JumpServer 网关复用通道。".into());
        }
        let gateway = Self {
            owner: owner.to_owned(),
            path,
            directory: Mutex::new(Some(directory)),
            state: Mutex::new(GatewayState {
                phase: Phase::Starting,
                reusable: true,
                users: HashSet::from([owner.to_owned()]),
                started: false,
                running: false,
                pid: None,
                termination_sent: false,
                auth: None,
            }),
            available: Condvar::new(),
        };
        gateway.control_option()?;
        Ok(gateway)
    }

    #[cfg(test)]
    pub fn control_path(&self) -> PathBuf {
        self.path.clone()
    }

    pub fn control_option(&self) -> Result<String, String> {
        let path = self
            .path
            .to_str()
            .ok_or("JumpServer 网关临时路径需要 UTF-8 编码。")?;
        if path.contains("${") {
            return Err("JumpServer 网关临时路径不能包含 OpenSSH 环境变量展开语法。".into());
        }
        Ok(format!("ControlPath={}", terminal::config_value(path)))
    }

    pub fn is_ready(&self) -> Result<bool, String> {
        Ok(matches!(
            self.state.lock().map_err(|error| error.to_string())?.phase,
            Phase::Ready
        ))
    }

    pub fn wait_ready(&self, id: &str) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        loop {
            if !state.users.contains(id) {
                return Err("当前 JumpServer 会话已取消。".into());
            }
            match &state.phase {
                Phase::Ready => return Ok(()),
                Phase::Failed(error) => return Err(error.clone()),
                Phase::Closed => return Err("JumpServer 网关连接已关闭。".into()),
                Phase::Starting => {
                    state = self
                        .available
                        .wait(state)
                        .map_err(|error| error.to_string())?;
                }
            }
        }
    }

    pub fn channel_args(&self) -> Result<Vec<String>, String> {
        if !self.is_ready()? {
            return Err("JumpServer 网关尚未完成认证或已断开。".into());
        }
        Ok(vec![
            "-F".into(),
            "/dev/null".into(),
            "-o".into(),
            self.control_option()?,
            "-o".into(),
            "ControlMaster=no".into(),
            "-o".into(),
            "BatchMode=yes".into(),
            "-o".into(),
            "ProxyCommand=false".into(),
            "-o".into(),
            "ForwardAgent=no".into(),
            "-o".into(),
            "PermitLocalCommand=no".into(),
            "-o".into(),
            "ClearAllForwardings=yes".into(),
            "-o".into(),
            "ConnectTimeout=1".into(),
            "-tt".into(),
            "--".into(),
            "termfaro-jumpserver.invalid".into(),
        ])
    }

    pub fn check(&self) -> Result<(), String> {
        if !self.is_ready()? {
            return Err("JumpServer 网关尚未完成认证或已断开。".into());
        }
        match self.control_check() {
            Ok(()) => Ok(()),
            Err(error) => {
                let failure = format!("JumpServer 网关复用失败：{error}");
                let mut state = self.state.lock().map_err(|error| error.to_string())?;
                state.reusable = false;
                if matches!(state.phase, Phase::Ready) {
                    state.phase = Phase::Failed(failure.clone());
                }
                self.available.notify_all();
                Err(failure)
            }
        }
    }

    fn control_check(&self) -> Result<(), String> {
        let mut child = Command::new(ssh_runtime::program("ssh")?)
            .env("PATH", ssh_runtime::directory()?)
            .env("SSH_ASKPASS_REQUIRE", "never")
            .args(["-F", "/dev/null", "-o", &self.control_option()?])
            .args([
                "-o",
                "ControlMaster=no",
                "-o",
                "BatchMode=yes",
                "-o",
                "ProxyCommand=false",
                "-o",
                "PermitLocalCommand=no",
                "-O",
                "check",
                "--",
                "termfaro-jumpserver.invalid",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| format!("无法检查 JumpServer 网关连接：{error}"))?;
        let deadline = Instant::now() + CHECK_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() {
                        return Ok(());
                    }
                    let mut diagnostic = Vec::new();
                    child
                        .stderr
                        .take()
                        .unwrap()
                        .take(MAX_DIAGNOSTIC as u64)
                        .read_to_end(&mut diagnostic)
                        .map_err(|error| error.to_string())?;
                    return Err(format!(
                        "网关控制通道检查失败（{status}）：{}",
                        String::from_utf8_lossy(&diagnostic).trim()
                    ));
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Ok(None) => {
                    terminate_group(child.id() as i32)?;
                    child.wait().map_err(|error| error.to_string())?;
                    return Err("JumpServer 网关控制通道检查超时。".into());
                }
                Err(error) => {
                    let cleanup = terminate_group(child.id() as i32)
                        .and_then(|()| child.wait().map(|_| ()).map_err(|error| error.to_string()));
                    return Err(match cleanup {
                        Ok(()) => error.to_string(),
                        Err(cleanup) => format!("{error}；{cleanup}"),
                    });
                }
            }
        }
    }

    pub fn run(
        self: Arc<Self>,
        mut command: Command,
        auth: Arc<AuthBridge>,
        key: Option<tempfile::TempPath>,
        config: tempfile::TempPath,
    ) -> Result<(), String> {
        {
            let mut state = self.state.lock().map_err(|error| error.to_string())?;
            if state.started || !matches!(state.phase, Phase::Starting) {
                return Err("JumpServer 网关启动已取消或已开始。".into());
            }
            state.started = true;
            state.running = true;
            state.auth = Some(auth.clone());
        }
        let result = self.run_process(&mut command, &auth);
        let mut errors = Vec::new();
        if let Err(error) = result {
            errors.push(error);
        }
        if let Err(error) = auth.cancel() {
            errors.push(error);
        }
        if let Some(key) = key {
            if let Err(error) = key.close() {
                errors.push(format!("无法删除 JumpServer 临时私钥：{error}"));
            }
        }
        if let Err(error) = config.close() {
            errors.push(format!("无法删除 JumpServer 临时用户配置：{error}"));
        }
        if let Err(error) = self.clean_directory() {
            errors.push(error);
        }
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        state.running = false;
        state.pid = None;
        state.auth.take();
        state.reusable = false;
        if !matches!(state.phase, Phase::Closed | Phase::Failed(_)) {
            state.phase = Phase::Failed(if errors.is_empty() {
                "JumpServer 网关连接已断开。".into()
            } else {
                errors.join("；")
            });
        }
        self.available.notify_all();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }

    fn run_process(&self, command: &mut Command, auth: &AuthBridge) -> Result<(), String> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| format!("无法启动 JumpServer 网关：{error}"))?;
        {
            let mut state = self.state.lock().map_err(|error| error.to_string())?;
            state.pid = Some(child.id() as i32);
            if !matches!(state.phase, Phase::Starting) {
                terminate_master(&mut state)?;
            }
        }
        let diagnostic = Arc::new(Mutex::new(Vec::new()));
        let stderr = child.stderr.take().unwrap();
        let reader_buffer = diagnostic.clone();
        let reader = std::thread::Builder::new()
            .name("termfaro-gateway-stderr".into())
            .spawn(move || read_diagnostic(stderr, &reader_buffer))
            .map_err(|error| error.to_string());
        let outcome = match &reader {
            Ok(_) => self.authenticate(&mut child, auth),
            Err(error) => Err(format!("无法读取 JumpServer 网关诊断：{error}")),
        };
        if outcome.is_err() {
            let mut state = self.state.lock().map_err(|error| error.to_string())?;
            terminate_master(&mut state)?;
        }
        let waited = self.wait_process(&mut child);
        let read_result = match reader {
            Ok(reader) => reader
                .join()
                .map_err(|_| "JumpServer 网关诊断线程异常结束。".to_owned())
                .and_then(|result| result),
            Err(error) => Err(error.to_string()),
        };
        let mut errors = Vec::new();
        if let Err(error) = outcome {
            errors.push(error);
        }
        match waited {
            Ok(status) => {
                let state = self.state.lock().map_err(|error| error.to_string())?;
                if !matches!(state.phase, Phase::Closed | Phase::Failed(_)) {
                    let diagnostic = diagnostic.lock().map_err(|error| error.to_string())?;
                    errors.push(format!(
                        "JumpServer 网关连接已断开（{status}）：{}",
                        String::from_utf8_lossy(&diagnostic).trim()
                    ));
                }
            }
            Err(error) => errors.push(error),
        }
        if let Err(error) = read_result {
            errors.push(error);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }

    fn authenticate(&self, child: &mut Child, auth: &AuthBridge) -> Result<(), String> {
        let deadline = Instant::now() + AUTH_TIMEOUT;
        loop {
            {
                let state = self.state.lock().map_err(|error| error.to_string())?;
                match &state.phase {
                    Phase::Failed(error) => return Err(error.clone()),
                    Phase::Closed => return Err("JumpServer 网关认证已取消。".into()),
                    Phase::Ready => return Err("JumpServer 网关认证状态重复。".into()),
                    Phase::Starting => {}
                }
                if observe_exit(child.id(), libc::WNOHANG)? {
                    return Err("JumpServer 网关在认证完成前退出。".into());
                }
            }
            if auth.is_cancelled() {
                return Err("JumpServer 网关认证已取消。".into());
            }
            match std::fs::symlink_metadata(&self.path) {
                Ok(metadata) if metadata.file_type().is_socket() => {
                    self.control_check()?;
                    let mut state = self.state.lock().map_err(|error| error.to_string())?;
                    if matches!(state.phase, Phase::Starting) && !auth.is_cancelled() {
                        state.phase = Phase::Ready;
                        self.available.notify_all();
                        return Ok(());
                    }
                    return Err("JumpServer 网关认证已取消。".into());
                }
                Ok(_) => return Err("JumpServer 网关控制路径不是本机 SSH 套接字。".into()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("无法读取 JumpServer 网关控制通道：{error}")),
            }
            if Instant::now() >= deadline {
                return Err("JumpServer 网关认证超时。".into());
            }
            let state = self.state.lock().map_err(|error| error.to_string())?;
            let _ = self
                .available
                .wait_timeout(state, Duration::from_millis(50))
                .map_err(|error| error.to_string())?;
        }
    }

    fn wait_process(&self, child: &mut Child) -> Result<ExitStatus, String> {
        observe_exit(child.id(), 0)?;
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        // stop() signals live groups; macOS reports EPERM for a zombie-only group.
        state.pid = None;
        child
            .wait()
            .map_err(|error| format!("无法回收 JumpServer 网关：{error}"))
    }

    fn clean_directory(&self) -> Result<(), String> {
        match self
            .directory
            .lock()
            .map_err(|error| error.to_string())?
            .take()
        {
            Some(directory) => directory
                .close()
                .map_err(|error| format!("无法删除 JumpServer 网关临时目录：{error}")),
            None => Ok(()),
        }
    }

    fn release_user(&self, id: &str, wait: bool) -> Result<(), String> {
        let (stop, never_started) = {
            let mut state = self.state.lock().map_err(|error| error.to_string())?;
            if !state.users.remove(id) {
                return Err("JumpServer 会话已释放。".into());
            }
            self.available.notify_all();
            let stop = state.users.is_empty()
                || (id == self.owner && matches!(state.phase, Phase::Starting));
            if state.users.is_empty() && !matches!(state.phase, Phase::Failed(_)) {
                state.phase = Phase::Closed;
            }
            (stop, !state.started)
        };
        if stop {
            self.stop("JumpServer 网关认证已取消。", wait)?;
            if never_started {
                self.clean_directory()?;
            }
        }
        Ok(())
    }

    pub(crate) fn stop(&self, message: &str, wait: bool) -> Result<(), String> {
        let auth = {
            let mut state = self.state.lock().map_err(|error| error.to_string())?;
            state.reusable = false;
            if !matches!(state.phase, Phase::Failed(_) | Phase::Closed) {
                state.phase = Phase::Failed(message.to_owned());
            }
            self.available.notify_all();
            terminate_master(&mut state)?;
            state.auth.clone()
        };
        let auth_result = match auth {
            Some(auth) => auth.cancel(),
            None => Ok(()),
        };
        if wait {
            let mut state = self.state.lock().map_err(|error| error.to_string())?;
            while state.running {
                state = self
                    .available
                    .wait(state)
                    .map_err(|error| error.to_string())?;
            }
        }
        auth_result
    }
}

fn terminate_master(state: &mut GatewayState) -> Result<(), String> {
    if let Some(pid) = state.pid {
        if !state.termination_sent {
            terminate_group(pid)?;
            state.termination_sent = true;
        }
    }
    Ok(())
}

fn terminate_group(pid: i32) -> Result<(), String> {
    if observe_exit(pid as u32, libc::WNOHANG)? {
        return Ok(());
    }
    if unsafe { libc::kill(-pid, libc::SIGKILL) } == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH)
        || (error.raw_os_error() == Some(libc::EPERM) && observe_exit(pid as u32, libc::WNOHANG)?)
    {
        // Darwin can observe a zombie-only group between the live check and killpg.
        Ok(())
    } else {
        Err(format!("无法停止 JumpServer 网关进程：{error}"))
    }
}

fn observe_exit(pid: u32, options: libc::c_int) -> Result<bool, String> {
    loop {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        // WNOWAIT keeps the PID reserved until reaping under the gateway state lock.
        if unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOWAIT | options,
            )
        } == 0
        {
            return Ok(unsafe { info.assume_init() }.si_signo != 0);
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(format!("无法等待 JumpServer 网关：{error}"));
        }
    }
}

fn read_diagnostic(
    mut stderr: std::process::ChildStderr,
    output: &Mutex<Vec<u8>>,
) -> Result<(), String> {
    let mut buffer = [0u8; 1024];
    loop {
        match stderr.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(length) => {
                let mut output = output.lock().map_err(|error| error.to_string())?;
                let retained = length.min(MAX_DIAGNOSTIC - output.len());
                output.extend_from_slice(&buffer[..retained]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("无法读取 JumpServer 网关诊断：{error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn key() -> GatewayKey {
        GatewayKey {
            directory: PathBuf::from("/same-space/data"),
            hostname: "gateway.example".into(),
            port: 2222,
            username: "actual-account".into(),
            credential_id: Some("password-id".into()),
            identity_digest: [3; 32],
            proxy_jump: String::new(),
            trust_args: vec!["separate-trust".into()],
        }
    }

    #[test]
    fn concurrent_reservations_share_one_pending_authentication_generation() {
        let pool = Arc::new(Gateways::default());
        let first = pool.reserve(key(), "first").unwrap();
        assert!(first.1);
        let expected = first.0.gateway.clone();
        let followers = (0..8)
            .map(|index| {
                let pool = pool.clone();
                std::thread::spawn(move || pool.reserve(key(), &format!("tab-{index}")))
            })
            .collect::<Vec<_>>();
        let followers = followers
            .into_iter()
            .map(|worker| worker.join().unwrap().unwrap())
            .collect::<Vec<_>>();
        for (lease, fresh) in &followers {
            assert!(!fresh);
            assert!(Arc::ptr_eq(&expected, &lease.gateway));
        }
        for (lease, _) in followers {
            lease.release().unwrap();
        }
        assert!(pool
            .reserve(key(), "still-same-round")
            .is_ok_and(|(lease, fresh)| {
                drop(lease);
                !fresh
            }));
        let path = expected.control_path();
        first.0.release().unwrap();
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn cancellation_wakes_only_the_waiter_until_the_authentication_owner_cancels() {
        let pool = Gateways::default();
        let (owner, _) = pool.reserve(key(), "owner").unwrap();
        let (waiter, _) = pool.reserve(key(), "waiter").unwrap();
        let waiting = waiter.gateway.clone();
        let (send, receive) = mpsc::channel();
        let worker = std::thread::spawn(move || send.send(waiting.wait_ready("waiter")).unwrap());
        waiter.release().unwrap();
        assert!(receive
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap_err()
            .contains("取消"));
        worker.join().unwrap();
        let (other, fresh) = pool.reserve(key(), "other").unwrap();
        assert!(!fresh);
        let waiting = other.gateway.clone();
        let worker = std::thread::spawn(move || waiting.wait_ready("other"));
        owner.release().unwrap();
        let error = worker.join().unwrap().unwrap_err();
        assert!(error.contains("取消"), "{error}");
        other.release().unwrap();
        let (new_round, fresh) = pool.reserve(key(), "new-round").unwrap();
        assert!(fresh);
        new_round.release().unwrap();
    }

    #[test]
    fn accounts_credentials_proxy_trust_and_directories_never_share_a_generation() {
        let pool = Gateways::default();
        let (original, _) = pool.reserve(key(), "original").unwrap();
        let mut variants = Vec::new();
        let mut changed = key();
        changed.directory = "/other-space/data".into();
        variants.push(changed);
        let mut changed = key();
        changed.hostname = "other.example".into();
        variants.push(changed);
        let mut changed = key();
        changed.port = 22;
        variants.push(changed);
        let mut changed = key();
        changed.username = "other-account".into();
        variants.push(changed);
        let mut changed = key();
        changed.credential_id = Some("other-credential".into());
        variants.push(changed);
        let mut changed = key();
        changed.identity_digest = [4; 32];
        variants.push(changed);
        let mut changed = key();
        changed.proxy_jump = "proxy".into();
        variants.push(changed);
        let mut changed = key();
        changed.trust_args = vec!["other-trust".into()];
        variants.push(changed);
        for (index, changed) in variants.into_iter().enumerate() {
            let (lease, fresh) = pool.reserve(changed, &format!("other-{index}")).unwrap();
            assert!(fresh);
            assert!(!Arc::ptr_eq(&original.gateway, &lease.gateway));
            lease.release().unwrap();
        }
        original.release().unwrap();
    }

    #[test]
    fn directory_switch_cancels_pending_round_and_cannot_rejoin_it_after_return() {
        let pool = Gateways::default();
        let (owner, _) = pool.reserve(key(), "owner").unwrap();
        let (waiter, _) = pool.reserve(key(), "waiter").unwrap();
        pool.invalidate_directory(&key().directory).unwrap();
        assert!(waiter
            .gateway
            .wait_ready(waiter.id())
            .unwrap_err()
            .contains("数据目录"));
        let (new_round, fresh) = pool.reserve(key(), "after-return").unwrap();
        assert!(fresh);
        assert!(!Arc::ptr_eq(&owner.gateway, &new_round.gateway));
        owner.release().unwrap();
        waiter.release().unwrap();
        new_round.release().unwrap();
    }

    #[test]
    fn actual_master_spawn_failure_ends_waiters_and_removes_temporary_files() {
        let pool = Gateways::default();
        let (owner, _) = pool.reserve(key(), "owner").unwrap();
        let (waiter, _) = pool.reserve(key(), "waiter").unwrap();
        let path = owner.gateway.control_path();
        let config = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let key = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let config_path = config.to_path_buf();
        let key_path = key.to_path_buf();
        let auth =
            Arc::new(AuthBridge::start(|_| Err("Unexpected authentication".into())).unwrap());
        let result = owner.gateway.clone().run(
            Command::new("/termfaro-test-no-such-ssh"),
            auth.clone(),
            Some(key),
            config,
        );
        assert!(result.unwrap_err().contains("无法启动"));
        assert!(waiter
            .gateway
            .wait_ready(waiter.id())
            .unwrap_err()
            .contains("无法启动"));
        assert!(auth.is_cancelled());
        assert!(!path.parent().unwrap().exists());
        assert!(!config_path.exists());
        assert!(!key_path.exists());
        owner.release().unwrap();
        waiter.release().unwrap();
    }

    #[test]
    fn an_exited_owned_child_is_reaped_without_signalling_its_zombie_group() {
        let pool = Gateways::default();
        let (lease, _) = pool.reserve(key(), "owner").unwrap();
        let mut child = Command::new("/usr/bin/true")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        lease.gateway.state.lock().unwrap().pid = Some(pid);
        assert!(lease.gateway.wait_process(&mut child).unwrap().success());
        let mut status = 0;
        assert_eq!(
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) },
            -1
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
        lease.release().unwrap();
    }

    #[test]
    fn last_pending_lease_terminates_and_reaps_a_real_live_process_group() {
        let pool = Gateways::default();
        let (lease, _) = pool.reserve(key(), "owner").unwrap();
        let gateway = lease.gateway.clone();
        let path = gateway.control_path();
        let auth =
            Arc::new(AuthBridge::start(|_| Err("Unexpected authentication".into())).unwrap());
        let config = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let worker_gateway = gateway.clone();
        let worker = std::thread::spawn(move || {
            let mut command = Command::new("/bin/sleep");
            command.arg("60");
            worker_gateway.run(command, auth, None, config)
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        let pid = loop {
            if let Some(pid) = gateway.state.lock().unwrap().pid {
                break pid;
            }
            assert!(
                Instant::now() < deadline,
                "The actual test child did not start"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
        lease.release().unwrap();
        let error = worker.join().unwrap().unwrap_err();
        assert!(error.contains("取消"), "{error}");
        let mut status = 0;
        assert_eq!(
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) },
            -1
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
        assert!(!path.parent().unwrap().exists());
    }
}
