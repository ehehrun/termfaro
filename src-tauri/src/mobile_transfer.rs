use crate::{
    credentials,
    models::{Credential, Host},
    storage,
};
use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use p256::{ecdh::diffie_hellman, elliptic_curve::sec1::ToEncodedPoint, PublicKey, SecretKey};
use rand::{rngs::OsRng, RngCore};
use ring::hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    net::Ipv4Addr,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::ipc::Channel;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::Notify,
    task::JoinSet,
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const LIFETIME: Duration = Duration::from_secs(180);
const MAX_FRAME: usize = 16 * 1024 * 1024;
const MAX_PLAINTEXT: usize = MAX_FRAME - 28;
static GENERATION: AtomicU64 = AtomicU64::new(0);
static ACTIVE: Mutex<Option<Arc<TransferSession>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    WaitingForPhone,
    AwaitingConfirmation,
    Sending,
    AwaitingImport,
    Imported,
    Cancelled,
    Expired,
    Failed,
}

impl Phase {
    fn terminal(self) -> bool {
        matches!(
            self,
            Self::Imported | Self::Cancelled | Self::Expired | Self::Failed
        )
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTransferStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    state: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmation_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTransferStart {
    id: String,
    qr_data_url: String,
    expires_at: u64,
    host_count: usize,
    credential_count: usize,
}

#[derive(Serialize)]
pub struct TransferAddress {
    name: String,
    address: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransferTransport {
    #[default]
    Lan,
    ApplePeer,
}

impl TransferTransport {
    fn version(self) -> u32 {
        match self {
            Self::Lan => 1,
            Self::ApplePeer => 2,
        }
    }

    fn context(self) -> &'static [u8] {
        match self {
            Self::Lan => b"termato-transfer-v1\0",
            Self::ApplePeer => b"Termfaro transfer v2\0applePeer\0",
        }
    }
}

enum TransferListener {
    Lan(TcpListener),
    #[cfg(target_os = "macos")]
    ApplePeer(crate::apple_peer::PeerListener),
}

impl From<TcpListener> for TransferListener {
    fn from(listener: TcpListener) -> Self {
        Self::Lan(listener)
    }
}

impl TransferListener {
    async fn accept(&mut self) -> Result<TransferStream, String> {
        match self {
            Self::Lan(listener) => listener
                .accept()
                .await
                .map(|(stream, _)| TransferStream::Lan(stream))
                .map_err(|error| error.to_string()),
            #[cfg(target_os = "macos")]
            Self::ApplePeer(listener) => listener.accept().await.map(TransferStream::ApplePeer),
        }
    }
}

enum TransferStream {
    Lan(TcpStream),
    #[cfg(target_os = "macos")]
    ApplePeer(crate::apple_peer::PeerStream),
}

impl AsyncRead for TransferStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        output: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Lan(stream) => Pin::new(stream).poll_read(cx, output),
            #[cfg(target_os = "macos")]
            Self::ApplePeer(stream) => Pin::new(stream).poll_read(cx, output),
        }
    }
}

impl AsyncWrite for TransferStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Lan(stream) => Pin::new(stream).poll_write(cx, bytes),
            #[cfg(target_os = "macos")]
            Self::ApplePeer(stream) => Pin::new(stream).poll_write(cx, bytes),
        }
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Lan(stream) => Pin::new(stream).poll_flush(cx),
            #[cfg(target_os = "macos")]
            Self::ApplePeer(stream) => Pin::new(stream).poll_flush(cx),
        }
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Lan(stream) => Pin::new(stream).poll_shutdown(cx),
            #[cfg(target_os = "macos")]
            Self::ApplePeer(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TransferPayload {
    version: u32,
    hosts: Vec<Host>,
    credentials: Vec<Credential>,
    passwords: HashMap<String, Zeroizing<String>>,
    private_keys: HashMap<String, Zeroizing<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Hello {
    version: u32,
    session_id: String,
    public_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    status: ReceiptStatus,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ReceiptStatus {
    Imported,
    Cancelled,
}

struct TransferSession {
    id: String,
    directory: PathBuf,
    generation: u64,
    deadline: Instant,
    host_ids: Vec<String>,
    credential_ids: Vec<String>,
    transport: TransferTransport,
    phase: Mutex<Phase>,
    status: Channel<DeviceTransferStatus>,
    cancel: CancellationToken,
    approval: Notify,
}

impl TransferSession {
    fn publish(&self, state: Phase, confirmation_code: Option<String>) -> Result<(), String> {
        let mut phase = self.phase.lock().map_err(|_| "传输状态锁不可用。")?;
        if phase.terminal() {
            return Err("传输已结束。".into());
        }
        *phase = state;
        self.status
            .send(DeviceTransferStatus {
                id: Some(self.id.clone()),
                state,
                confirmation_code,
                error: None,
            })
            .map_err(|error| error.to_string())
    }

    fn end(&self, state: Phase, error: Option<String>) -> Result<(), String> {
        let mut phase = self.phase.lock().map_err(|_| "传输状态锁不可用。")?;
        if phase.terminal() {
            return Ok(());
        }
        *phase = state;
        self.cancel.cancel();
        self.status
            .send(DeviceTransferStatus {
                id: Some(self.id.clone()),
                state,
                confirmation_code: None,
                error,
            })
            .map_err(|error| error.to_string())
    }

    fn context_valid(&self) -> Result<(), String> {
        if self.cancel.is_cancelled() || GENERATION.load(Ordering::SeqCst) != self.generation {
            return Err("传输已取消或数据目录上下文已改变。".into());
        }
        Ok(())
    }
}

// Called only under STORAGE_LOCK by storage/provider mutation paths. Network
// tasks never retain that lock or acquire it while holding ACTIVE/phase locks.
pub(crate) fn invalidate_context() -> Result<(), String> {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let previous = ACTIVE.lock().map_err(|_| "设备传输锁不可用。")?.take();
    if let Some(previous) = previous {
        previous.end(Phase::Cancelled, None)?;
    }
    Ok(())
}

fn active(id: &str) -> Result<Arc<TransferSession>, String> {
    ACTIVE
        .lock()
        .map_err(|_| "设备传输锁不可用。")?
        .as_ref()
        .filter(|session| session.id == id)
        .cloned()
        .ok_or_else(|| "设备传输已结束或标识已失效。".into())
}

#[tauri::command]
pub fn cancel_device_transfer(id: String) -> Result<(), String> {
    let session = ACTIVE
        .lock()
        .map_err(|_| "设备传输锁不可用。")?
        .as_ref()
        .filter(|session| session.id == id)
        .cloned();
    match session {
        Some(session) => session.end(Phase::Cancelled, None),
        None => Ok(()),
    }
}

#[tauri::command]
pub fn approve_device_transfer(id: String) -> Result<(), String> {
    let session = active(&id)?;
    session.context_valid()?;
    let mut phase = session.phase.lock().map_err(|_| "传输状态锁不可用。")?;
    if *phase != Phase::AwaitingConfirmation {
        return Err("手机尚未验证或传输已批准，不能发送。".into());
    }
    *phase = Phase::Sending;
    session
        .status
        .send(DeviceTransferStatus {
            id: Some(session.id.clone()),
            state: Phase::Sending,
            confirmation_code: None,
            error: None,
        })
        .map_err(|error| error.to_string())?;
    drop(phase);
    session.approval.notify_one();
    Ok(())
}

fn private_interface(address: Ipv4Addr) -> bool {
    address.is_private() || address.is_link_local()
}

#[tauri::command]
pub fn get_transfer_addresses() -> Result<Vec<TransferAddress>, String> {
    let mut seen = HashSet::new();
    let mut addresses = Vec::new();
    for interface in
        if_addrs::get_if_addrs().map_err(|error| format!("无法枚举局域网接口：{error}"))?
    {
        if let std::net::IpAddr::V4(ip) = interface.ip() {
            if private_interface(ip) && seen.insert(ip) {
                addresses.push(TransferAddress {
                    name: interface.name,
                    address: ip.to_string(),
                });
            }
        }
    }
    addresses.sort_by(|a, b| a.name.cmp(&b.name).then(a.address.cmp(&b.address)));
    Ok(addresses)
}

fn selected_hosts(directory: &Path, key: &[u8; 32], ids: &[String]) -> Result<Vec<Host>, String> {
    let selected: HashSet<_> = ids.iter().map(String::as_str).collect();
    if selected.len() != ids.len() {
        return Err("主机选择包含重复标识。".into());
    }
    let mut workspace = storage::read_workspace_readonly(directory, key)?;
    workspace
        .hosts
        .retain(|host| selected.contains(host.id.as_str()));
    if workspace.hosts.len() != ids.len() {
        return Err("选中的主机已删除，请重新选择。".into());
    }
    if workspace.hosts.iter().any(|host| !host.protocol.is_ssh()) {
        return Err("手机目前只支持扫码接收 SSH 主机。".into());
    }
    Ok(workspace.hosts)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn start_device_transfer(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    host_ids: Vec<String>,
    credential_ids: Vec<String>,
    address: String,
    transport: Option<TransferTransport>,
    expected_directory: String,
    status: Channel<DeviceTransferStatus>,
) -> Result<DeviceTransferStart, String> {
    let requested_generation = GENERATION.load(Ordering::SeqCst);
    let transport = transport.unwrap_or_default();
    #[cfg(not(target_os = "macos"))]
    if transport == TransferTransport::ApplePeer {
        return Err("附近设备直连仅支持 Mac 与 iPhone/iPad，请选择局域网传输。".into());
    }
    if window.label() != "main" {
        return Err("请在主窗口显式开启设备传输。".into());
    }
    let worker_app = app.clone();
    let prepare_address = address.clone();
    let (session, secret, id, expires_at) = tauri::async_runtime::spawn_blocking(move || {
        if host_ids.is_empty() && credential_ids.is_empty() {
            return Err("请先选择需要发送的主机或凭据。".into());
        }
        if host_ids.len() > 10_000
            || credential_ids.len() > 10_000
            || credential_ids.iter().collect::<HashSet<_>>().len() != credential_ids.len()
        {
            return Err("传输选择过多或包含重复凭据。".into());
        }
        if transport == TransferTransport::Lan
            && !get_transfer_addresses()?
                .iter()
                .any(|item| item.address == prepare_address)
        {
            return Err("请选择当前可用的私有 IPv4 局域网接口。".into());
        }
        if transport == TransferTransport::ApplePeer && !prepare_address.is_empty() {
            return Err("附近设备直连不能指定局域网地址。".into());
        }
        storage::with_unlocked_storage(&app, |directory, key| {
            if directory != Path::new(&expected_directory) {
                return Err("数据目录已切换，请重新选择传输内容。".into());
            }
            selected_hosts(directory, key, &host_ids)?;
            let mut active = ACTIVE.lock().map_err(|_| "设备传输锁不可用。")?;
            if GENERATION.load(Ordering::SeqCst) != requested_generation {
                return Err("数据目录或主窗口上下文已改变，请重新发起传输。".into());
            }
            if let Some(previous) = active.as_ref() {
                if !previous
                    .phase
                    .lock()
                    .map_err(|_| "传输状态锁不可用。")?
                    .terminal()
                {
                    return Err("已有设备传输会话，请先关闭。".into());
                }
            }
            let mut id = [0_u8; 16];
            OsRng.fill_bytes(&mut id);
            let text_id = hex(&id);
            // ring's EphemeralPrivateKey is consumed by one agreement. P-256's
            // reusable SecretKey lets invalid, unproved peers leave this QR valid.
            let secret = SecretKey::random(&mut OsRng);
            let expires_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_millis() as u64
                + LIFETIME.as_millis() as u64;
            let session = Arc::new(TransferSession {
                id: text_id,
                directory: directory.to_owned(),
                generation: requested_generation,
                deadline: Instant::now() + LIFETIME,
                host_ids,
                credential_ids,
                transport,
                phase: Mutex::new(Phase::WaitingForPhone),
                status,
                cancel: CancellationToken::new(),
                approval: Notify::new(),
            });
            *active = Some(session.clone());
            Ok((session, secret, id, expires_at))
        })
    })
    .await
    .map_err(|error| error.to_string())??;
    if let Err(error) = session.publish(Phase::WaitingForPhone, None) {
        session.end(Phase::Cancelled, None)?;
        return Err(error);
    }
    let create = async {
        let (listener, port) = match transport {
            TransferTransport::Lan => {
                let listener = TcpListener::bind((address.as_str(), 0))
                    .await
                    .map_err(|error| format!("无法开启局域网传输：{error}"))?;
                let port = listener
                    .local_addr()
                    .map_err(|error| error.to_string())?
                    .port();
                (TransferListener::Lan(listener), Some(port))
            }
            #[cfg(target_os = "macos")]
            TransferTransport::ApplePeer => {
                let listener =
                    crate::apple_peer::PeerListener::bind(&format!("tf-{}", session.id)).await?;
                (TransferListener::ApplePeer(listener), None)
            }
            #[cfg(not(target_os = "macos"))]
            TransferTransport::ApplePeer => unreachable!(),
        };
        session.context_valid()?;
        let public = secret.public_key().to_encoded_point(false);
        let uri = match port {
            Some(port) => format!(
                "termfaro://transfer?v=1&address={address}&port={port}&id={}&publicKey={}",
                session.id,
                URL_SAFE_NO_PAD.encode(public.as_bytes())
            ),
            None => format!(
                "termfaro://transfer?v=2&transport=applePeer&id={}&publicKey={}",
                session.id,
                URL_SAFE_NO_PAD.encode(public.as_bytes())
            ),
        };
        let svg = qrcode::QrCode::new(uri.as_bytes())
            .map_err(|error| error.to_string())?
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(320, 320)
            .build();
        let response = DeviceTransferStart {
            id: session.id.clone(),
            qr_data_url: format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg)),
            expires_at,
            host_count: session.host_ids.len(),
            credential_count: session.credential_ids.len(),
        };
        Ok::<_, String>((listener, response))
    };
    let prepared = tokio::select! {
        biased;
        _ = session.cancel.cancelled() => return Err("本次传输已取消。".into()),
        _ = tokio::time::sleep_until(session.deadline) => {
            session.end(Phase::Expired, None)?;
            return Err("二维码准备超时，请重新发起。".into());
        }
        result = create => result,
    };
    let (listener, response) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            session.end(Phase::Failed, Some(error.clone()))?;
            return Err(error);
        }
    };
    let worker = session.clone();
    tauri::async_runtime::spawn(async move {
        let result = async {
            let app = worker_app;
            serve(&worker, listener, secret, id, move |session| {
                let app = app.clone();
                async move {
                    tauri::async_runtime::spawn_blocking(move || snapshot(&app, &session))
                        .await
                        .map_err(|error| error.to_string())?
                }
            })
            .await
        };
        drive(&worker, result).await;
    });
    Ok(response)
}

async fn drive(
    session: &TransferSession,
    work: impl std::future::Future<Output = Result<Phase, String>>,
) {
    let ending = tokio::select! {
        biased;
        _ = session.cancel.cancelled() => return,
        _ = tokio::time::sleep_until(session.deadline) => (Phase::Expired, None),
        result = work => match result { Ok(phase) => (phase, None), Err(error) => (Phase::Failed, Some(error)) },
    };
    if let Err(error) = session.end(ending.0, ending.1) {
        eprintln!("Termfaro transfer status: {error}");
    }
}

fn snapshot(
    app: &tauri::AppHandle,
    session: &TransferSession,
) -> Result<Zeroizing<Vec<u8>>, String> {
    storage::with_unlocked_storage(app, |directory, key| {
        session.context_valid()?;
        if directory != session.directory {
            return Err("传输数据目录已改变。".into());
        }
        let hosts = selected_hosts(directory, key, &session.host_ids)?;
        let store = credentials::transfer_credentials(directory, key, &session.credential_ids)?;
        let payload = TransferPayload {
            version: 1,
            hosts,
            credentials: store.credentials,
            passwords: store.passwords,
            private_keys: store.private_keys,
        };
        let bytes =
            Zeroizing::new(serde_json::to_vec(&payload).map_err(|error| error.to_string())?);
        if bytes.len() > MAX_PLAINTEXT {
            return Err("所选内容超过 16 MiB 传输限制，请减少选择。".into());
        }
        Ok(bytes)
    })
}

struct TransferCrypto {
    key: Zeroizing<[u8; 32]>,
    base: Vec<u8>,
}

impl TransferCrypto {
    fn derive(
        secret: &SecretKey,
        peer: &[u8],
        id: &[u8; 16],
        desktop: &[u8],
        phone: &[u8],
        transport: TransferTransport,
    ) -> Result<Self, String> {
        if peer.len() != 65 || peer.first() != Some(&4) {
            return Err("无效的 P-256 公钥格式。".into());
        }
        let peer = PublicKey::from_sec1_bytes(peer).map_err(|_| "无效的 P-256 曲线公钥。")?;
        let shared = diffie_hellman(secret.to_nonzero_scalar(), peer.as_affine());
        let mut base = transport.context().to_vec();
        base.extend_from_slice(id);
        base.extend_from_slice(desktop);
        base.extend_from_slice(phone);
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, id).extract(shared.raw_secret_bytes());
        let mut key = Zeroizing::new([0_u8; 32]);
        prk.expand(&[base.as_slice()], hkdf::HKDF_SHA256)
            .map_err(|_| "无法派生传输密钥。")?
            .fill(key.as_mut())
            .map_err(|_| "无法派生传输密钥。")?;
        Ok(Self { key, base })
    }

    fn code(&self, challenge: &[u8; 32]) -> String {
        let digest = Sha256::new()
            .chain_update(self.key.as_slice())
            .chain_update(&self.base)
            .chain_update(b"confirm")
            .chain_update(challenge)
            .finalize();
        format!(
            "{:06}",
            u32::from_be_bytes(digest[..4].try_into().unwrap()) % 1_000_000
        )
    }

    fn aad(&self, kind: &str) -> Vec<u8> {
        let mut aad = self.base.clone();
        aad.extend_from_slice(kind.as_bytes());
        aad
    }

    fn seal(&self, plaintext: &[u8], kind: &str) -> Result<Vec<u8>, String> {
        if plaintext.len() > MAX_PLAINTEXT {
            return Err("传输正文过大。".into());
        }
        let mut nonce = [0_u8; 12];
        OsRng.fill_bytes(&mut nonce);
        let cipher =
            Aes256Gcm::new_from_slice(self.key.as_slice()).map_err(|error| error.to_string())?;
        let encrypted = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: &self.aad(kind),
                },
            )
            .map_err(|_| "传输加密失败。")?;
        let mut frame = nonce.to_vec();
        frame.extend_from_slice(&encrypted);
        Ok(frame)
    }

    fn open(&self, frame: &[u8], kind: &str) -> Result<Zeroizing<Vec<u8>>, String> {
        if frame.len() < 28 || frame.len() > MAX_FRAME {
            return Err("无效的加密帧长度。".into());
        }
        Aes256Gcm::new_from_slice(self.key.as_slice())
            .map_err(|error| error.to_string())?
            .decrypt(
                Nonce::from_slice(&frame[..12]),
                Payload {
                    msg: &frame[12..],
                    aad: &self.aad(kind),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| "传输认证失败，数据未被接受。".into())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn read_frame(
    stream: &mut (impl AsyncRead + Unpin),
    limit: usize,
) -> Result<Vec<u8>, String> {
    let length = stream
        .read_u32()
        .await
        .map_err(|error| format!("读取传输帧失败：{error}"))? as usize;
    if length == 0 || length > limit {
        return Err("传输帧长度超过限制。".into());
    }
    let mut bytes = vec![0; length];
    stream
        .read_exact(&mut bytes)
        .await
        .map_err(|error| format!("传输连接提前结束：{error}"))?;
    Ok(bytes)
}

async fn write_frame(stream: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > MAX_FRAME {
        return Err("传输帧长度超过限制。".into());
    }
    stream
        .write_u32(bytes.len() as u32)
        .await
        .map_err(|error| error.to_string())?;
    stream
        .write_all(bytes)
        .await
        .map_err(|error| error.to_string())?;
    stream.flush().await.map_err(|error| error.to_string())
}

async fn authenticate<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    secret: Arc<SecretKey>,
    id: [u8; 16],
    transport: TransferTransport,
) -> Result<(S, TransferCrypto), String> {
    let hello: Hello = serde_json::from_slice(&read_frame(&mut stream, 4096).await?)
        .map_err(|_| "无效的手机握手。")?;
    if hello.version != transport.version() || hello.session_id != hex(&id) {
        return Err("手机握手版本或会话不匹配。".into());
    }
    let phone = URL_SAFE_NO_PAD
        .decode(hello.public_key)
        .map_err(|_| "手机公钥编码无效。")?;
    let desktop = secret.public_key().to_encoded_point(false);
    let crypto =
        TransferCrypto::derive(&secret, &phone, &id, desktop.as_bytes(), &phone, transport)?;
    if !crypto
        .open(&read_frame(&mut stream, 28).await?, "hello")?
        .is_empty()
    {
        return Err("手机握手证明无效。".into());
    }
    Ok((stream, crypto))
}

async fn authenticated_phone(
    listener: impl Into<TransferListener>,
    secret: SecretKey,
    id: [u8; 16],
    transport: TransferTransport,
) -> Result<(TransferStream, TransferCrypto), String> {
    let mut listener = listener.into();
    let secret = Arc::new(secret);
    let mut attempts = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept(), if attempts.len() < 4 => {
                let stream = accepted?;
                let secret = secret.clone();
                attempts.spawn(async move { tokio::time::timeout(Duration::from_secs(5), authenticate(stream, secret, id, transport)).await.map_err(|_| "手机握手超时。".to_string())? });
            }
            completed = attempts.join_next(), if !attempts.is_empty() => {
                match completed {
                    Some(Ok(Ok(phone))) => { attempts.shutdown().await; return Ok(phone); }
                    Some(Ok(Err(_))) => {}, // Unproved peers neither claim the session nor read credentials.
                    Some(Err(error)) => return Err(format!("传输握手任务失败：{error}")),
                    None => {},
                }
            }
        }
    }
}

async fn receipt(
    stream: &mut (impl AsyncRead + Unpin),
    crypto: &TransferCrypto,
) -> Result<ReceiptStatus, String> {
    let bytes = read_frame(stream, 1024).await?;
    let receipt: Receipt = serde_json::from_slice(&crypto.open(&bytes, "receipt")?)
        .map_err(|_| "手机回执格式无效。")?;
    Ok(receipt.status)
}

async fn serve<F, Fut>(
    session: &Arc<TransferSession>,
    listener: impl Into<TransferListener>,
    secret: SecretKey,
    id: [u8; 16],
    snapshot: F,
) -> Result<Phase, String>
where
    F: FnOnce(Arc<TransferSession>) -> Fut,
    Fut: std::future::Future<Output = Result<Zeroizing<Vec<u8>>, String>>,
{
    let (stream, crypto) = authenticated_phone(listener, secret, id, session.transport).await?;
    let mut stream = BufReader::with_capacity(4096, stream);
    session.context_valid()?;
    // The phone public key is already committed and all other candidates are
    // closed. A fresh challenge prevents a QR observer grinding a matching SAS
    // offline by choosing a different phone key after seeing another phone's code.
    let mut challenge = [0_u8; 32];
    OsRng.fill_bytes(&mut challenge);
    let confirmation =
        serde_json::to_vec(&serde_json::json!({"challenge": URL_SAFE_NO_PAD.encode(challenge)}))
            .map_err(|error| error.to_string())?;
    write_frame(&mut stream, &crypto.seal(&confirmation, "confirm")?).await?;
    session.publish(Phase::AwaitingConfirmation, Some(crypto.code(&challenge)))?;
    tokio::select! {
        _ = session.approval.notified() => {},
        available = stream.fill_buf() => {
            if available.map_err(|error| error.to_string())?.is_empty() { return Ok(Phase::Cancelled); }
            return match receipt(&mut stream, &crypto).await? { ReceiptStatus::Cancelled => Ok(Phase::Cancelled), ReceiptStatus::Imported => Err("手机在内容发送前报告导入，回执无效。".into()) };
        }
    }
    session.context_valid()?;
    let plaintext = snapshot(session.clone()).await?;
    session.context_valid()?;
    let encrypted = crypto.seal(&plaintext, "payload")?;
    drop(plaintext);
    write_frame(&mut stream, &encrypted).await?;
    session.publish(Phase::AwaitingImport, None)?;
    match receipt(&mut stream, &crypto).await? {
        ReceiptStatus::Imported => Ok(Phase::Imported),
        ReceiptStatus::Cancelled => Ok(Phase::Cancelled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    // The application has one native context and transfer registry. Tests that
    // exercise that singleton run serially, just like storage-context tests.
    static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn vector() -> serde_json::Value {
        serde_json::from_str(include_str!("../../mobile/transfer/vector.json")).unwrap()
    }
    fn unhex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
            .collect()
    }
    fn secrets() -> (SecretKey, SecretKey, [u8; 16]) {
        let vector = vector();
        (
            SecretKey::from_slice(&unhex(vector["serverPrivateKeyHex"].as_str().unwrap())).unwrap(),
            SecretKey::from_slice(&unhex(vector["clientPrivateKeyHex"].as_str().unwrap())).unwrap(),
            unhex(vector["sessionId"].as_str().unwrap())
                .try_into()
                .unwrap(),
        )
    }
    fn crypto_client(
        server: &SecretKey,
        client: &SecretKey,
        id: &[u8; 16],
        transport: TransferTransport,
    ) -> TransferCrypto {
        let desktop = server.public_key().to_encoded_point(false);
        let phone = client.public_key().to_encoded_point(false);
        TransferCrypto::derive(
            client,
            desktop.as_bytes(),
            id,
            desktop.as_bytes(),
            phone.as_bytes(),
            transport,
        )
        .unwrap()
    }
    fn session(
        id: String,
        duration: Duration,
    ) -> (Arc<TransferSession>, Arc<Mutex<Vec<DeviceTransferStatus>>>) {
        let statuses = Arc::new(Mutex::new(Vec::new()));
        let captured = statuses.clone();
        let channel = Channel::new(move |body| {
            captured
                .lock()
                .unwrap()
                .push(body.deserialize::<DeviceTransferStatus>()?);
            Ok(())
        });
        (
            Arc::new(TransferSession {
                id,
                directory: PathBuf::from("/same-original-directory"),
                generation: GENERATION.load(Ordering::SeqCst),
                deadline: Instant::now() + duration,
                host_ids: vec![],
                credential_ids: vec![],
                transport: TransferTransport::Lan,
                phase: Mutex::new(Phase::WaitingForPhone),
                status: channel,
                cancel: CancellationToken::new(),
                approval: Notify::new(),
            }),
            statuses,
        )
    }
    async fn hello(stream: &mut TcpStream, client: &SecretKey, id: &[u8; 16], proof: &[u8]) {
        let hello = serde_json::json!({"version":1,"sessionId":hex(id),"publicKey":URL_SAFE_NO_PAD.encode(client.public_key().to_encoded_point(false).as_bytes())});
        write_frame(stream, &serde_json::to_vec(&hello).unwrap())
            .await
            .unwrap();
        write_frame(stream, proof).await.unwrap();
    }
    async fn phase(session: &TransferSession, expected: Phase) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while *session.phase.lock().unwrap() != expected {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    #[test]
    fn transfer_preflights_ssh_eligibility_from_the_actual_encrypted_workspace() {
        use crate::{crypto, models::HostProtocol, storage_files};

        let ssh: Host = serde_json::from_value(vector()["payload"]["hosts"][0].clone()).unwrap();
        let mut telnet = ssh.clone();
        telnet.id = "telnet".into();
        telnet.protocol = HostProtocol::Telnet;
        telnet.port = 23;
        telnet.username.clear();
        telnet.credential_id = None;
        let workspace = crate::models::Workspace {
            hosts: vec![ssh.clone(), telnet],
            ..Default::default()
        };
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let ciphertext =
            crypto::seal_local(&storage::workspace_bytes(&workspace).unwrap(), &key).unwrap();
        std::fs::write(directory.path().join(storage_files::WORKSPACE), ciphertext).unwrap();

        assert_eq!(
            selected_hosts(directory.path(), &key, std::slice::from_ref(&ssh.id)).unwrap(),
            std::slice::from_ref(&ssh)
        );
        assert!(
            selected_hosts(directory.path(), &key, &[ssh.id, "telnet".into()])
                .unwrap_err()
                .contains("扫码接收 SSH")
        );
    }

    #[test]
    fn official_cross_platform_vector_authenticates_all_directions() {
        let vector = vector();
        let (server, client, id) = secrets();
        let crypto = crypto_client(&server, &client, &id, TransferTransport::Lan);
        assert_eq!(hex(crypto.key.as_slice()), vector["keyHex"]);
        assert_eq!(hex(&crypto.base), vector["baseHex"]);
        let challenge: [u8; 32] = unhex(vector["challengeHex"].as_str().unwrap())
            .try_into()
            .unwrap();
        assert_eq!(crypto.code(&challenge), vector["code"]);
        assert_eq!(
            crypto
                .open(
                    &unhex(vector["confirmationFrameHex"].as_str().unwrap()),
                    "confirm"
                )
                .unwrap()
                .as_slice(),
            vector["confirmationPlaintext"].as_str().unwrap().as_bytes()
        );
        assert!(crypto
            .open(&unhex(vector["helloProofHex"].as_str().unwrap()), "hello")
            .unwrap()
            .is_empty());
        assert_eq!(
            crypto
                .open(
                    &unhex(vector["payloadFrameHex"].as_str().unwrap()),
                    "payload"
                )
                .unwrap()
                .as_slice(),
            vector["plaintext"].as_str().unwrap().as_bytes()
        );
        assert_eq!(
            crypto
                .open(
                    &unhex(vector["receiptFrameHex"].as_str().unwrap()),
                    "receipt"
                )
                .unwrap()
                .as_slice(),
            vector["receiptPlaintext"].as_str().unwrap().as_bytes()
        );
        let mut damaged = unhex(vector["payloadFrameHex"].as_str().unwrap());
        *damaged.last_mut().unwrap() ^= 1;
        assert!(crypto.open(&damaged, "payload").is_err());
        assert!(crypto
            .open(&unhex(vector["helloProofHex"].as_str().unwrap()), "receipt")
            .is_err());
        assert!(TransferCrypto::derive(
            &server,
            &[0; 65],
            &id,
            &[0; 65],
            &[0; 65],
            TransferTransport::Lan
        )
        .is_err());
        let payload: TransferPayload =
            serde_json::from_str(vector["plaintext"].as_str().unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&payload).unwrap(), vector["payload"]);
    }

    #[tokio::test]
    async fn malformed_or_unproved_connections_do_not_consume_the_qr() {
        let (server, client, id) = secrets();
        let crypto = crypto_client(&server, &client, &id, TransferTransport::Lan);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let accepting = tokio::spawn(authenticated_phone(
            listener,
            server,
            id,
            TransferTransport::Lan,
        ));
        let mut oversized = TcpStream::connect(address).await.unwrap();
        oversized.write_u32(u32::MAX).await.unwrap();
        assert!(oversized.read_u8().await.is_err());
        let mut invalid = TcpStream::connect(address).await.unwrap();
        hello(&mut invalid, &client, &id, &[0; 28]).await;
        assert!(invalid.read_u8().await.is_err());
        let mut valid = TcpStream::connect(address).await.unwrap();
        hello(
            &mut valid,
            &client,
            &id,
            &crypto.seal(b"", "hello").unwrap(),
        )
        .await;
        let (_, accepted_crypto) = tokio::time::timeout(Duration::from_secs(2), accepting)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(accepted_crypto.key.as_slice(), crypto.key.as_slice());
    }

    #[test]
    fn peer_vector_is_interoperable_and_cannot_replay_lan_frames() {
        let peer: serde_json::Value =
            serde_json::from_str(include_str!("../../mobile/transfer/vector-peer.json")).unwrap();
        let legacy = vector();
        let (server, client, id) = secrets();
        let crypto = crypto_client(&server, &client, &id, TransferTransport::ApplePeer);
        let lan = crypto_client(&server, &client, &id, TransferTransport::Lan);
        assert_eq!(hex(crypto.key.as_slice()), peer["keyHex"]);
        assert_eq!(hex(&crypto.base), peer["baseHex"]);
        let challenge: [u8; 32] = unhex(peer["challengeHex"].as_str().unwrap())
            .try_into()
            .unwrap();
        assert_eq!(crypto.code(&challenge), peer["code"]);
        for (field, kind, plaintext) in [
            ("helloProofHex", "hello", ""),
            (
                "confirmationFrameHex",
                "confirm",
                peer["confirmationPlaintext"].as_str().unwrap(),
            ),
            (
                "payloadFrameHex",
                "payload",
                peer["plaintext"].as_str().unwrap(),
            ),
            (
                "receiptFrameHex",
                "receipt",
                peer["receiptPlaintext"].as_str().unwrap(),
            ),
        ] {
            let frame = unhex(peer[field].as_str().unwrap());
            assert_eq!(
                crypto.open(&frame, kind).unwrap().as_slice(),
                plaintext.as_bytes()
            );
            assert!(lan.open(&frame, kind).is_err());
            assert!(crypto
                .open(&unhex(legacy[field].as_str().unwrap()), kind)
                .is_err());
        }
        assert_eq!(peer["payload"], legacy["payload"]);
        assert_eq!(TransferTransport::ApplePeer.version(), 2);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "Explicit Bonjour test requires TERMFARO_PEER_SWIFT_TEST pointing to the compiled iOS transfer CLI"]
    async fn peer_bonjour_to_swift_scan_import_and_authenticated_receipt() {
        let _guard = TEST_LOCK.lock().await;
        let swift = std::env::var_os("TERMFARO_PEER_SWIFT_TEST")
            .expect("Compile mobile/ios/Tests/TransferTests.swift first");
        let vector: serde_json::Value =
            serde_json::from_str(include_str!("../../mobile/transfer/vector-peer.json")).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let qr = directory.path().join("qr.txt");
        std::fs::write(&qr, vector["qr"].as_str().unwrap()).unwrap();
        let (server, _, id) = secrets();
        let (mut session, statuses) = session(hex(&id), Duration::from_secs(40));
        Arc::get_mut(&mut session).unwrap().transport = TransferTransport::ApplePeer;
        *ACTIVE.lock().unwrap() = Some(session.clone());
        let listener = tokio::time::timeout(
            Duration::from_secs(10),
            crate::apple_peer::PeerListener::bind(&format!("tf-{}", session.id)),
        )
        .await
        .expect("Native Bonjour registration timed out")
        .unwrap();
        let plaintext = vector["plaintext"].as_str().unwrap().as_bytes().to_vec();
        let owner = session.clone();
        let work = tokio::spawn(async move {
            drive(
                &owner,
                serve(
                    &owner,
                    TransferListener::ApplePeer(listener),
                    server,
                    id,
                    move |_| async move { Ok(Zeroizing::new(plaintext)) },
                ),
            )
            .await;
        });
        let approval = session.clone();
        let allow = tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(30), async {
                while *approval.phase.lock().unwrap() != Phase::AwaitingConfirmation {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("Swift did not authenticate the advertised QR");
            approve_device_transfer(approval.id.clone()).unwrap();
        });
        let mut command = tokio::process::Command::new(swift);
        command
            .args([
                "--peer-smoke".as_ref(),
                qr.as_os_str(),
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../mobile/transfer/vector-peer.json")
                    .as_os_str(),
            ])
            .kill_on_drop(true);
        let result = tokio::time::timeout(Duration::from_secs(35), command.output()).await;
        if !matches!(&result, Ok(Ok(output)) if output.status.success()) {
            session.end(Phase::Cancelled, None).unwrap();
            allow.abort();
            work.await.unwrap();
            ACTIVE.lock().unwrap().take();
            match result {
                Ok(Ok(output)) => panic!(
                    "Swift peer import failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                ),
                Ok(Err(error)) => panic!("Could not launch Swift transfer CLI: {error}"),
                Err(error) => panic!("Swift peer import timed out: {error}"),
            }
        }
        allow.await.unwrap();
        work.await.unwrap();
        assert_eq!(*session.phase.lock().unwrap(), Phase::Imported);
        assert!(statuses
            .lock()
            .unwrap()
            .iter()
            .any(|status| status.state == Phase::AwaitingImport));
        assert_eq!(
            statuses.lock().unwrap().last().unwrap().state,
            Phase::Imported
        );
        ACTIVE.lock().unwrap().take();
    }

    #[tokio::test]
    async fn peer_listener_rejects_legacy_hello_without_consuming_the_offer() {
        let (server, client, id) = secrets();
        let crypto = crypto_client(&server, &client, &id, TransferTransport::ApplePeer);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let accepting = tokio::spawn(authenticated_phone(
            listener,
            server,
            id,
            TransferTransport::ApplePeer,
        ));
        let mut old = TcpStream::connect(address).await.unwrap();
        let old_hello = serde_json::json!({"version":1,"sessionId":hex(&id),"publicKey":URL_SAFE_NO_PAD.encode(client.public_key().to_encoded_point(false).as_bytes())});
        write_frame(&mut old, &serde_json::to_vec(&old_hello).unwrap())
            .await
            .unwrap();
        assert!(old.read_u8().await.is_err());
        let mut phone = TcpStream::connect(address).await.unwrap();
        let hello = serde_json::json!({"version":2,"sessionId":hex(&id),"publicKey":URL_SAFE_NO_PAD.encode(client.public_key().to_encoded_point(false).as_bytes())});
        write_frame(&mut phone, &serde_json::to_vec(&hello).unwrap())
            .await
            .unwrap();
        write_frame(&mut phone, &crypto.seal(b"", "hello").unwrap())
            .await
            .unwrap();
        let (_, accepted) = tokio::time::timeout(Duration::from_secs(2), accepting)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(accepted.key.as_slice(), crypto.key.as_slice());
    }

    #[tokio::test]
    async fn proof_and_desktop_approval_precede_snapshot_and_authenticated_receipt() {
        let _guard = TEST_LOCK.lock().await;
        let (server, client, id) = secrets();
        let crypto = crypto_client(&server, &client, &id, TransferTransport::Lan);
        let (session, statuses) = session(hex(&id), Duration::from_secs(5));
        *ACTIVE.lock().unwrap() = Some(session.clone());
        assert!(approve_device_transfer(session.id.clone()).is_err());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let snapshots = Arc::new(AtomicUsize::new(0));
        let count = snapshots.clone();
        let owner = session.clone();
        let work = tokio::spawn(async move {
            drive(
                &owner,
                serve(&owner, listener, server, id, move |_| async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(Zeroizing::new(b"selected-only".to_vec()))
                }),
            )
            .await;
        });
        let mut phone = TcpStream::connect(address).await.unwrap();
        hello(
            &mut phone,
            &client,
            &id,
            &crypto.seal(b"", "hello").unwrap(),
        )
        .await;
        phase(&session, Phase::AwaitingConfirmation).await;
        let confirm = crypto
            .open(&read_frame(&mut phone, 4096).await.unwrap(), "confirm")
            .unwrap();
        let confirm: serde_json::Value = serde_json::from_slice(&confirm).unwrap();
        let challenge: [u8; 32] = URL_SAFE_NO_PAD
            .decode(confirm["challenge"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(
            statuses
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .confirmation_code
                .as_deref(),
            Some(crypto.code(&challenge).as_str())
        );
        assert_eq!(snapshots.load(Ordering::SeqCst), 0);
        let mut unexpected = [0_u8; 1];
        assert!(
            tokio::time::timeout(Duration::from_millis(40), phone.read(&mut unexpected))
                .await
                .is_err()
        );
        approve_device_transfer(session.id.clone()).unwrap();
        let encrypted = read_frame(&mut phone, MAX_FRAME).await.unwrap();
        assert_eq!(
            crypto.open(&encrypted, "payload").unwrap().as_slice(),
            b"selected-only"
        );
        phase(&session, Phase::AwaitingImport).await;
        assert_eq!(snapshots.load(Ordering::SeqCst), 1);
        assert!(!statuses
            .lock()
            .unwrap()
            .iter()
            .any(|status| status.state == Phase::Imported));
        write_frame(
            &mut phone,
            &crypto.seal(br#"{"status":"imported"}"#, "receipt").unwrap(),
        )
        .await
        .unwrap();
        work.await.unwrap();
        assert_eq!(*session.phase.lock().unwrap(), Phase::Imported);
        assert!(phone.read_u8().await.is_err());
        ACTIVE.lock().unwrap().take();
    }

    #[tokio::test]
    async fn cancellation_and_expiry_close_the_listener_without_snapshot() {
        let _guard = TEST_LOCK.lock().await;
        for expire in [false, true] {
            let (server, _, id) = secrets();
            let (session, _) = session(
                hex(&id),
                if expire {
                    Duration::from_millis(30)
                } else {
                    Duration::from_secs(5)
                },
            );
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let owner = session.clone();
            let work = tokio::spawn(async move {
                drive(
                    &owner,
                    serve(&owner, listener, server, id, |_| async {
                        panic!("Unproved connection read credentials")
                    }),
                )
                .await;
            });
            if !expire {
                session.end(Phase::Cancelled, None).unwrap();
            }
            work.await.unwrap();
            assert_eq!(
                *session.phase.lock().unwrap(),
                if expire {
                    Phase::Expired
                } else {
                    Phase::Cancelled
                }
            );
            assert!(TcpStream::connect(address).await.is_err());
        }
    }

    #[tokio::test]
    async fn context_change_closes_authenticated_socket_and_tampered_receipt_never_marks_imported()
    {
        let _guard = TEST_LOCK.lock().await;
        for tampered_receipt in [false, true] {
            let (server, client, id) = secrets();
            let crypto = crypto_client(&server, &client, &id, TransferTransport::Lan);
            let (session, statuses) = session(hex(&id), Duration::from_secs(5));
            *ACTIVE.lock().unwrap() = Some(session.clone());
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let snapshots = Arc::new(AtomicUsize::new(0));
            let count = snapshots.clone();
            let owner = session.clone();
            let work = tokio::spawn(async move {
                drive(
                    &owner,
                    serve(&owner, listener, server, id, move |_| async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        Ok(Zeroizing::new(b"selected-only".to_vec()))
                    }),
                )
                .await;
            });
            let mut phone = TcpStream::connect(address).await.unwrap();
            hello(
                &mut phone,
                &client,
                &id,
                &crypto.seal(b"", "hello").unwrap(),
            )
            .await;
            crypto
                .open(&read_frame(&mut phone, 4096).await.unwrap(), "confirm")
                .unwrap();
            phase(&session, Phase::AwaitingConfirmation).await;
            if tampered_receipt {
                approve_device_transfer(session.id.clone()).unwrap();
                crypto
                    .open(&read_frame(&mut phone, MAX_FRAME).await.unwrap(), "payload")
                    .unwrap();
                let mut receipt = crypto.seal(br#"{"status":"imported"}"#, "receipt").unwrap();
                *receipt.last_mut().unwrap() ^= 1;
                write_frame(&mut phone, &receipt).await.unwrap();
            } else {
                invalidate_context().unwrap();
            }
            work.await.unwrap();
            assert_eq!(
                snapshots.load(Ordering::SeqCst),
                usize::from(tampered_receipt)
            );
            assert_eq!(
                *session.phase.lock().unwrap(),
                if tampered_receipt {
                    Phase::Failed
                } else {
                    Phase::Cancelled
                }
            );
            assert!(!statuses
                .lock()
                .unwrap()
                .iter()
                .any(|status| status.state == Phase::Imported));
            assert!(phone.read_u8().await.is_err());
            ACTIVE.lock().unwrap().take();
        }
    }

    #[tokio::test]
    async fn stale_cancel_never_closes_new_session_and_same_directory_does_not_resurrect_old_context(
    ) {
        let _guard = TEST_LOCK.lock().await;
        let (old, _) = session("old".into(), LIFETIME);
        *ACTIVE.lock().unwrap() = Some(old.clone());
        invalidate_context().unwrap();
        invalidate_context().unwrap();
        let (new, _) = session("new".into(), LIFETIME);
        *ACTIVE.lock().unwrap() = Some(new.clone());
        assert_eq!(old.directory, new.directory);
        assert!(old.context_valid().is_err());
        assert!(new.context_valid().is_ok());
        cancel_device_transfer("old".into()).unwrap();
        assert!(!new.cancel.is_cancelled());
        assert!(approve_device_transfer("old".into()).is_err());
        invalidate_context().unwrap();
    }

    #[test]
    fn only_private_ipv4_interfaces_are_advertised() {
        for address in [
            "127.0.0.1",
            "0.0.0.0",
            "8.8.8.8",
            "224.0.0.1",
            "255.255.255.255",
        ] {
            assert!(!private_interface(address.parse().unwrap()));
        }
        for address in ["192.168.1.2", "10.0.0.2", "172.16.0.2", "169.254.2.3"] {
            assert!(private_interface(address.parse().unwrap()));
        }
    }
}
