use crate::{
    askpass::{AuthBridge, AuthKind, AuthPrompt},
    credentials, health_collect,
    models::{HealthScanChecks, HealthScanTask, Host},
    ssh_runtime, storage, terminal,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Condvar, LazyLock, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{ipc::Channel, AppHandle, State};
use tokio_util::sync::CancellationToken;

const MAX_CHECKS: usize = 4096;
const AUTH_TIMEOUT: Duration = Duration::from_secs(180);
const COLLECT_TIMEOUT: Duration = Duration::from_secs(45);
const MAX_STDERR: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthCheckKind {
    Cpu,
    Memory,
    Disk,
    Docker,
    Nginx,
    Port,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthCheckStatus {
    Normal,
    Warning,
    Critical,
    Unknown,
    Unsupported,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthCheckResult {
    pub kind: HealthCheckKind,
    pub name: String,
    pub status: HealthCheckStatus,
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub detail: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthDockerSample {
    pub id: String,
    pub name: String,
    pub restart_count: u32,
    pub observed_at: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthHostStatus {
    Queued,
    Authenticating,
    Scanning,
    Completed,
    Failed,
    Cancelled,
    Unsupported,
}
impl HealthHostStatus {
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Authenticating | Self::Scanning)
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthScanHostResult {
    pub host_id: String,
    pub name: String,
    pub hostname: String,
    pub port: u16,
    pub credential_name: Option<String>,
    pub started_at: Option<u64>,
    pub ended_at: Option<u64>,
    pub status: HealthHostStatus,
    pub checks: Vec<HealthCheckResult>,
    pub docker: Vec<HealthDockerSample>,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthRunStatus {
    Running,
    Completed,
    Cancelled,
    Interrupted,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthScanRun {
    pub id: String,
    pub task_id: String,
    pub task_name: String,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub status: HealthRunStatus,
    pub hosts: Vec<HealthScanHostResult>,
}
impl HealthScanRun {
    pub fn validate(&self) -> Result<(), String> {
        let timestamp = |value: u64| value <= 8_640_000_000_000_000;
        if self.id.is_empty()
            || self.id.len() > 128
            || self.task_id.is_empty()
            || self.task_id.len() > 128
            || self.task_name.is_empty()
            || self.task_name.len() > 160
            || !timestamp(self.started_at)
            || self.ended_at.is_some_and(|value| !timestamp(value))
            || self.hosts.is_empty()
            || self.hosts.len() > 1000
        {
            return Err("健康扫描记录的标识、时间或主机数量无效。".into());
        }
        if (self.status == HealthRunStatus::Running && self.ended_at.is_some())
            || (matches!(
                self.status,
                HealthRunStatus::Completed | HealthRunStatus::Cancelled
            ) && self.ended_at.is_none())
            || (self.status == HealthRunStatus::Interrupted && self.ended_at.is_some())
        {
            return Err("健康扫描记录状态与结束时间不一致。".into());
        }
        let mut hosts = HashSet::new();
        for host in &self.hosts {
            if host.host_id.is_empty()
                || host.host_id.len() > 128
                || !hosts.insert(&host.host_id)
                || host.name.is_empty()
                || host.name.len() > 160
                || host.hostname.len() > 253
                || host
                    .credential_name
                    .as_ref()
                    .is_some_and(|value| value.is_empty() || value.len() > 160)
                || host
                    .error
                    .as_ref()
                    .is_some_and(|value| value.len() > MAX_STDERR)
                || host.started_at.is_some_and(|value| !timestamp(value))
                || host.ended_at.is_some_and(|value| !timestamp(value))
                || host.checks.len() > MAX_CHECKS
                || host.docker.len() > 256
            {
                return Err("健康扫描主机记录超过限制或包含重复标识。".into());
            }
            if (host.status.active() && host.ended_at.is_some())
                || (!host.status.active()
                    && host.ended_at.is_none()
                    && self.status != HealthRunStatus::Interrupted)
                || (self.status != HealthRunStatus::Running && host.status.active())
            {
                return Err("健康扫描主机状态与结束时间不一致。".into());
            }
            if !matches!(
                host.status,
                HealthHostStatus::Failed | HealthHostStatus::Cancelled
            ) && (host.hostname.is_empty() || host.port == 0)
            {
                return Err("健康扫描主机地址缺失。".into());
            }
            for check in &host.checks {
                if check.name.is_empty()
                    || check.name.len() > 4096
                    || check.detail.len() > 8192
                    || check.value.is_some_and(|value| !value.is_finite())
                    || check
                        .unit
                        .as_ref()
                        .is_some_and(|value| value.is_empty() || value.len() > 32)
                {
                    return Err("健康扫描指标值无效或超过限制。".into());
                }
            }
            let mut containers = HashSet::new();
            for sample in &host.docker {
                if sample.id.len() != 64
                    || !sample.id.bytes().all(|byte| byte.is_ascii_hexdigit())
                    || !containers.insert(&sample.id)
                    || sample.name.is_empty()
                    || sample.name.len() > 256
                    || !timestamp(sample.observed_at)
                {
                    return Err("健康扫描容器基线无效。".into());
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum HealthScanEvent {
    Host {
        run_id: String,
        result: HealthScanHostResult,
    },
    Auth {
        run_id: String,
        host_id: String,
        prompt_id: String,
        prompt: String,
        kind: AuthKind,
        error: Option<String>,
    },
    Finished {
        run: HealthScanRun,
    },
    Error {
        run_id: String,
        message: String,
    },
}

fn now_ms() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_millis()
        .try_into()
        .map_err(|_| "健康扫描时间超过限制。".into())
}

struct HostJob {
    child: Mutex<Option<Child>>,
    auth: Arc<AuthBridge>,
    cancelled: CancellationToken,
    auth_timeout: Duration,
    collect_timeout: Duration,
}
impl HostJob {
    fn cancel(&self) -> Result<(), String> {
        self.cancelled.cancel();
        let auth = self.auth.cancel();
        let kill = self.kill();
        match (auth, kill) {
            (Err(first), Err(second)) => Err(format!("{first}；{second}")),
            (Err(error), _) | (_, Err(error)) => Err(error),
            _ => Ok(()),
        }
    }
    fn kill(&self) -> Result<(), String> {
        let mut slot = self.child.lock().map_err(|_| "健康扫描进程锁不可用。")?;
        if let Some(child) = slot.as_mut() {
            let running = child
                .try_wait()
                .map_err(|error| error.to_string())?
                .is_none();
            let mut errors = Vec::new();
            #[cfg(unix)]
            if unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) } != 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ESRCH) {
                    errors.push(format!("无法终止扫描进程组：{error}"));
                }
            }
            if running {
                if let Err(error) = child.kill() {
                    errors.push(format!("无法终止扫描进程：{error}"));
                }
            }
            if !errors.is_empty() {
                return Err(errors.join("；"));
            }
        }
        Ok(())
    }
}
struct RunState {
    app: AppHandle,
    directory: PathBuf,
    run: Mutex<HealthScanRun>,
    events: Channel<HealthScanEvent>,
    cancel: CancellationToken,
    jobs: Mutex<HashMap<String, Arc<HostJob>>>,
    prompt: Mutex<Option<(String, String)>>,
    prompt_available: Condvar,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
}
impl RunState {
    fn id(&self) -> Result<String, String> {
        Ok(self
            .run
            .lock()
            .map_err(|_| "健康扫描状态不可用。")?
            .id
            .clone())
    }
    fn snapshot(&self) -> Result<HealthScanRun, String> {
        Ok(self.run.lock().map_err(|_| "健康扫描状态不可用。")?.clone())
    }
    fn emit(&self, event: HealthScanEvent) -> Result<(), String> {
        self.events
            .send(event)
            .map_err(|error| format!("健康扫描界面不可用：{error}"))
    }
    fn update(&self, result: HealthScanHostResult) -> Result<(), String> {
        let id = {
            let mut run = self.run.lock().map_err(|_| "健康扫描状态不可用。")?;
            let host = run
                .hosts
                .iter_mut()
                .find(|host| host.host_id == result.host_id)
                .ok_or("扫描主机已不存在。")?;
            *host = result.clone();
            run.id.clone()
        };
        self.emit(HealthScanEvent::Host { run_id: id, result })
    }
    fn report(&self, error: String) {
        match self.id().and_then(|run_id| {
            self.emit(HealthScanEvent::Error {
                run_id,
                message: error.clone(),
            })
        }) {
            Ok(()) => {}
            Err(delivery) => eprintln!("Termfaro health scan: {error}; {delivery}"),
        }
    }
    fn release_prompt(&self, host_id: &str) -> Result<(), String> {
        let mut prompt = self.prompt.lock().map_err(|_| "扫描认证队列不可用。")?;
        if prompt.as_ref().is_some_and(|(host, _)| host == host_id) {
            *prompt = None;
            self.prompt_available.notify_all();
        }
        Ok(())
    }
    fn show_prompt(
        &self,
        host_id: &str,
        prompt: AuthPrompt,
        cancelled: &CancellationToken,
    ) -> Result<(), String> {
        wait_for_auth_turn(
            &self.prompt,
            &self.prompt_available,
            &self.cancel,
            cancelled,
            host_id,
            &prompt.prompt_id,
        )?;
        self.emit(HealthScanEvent::Auth {
            run_id: self.id()?,
            host_id: host_id.to_owned(),
            prompt_id: prompt.prompt_id,
            prompt: prompt.prompt,
            kind: prompt.kind,
            error: prompt.error,
        })
    }
    fn cancel(&self) -> Result<(), String> {
        self.cancel.cancel();
        self.prompt_available.notify_all();
        let jobs = self.jobs.lock().map_err(|_| "扫描进程集合不可用。")?;
        let mut errors = Vec::new();
        for job in jobs.values() {
            if let Err(error) = job.cancel() {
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

fn wait_for_auth_turn(
    pending: &Mutex<Option<(String, String)>>,
    available: &Condvar,
    run_cancelled: &CancellationToken,
    host_cancelled: &CancellationToken,
    host_id: &str,
    prompt_id: &str,
) -> Result<(), String> {
    let mut active = pending.lock().map_err(|_| "扫描认证队列不可用。")?;
    while active.is_some() {
        if run_cancelled.is_cancelled() || host_cancelled.is_cancelled() {
            return Err("健康扫描已取消。".into());
        }
        let (next, _) = available
            .wait_timeout(active, Duration::from_millis(100))
            .map_err(|_| "扫描认证队列不可用。")?;
        active = next;
    }
    if run_cancelled.is_cancelled() || host_cancelled.is_cancelled() {
        return Err("健康扫描已取消。".into());
    }
    *active = Some((host_id.to_owned(), prompt_id.to_owned()));
    Ok(())
}
// Registry ownership prevents cancellation under STORAGE_LOCK from dropping an AuthBridge.
static RUNS: LazyLock<Mutex<Vec<Arc<RunState>>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub(crate) fn cancel_directory(directory: &Path) -> Result<(), String> {
    let registry = RUNS.lock().map_err(|_| "健康扫描注册表不可用。")?;
    let mut errors = Vec::new();
    for run in registry.iter().filter(|run| run.directory == directory) {
        if let Err(error) = run.cancel() {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}
#[derive(Default)]
pub struct HealthScans {
    active: Mutex<Option<Arc<RunState>>>,
}
impl HealthScans {
    pub fn close_all(&self) -> Result<(), String> {
        let active = self
            .active
            .lock()
            .map_err(|_| "健康扫描管理器不可用。")?
            .take();
        if let Some(run) = active {
            let cancelled = run.cancel();
            let handle = run
                .worker
                .lock()
                .map_err(|_| "健康扫描工作线程锁不可用。")?
                .take();
            let joined = match handle {
                Some(handle) => handle
                    .join()
                    .map_err(|_| "健康扫描工作线程异常结束。".to_owned()),
                None => Ok(()),
            };
            cancelled?;
            joined?;
        }
        Ok(())
    }
    pub fn cancel_all(&self) -> Result<(), String> {
        let run = self
            .active
            .lock()
            .map_err(|_| "健康扫描管理器不可用。")?
            .clone();
        match run {
            Some(run) => run.cancel(),
            None => Ok(()),
        }
    }
    fn get(&self, run_id: &str) -> Result<Arc<RunState>, String> {
        let run = self
            .active
            .lock()
            .map_err(|_| "健康扫描管理器不可用。")?
            .as_ref()
            .cloned()
            .ok_or("健康扫描已结束或标识无效。")?;
        if run.id()? != run_id {
            return Err("健康扫描已结束或标识无效。".into());
        }
        Ok(run)
    }
}
impl Drop for HealthScans {
    fn drop(&mut self) {
        if let Err(error) = self.cancel_all() {
            eprintln!("Termfaro health scan cleanup: {error}");
        }
    }
}

fn check_directory(directory: &Path, expected: &Path) -> Result<(), String> {
    if directory == expected {
        Ok(())
    } else {
        Err("数据目录已切换，已取消原目录的健康扫描。".into())
    }
}

#[tauri::command]
pub async fn start_health_scan(
    app: AppHandle,
    state: State<'_, HealthScans>,
    task_id: String,
    expected_directory: PathBuf,
    on_event: Channel<HealthScanEvent>,
) -> Result<HealthScanRun, String> {
    let loaded = tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        let expected = expected_directory.clone();
        move || {
            storage::with_unlocked_storage(&app, |directory, key| {
                check_directory(directory, &expected)?;
                let workspace = storage::read_workspace_readonly(directory, key)?;
                let task = workspace
                    .health_scans
                    .iter()
                    .find(|task| task.id == task_id)
                    .ok_or("扫描任务已不存在，请重新选择。")?
                    .clone();
                storage::validate_health_scan_task(&task)?;
                let hosts: Vec<_> = task
                    .host_ids
                    .iter()
                    .map(|id| workspace.hosts.iter().find(|host| &host.id == id).cloned())
                    .collect();
                let history = storage::read_health_scan_history(directory, key)?;
                Ok((task, hosts, history))
            })
        }
    })
    .await
    .map_err(|error| error.to_string())??;
    let (task, hosts, history) = loaded;
    let time = now_ms()?;
    let run = HealthScanRun {
        id: uuid::Uuid::new_v4().to_string(),
        task_id: task.id.clone(),
        task_name: task.name.clone(),
        started_at: time,
        ended_at: None,
        status: HealthRunStatus::Running,
        hosts: task
            .host_ids
            .iter()
            .zip(&hosts)
            .map(|(id, host)| match host {
                Some(host) => HealthScanHostResult {
                    host_id: id.clone(),
                    name: host.name.clone(),
                    hostname: host.hostname.clone(),
                    port: host.port,
                    credential_name: None,
                    started_at: None,
                    ended_at: None,
                    status: HealthHostStatus::Queued,
                    checks: Vec::new(),
                    docker: Vec::new(),
                    error: None,
                },
                None => HealthScanHostResult {
                    host_id: id.clone(),
                    name: id.clone(),
                    hostname: String::new(),
                    port: 0,
                    credential_name: None,
                    started_at: None,
                    ended_at: Some(time),
                    status: HealthHostStatus::Failed,
                    checks: Vec::new(),
                    docker: Vec::new(),
                    error: Some("主机已被删除，请编辑扫描任务。".into()),
                },
            })
            .collect(),
    };
    run.validate()?;
    let active = Arc::new(RunState {
        app,
        directory: expected_directory,
        run: Mutex::new(run.clone()),
        events: on_event,
        cancel: CancellationToken::new(),
        jobs: Mutex::new(HashMap::new()),
        prompt: Mutex::new(None),
        prompt_available: Condvar::new(),
        worker: Mutex::new(None),
    });
    let mut slot = state.active.lock().map_err(|_| "健康扫描管理器不可用。")?;
    if let Some(previous) = slot.as_ref() {
        if previous.snapshot()?.status == HealthRunStatus::Running {
            return Err("已有健康扫描正在执行，请先取消或等待完成。".into());
        }
    }
    RUNS.lock()
        .map_err(|_| "健康扫描注册表不可用。")?
        .push(active.clone());
    let worker = active.clone();
    let handle = thread::Builder::new()
        .name("termfaro-health-run".into())
        .spawn(move || run_scan(worker, task, hosts, history));
    let handle = match handle {
        Ok(handle) => handle,
        Err(error) => {
            RUNS.lock()
                .map_err(|_| "健康扫描注册表不可用。")?
                .retain(|run| !Arc::ptr_eq(run, &active));
            return Err(format!("无法启动健康扫描：{error}"));
        }
    };
    *active
        .worker
        .lock()
        .map_err(|_| "健康扫描工作线程锁不可用。")? = Some(handle);
    *slot = Some(active);
    Ok(run)
}

fn run_scan(
    state: Arc<RunState>,
    task: HealthScanTask,
    hosts: Vec<Option<Host>>,
    history: Vec<HealthScanRun>,
) {
    let next = Arc::new(AtomicUsize::new(0));
    let task = Arc::new(task);
    let hosts = Arc::new(hosts);
    let history = Arc::new(history);
    let mut workers = Vec::new();
    for index in 0..4.min(hosts.len()) {
        let worker_state = state.clone();
        let next = next.clone();
        let task = task.clone();
        let hosts = hosts.clone();
        let history = history.clone();
        match thread::Builder::new()
            .name(format!("termfaro-health-{index}"))
            .spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= hosts.len() {
                    break;
                }
                let Some(host) = &hosts[index] else {
                    continue;
                };
                if let Err(error) = scan_host(&worker_state, &task, host, &history) {
                    worker_state.report(error);
                    if let Err(error) = worker_state.cancel() {
                        worker_state.report(error);
                    }
                }
            }) {
            Ok(worker) => workers.push(worker),
            Err(error) => {
                state.report(format!("无法启动扫描工作线程：{error}"));
                if let Err(error) = state.cancel() {
                    state.report(error);
                }
                break;
            }
        }
    }
    for worker in workers {
        if worker.join().is_err() {
            state.report("健康扫描工作线程异常结束。".into());
            if let Err(error) = state.cancel() {
                state.report(error);
            }
        }
    }
    let finished = (|| -> Result<HealthScanRun, String> {
        let mut run = state.run.lock().map_err(|_| "健康扫描状态不可用。")?;
        let time = now_ms()?;
        for host in &mut run.hosts {
            if host.status.active() {
                host.status = HealthHostStatus::Cancelled;
                host.ended_at = Some(time);
                host.error = Some("健康扫描已取消。".into());
            }
        }
        run.status = if state.cancel.is_cancelled() {
            HealthRunStatus::Cancelled
        } else {
            HealthRunStatus::Completed
        };
        run.ended_at = Some(time);
        run.validate()?;
        Ok(run.clone())
    })();
    match finished {
        Ok(run) => {
            let saved = storage::with_unlocked_storage(&state.app, |directory, key| {
                check_directory(directory, &state.directory)?;
                let mut history = storage::read_health_scan_history(directory, key)?;
                history.retain(|previous| previous.id != run.id);
                history.push(run.clone());
                history.sort_by_key(|run| run.started_at);
                if history.len() > 100 {
                    history.drain(..history.len() - 100);
                }
                storage::write_health_scan_history(directory, key, &history)
            });
            if let Err(error) = saved {
                state.report(format!("扫描已结束，但历史记录未能保存：{error}"));
            }
            if let Err(error) = state.emit(HealthScanEvent::Finished { run }) {
                state.report(error);
            }
        }
        Err(error) => state.report(error),
    }
    match RUNS.lock() {
        Ok(mut registry) => registry.retain(|run| !Arc::ptr_eq(run, &state)),
        Err(_) => state.report("健康扫描注册表不可用。".into()),
    }
}

fn scan_host(
    state: &Arc<RunState>,
    task: &HealthScanTask,
    host: &Host,
    history: &[HealthScanRun],
) -> Result<(), String> {
    let mut row = state
        .run
        .lock()
        .map_err(|_| "健康扫描状态不可用。")?
        .hosts
        .iter()
        .find(|result| result.host_id == host.id)
        .cloned()
        .ok_or("扫描主机记录不存在。")?;
    if state.cancel.is_cancelled() {
        row.status = HealthHostStatus::Cancelled;
        row.ended_at = Some(now_ms()?);
        row.error = Some("健康扫描已取消。".into());
        return state.update(row);
    }
    row.started_at = Some(now_ms()?);
    if !host.protocol.is_ssh() {
        row.status = HealthHostStatus::Unsupported;
        row.ended_at = Some(now_ms()?);
        row.error = Some("健康扫描仅支持 SSH 主机。".into());
        return state.update(row);
    }
    if host.jumpserver.is_some() || host.jumpserver_menu == Some(true) {
        row.status = HealthHostStatus::Unsupported;
        row.ended_at = Some(now_ms()?);
        row.error = Some("首版健康扫描暂不支持 JumpServer 主机。".into());
        return state.update(row);
    }
    row.status = HealthHostStatus::Authenticating;
    state.update(row.clone())?;
    let checks = &task
        .overrides
        .iter()
        .find(|entry| entry.host_id == host.id)
        .map_or(&task.checks, |entry| &entry.checks);
    let mut host_cancelled = false;
    let outcome = (|| -> Result<health_collect::Collection, String> {
        storage::with_unlocked_storage(&state.app, |directory, _| {
            check_directory(directory, &state.directory)
        })?;
        let resolved = credentials::resolve_host(&state.app, host, Some(&state.directory))?;
        let credentials::ResolvedHost {
            host: effective,
            password,
            credential_directory,
            private_key_file,
            credential_name,
            ..
        } = resolved;
        drop(password);
        terminal::validate_host(&effective)?;
        row.credential_name = credential_name;
        state.update(row.clone())?;
        let weak = Arc::downgrade(state);
        let prompt_host = host.id.clone();
        let cancelled = CancellationToken::new();
        let prompt_cancelled = cancelled.clone();
        let on_prompt = move |prompt| {
            weak.upgrade().ok_or("扫描任务已结束。")?.show_prompt(
                &prompt_host,
                prompt,
                &prompt_cancelled,
            )
        };
        let auth = match credential_directory {
            Some(directory) => {
                let app = state.app.clone();
                let password_host = effective.clone();
                AuthBridge::start_with_password(
                    &effective,
                    move || credentials::saved_password(&app, &password_host, &directory),
                    on_prompt,
                )?
            }
            None => AuthBridge::start(on_prompt)?,
        };
        let job = Arc::new(HostJob {
            child: Mutex::new(None),
            auth: Arc::new(auth),
            cancelled,
            auth_timeout: AUTH_TIMEOUT,
            collect_timeout: COLLECT_TIMEOUT,
        });
        state
            .jobs
            .lock()
            .map_err(|_| "扫描进程集合不可用。")?
            .insert(host.id.clone(), job.clone());
        let result = (|| {
            let nonce = uuid::Uuid::new_v4().to_string();
            let bytes = execute(
                state,
                &job,
                &effective,
                &nonce,
                checks,
                &mut row,
                &mut host_cancelled,
            )?;
            let previous = history
                .iter()
                .rev()
                .flat_map(|run| run.hosts.iter())
                .find(|result| {
                    result.host_id == host.id
                        && result.hostname == host.hostname
                        && result.port == host.port
                        && !result.docker.is_empty()
                })
                .map_or(&[][..], |result| result.docker.as_slice());
            health_collect::evaluate(&bytes, &nonce, checks, previous, now_ms()?)
        })();
        let cleanup = job.cancel();
        let released = state.release_prompt(&host.id);
        state
            .jobs
            .lock()
            .map_err(|_| "扫描进程集合不可用。")?
            .remove(&host.id);
        if let Some(file) = private_key_file {
            file.close()
                .map_err(|error| format!("无法删除临时扫描私钥：{error}"))?;
        }
        cleanup?;
        released?;
        result
    })();
    row.ended_at = Some(now_ms()?);
    match outcome {
        Ok(result) => {
            row.status = if result.unsupported {
                HealthHostStatus::Unsupported
            } else {
                HealthHostStatus::Completed
            };
            row.checks = result.checks;
            row.docker = result.docker;
            row.error = None;
        }
        Err(error) => {
            row.status = if state.cancel.is_cancelled() || host_cancelled {
                HealthHostStatus::Cancelled
            } else {
                HealthHostStatus::Failed
            };
            row.error = Some(error.chars().take(MAX_STDERR / 4).collect());
        }
    }
    state.update(row)
}

fn ssh_command(job: &HostJob, host: &Host) -> Result<(Command, tempfile::TempPath), String> {
    let terminal::ConnectionArgs {
        args,
        user_config,
        target,
    } = terminal::connection_args(host, "-p")?;
    let mut command = Command::new(ssh_runtime::program("ssh")?);
    command
        .env("PATH", ssh_runtime::directory()?)
        .env("LC_ALL", "C")
        .args(args)
        .args([
            "-T",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "--",
            &target,
            "/bin/sh -s",
        ]);
    job.auth.configure(&mut command)?;
    Ok((command, user_config))
}

fn execute(
    state: &RunState,
    job: &HostJob,
    host: &Host,
    nonce: &str,
    checks: &HealthScanChecks,
    row: &mut HealthScanHostResult,
    was_cancelled: &mut bool,
) -> Result<Vec<u8>, String> {
    let (command, user_config) = ssh_command(job, host)?;
    let script = health_collect::script(checks, nonce).into_bytes();
    let marker = format!("TERMFARO_HEALTH_{nonce}_BEGIN\n").into_bytes();
    let result = run_process(
        command,
        job,
        &state.cancel,
        script,
        marker,
        || {
            row.status = HealthHostStatus::Scanning;
            state.update(row.clone())
        },
        was_cancelled,
    );
    drop(user_config);
    result
}

fn run_process(
    mut command: Command,
    job: &HostJob,
    cancel: &CancellationToken,
    script: Vec<u8>,
    marker: Vec<u8>,
    mut on_scanning: impl FnMut() -> Result<(), String>,
    was_cancelled: &mut bool,
) -> Result<Vec<u8>, String> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut slot = job.child.lock().map_err(|_| "健康扫描进程锁不可用。")?;
    *slot = Some(
        command
            .spawn()
            .map_err(|error| format!("无法启动内置 SSH 扫描：{error}"))?,
    );
    let child = slot.as_mut().unwrap();
    let stdin = child.stdin.take().ok_or("扫描进程缺少输入管道。")?;
    let stdout = child.stdout.take().ok_or("扫描进程缺少输出管道。")?;
    let stderr = child.stderr.take().ok_or("扫描进程缺少诊断管道。")?;
    drop(slot);
    if cancel.is_cancelled() || job.cancelled.is_cancelled() {
        job.cancel()?;
    }
    let overflow = Arc::new(AtomicBool::new(false));
    let (start_signal, started) = mpsc::channel();
    let out_overflow = overflow.clone();
    let output = thread::spawn(move || -> Result<Vec<u8>, String> {
        let mut stdout = stdout;
        let mut output = Vec::new();
        let mut buffer = [0u8; 8192];
        let mut sent = false;
        loop {
            let count = stdout
                .read(&mut buffer)
                .map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            if output.len() + count > health_collect::MAX_OUTPUT {
                out_overflow.store(true, Ordering::Release);
                return Err("健康扫描输出超过 1 MiB。".into());
            }
            output.extend_from_slice(&buffer[..count]);
            if !sent && output.windows(marker.len()).any(|value| value == marker) {
                sent = true;
                let _ = start_signal.send(());
            }
        }
        Ok(output)
    });
    let err_overflow = overflow.clone();
    let diagnostic = thread::spawn(move || -> Result<Vec<u8>, String> {
        let mut stderr = stderr;
        let mut output = Vec::new();
        let mut buffer = [0u8; 2048];
        loop {
            let count = stderr
                .read(&mut buffer)
                .map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            if output.len() + count > MAX_STDERR {
                err_overflow.store(true, Ordering::Release);
                return Err("健康扫描诊断输出超过 8 KiB。".into());
            }
            output.extend_from_slice(&buffer[..count]);
        }
        Ok(output)
    });
    let input = thread::spawn(move || {
        let mut stdin = stdin;
        stdin.write_all(&script).map_err(|error| error.to_string())
    });
    let beginning = Instant::now();
    let mut scanning = None;
    let status: Result<std::process::ExitStatus, String> = (|| loop {
        if scanning.is_none() && started.try_recv().is_ok() {
            scanning = Some(Instant::now());
            on_scanning()?;
        }
        if cancel.is_cancelled() || job.cancelled.is_cancelled() || job.auth.is_cancelled() {
            *was_cancelled = true;
            return Err("此主机的健康扫描已取消。".into());
        }
        if overflow.load(Ordering::Acquire) {
            return Err("健康扫描输出超过限制。".into());
        }
        if scanning.map_or_else(
            || beginning.elapsed() >= job.auth_timeout,
            |start| start.elapsed() >= job.collect_timeout,
        ) {
            return Err(if scanning.is_some() {
                "健康扫描采集超时。"
            } else {
                "健康扫描认证等待超时。"
            }
            .into());
        }
        if let Some(status) = job
            .child
            .lock()
            .map_err(|_| "健康扫描进程锁不可用。")?
            .as_mut()
            .ok_or("健康扫描进程已丢失。")?
            .try_wait()
            .map_err(|error| error.to_string())?
        {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(30));
    })();
    let cleanup = if status.is_err() {
        job.cancel()
    } else {
        job.kill()
    };
    let reaped = (|| -> Result<(), String> {
        let mut slot = job.child.lock().map_err(|_| "健康扫描进程锁不可用。")?;
        if let Some(child) = slot.as_mut() {
            child
                .wait()
                .map_err(|error| format!("无法回收扫描进程：{error}"))?;
        }
        slot.take();
        Ok(())
    })();
    let written = input.join().map_err(|_| "扫描输入线程异常结束。");
    let output = output.join().map_err(|_| "扫描输出线程异常结束。");
    let diagnostic = diagnostic.join().map_err(|_| "扫描诊断线程异常结束。");
    cleanup?;
    reaped?;
    let status = status?;
    let output = output??;
    let diagnostic = diagnostic??;
    if !status.success() {
        return Err(format!(
            "SSH 扫描失败（{}）：{}",
            status
                .code()
                .map_or_else(|| "进程被终止".into(), |code| code.to_string()),
            String::from_utf8_lossy(&diagnostic)
        ));
    }
    written?.map_err(|error| format!("无法发送扫描检查脚本：{error}"))?;
    Ok(output)
}

#[tauri::command]
pub async fn cancel_health_scan(
    state: State<'_, HealthScans>,
    run_id: String,
) -> Result<(), String> {
    let active = state
        .active
        .lock()
        .map_err(|_| "健康扫描管理器不可用。")?
        .clone();
    if let Some(run) = active {
        if run.id()? == run_id {
            return run.cancel();
        }
    }
    Ok(())
}
#[tauri::command]
pub async fn answer_health_scan_auth(
    state: State<'_, HealthScans>,
    run_id: String,
    host_id: String,
    prompt_id: String,
    answer: Option<String>,
) -> Result<(), String> {
    let run = state.get(&run_id)?;
    let pending = run
        .prompt
        .lock()
        .map_err(|_| "扫描认证队列不可用。")?
        .clone();
    if pending.as_ref() != Some(&(host_id.clone(), prompt_id.clone())) {
        return Err("扫描认证问题已结束或不匹配。".into());
    }
    let job = run
        .jobs
        .lock()
        .map_err(|_| "扫描进程集合不可用。")?
        .get(&host_id)
        .cloned()
        .ok_or("此主机的扫描已结束。")?;
    let declined = answer.is_none();
    job.auth.answer(&prompt_id, answer)?;
    if declined {
        job.cancel()?;
    }
    run.release_prompt(&host_id)
}
#[tauri::command]
pub async fn list_health_scan_history(
    app: AppHandle,
    state: State<'_, HealthScans>,
    expected_directory: PathBuf,
) -> Result<Vec<HealthScanRun>, String> {
    let active = state
        .active
        .lock()
        .map_err(|_| "健康扫描管理器不可用。")?
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            check_directory(directory, &expected_directory)?;
            let mut history = storage::read_health_scan_history(directory, key)?;
            if let Some(active) = active {
                if active.directory == directory {
                    let run = active.snapshot()?;
                    history.retain(|previous| previous.id != run.id);
                    history.push(run);
                }
            }
            history.sort_by_key(|run| std::cmp::Reverse(run.started_at));
            Ok(history)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::models::{HealthDiskCheck, HealthThreshold};

    #[cfg(unix)]
    fn checks() -> HealthScanChecks {
        HealthScanChecks {
            cpu: Some(HealthThreshold {
                warning: 80.0,
                critical: 95.0,
            }),
            memory: Some(HealthThreshold {
                warning: 80.0,
                critical: 95.0,
            }),
            disk: Some(HealthDiskCheck {
                warning: 20.0,
                critical: 10.0,
                mounts: vec!["/".into()],
            }),
            docker: None,
            nginx: None,
            ports: Vec::new(),
        }
    }

    #[cfg(unix)]
    fn process_job() -> HostJob {
        HostJob {
            child: Mutex::new(None),
            auth: Arc::new(
                AuthBridge::start(|_| Err("Unexpected authentication in process fixture".into()))
                    .unwrap(),
            ),
            cancelled: CancellationToken::new(),
            auth_timeout: Duration::from_millis(200),
            collect_timeout: Duration::from_millis(200),
        }
    }

    #[test]
    fn run_validation_rejects_inconsistent_status_duplicate_hosts_and_nonfinite_metrics() {
        let mut run = HealthScanRun {
            id: "run".into(),
            task_id: "task".into(),
            task_name: "Main".into(),
            started_at: 100,
            ended_at: Some(200),
            status: HealthRunStatus::Completed,
            hosts: vec![HealthScanHostResult {
                host_id: "host".into(),
                name: "Host".into(),
                hostname: "example.test".into(),
                port: 22,
                credential_name: Some("Shared login".into()),
                started_at: Some(100),
                ended_at: Some(200),
                status: HealthHostStatus::Completed,
                checks: vec![HealthCheckResult {
                    kind: HealthCheckKind::Cpu,
                    name: "CPU".into(),
                    status: HealthCheckStatus::Normal,
                    value: Some(25.0),
                    unit: Some("%".into()),
                    detail: "sample".into(),
                }],
                docker: Vec::new(),
                error: None,
            }],
        };
        run.validate().unwrap();
        assert_eq!(
            serde_json::to_value(&run).unwrap()["hosts"][0]["credentialName"],
            "Shared login"
        );
        run.hosts[0].checks[0].value = Some(f64::NAN);
        assert!(run.validate().is_err());
        run.hosts[0].checks[0].value = Some(25.0);
        run.hosts.push(run.hosts[0].clone());
        assert!(run.validate().is_err());
        run.hosts.pop();
        run.hosts[0].status = HealthHostStatus::Scanning;
        assert!(run.validate().is_err());
        run.hosts[0].status = HealthHostStatus::Completed;
        run.status = HealthRunStatus::Running;
        assert!(run.validate().is_err());
    }

    #[test]
    fn authentication_turns_are_serialized_and_cancelled_waiter_never_takes_turn() {
        let pending = Arc::new(Mutex::new(None));
        let available = Arc::new(Condvar::new());
        let run_cancelled = CancellationToken::new();
        wait_for_auth_turn(
            &pending,
            &available,
            &run_cancelled,
            &CancellationToken::new(),
            "first",
            "p1",
        )
        .unwrap();
        let (entered, received) = mpsc::channel();
        let waiting = {
            let pending = pending.clone();
            let available = available.clone();
            let run_cancelled = run_cancelled.clone();
            thread::spawn(move || {
                wait_for_auth_turn(
                    &pending,
                    &available,
                    &run_cancelled,
                    &CancellationToken::new(),
                    "second",
                    "p2",
                )
                .unwrap();
                entered.send(()).unwrap();
            })
        };
        assert!(received.recv_timeout(Duration::from_millis(50)).is_err());
        assert_eq!(pending.lock().unwrap().as_ref().unwrap().0, "first");
        *pending.lock().unwrap() = None;
        available.notify_all();
        received.recv_timeout(Duration::from_secs(2)).unwrap();
        waiting.join().unwrap();
        assert_eq!(pending.lock().unwrap().as_ref().unwrap().0, "second");
        let host_cancelled = CancellationToken::new();
        let waiting = {
            let pending = pending.clone();
            let available = available.clone();
            let run_cancelled = run_cancelled.clone();
            let host_cancelled = host_cancelled.clone();
            thread::spawn(move || {
                wait_for_auth_turn(
                    &pending,
                    &available,
                    &run_cancelled,
                    &host_cancelled,
                    "third",
                    "p3",
                )
            })
        };
        host_cancelled.cancel();
        available.notify_all();
        assert!(waiting.join().unwrap().unwrap_err().contains("取消"));
        assert_eq!(pending.lock().unwrap().as_ref().unwrap().0, "second");
    }

    #[test]
    #[cfg(unix)]
    fn process_timeout_cancellation_and_output_limits_reap_owned_children() {
        let marker = b"begin\n".to_vec();
        for (script, expected, cancelled) in [
            ("sleep 30\n", "认证等待超时", false),
            ("printf 'begin\\n'; sleep 30\n", "采集超时", false),
            (
                "printf 'begin\\n'; dd if=/dev/zero bs=65536 count=20 2>/dev/null; sleep 30\n",
                "超过",
                false,
            ),
            (
                "printf 'begin\\n'; dd if=/dev/zero bs=8193 count=1 1>&2 2>/dev/null; sleep 30\n",
                "超过",
                false,
            ),
        ] {
            let job = process_job();
            let mut command = Command::new("/bin/sh");
            command.arg("-s");
            let mut was_cancelled = false;
            let start = Instant::now();
            let result = run_process(
                command,
                &job,
                &CancellationToken::new(),
                script.as_bytes().to_vec(),
                marker.clone(),
                || Ok(()),
                &mut was_cancelled,
            );
            assert!(result.unwrap_err().contains(expected), "{script}");
            assert_eq!(was_cancelled, cancelled);
            assert!(job.child.lock().unwrap().is_none());
            assert!(start.elapsed() < Duration::from_secs(4));
        }
        let job = process_job();
        let cancel = CancellationToken::new();
        let cancel_later = cancel.clone();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            cancel_later.cancel();
        });
        let mut command = Command::new("/bin/sh");
        command.arg("-s");
        let mut was_cancelled = false;
        let result = run_process(
            command,
            &job,
            &cancel,
            b"printf 'begin\\n'; sleep 30\n".to_vec(),
            marker,
            || Ok(()),
            &mut was_cancelled,
        );
        worker.join().unwrap();
        assert!(result.unwrap_err().contains("取消"));
        assert!(was_cancelled);
        assert!(job.child.lock().unwrap().is_none());
    }

    #[test]
    #[cfg(unix)]
    fn process_nonzero_exit_and_background_descendant_do_not_hang_or_hide_error() {
        let job = process_job();
        let mut command = Command::new("/bin/sh");
        command.arg("-s");
        let error = run_process(
            command,
            &job,
            &CancellationToken::new(),
            b"printf 'permission denied' >&2; exit 7\n".to_vec(),
            b"begin\n".to_vec(),
            || Ok(()),
            &mut false,
        )
        .unwrap_err();
        assert!(error.contains('7') && error.contains("permission denied"));
        assert!(job.child.lock().unwrap().is_none());
        let job = process_job();
        let mut command = Command::new("/bin/sh");
        command.arg("-s");
        let start = Instant::now();
        let output = run_process(
            command,
            &job,
            &CancellationToken::new(),
            b"sleep 30 &\nprintf 'begin\\ncomplete\\n'\n".to_vec(),
            b"begin\n".to_vec(),
            || Ok(()),
            &mut false,
        )
        .unwrap();
        assert_eq!(output, b"begin\ncomplete\n");
        assert!(start.elapsed() < Duration::from_secs(4));
        assert!(job.child.lock().unwrap().is_none());
    }

    #[test]
    #[cfg(unix)]
    #[ignore = "Run scripts/transport-smoke.mjs with a disposable local sshd"]
    fn loopback_health_scan_collects_without_pty_and_reaps_process() {
        let directory = PathBuf::from(
            std::env::var_os("TERMFARO_TEST_FIXTURE").expect("Use scripts/transport-smoke.mjs"),
        );
        let host = Host {
            protocol: Default::default(),
            id: "fixture".into(),
            name: "Loopback health fixture".into(),
            hostname: "127.0.0.1".into(),
            port: std::env::var("TERMFARO_TEST_PORT")
                .unwrap()
                .parse()
                .unwrap(),
            username: std::env::var("TERMFARO_TEST_USER").unwrap(),
            group: String::new(),
            tags: Vec::new(),
            identity_file: directory.join("client_key").to_str().unwrap().into(),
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
        };
        let mut job = process_job();
        job.auth_timeout = Duration::from_secs(10);
        job.collect_timeout = Duration::from_secs(10);
        let terminal::ConnectionArgs {
            args,
            user_config,
            target,
        } = terminal::connection_args(&host, "-p").unwrap();
        let mut command = Command::new(ssh_runtime::program("ssh").unwrap());
        command
            .env("PATH", ssh_runtime::directory().unwrap())
            .args([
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
            ])
            .args(args)
            .args([
                "-T",
                "-o",
                "ClearAllForwardings=yes",
                "-o",
                "ControlMaster=no",
                "-o",
                "ControlPath=none",
                "--",
                &target,
                "/bin/sh -s",
            ]);
        job.auth.configure(&mut command).unwrap();
        let options = checks();
        let mut cancelled = false;
        let mut script = health_collect::script(&options, "loopback");
        script.insert_str(
            0,
            "if test -t 0; then echo 'unexpected PTY' >&2; exit 77; fi\n",
        );
        let bytes = run_process(
            command,
            &job,
            &CancellationToken::new(),
            script.into_bytes(),
            b"TERMFARO_HEALTH_loopback_BEGIN\n".to_vec(),
            || Ok(()),
            &mut cancelled,
        )
        .unwrap();
        let result =
            health_collect::evaluate(&bytes, "loopback", &options, &[], now_ms().unwrap()).unwrap();
        assert!(!cancelled);
        assert!(job.child.lock().unwrap().is_none());
        assert_eq!(result.unsupported, std::env::consts::OS != "linux");
        assert!(!result.checks.is_empty());
        if !result.unsupported {
            assert!(
                result.checks.iter().all(|check| check.value.is_some()),
                "{:?}",
                result.checks
            );
        }
        user_config.close().unwrap();
    }
}
