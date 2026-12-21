use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rand::{rngs::OsRng, RngCore};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    process::{Command, Stdio},
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const MODE: &str = "TERMFARO_ASKPASS_MODE";
const ADDRESS: &str = "TERMFARO_ASKPASS_ADDR";
const KEY: &str = "TERMFARO_ASKPASS_NONCE";
const MAX_FRAME: usize = 64 * 1024;
const MAX_PROMPT: usize = 8 * 1024;
// OpenSSH reads askpass stdout into a 1024-byte buffer, including the newline.
const MAX_ANSWER: usize = 1022;
const IO_TIMEOUT: Duration = Duration::from_secs(3);
const AUTH_TIMEOUT: Duration = Duration::from_secs(120);
const REQUEST_AAD: &[u8] = b"Termfaro SSH askpass request v1";
const REPLY_AAD: &[u8] = b"Termfaro SSH askpass reply v1";
const CONTROL_MAGIC: [u8; 4] = *b"TMC1";
const CONTROL_REQUEST_AAD: &[u8] = b"Termfaro SSH control request v1";
const CONTROL_REPLY_AAD: &[u8] = b"Termfaro SSH control reply v1";

#[derive(Serialize, Deserialize)]
#[serde(tag = "control", rename_all = "camelCase", deny_unknown_fields)]
enum ControlRequest {
    WatchStart,
    RawReady,
    Failed { message: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ControlReply {
    Watching,
    Done,
}

type ShellReadyCallback = dyn Fn(Result<(), String>) -> Result<(), String> + Send + Sync;
type AuthenticatedCallback = dyn Fn() + Send + Sync;

struct ShellTracking {
    on_ready: Arc<ShellReadyCallback>,
    on_authenticated: Arc<AuthenticatedCallback>,
    control_only: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum AuthKind {
    Confirm,
    Secret,
    Text,
}

pub struct AuthPrompt {
    pub prompt_id: String,
    pub prompt: String,
    pub kind: AuthKind,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    prompt: String,
    kind: AuthKind,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    answer: Option<String>,
}

#[derive(Serialize)]
struct BorrowedReply<'a> {
    answer: Option<&'a str>,
}

struct Pending {
    id: String,
    kind: AuthKind,
    reply: SyncSender<Option<Zeroizing<String>>>,
}

struct BridgeState {
    key: Zeroizing<[u8; 32]>,
    cancelled: CancellationToken,
    pending: Mutex<Option<Pending>>,
    active: Mutex<Option<TcpStream>>,
    shell: Mutex<Option<ShellTracking>>,
}

pub struct AuthBridge {
    state: Arc<BridgeState>,
    address: SocketAddr,
    worker: Option<JoinHandle<Result<(), String>>>,
}

impl AuthBridge {
    pub fn start<F>(on_prompt: F) -> Result<Self, String>
    where
        F: Fn(AuthPrompt) -> Result<(), String> + Send + Sync + 'static,
    {
        Self::start_responding(move |prompt, cancelled| {
            if cancelled.is_cancelled() {
                return Ok(None);
            }
            on_prompt(prompt).map_err(|_| "SSH 认证界面不可用。".to_string())?;
            Ok(None)
        })
    }

    pub fn start_with_password<F, G>(
        host: &crate::models::Host,
        get_password: G,
        on_prompt: F,
    ) -> Result<Self, String>
    where
        F: Fn(AuthPrompt) -> Result<(), String> + Send + Sync + 'static,
        G: Fn() -> Result<Zeroizing<String>, String> + Send + Sync + 'static,
    {
        let host = host.clone();
        let mut attempted = false;
        Self::start_responding(move |mut prompt, cancelled| {
            if !attempted && is_login_password_prompt(&host, &prompt) {
                // A rejected password must not be resubmitted to a later OTP or retry prompt.
                attempted = true;
                match get_password().and_then(|password| {
                    validate_answer(&password)?;
                    Ok(password)
                }) {
                    Ok(password) => {
                        return Ok(Some(password));
                    }
                    Err(error) => {
                        prompt.error =
                            Some(format!("无法自动使用已配置密码，请手动完成认证：{error}"));
                    }
                }
            }
            if cancelled.is_cancelled() {
                return Ok(None);
            }
            on_prompt(prompt).map_err(|_| "SSH 认证界面不可用。".to_string())?;
            Ok(None)
        })
    }

    fn start_responding<F>(on_prompt: F) -> Result<Self, String>
    where
        F: FnMut(AuthPrompt, &CancellationToken) -> Result<Option<Zeroizing<String>>, String>
            + Send
            + 'static,
    {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|error| format!("无法创建本机 SSH 认证通道：{error}"))?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let state = Arc::new(BridgeState {
            key: crate::crypto::random_key(),
            cancelled: CancellationToken::new(),
            pending: Mutex::new(None),
            active: Mutex::new(None),
            shell: Mutex::new(None),
        });
        let worker_state = state.clone();
        let worker = thread::Builder::new()
            .name("termfaro-askpass".into())
            .spawn(move || {
                let result = serve(listener, &worker_state, on_prompt);
                if result.is_err() {
                    worker_state.cancelled.cancel();
                }
                result
            })
            .map_err(|error| format!("无法启动 SSH 认证通道：{error}"))?;
        Ok(Self {
            state,
            address,
            worker: Some(worker),
        })
    }

    pub fn configure(&self, command: &mut Command) -> Result<(), String> {
        if self.state.cancelled.is_cancelled() {
            return Err("SSH 认证已取消。".into());
        }
        command
            .env("SSH_ASKPASS", helper_executable()?)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env_remove("SSH_ASKPASS_PROMPT")
            .env(MODE, "1")
            .env(ADDRESS, self.address.to_string())
            .env(KEY, STANDARD.encode(self.state.key.as_ref()));
        Ok(())
    }

    pub fn configure_pty(&self, command: &mut portable_pty::CommandBuilder) -> Result<(), String> {
        self.configure_control_pty(command)?;
        command.env("SSH_ASKPASS_REQUIRE", "force");
        Ok(())
    }

    pub fn configure_control_pty(
        &self,
        command: &mut portable_pty::CommandBuilder,
    ) -> Result<(), String> {
        if self.state.cancelled.is_cancelled() {
            return Err("SSH 认证已取消。".into());
        }
        command.env("SSH_ASKPASS", helper_executable()?);
        command.env_remove("SSH_ASKPASS_PROMPT");
        command.env(MODE, "1");
        command.env(ADDRESS, self.address.to_string());
        command.env(KEY, STANDARD.encode(self.state.key.as_ref()));
        Ok(())
    }

    pub fn track_shell<F, G>(
        &self,
        control_only: bool,
        on_authenticated: G,
        on_ready: F,
    ) -> Result<(), String>
    where
        F: Fn(Result<(), String>) -> Result<(), String> + Send + Sync + 'static,
        G: Fn() + Send + Sync + 'static,
    {
        let mut shell = self.state.shell.lock().map_err(|error| error.to_string())?;
        if shell.is_some() {
            return Err("SSH 终端就绪监听已启动。".into());
        }
        *shell = Some(ShellTracking {
            on_ready: Arc::new(on_ready),
            on_authenticated: Arc::new(on_authenticated),
            control_only,
        });
        Ok(())
    }

    pub fn answer(&self, prompt_id: &str, answer: Option<String>) -> Result<(), String> {
        self.respond(prompt_id, answer.map(Zeroizing::new), false)
    }

    #[cfg(test)]
    pub fn answer_saved_password(
        &self,
        prompt_id: &str,
        password: Zeroizing<String>,
    ) -> Result<(), String> {
        self.respond(prompt_id, Some(password), true)
    }

    fn respond(
        &self,
        prompt_id: &str,
        answer: Option<Zeroizing<String>>,
        use_credential: bool,
    ) -> Result<(), String> {
        if let Some(answer) = &answer {
            validate_answer(answer)?;
        }
        let mut pending_guard = self
            .state
            .pending
            .lock()
            .map_err(|error| error.to_string())?;
        if pending_guard.as_ref().map(|value| value.id.as_str()) != Some(prompt_id) {
            return Err("SSH 认证问题已结束或不匹配。".into());
        }
        if use_credential
            && pending_guard
                .as_ref()
                .is_some_and(|pending| pending.kind != AuthKind::Secret)
        {
            return Err("保存的密码不能用于 SSH 确认或文本回答。".into());
        }
        if pending_guard
            .as_ref()
            .is_some_and(|pending| pending.kind == AuthKind::Confirm)
            && answer
                .as_ref()
                .is_some_and(|answer| answer.as_str() != "yes" && answer.as_str() != "no")
        {
            return Err("请明确选择信任或拒绝该 SSH 请求。".into());
        }
        let pending = pending_guard.take().ok_or("SSH 认证问题已结束。")?;
        drop(pending_guard);
        if answer.is_none() {
            drop(pending);
            return self.cancel();
        }
        pending
            .reply
            .send(answer)
            .map_err(|_| "SSH 认证问题已结束。".into())
    }

    pub fn cancel(&self) -> Result<(), String> {
        self.state.cancelled.cancel();
        self.state
            .pending
            .lock()
            .map_err(|error| error.to_string())?
            .take();
        if let Some(stream) = self
            .state
            .active
            .lock()
            .map_err(|error| error.to_string())?
            .take()
        {
            if let Err(error) = stream.shutdown(Shutdown::Both) {
                if error.kind() != std::io::ErrorKind::NotConnected {
                    return Err(format!("无法关闭 SSH 认证通道：{error}"));
                }
            }
        }
        Ok(())
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.is_cancelled()
    }

    pub async fn cancelled(&self) {
        self.state.cancelled.cancelled().await;
    }
}

fn helper_executable() -> Result<std::path::PathBuf, String> {
    #[cfg(test)]
    if let Some(path) = std::env::var_os("TERMFARO_TEST_ASKPASS_EXE") {
        return Ok(path.into());
    }
    std::env::current_exe().map_err(|error| error.to_string())
}

impl Drop for AuthBridge {
    fn drop(&mut self) {
        if let Err(error) = self.cancel() {
            eprintln!("Termfaro askpass cleanup: {error}");
        }
        if let Some(worker) = self.worker.take() {
            match worker.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => eprintln!("Termfaro askpass worker: {error}"),
                Err(_) => eprintln!("Termfaro askpass worker stopped unexpectedly"),
            }
        }
    }
}

fn validate_answer(answer: &str) -> Result<(), String> {
    if answer.len() > MAX_ANSWER || answer.contains(['\0', '\r', '\n']) {
        return Err("SSH 认证回答不能超过 1022 字节或包含换行、NUL。".into());
    }
    Ok(())
}

fn write_frame<T: Serialize>(
    stream: &mut TcpStream,
    key: &[u8; 32],
    aad: &[u8],
    value: &T,
) -> Result<(), String> {
    let plaintext =
        Zeroizing::new(serde_json::to_vec(value).map_err(|_| "SSH 认证消息无效。".to_string())?);
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "SSH 认证密钥无效。".to_string())?;
    let mut nonce = [0_u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &plaintext,
                aad,
            },
        )
        .map_err(|_| "无法加密 SSH 认证消息。".to_string())?;
    let length = nonce.len() + ciphertext.len();
    if length > MAX_FRAME {
        return Err("SSH 认证消息超过大小限制。".into());
    }
    stream
        .write_all(&(length as u32).to_be_bytes())
        .and_then(|_| stream.write_all(&nonce))
        .and_then(|_| stream.write_all(&ciphertext))
        .map_err(|_| "无法发送 SSH 认证消息。".to_string())
}

fn read_frame<T: DeserializeOwned>(
    stream: &mut TcpStream,
    key: &[u8; 32],
    aad: &[u8],
) -> Result<T, String> {
    let mut length = [0_u8; 4];
    stream
        .read_exact(&mut length)
        .map_err(|error| format!("SSH 认证帧头读取失败（{:?}）。", error.kind()))?;
    read_frame_body(stream, key, aad, length)
}

fn read_frame_body<T: DeserializeOwned>(
    stream: &mut TcpStream,
    key: &[u8; 32],
    aad: &[u8],
    length: [u8; 4],
) -> Result<T, String> {
    let length = u32::from_be_bytes(length) as usize;
    if !(28..=MAX_FRAME).contains(&length) {
        return Err("SSH 认证消息大小无效。".into());
    }
    let mut frame = vec![0_u8; length];
    stream
        .read_exact(&mut frame)
        .map_err(|error| format!("SSH 认证帧读取失败（{:?}）。", error.kind()))?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "SSH 认证密钥无效。".to_string())?;
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                Nonce::from_slice(&frame[..12]),
                Payload {
                    msg: &frame[12..],
                    aad,
                },
            )
            .map_err(|_| "SSH 认证通道验证失败。".to_string())?,
    );
    serde_json::from_slice(&plaintext).map_err(|_| "SSH 认证消息无效。".into())
}

fn serve<F>(listener: TcpListener, state: &BridgeState, mut on_prompt: F) -> Result<(), String>
where
    F: FnMut(AuthPrompt, &CancellationToken) -> Result<Option<Zeroizing<String>>, String>,
{
    while !state.cancelled.is_cancelled() {
        let (mut stream, _) = match listener.accept() {
            Ok(value) => value,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("SSH 认证通道不可用：{error}")),
        };
        // BSD/macOS accept inherits the listener's nonblocking flag. Framed reads
        // must wait for bytes even when the helper has only just connected.
        stream
            .set_nonblocking(false)
            .map_err(|error| error.to_string())?;
        stream
            .set_read_timeout(Some(IO_TIMEOUT))
            .map_err(|error| error.to_string())?;
        stream
            .set_write_timeout(Some(IO_TIMEOUT))
            .map_err(|error| error.to_string())?;
        {
            let mut active = state.active.lock().map_err(|error| error.to_string())?;
            if state.cancelled.is_cancelled() {
                break;
            }
            *active = Some(stream.try_clone().map_err(|error| error.to_string())?);
        }
        // Reject unauthenticated frames before dispatching any UI or accepting answers.
        let mut header = [0; 4];
        if stream.read_exact(&mut header).is_err() {
            state
                .active
                .lock()
                .map_err(|error| error.to_string())?
                .take();
            continue;
        }
        if header == CONTROL_MAGIC {
            let request =
                read_frame::<ControlRequest>(&mut stream, &state.key, CONTROL_REQUEST_AAD);
            let handled = match request {
                Ok(request) => handle_control(&mut stream, state, request),
                Err(_) => Ok(false),
            };
            state
                .active
                .lock()
                .map_err(|error| error.to_string())?
                .take();
            if handled? {
                return Ok(());
            }
            continue;
        }
        let request = match read_frame_body::<Request>(&mut stream, &state.key, REQUEST_AAD, header)
        {
            Ok(request) => request,
            Err(_) => {
                state
                    .active
                    .lock()
                    .map_err(|error| error.to_string())?
                    .take();
                continue;
            }
        };
        if let Err(error) = handle_request(&mut stream, state, &mut on_prompt, request) {
            let cancelled = state.cancelled.is_cancelled();
            state.cancelled.cancel();
            state
                .pending
                .lock()
                .map_err(|error| error.to_string())?
                .take();
            state
                .active
                .lock()
                .map_err(|error| error.to_string())?
                .take();
            return if cancelled { Ok(()) } else { Err(error) };
        }
        state
            .active
            .lock()
            .map_err(|error| error.to_string())?
            .take();
    }
    Ok(())
}

fn handle_control(
    stream: &mut TcpStream,
    state: &BridgeState,
    request: ControlRequest,
) -> Result<bool, String> {
    if matches!(request, ControlRequest::RawReady) {
        return Ok(false);
    }
    let Some(tracking) = state
        .shell
        .lock()
        .map_err(|error| error.to_string())?
        .take()
    else {
        return Ok(false);
    };
    let mut result = match request {
        ControlRequest::WatchStart => {
            if !state.cancelled.is_cancelled() {
                (tracking.on_authenticated)();
            }
            write_frame(
                stream,
                &state.key,
                CONTROL_REPLY_AAD,
                &ControlReply::Watching,
            )
            .and_then(|()| {
                stream
                    .set_read_timeout(Some(AUTH_TIMEOUT + IO_TIMEOUT))
                    .map_err(|error| error.to_string())?;
                match read_frame::<ControlRequest>(stream, &state.key, CONTROL_REQUEST_AAD)? {
                    ControlRequest::RawReady => Ok(()),
                    ControlRequest::Failed { message } => Err(message),
                    ControlRequest::WatchStart => Err("SSH 终端监听收到重复握手。".into()),
                }
            })
        }
        ControlRequest::Failed { message } => Err(message),
        ControlRequest::RawReady => unreachable!(),
    };
    if !state.cancelled.is_cancelled() {
        // The socket stays open until the authenticated watcher receives this ack.
        // A control-only bridge can then end its worker without cancelling SSH.
        if let Err(error) = write_frame(stream, &state.key, CONTROL_REPLY_AAD, &ControlReply::Done)
        {
            if result.is_ok() {
                result = Err(error);
            }
        }
        (tracking.on_ready)(result)?;
    }
    Ok(tracking.control_only)
}

fn handle_request<F>(
    stream: &mut TcpStream,
    state: &BridgeState,
    on_prompt: &mut F,
    request: Request,
) -> Result<(), String>
where
    F: FnMut(AuthPrompt, &CancellationToken) -> Result<Option<Zeroizing<String>>, String>,
{
    if request.prompt.is_empty() || request.prompt.len() > MAX_PROMPT {
        return Err("SSH 认证问题长度无效。".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let (sender, receiver) = mpsc::sync_channel(1);
    {
        let mut pending = state.pending.lock().map_err(|error| error.to_string())?;
        if state.cancelled.is_cancelled() {
            return Err("SSH 认证已取消。".into());
        }
        *pending = Some(Pending {
            id: id.clone(),
            kind: request.kind,
            reply: sender,
        });
    }
    let answer = on_prompt(
        AuthPrompt {
            prompt_id: id,
            prompt: request.prompt,
            kind: request.kind,
            error: None,
        },
        &state.cancelled,
    )
    .and_then(|automatic| {
        if automatic.is_some() {
            Ok(automatic)
        } else {
            stream
                .set_nonblocking(true)
                .map_err(|error| error.to_string())?;
            wait_answer(stream, state, receiver)
        }
    });
    state
        .pending
        .lock()
        .map_err(|error| error.to_string())?
        .take();
    stream
        .set_nonblocking(false)
        .map_err(|error| error.to_string())?;
    let answer = if state.cancelled.is_cancelled() {
        None
    } else {
        answer?
    };
    if answer.is_none() {
        state.cancelled.cancel();
    }
    write_frame(
        stream,
        &state.key,
        REPLY_AAD,
        &BorrowedReply {
            answer: answer.as_deref().map(String::as_str),
        },
    )
}

fn is_login_password_prompt(host: &crate::models::Host, prompt: &AuthPrompt) -> bool {
    if prompt.kind != AuthKind::Secret {
        return false;
    }
    let prompt = prompt.prompt.trim_end();
    let hostname = host
        .hostname
        .strip_prefix('[')
        .and_then(|hostname| hostname.strip_suffix(']'))
        .unwrap_or(&host.hostname);
    let matches_host = |candidate: &str| {
        candidate.eq_ignore_ascii_case(hostname)
            || matches!(
                (candidate.parse::<std::net::IpAddr>(), hostname.parse::<std::net::IpAddr>()),
                (Ok(candidate), Ok(hostname)) if candidate == hostname
            )
    };
    if host.proxy_jump.split(',').any(|hop| {
        let (username, endpoint) = match hop.rsplit_once('@') {
            Some((username, endpoint)) => (Some(username), endpoint),
            None => (None, hop),
        };
        let hostname = if let Some(endpoint) = endpoint.strip_prefix('[') {
            endpoint.split_once(']').map(|(hostname, _)| hostname)
        } else {
            Some(
                endpoint
                    .split_once(':')
                    .map_or(endpoint, |(hostname, _)| hostname),
            )
        };
        username.is_none_or(|username| username == host.username)
            && hostname.is_some_and(matches_host)
    }) {
        // OpenSSH's displayed identity omits the port, so these hops are indistinguishable.
        return false;
    }
    let password_label = |label: &str| {
        label.eq_ignore_ascii_case("password:")
            || label.strip_prefix(&host.username).is_some_and(|suffix| {
                suffix.eq_ignore_ascii_case(" password:")
                    || suffix.eq_ignore_ascii_case("'s password:")
            })
    };
    // These destination prefixes are generated by our bundled OpenSSH client, including
    // keyboard-interactive prompts. Never send the destination password to a jump host.
    if prompt
        .strip_prefix(&format!("{}@", host.username))
        .and_then(|prompt| prompt.strip_suffix("'s password:"))
        .is_some_and(matches_host)
    {
        return true;
    }
    if let Some(destination) = prompt.strip_prefix(&format!("({}@", host.username)) {
        if let Some((hostname, label)) = destination.split_once(") ") {
            return matches_host(hostname) && password_label(label);
        }
    }
    host.proxy_jump.is_empty() && password_label(prompt)
}

fn wait_answer(
    stream: &TcpStream,
    state: &BridgeState,
    receiver: Receiver<Option<Zeroizing<String>>>,
) -> Result<Option<Zeroizing<String>>, String> {
    let deadline = Instant::now() + AUTH_TIMEOUT;
    loop {
        if state.cancelled.is_cancelled() || Instant::now() >= deadline {
            return Ok(None);
        }
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(answer) => return Ok(answer),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let mut byte = [0_u8; 1];
        match stream.peek(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) => return Err("SSH 认证通道收到额外数据。".into()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Ok(None),
        }
    }
}

fn prompt_kind(prompt: &str, hint: &str) -> AuthKind {
    if hint == "confirm"
        || (prompt.contains("Are you sure you want to continue connecting")
            && prompt.contains("yes/no"))
    {
        AuthKind::Confirm
    } else {
        AuthKind::Secret
    }
}

fn exchange(
    address: SocketAddr,
    key: &[u8; 32],
    prompt: String,
    kind: AuthKind,
) -> Result<Option<Zeroizing<String>>, String> {
    let mut stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)
        .map_err(|_| "SSH 认证通道不可用。".to_string())?;
    stream
        .set_read_timeout(Some(AUTH_TIMEOUT + IO_TIMEOUT))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(IO_TIMEOUT))
        .map_err(|error| error.to_string())?;
    write_frame(&mut stream, key, REQUEST_AAD, &Request { prompt, kind })?;
    let reply: Reply = read_frame(&mut stream, key, REPLY_AAD)?;
    let answer = reply.answer.map(Zeroizing::new);
    if let Some(answer) = &answer {
        validate_answer(answer)?;
    }
    Ok(answer)
}

fn helper() -> Result<(), String> {
    if std::env::var(MODE).as_deref() != Ok("1") {
        return Err("SSH 认证辅助模式无效。".into());
    }
    let address: SocketAddr = std::env::var(ADDRESS)
        .map_err(|_| "SSH 认证地址缺失。".to_string())?
        .parse()
        .map_err(|_| "SSH 认证地址无效。".to_string())?;
    if address.ip() != Ipv4Addr::LOCALHOST || address.port() == 0 {
        return Err("SSH 认证只接受本机回环地址。".into());
    }
    let encoded = Zeroizing::new(std::env::var(KEY).map_err(|_| "SSH 认证密钥缺失。".to_string())?);
    let decoded = Zeroizing::new(
        STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| "SSH 认证密钥无效。".to_string())?,
    );
    let mut key = Zeroizing::new([0_u8; 32]);
    if decoded.len() != key.len() {
        return Err("SSH 认证密钥无效。".into());
    }
    key.copy_from_slice(&decoded);
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if arguments.len() == 2 && arguments[0] == crate::ssh_ready::CONTROL_FLAG {
        return match arguments[1].to_str() {
            Some(crate::ssh_ready::START_WATCH) => launch_raw_watcher(address, &key),
            Some(crate::ssh_ready::WATCH_RAW) => watch_raw_input(address, &key),
            _ => Err("SSH 终端控制操作无效。".into()),
        };
    }
    if arguments.len() != 1 {
        return Err("SSH 认证辅助参数无效。".into());
    }
    let hint = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    // OpenSSH's "none" hint is a nonblocking hardware-key notification, not a question.
    if hint == "none" {
        return Ok(());
    }
    let prompt = arguments
        .into_iter()
        .next()
        .unwrap()
        .into_string()
        .map_err(|_| "SSH 认证问题编码无效。".to_string())?;
    if prompt.is_empty() || prompt.len() > MAX_PROMPT {
        return Err("SSH 认证问题长度无效。".into());
    }
    let kind = prompt_kind(&prompt, &hint);
    let answer = exchange(address, &key, prompt, kind)?.ok_or("SSH 认证已取消。")?;
    let mut output = std::io::stdout().lock();
    output
        .write_all(answer.as_bytes())
        .and_then(|_| output.write_all(b"\n"))
        .and_then(|_| output.flush())
        .map_err(|_| "无法返回 SSH 认证回答。".to_string())
}

/// Run before the desktop runtime; a malformed helper invocation never opens a window.
pub fn run_helper() -> Option<i32> {
    if [MODE, ADDRESS, KEY]
        .iter()
        .all(|key| std::env::var_os(key).is_none())
    {
        return if std::env::args_os()
            .nth(1)
            .is_some_and(|argument| argument == crate::ssh_ready::CONTROL_FLAG)
        {
            Some(1)
        } else {
            None
        };
    }
    Some(if helper().is_ok() { 0 } else { 1 })
}

fn connect_control(
    address: SocketAddr,
    key: &[u8; 32],
    request: &ControlRequest,
) -> Result<TcpStream, String> {
    let mut stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)
        .map_err(|error| format!("SSH 终端控制通道不可用：{error}"))?;
    stream
        .set_read_timeout(Some(IO_TIMEOUT))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(IO_TIMEOUT))
        .map_err(|error| error.to_string())?;
    stream
        .write_all(&CONTROL_MAGIC)
        .map_err(|error| error.to_string())?;
    write_frame(&mut stream, key, CONTROL_REQUEST_AAD, request)?;
    Ok(stream)
}

fn launch_raw_watcher(address: SocketAddr, key: &[u8; 32]) -> Result<(), String> {
    let launch = || -> Result<(), String> {
        // Windows GUI helpers need an attached console before their child can join it.
        let _input = crate::ssh_ready::RawInput::new()?;
        let mut child = Command::new(helper_executable()?)
            .args([crate::ssh_ready::CONTROL_FLAG, crate::ssh_ready::WATCH_RAW])
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| format!("无法启动 SSH 终端监听：{error}"))?;
        let mut output = child.stdout.take().ok_or("SSH 终端监听未创建握手通道。")?;
        if let Err(message) = crate::ssh_ready::read_setup_ack(&mut output) {
            if child
                .try_wait()
                .map_err(|error| error.to_string())?
                .is_none()
            {
                child
                    .kill()
                    .and_then(|()| child.wait().map(|_| ()))
                    .map_err(|error| format!("{message} 无法终止 SSH 终端监听：{error}"))?;
            }
            return Err(message);
        }
        // LocalCommand is synchronous. Return only after the watcher has connected,
        // then SSH itself can enter raw mode and the watcher can observe that change.
        Ok(())
    };
    if let Err(message) = launch() {
        let mut stream = connect_control(
            address,
            key,
            &ControlRequest::Failed {
                message: message.clone(),
            },
        )?;
        let _: ControlReply = read_frame(&mut stream, key, CONTROL_REPLY_AAD)?;
        return Err(message);
    }
    Ok(())
}

fn watch_raw_input(address: SocketAddr, key: &[u8; 32]) -> Result<(), String> {
    let input = crate::ssh_ready::RawInput::new()?;
    let mut stream = connect_control(address, key, &ControlRequest::WatchStart)?;
    if !matches!(
        read_frame(&mut stream, key, CONTROL_REPLY_AAD)?,
        ControlReply::Watching
    ) {
        return Err("SSH 终端监听握手无效。".into());
    }
    {
        let mut output = std::io::stdout().lock();
        output
            .write_all(&[1])
            .and_then(|()| output.flush())
            .map_err(|error| error.to_string())?;
    }
    stream
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + AUTH_TIMEOUT;
    let result = loop {
        let mut byte = [0];
        match stream.peek(&mut byte) {
            Ok(0) => return Err("SSH 终端监听已取消。".into()),
            Ok(_) => break Err("SSH 终端监听收到额外数据。".into()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("SSH 终端监听已断开：{error}")),
        }
        match input.is_raw() {
            Ok(true) => break Ok(()),
            Ok(false) => {}
            Err(error) => break Err(error),
        }
        if Instant::now() >= deadline {
            break Err("SSH 终端未进入可用的输入模式。".into());
        }
        thread::sleep(Duration::from_millis(20));
    };
    stream
        .set_nonblocking(false)
        .map_err(|error| error.to_string())?;
    let request = match result {
        Ok(()) => ControlRequest::RawReady,
        Err(message) => ControlRequest::Failed { message },
    };
    write_frame(&mut stream, key, CONTROL_REQUEST_AAD, &request)?;
    if !matches!(
        read_frame(&mut stream, key, CONTROL_REPLY_AAD)?,
        ControlReply::Done
    ) {
        return Err("SSH 终端监听结束握手无效。".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn password_host() -> crate::models::Host {
        crate::models::Host {
            protocol: Default::default(),
            id: "auth-host".into(),
            name: "Auth fixture".into(),
            hostname: "server.example".into(),
            port: 22,
            username: "user#用户@domain".into(),
            group: String::new(),
            tags: Vec::new(),
            identity_file: String::new(),
            credential_id: Some("saved-password".into()),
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
        }
    }

    #[test]
    fn jumpserver_password_prompts_match_the_gateway_identity_and_never_asset_or_otp() {
        let mut host = password_host();
        host.jumpserver = Some(crate::models::JumpServerTarget {
            asset: "10.0.0.12".into(),
            username: "root".into(),
        });
        host.username = host
            .jumpserver
            .as_ref()
            .unwrap()
            .connection_username("login#用户")
            .unwrap();
        for text in [
            "login#用户@root@10.0.0.12@server.example's password:",
            "(login#用户@root@10.0.0.12@server.example) Password:",
            "Password:",
        ] {
            let prompt = AuthPrompt {
                prompt_id: String::new(),
                prompt: text.into(),
                kind: AuthKind::Secret,
                error: None,
            };
            assert!(is_login_password_prompt(&host, &prompt), "{text}");
        }
        for text in [
            "root@10.0.0.12's password:",
            "(root@10.0.0.12) Password:",
            "(login#用户@root@10.0.0.12@other.example) Password:",
            "(login#用户@root@10.0.0.12@server.example) [OTP Code]:",
            "Verification code:",
            "Enter passphrase for key '/tmp/key':",
        ] {
            let prompt = AuthPrompt {
                prompt_id: String::new(),
                prompt: text.into(),
                kind: AuthKind::Secret,
                error: None,
            };
            assert!(!is_login_password_prompt(&host, &prompt), "{text}");
        }
    }

    #[test]
    fn configured_login_password_is_sent_without_emitting_an_interactive_prompt() {
        for prompt in [
            "user#用户@domain@server.example's password: ",
            "(user#用户@domain@server.example) Password: ",
            "(user#用户@domain@server.example) user#用户@domain password: ",
            "Password:",
            "user#用户@domain password:",
        ] {
            let calls = Arc::new(AtomicUsize::new(0));
            let reads = calls.clone();
            let (sender, prompts) = mpsc::channel();
            let bridge = AuthBridge::start_with_password(
                &password_host(),
                move || {
                    reads.fetch_add(1, Ordering::SeqCst);
                    Ok(Zeroizing::new("fixture saved login".into()))
                },
                move |prompt| sender.send(prompt).map_err(|_| "UI closed".into()),
            )
            .unwrap();
            let answer = exchange(
                bridge.address,
                &bridge.state.key,
                prompt.into(),
                AuthKind::Secret,
            )
            .unwrap()
            .unwrap();
            assert_eq!(answer.as_str(), "fixture saved login");
            assert!(prompts.try_recv().is_err());
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn configured_password_is_attempted_once_and_never_answers_other_factors() {
        let calls = Arc::new(AtomicUsize::new(0));
        let reads = calls.clone();
        let (sender, prompts) = mpsc::channel();
        let bridge = AuthBridge::start_with_password(
            &password_host(),
            move || {
                reads.fetch_add(1, Ordering::SeqCst);
                Ok(Zeroizing::new("configured login".into()))
            },
            move |prompt| sender.send(prompt).map_err(|_| "UI closed".into()),
        )
        .unwrap();
        let address = bridge.address;
        let key = bridge.state.key.clone();
        let request = thread::spawn(move || {
            let mut answers = Vec::new();
            for (prompt, kind) in [
                ("Trust host?", AuthKind::Confirm),
                ("Enter passphrase for key 'fixture':", AuthKind::Secret),
                (
                    "(user#用户@domain@server.example) Verification code:",
                    AuthKind::Secret,
                ),
                (
                    "user#用户@domain@server.example's password:",
                    AuthKind::Secret,
                ),
                (
                    "(user#用户@domain@server.example) Password:",
                    AuthKind::Secret,
                ),
                ("(user#用户@domain@server.example) OTP:", AuthKind::Secret),
            ] {
                answers.push(exchange(address, &key, prompt.into(), kind)?);
            }
            Ok::<_, String>(answers)
        });
        for (expected, answer) in [
            ("Trust host?", "yes"),
            ("Enter passphrase for key 'fixture':", "key passphrase"),
            (
                "(user#用户@domain@server.example) Verification code:",
                "654321",
            ),
            (
                "(user#用户@domain@server.example) Password:",
                "manual retry",
            ),
            ("(user#用户@domain@server.example) OTP:", "123456"),
        ] {
            let prompt = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(prompt.prompt, expected);
            assert_eq!(prompt.error, None);
            bridge
                .answer(&prompt.prompt_id, Some(answer.into()))
                .unwrap();
        }
        let answers = request.join().unwrap().unwrap();
        assert_eq!(
            answers[3].as_deref().map(String::as_str),
            Some("configured login")
        );
        assert_eq!(
            answers[4].as_deref().map(String::as_str),
            Some("manual retry")
        );
        assert_eq!(answers[5].as_deref().map(String::as_str), Some("123456"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(prompts.try_recv().is_err());
    }

    #[test]
    fn proxy_prompts_and_unknown_factors_do_not_consume_the_target_password() {
        let mut host = password_host();
        host.proxy_jump = "jump@bastion.example:22".into();
        let calls = Arc::new(AtomicUsize::new(0));
        let reads = calls.clone();
        let (sender, prompts) = mpsc::channel();
        let bridge = AuthBridge::start_with_password(
            &host,
            move || {
                reads.fetch_add(1, Ordering::SeqCst);
                Ok(Zeroizing::new("target only".into()))
            },
            move |prompt| sender.send(prompt).map_err(|_| "UI closed".into()),
        )
        .unwrap();
        let address = bridge.address;
        let key = bridge.state.key.clone();
        let request = thread::spawn(move || {
            for (prompt, kind) in [
                ("Password:", AuthKind::Secret),
                ("user#用户@domain password:", AuthKind::Secret),
                ("jump@bastion.example's password:", AuthKind::Secret),
                ("(jump@bastion.example) Password:", AuthKind::Secret),
                (
                    "user#用户@domain@server.example's password:",
                    AuthKind::Text,
                ),
                (
                    "(user#用户@domain@server.example) New Password:",
                    AuthKind::Secret,
                ),
                (
                    "(user#用户@domain@server.example) Password + OTP:",
                    AuthKind::Secret,
                ),
            ] {
                exchange(address, &key, prompt.into(), kind)?;
            }
            exchange(
                address,
                &key,
                "(user#用户@domain@server.example) Password:".into(),
                AuthKind::Secret,
            )
        });
        for _ in 0..7 {
            let prompt = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            bridge
                .answer(&prompt.prompt_id, Some("manual".into()))
                .unwrap();
        }
        assert_eq!(
            request.join().unwrap().unwrap().unwrap().as_str(),
            "target only"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn unavailable_or_invalid_saved_password_reports_once_and_keeps_manual_authentication() {
        for source_error in [true, false] {
            let calls = Arc::new(AtomicUsize::new(0));
            let reads = calls.clone();
            let (sender, prompts) = mpsc::channel();
            let bridge = AuthBridge::start_with_password(
                &password_host(),
                move || {
                    reads.fetch_add(1, Ordering::SeqCst);
                    if source_error {
                        Err("credential directory changed".into())
                    } else {
                        Ok(Zeroizing::new("invalid\nsecret".into()))
                    }
                },
                move |prompt| sender.send(prompt).map_err(|_| "UI closed".into()),
            )
            .unwrap();
            let key = bridge.state.key.clone();
            let address = bridge.address;
            let request = thread::spawn(move || {
                let first = exchange(address, &key, "Password:".into(), AuthKind::Secret)?;
                let retry = exchange(address, &key, "Password:".into(), AuthKind::Secret)?;
                Ok::<_, String>((first, retry))
            });
            let first = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
            let error = first.error.as_ref().unwrap();
            assert!(error.contains("请手动完成认证"));
            assert_eq!(error.contains("credential directory changed"), source_error);
            assert!(!error.contains("invalid\nsecret"));
            assert_eq!(first.prompt, "Password:");
            bridge
                .answer(&first.prompt_id, Some("manual first".into()))
                .unwrap();
            let retry = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(retry.error, None);
            bridge
                .answer(&retry.prompt_id, Some("manual retry".into()))
                .unwrap();
            let (first, retry) = request.join().unwrap().unwrap();
            assert_eq!(first.as_deref().map(String::as_str), Some("manual first"));
            assert_eq!(retry.as_deref().map(String::as_str), Some("manual retry"));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            assert!(!bridge.is_cancelled());
        }
    }

    #[test]
    fn jump_hosts_with_the_same_displayed_identity_cannot_receive_the_target_password() {
        let mut host = password_host();
        host.username = "deploy".into();
        for proxy in [
            "deploy@server.example:2200",
            "server.example:2200",
            "jump@bastion.example:22,deploy@server.example:2200",
        ] {
            host.proxy_jump = proxy.into();
            let (sender, prompts) = mpsc::channel();
            let bridge = AuthBridge::start_with_password(
                &host,
                || panic!("An ambiguous hop must never read the destination password"),
                move |prompt| sender.send(prompt).map_err(|_| "UI closed".into()),
            )
            .unwrap();
            let key = bridge.state.key.clone();
            let address = bridge.address;
            let request = thread::spawn(move || {
                exchange(
                    address,
                    &key,
                    "deploy@server.example's password:".into(),
                    AuthKind::Secret,
                )
            });
            let prompt = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
            bridge
                .answer(&prompt.prompt_id, Some("manual hop or target".into()))
                .unwrap();
            assert_eq!(
                request.join().unwrap().unwrap().unwrap().as_str(),
                "manual hop or target"
            );
        }
    }

    #[test]
    fn cancellation_during_password_lookup_never_sends_a_secret_or_opens_manual_auth() {
        for lookup_fails in [false, true] {
            let (entered, lookup_started) = mpsc::sync_channel(1);
            let release = Arc::new(std::sync::Barrier::new(2));
            let resolver_release = release.clone();
            let (sender, prompts) = mpsc::channel();
            let bridge = AuthBridge::start_with_password(
                &password_host(),
                move || {
                    entered.send(()).unwrap();
                    resolver_release.wait();
                    if lookup_fails {
                        Err("lookup cancelled".into())
                    } else {
                        Ok(Zeroizing::new("never send after cancellation".into()))
                    }
                },
                move |prompt| sender.send(prompt).map_err(|_| "UI closed".into()),
            )
            .unwrap();
            let key = bridge.state.key.clone();
            let address = bridge.address;
            let request = thread::spawn(move || {
                exchange(address, &key, "Password:".into(), AuthKind::Secret)
            });
            lookup_started.recv_timeout(Duration::from_secs(2)).unwrap();
            bridge.cancel().unwrap();
            release.wait();
            assert!(!matches!(request.join().unwrap(), Ok(Some(_))));
            assert!(prompts.try_recv().is_err());
            assert!(bridge.is_cancelled());
            assert!(bridge.state.pending.lock().unwrap().is_none());
        }
    }

    fn bridge() -> (AuthBridge, Receiver<AuthPrompt>) {
        let (sender, receiver) = mpsc::channel();
        let bridge =
            AuthBridge::start(move |prompt| sender.send(prompt).map_err(|_| "UI closed".into()))
                .unwrap();
        (bridge, receiver)
    }

    #[test]
    fn authenticates_peer_before_emitting_prompt() {
        let (bridge, prompts) = bridge();
        let key = crate::crypto::random_key();
        let address = bridge.address;
        let request =
            thread::spawn(move || exchange(address, &key, "Password:".into(), AuthKind::Secret));
        assert!(request.join().unwrap().is_err());
        assert!(prompts.try_recv().is_err());
        bridge.cancel().unwrap();
    }

    #[test]
    fn accepts_authenticated_frame_written_after_connection_is_accepted() {
        let (bridge, prompts) = bridge();
        let mut stream = TcpStream::connect(bridge.address).unwrap();
        stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while bridge.state.active.lock().unwrap().is_none() {
            assert!(
                Instant::now() < deadline,
                "Bridge did not retain the accepted socket while waiting for the frame"
            );
            thread::sleep(Duration::from_millis(1));
        }
        write_frame(
            &mut stream,
            &bridge.state.key,
            REQUEST_AAD,
            &Request {
                prompt: "Password:".into(),
                kind: AuthKind::Secret,
            },
        )
        .unwrap();
        let prompt = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
        bridge
            .answer(&prompt.prompt_id, Some("fixture answer".into()))
            .unwrap();
        let reply: Reply = read_frame(&mut stream, &bridge.state.key, REPLY_AAD).unwrap();
        assert_eq!(reply.answer.as_deref(), Some("fixture answer"));
    }

    #[test]
    fn rejects_stale_prompt_and_invalid_answers_before_secret_roundtrip() {
        let (bridge, prompts) = bridge();
        let key = bridge.state.key.clone();
        let address = bridge.address;
        let request = thread::spawn(move || {
            exchange(
                address,
                &key,
                "Enter passphrase for key:".into(),
                AuthKind::Secret,
            )
        });
        let prompt = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(prompt.kind, AuthKind::Secret);
        assert!(bridge
            .answer("wrong-id", Some("fixture answer".into()))
            .is_err());
        assert!(bridge
            .answer(&prompt.prompt_id, Some("line\nbreak".into()))
            .is_err());
        bridge
            .answer(&prompt.prompt_id, Some("fixture answer".into()))
            .unwrap();
        assert_eq!(
            request.join().unwrap().unwrap().unwrap().as_str(),
            "fixture answer"
        );
    }

    #[test]
    fn cancellation_unblocks_helper_and_removes_pending_prompt() {
        let (bridge, prompts) = bridge();
        let key = bridge.state.key.clone();
        let address = bridge.address;
        let request =
            thread::spawn(move || exchange(address, &key, "Password:".into(), AuthKind::Secret));
        prompts.recv_timeout(Duration::from_secs(2)).unwrap();
        bridge.cancel().unwrap();
        assert!(!matches!(request.join().unwrap(), Ok(Some(_))));
        assert!(bridge.state.pending.lock().unwrap().is_none());
    }

    #[test]
    fn declining_confirmation_cancels_instead_of_accepting_empty_response() {
        let (bridge, prompts) = bridge();
        let key = bridge.state.key.clone();
        let address = bridge.address;
        let request =
            thread::spawn(move || exchange(address, &key, "Trust host?".into(), AuthKind::Confirm));
        let prompt = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(bridge
            .answer(&prompt.prompt_id, Some(String::new()))
            .is_err());
        bridge.answer(&prompt.prompt_id, None).unwrap();
        assert!(!matches!(request.join().unwrap(), Ok(Some(_))));
        assert!(bridge.is_cancelled());
    }

    #[test]
    fn saved_password_requires_explicit_secret_answer_and_never_answers_confirmation() {
        let (bridge, prompts) = bridge();
        let key = bridge.state.key.clone();
        let address = bridge.address;
        let request = thread::spawn(move || {
            let confirmation = exchange(address, &key, "Trust host?".into(), AuthKind::Confirm)?;
            let password = exchange(address, &key, "Password:".into(), AuthKind::Secret)?;
            let otp = exchange(address, &key, "Verification code:".into(), AuthKind::Secret)?;
            Ok::<_, String>((confirmation, password, otp))
        });

        let confirmation = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(bridge
            .answer_saved_password(
                &confirmation.prompt_id,
                Zeroizing::new("saved password".into())
            )
            .is_err());
        bridge
            .answer(&confirmation.prompt_id, Some("yes".into()))
            .unwrap();

        let password = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(bridge
            .answer_saved_password("stale prompt", Zeroizing::new("saved password".into()))
            .is_err());
        bridge
            .answer_saved_password(&password.prompt_id, Zeroizing::new("saved password".into()))
            .unwrap();

        let otp = prompts.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(bridge
            .state
            .pending
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|pending| pending.id == otp.prompt_id));
        bridge
            .answer(&otp.prompt_id, Some("123456".into()))
            .unwrap();
        let (confirmation, password, otp) = request.join().unwrap().unwrap();
        assert_eq!(confirmation.as_deref().map(String::as_str), Some("yes"));
        assert_eq!(
            password.as_deref().map(String::as_str),
            Some("saved password")
        );
        assert_eq!(otp.as_deref().map(String::as_str), Some("123456"));
    }

    #[test]
    fn authenticated_ui_failure_stops_bridge_with_safe_error() {
        let (reached, callback) = mpsc::sync_channel(1);
        let mut bridge = AuthBridge::start(move |_| {
            reached
                .send(())
                .map_err(|_| "Test receiver closed".to_string())?;
            Err("raw callback content".into())
        })
        .unwrap();
        let key = bridge.state.key.clone();
        let result = exchange(bridge.address, &key, "Password:".into(), AuthKind::Secret);
        let failure = result.expect_err("UI failure must not produce credentials");
        assert_eq!(
            callback.recv_timeout(Duration::from_secs(1)),
            Ok(()),
            "Request failed before authenticated callback at {}: {failure}",
            bridge.address
        );
        let deadline = Instant::now() + Duration::from_secs(1);
        while !bridge.worker.as_ref().unwrap().is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            bridge.worker.as_ref().unwrap().is_finished(),
            "Authenticated callback failure did not stop bridge"
        );
        let result = bridge.worker.take().unwrap().join().unwrap();
        assert_eq!(result.unwrap_err(), "SSH 认证界面不可用。");
        assert!(bridge.is_cancelled());
        assert!(bridge.state.pending.lock().unwrap().is_none());
    }

    #[test]
    fn request_frame_cannot_be_reflected_as_authenticated_reply() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
            let mut length = [0_u8; 4];
            stream.read_exact(&mut length).unwrap();
            let mut frame = vec![0_u8; u32::from_be_bytes(length) as usize];
            stream.read_exact(&mut frame).unwrap();
            stream.write_all(&length).unwrap();
            stream.write_all(&frame).unwrap();
        });
        assert!(exchange(
            address,
            &crate::crypto::random_key(),
            "Password:".into(),
            AuthKind::Secret
        )
        .is_err());
        worker.join().unwrap();
    }

    #[test]
    fn bounded_frames_reject_invalid_size_without_a_prompt() {
        let (bridge, prompts) = bridge();
        let mut stream = TcpStream::connect(bridge.address).unwrap();
        stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
        stream
            .write_all(&((MAX_FRAME + 1) as u32).to_be_bytes())
            .unwrap();
        let mut response = [0_u8; 1];
        assert_eq!(stream.read(&mut response).unwrap(), 0);
        assert!(prompts.try_recv().is_err());
    }

    #[test]
    fn raw_ready_requires_authenticated_watch_and_control_only_worker_ends_without_cancel() {
        let (mut bridge, prompts) = bridge();
        let (sent, ready) = mpsc::channel();
        let (authenticated, authentication) = mpsc::channel();
        bridge
            .track_shell(
                true,
                move || {
                    authenticated.send(()).unwrap();
                },
                move |result| sent.send(result).map_err(|error| error.to_string()),
            )
            .unwrap();
        let mut premature =
            connect_control(bridge.address, &bridge.state.key, &ControlRequest::RawReady).unwrap();
        let mut byte = [0];
        assert_eq!(premature.read(&mut byte).unwrap(), 0);
        assert!(ready.try_recv().is_err());
        assert!(authentication.try_recv().is_err());

        let mut watcher = connect_control(
            bridge.address,
            &bridge.state.key,
            &ControlRequest::WatchStart,
        )
        .unwrap();
        assert!(matches!(
            read_frame(&mut watcher, &bridge.state.key, CONTROL_REPLY_AAD).unwrap(),
            ControlReply::Watching
        ));
        assert_eq!(authentication.try_recv(), Ok(()));
        assert!(authentication.try_recv().is_err());
        assert!(
            ready.try_recv().is_err(),
            "Watch setup must not announce raw input"
        );
        write_frame(
            &mut watcher,
            &bridge.state.key,
            CONTROL_REQUEST_AAD,
            &ControlRequest::RawReady,
        )
        .unwrap();
        assert!(matches!(
            read_frame(&mut watcher, &bridge.state.key, CONTROL_REPLY_AAD).unwrap(),
            ControlReply::Done
        ));
        assert!(ready.recv_timeout(IO_TIMEOUT).unwrap().is_ok());
        bridge.worker.take().unwrap().join().unwrap().unwrap();
        assert!(!bridge.is_cancelled());
        assert!(TcpStream::connect(bridge.address).is_err());
        assert!(prompts.try_recv().is_err());
    }

    #[test]
    fn an_async_log_checkpoint_cannot_delay_the_authenticated_watch_ack_or_fail_raw_ready() {
        let (mut bridge, _) = bridge();
        let (sent, ready) = mpsc::channel();
        let (entered, checkpoint_started) = mpsc::channel();
        let (failed, checkpoint_failed) = mpsc::channel();
        let (release, blocked) = mpsc::sync_channel(1);
        let blocked = Arc::new(Mutex::new(blocked));
        bridge
            .track_shell(
                true,
                move || {
                    let entered = entered.clone();
                    let failed = failed.clone();
                    let blocked = blocked.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        entered.send(()).unwrap();
                        blocked
                            .lock()
                            .unwrap()
                            .recv_timeout(IO_TIMEOUT * 2)
                            .unwrap();
                        failed.send("fixture checkpoint failed").unwrap();
                    });
                },
                move |result| sent.send(result).map_err(|error| error.to_string()),
            )
            .unwrap();
        let mut watcher = connect_control(
            bridge.address,
            &bridge.state.key,
            &ControlRequest::WatchStart,
        )
        .unwrap();
        assert!(matches!(
            read_frame(&mut watcher, &bridge.state.key, CONTROL_REPLY_AAD).unwrap(),
            ControlReply::Watching
        ));
        checkpoint_started.recv_timeout(IO_TIMEOUT).unwrap();
        assert!(checkpoint_failed.try_recv().is_err());
        assert!(ready.try_recv().is_err());
        release.send(()).unwrap();
        assert_eq!(
            checkpoint_failed.recv_timeout(IO_TIMEOUT).unwrap(),
            "fixture checkpoint failed"
        );
        write_frame(
            &mut watcher,
            &bridge.state.key,
            CONTROL_REQUEST_AAD,
            &ControlRequest::RawReady,
        )
        .unwrap();
        assert!(matches!(
            read_frame(&mut watcher, &bridge.state.key, CONTROL_REPLY_AAD).unwrap(),
            ControlReply::Done
        ));
        assert!(ready.recv_timeout(IO_TIMEOUT).unwrap().is_ok());
        bridge.worker.take().unwrap().join().unwrap().unwrap();
        assert!(!bridge.is_cancelled());
    }

    #[test]
    fn prompt_frame_and_wrong_aad_cannot_signal_raw_ready() {
        let (bridge, prompts) = bridge();
        let (sent, ready) = mpsc::channel();
        bridge
            .track_shell(
                false,
                || {},
                move |result| sent.send(result).map_err(|error| error.to_string()),
            )
            .unwrap();
        let mut forged = TcpStream::connect(bridge.address).unwrap();
        forged.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
        forged.write_all(&CONTROL_MAGIC).unwrap();
        write_frame(
            &mut forged,
            &bridge.state.key,
            REQUEST_AAD,
            &ControlRequest::WatchStart,
        )
        .unwrap();
        let mut byte = [0];
        assert_eq!(forged.read(&mut byte).unwrap(), 0);
        assert!(ready.try_recv().is_err());

        let key = bridge.state.key.clone();
        let address = bridge.address;
        let prompt = thread::spawn(move || {
            exchange(
                address,
                &key,
                "--termfaro-control raw-ready".into(),
                AuthKind::Secret,
            )
        });
        let question = prompts.recv_timeout(IO_TIMEOUT).unwrap();
        assert_eq!(question.prompt, "--termfaro-control raw-ready");
        assert!(ready.try_recv().is_err());
        bridge
            .answer(&question.prompt_id, Some("fixture".into()))
            .unwrap();
        assert_eq!(prompt.join().unwrap().unwrap().unwrap().as_str(), "fixture");
    }

    #[test]
    fn raw_watcher_failure_is_explicit_and_managed_auth_bridge_remains_available() {
        let (bridge, prompts) = bridge();
        let (sent, ready) = mpsc::channel();
        bridge
            .track_shell(
                false,
                || {},
                move |result| sent.send(result).map_err(|error| error.to_string()),
            )
            .unwrap();
        let mut watcher = connect_control(
            bridge.address,
            &bridge.state.key,
            &ControlRequest::WatchStart,
        )
        .unwrap();
        let _: ControlReply =
            read_frame(&mut watcher, &bridge.state.key, CONTROL_REPLY_AAD).unwrap();
        write_frame(
            &mut watcher,
            &bridge.state.key,
            CONTROL_REQUEST_AAD,
            &ControlRequest::Failed {
                message: "kernel mode unavailable".into(),
            },
        )
        .unwrap();
        assert!(matches!(
            read_frame(&mut watcher, &bridge.state.key, CONTROL_REPLY_AAD).unwrap(),
            ControlReply::Done
        ));
        assert_eq!(
            ready.recv_timeout(IO_TIMEOUT).unwrap().unwrap_err(),
            "kernel mode unavailable"
        );
        assert!(!bridge.is_cancelled());
        let key = bridge.state.key.clone();
        let address = bridge.address;
        let request =
            thread::spawn(move || exchange(address, &key, "Password:".into(), AuthKind::Secret));
        let prompt = prompts.recv_timeout(IO_TIMEOUT).unwrap();
        bridge
            .answer(&prompt.prompt_id, Some("fixture".into()))
            .unwrap();
        assert!(request.join().unwrap().unwrap().is_some());
        assert!(ready.try_recv().is_err());
    }

    #[test]
    fn cancellation_closes_active_raw_watcher_without_ready() {
        let (mut bridge, _) = bridge();
        let (sent, ready) = mpsc::channel();
        bridge
            .track_shell(
                true,
                || {},
                move |result| sent.send(result).map_err(|error| error.to_string()),
            )
            .unwrap();
        let mut watcher = connect_control(
            bridge.address,
            &bridge.state.key,
            &ControlRequest::WatchStart,
        )
        .unwrap();
        assert!(matches!(
            read_frame(&mut watcher, &bridge.state.key, CONTROL_REPLY_AAD).unwrap(),
            ControlReply::Watching
        ));
        bridge.cancel().unwrap();
        let mut byte = [0];
        assert_eq!(watcher.read(&mut byte).unwrap(), 0);
        bridge.worker.take().unwrap().join().unwrap().unwrap();
        assert!(ready.try_recv().is_err());
    }

    #[test]
    fn watcher_disconnect_is_reported_as_failure_once() {
        let (mut bridge, _) = bridge();
        let (sent, ready) = mpsc::channel();
        bridge
            .track_shell(
                true,
                || {},
                move |result| sent.send(result).map_err(|error| error.to_string()),
            )
            .unwrap();
        let mut watcher = connect_control(
            bridge.address,
            &bridge.state.key,
            &ControlRequest::WatchStart,
        )
        .unwrap();
        let _: ControlReply =
            read_frame(&mut watcher, &bridge.state.key, CONTROL_REPLY_AAD).unwrap();
        drop(watcher);
        assert!(ready.recv_timeout(IO_TIMEOUT).unwrap().is_err());
        bridge.worker.take().unwrap().join().unwrap().unwrap();
        assert!(ready.try_recv().is_err());
    }

    #[test]
    #[cfg(unix)]
    #[ignore = "Set TERMFARO_TEST_ASKPASS_EXE to the built Termfaro binary"]
    fn real_local_command_helper_observes_kernel_raw_and_cancel_closes_watcher() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        for cancel in [false, true] {
            let (mut bridge, _) = bridge();
            let (sent, ready) = mpsc::channel();
            let (authenticated, authentication) = mpsc::channel();
            bridge
                .track_shell(
                    true,
                    move || {
                        authenticated.send(()).unwrap();
                    },
                    move |result| sent.send(result).map_err(|error| error.to_string()),
                )
                .unwrap();
            let pair = native_pty_system()
                .openpty(PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .unwrap();
            let fd = pair.master.as_raw_fd().unwrap();
            let mut command = CommandBuilder::new("/bin/sh");
            command.args([
                "-c",
                &format!(
                    "{}; printf LAUNCHER_DONE; exec /bin/sleep 20",
                    crate::ssh_ready::local_command()
                ),
            ]);
            bridge.configure_control_pty(&mut command).unwrap();
            assert!(authentication.try_recv().is_err());
            let mut child = pair.slave.spawn_command(command).unwrap();
            drop(pair.slave);
            let mut reader = pair.master.try_clone_reader().unwrap();
            let mut poll = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            assert!(unsafe { libc::poll(&mut poll, 1, 5000) } > 0);
            let mut output = [0; 64];
            let length = reader.read(&mut output).unwrap();
            assert_eq!(&output[..length], b"LAUNCHER_DONE");
            assert_eq!(authentication.try_recv(), Ok(()));
            assert!(
                ready.try_recv().is_err(),
                "A returned LocalCommand still has canonical input"
            );
            if cancel {
                bridge.cancel().unwrap();
            } else {
                let mut mode = std::mem::MaybeUninit::<libc::termios>::uninit();
                assert_eq!(unsafe { libc::tcgetattr(fd, mode.as_mut_ptr()) }, 0);
                let mut mode = unsafe { mode.assume_init() };
                unsafe { libc::cfmakeraw(&mut mode) };
                assert_eq!(unsafe { libc::tcsetattr(fd, libc::TCSANOW, &mode) }, 0);
                assert!(ready.recv_timeout(IO_TIMEOUT).unwrap().is_ok());
            }
            bridge.worker.take().unwrap().join().unwrap().unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
            let end = Instant::now() + IO_TIMEOUT;
            loop {
                poll.revents = 0;
                let result = unsafe { libc::poll(&mut poll, 1, 50) };
                assert!(result >= 0);
                if poll.revents & libc::POLLHUP != 0 {
                    break;
                }
                assert!(
                    Instant::now() < end,
                    "The cancelled watcher retained the slave PTY"
                );
            }
            if cancel {
                assert!(ready.try_recv().is_err());
            }
        }
    }

    #[test]
    #[cfg(unix)]
    #[ignore = "Set TERMFARO_TEST_ASKPASS_EXE to the built Termfaro binary"]
    fn real_raw_watcher_exits_on_bridge_eof_without_a_parent_signal() {
        use std::os::fd::{FromRawFd, OwnedFd};
        let executable =
            std::env::var_os("TERMFARO_TEST_ASKPASS_EXE").expect("Build Termfaro first");
        let (mut bridge, _) = bridge();
        let (sent, ready) = mpsc::channel();
        bridge
            .track_shell(
                true,
                || {},
                move |result| sent.send(result).map_err(|error| error.to_string()),
            )
            .unwrap();
        let mut master = -1;
        let mut slave = -1;
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        let _master = unsafe { OwnedFd::from_raw_fd(master) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        let mut command = Command::new(executable);
        bridge.configure(&mut command).unwrap();
        let mut child = command
            .args([crate::ssh_ready::CONTROL_FLAG, crate::ssh_ready::WATCH_RAW])
            .stdin(Stdio::from(slave))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        crate::ssh_ready::read_setup_ack(child.stdout.as_mut().unwrap()).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        assert!(ready.try_recv().is_err());
        bridge.cancel().unwrap();
        bridge.worker.take().unwrap().join().unwrap().unwrap();
        let deadline = Instant::now() + IO_TIMEOUT;
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(1));
                break;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("The raw watcher ignored bridge EOF without a parent signal");
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(ready.try_recv().is_err());
    }

    #[test]
    fn confirms_only_explicit_confirmation_prompts() {
        assert_eq!(
            prompt_kind(
                "Are you sure you want to continue connecting (yes/no/[fingerprint])?",
                ""
            ),
            AuthKind::Confirm
        );
        assert_eq!(
            prompt_kind("Allow operation?", "confirm"),
            AuthKind::Confirm
        );
        assert_eq!(prompt_kind("Password:", ""), AuthKind::Secret);
        assert_eq!(
            prompt_kind("Verification code:", "unexpected"),
            AuthKind::Secret
        );
        assert!(validate_answer(&"x".repeat(MAX_ANSWER + 1)).is_err());
        assert!(validate_answer("nul\0secret").is_err());
    }

    #[test]
    #[ignore = "Set TERMFARO_TEST_ASKPASS_EXE to the built Termfaro binary"]
    fn malformed_control_invocations_exit_before_desktop_startup() {
        let executable =
            std::env::var_os("TERMFARO_TEST_ASKPASS_EXE").expect("Build Termfaro first");
        for arguments in [
            vec![crate::ssh_ready::CONTROL_FLAG],
            vec![
                crate::ssh_ready::CONTROL_FLAG,
                crate::ssh_ready::START_WATCH,
            ],
            vec![crate::ssh_ready::CONTROL_FLAG, "unknown", "extra"],
        ] {
            for partial_environment in [false, true] {
                let mut command = Command::new(&executable);
                command
                    .args(&arguments)
                    .env_remove(MODE)
                    .env_remove(ADDRESS)
                    .env_remove(KEY)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                if partial_environment {
                    command.env(MODE, "1");
                }
                let mut child = command.spawn().unwrap();
                let deadline = Instant::now() + IO_TIMEOUT;
                loop {
                    if let Some(status) = child.try_wait().unwrap() {
                        assert_eq!(status.code(), Some(1));
                        break;
                    }
                    if Instant::now() >= deadline {
                        child.kill().unwrap();
                        child.wait().unwrap();
                        panic!("Malformed helper invocation did not exit before desktop startup");
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                let output = child.wait_with_output().unwrap();
                assert!(output.stdout.is_empty());
                assert!(output.stderr.is_empty());
            }
        }
    }

    #[test]
    #[ignore = "Set TERMFARO_TEST_ASKPASS_EXE to the built Termfaro binary"]
    fn real_executable_helper_confirm_password_and_cancel() {
        use std::process::{Child, Stdio};
        fn output(mut child: Child) -> std::process::Output {
            let deadline = Instant::now() + Duration::from_secs(5);
            while child.try_wait().unwrap().is_none() {
                if Instant::now() >= deadline {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    panic!("Askpass helper did not terminate");
                }
                thread::sleep(Duration::from_millis(20));
            }
            child.wait_with_output().unwrap()
        }
        let executable = std::env::var_os("TERMFARO_TEST_ASKPASS_EXE")
            .expect("Build Termfaro and set TERMFARO_TEST_ASKPASS_EXE");
        let (bridge, prompts) = bridge();
        let (authenticated, authentication) = mpsc::channel();
        bridge
            .track_shell(
                false,
                move || {
                    authenticated.send(()).unwrap();
                },
                |_| Ok(()),
            )
            .unwrap();
        for (prompt, hint, kind, answer) in [
            (
                "Are you sure you want to continue connecting (yes/no/[fingerprint])?",
                "",
                AuthKind::Confirm,
                "yes",
            ),
            (
                "Enter passphrase for key 'fixture':",
                "",
                AuthKind::Secret,
                "fixture-only-passphrase",
            ),
            ("Password:", "", AuthKind::Secret, "fixture-only-password"),
            ("Verification code:", "", AuthKind::Secret, "123456"),
        ] {
            let mut command = Command::new(&executable);
            bridge.configure(&mut command).unwrap();
            let child = command
                .arg(prompt)
                .env("SSH_ASKPASS_PROMPT", hint)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let event = prompts.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(event.kind, kind);
            if prompt == "Password:" {
                bridge
                    .answer_saved_password(&event.prompt_id, Zeroizing::new(answer.into()))
                    .unwrap();
            } else {
                bridge
                    .answer(&event.prompt_id, Some(answer.into()))
                    .unwrap();
            }
            let result = output(child);
            assert!(result.status.success());
            assert_eq!(result.stdout, format!("{answer}\n").as_bytes());
            assert!(result.stderr.is_empty());
            assert!(
                authentication.try_recv().is_err(),
                "An askpass answer is not a successful SSH login"
            );
        }
        let mut command = Command::new(&executable);
        bridge.configure(&mut command).unwrap();
        let child = command
            .arg("Password:")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let event = prompts.recv_timeout(Duration::from_secs(3)).unwrap();
        bridge.answer(&event.prompt_id, None).unwrap();
        let result = output(child);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
        assert!(authentication.try_recv().is_err());

        let reads = Arc::new(AtomicUsize::new(0));
        let password_reads = reads.clone();
        let (sender, prompts) = mpsc::channel();
        let automatic = AuthBridge::start_with_password(
            &password_host(),
            move || {
                password_reads.fetch_add(1, Ordering::SeqCst);
                Ok(Zeroizing::new("fixture-auto-password".into()))
            },
            move |prompt| sender.send(prompt).map_err(|_| "UI closed".into()),
        )
        .unwrap();
        for (prompt, manual_answer, expected) in [
            (
                "user#用户@domain@server.example's password: ",
                None,
                "fixture-auto-password",
            ),
            (
                "(user#用户@domain@server.example) Verification code:",
                Some("123456"),
                "123456",
            ),
            (
                "(user#用户@domain@server.example) Password:",
                Some("fixture-manual-retry"),
                "fixture-manual-retry",
            ),
        ] {
            let mut command = Command::new(&executable);
            automatic.configure(&mut command).unwrap();
            let child = command
                .arg(prompt)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            if let Some(answer) = manual_answer {
                let event = prompts.recv_timeout(Duration::from_secs(3)).unwrap();
                assert_eq!(event.prompt, prompt);
                automatic
                    .answer(&event.prompt_id, Some(answer.into()))
                    .unwrap();
            }
            let result = output(child);
            assert!(result.status.success());
            assert_eq!(result.stdout, format!("{expected}\n").as_bytes());
            assert!(result.stderr.is_empty());
            assert!(prompts.try_recv().is_err());
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        let mut command = Command::new(&executable);
        automatic.configure(&mut command).unwrap();
        let child = command
            .arg("Password:")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let event = prompts.recv_timeout(Duration::from_secs(3)).unwrap();
        automatic.answer(&event.prompt_id, None).unwrap();
        let result = output(child);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }
}
