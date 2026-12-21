use crate::{
    models::{Host, HostProtocol},
    session_windows::SessionWindows,
    storage::authorize_session_start,
    terminal::{unbracket, validate_hostname},
    terminal_events::WindowOwner,
};
use des::{
    cipher::{Block, BlockEncrypt, KeyInit},
    Des,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{hash_map::Entry, HashMap},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};
use tauri::{
    ipc::{Channel, InvokeBody, Request, Response},
    Manager, State, WebviewWindow,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{tcp::OwnedWriteHalf, TcpStream},
    sync::{oneshot, Mutex as AsyncMutex, Notify},
    time::timeout,
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const START_TIMEOUT: Duration = Duration::from_secs(15);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const PAUSE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SESSIONS: usize = 16;
const MAX_DIMENSION: u16 = 8192;
const MAX_PIXELS: u32 = 4096 * 4096;
const MAX_TEXT: u32 = 1024 * 1024;
const MAX_FRAME_BYTES: usize = 256 * 1024;
const RAW: u8 = 0;
const COPY_RECT: u8 = 1;
const CLOSED: u8 = 2;
const PASSWORD_REQUIRED: &str = "vnc-password-required";
const PASSWORD_INVALID: &str = "vnc-password-invalid";
const PASSWORD_UNSUPPORTED: &str = "The server no longer offers VNC password authentication.";
const SESSION_CLOSED: &str = "The VNC session is closed.";

#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct FrameSize {
    width: u16,
    height: u16,
}

impl FrameSize {
    fn frame_bytes(self) -> usize {
        usize::from(self.width) * usize::from(self.height) * 4
    }

    fn snapshot_chunk(self, offset: usize) -> usize {
        let row_bytes = usize::from(self.width) * 4;
        let chunk_bytes = (MAX_FRAME_BYTES / row_bytes) * row_bytes;
        (self.frame_bytes() - offset).min(chunk_bytes)
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Input {
    Key { keysym: u32, down: bool },
    Pointer { x: u16, y: u16, buttons: u8 },
}

struct Session {
    binding: Mutex<Binding>,
    drained: Condvar,
    resumed: Notify,
    cancel: CancellationToken,
    write_error: OnceLock<String>,
    wire: OnceLock<(FrameSize, AsyncMutex<OwnedWriteHalf>)>,
}

struct Binding {
    owner: WindowOwner,
    channel: Channel<Response>,
    pending: Option<oneshot::Sender<()>>,
    transfer: Option<Snapshot>,
}

struct Snapshot {
    ticket: String,
    pixels: Vec<u8>,
    read: usize,
    target: Option<(WindowOwner, Channel<Response>)>,
}

impl Binding {
    fn authorize(&self, label: &str) -> Result<(), String> {
        if self.owner.label != label || !self.owner.is_alive() {
            return Err("This window does not own the VNC session.".into());
        }
        Ok(())
    }

    fn expect_ack(&mut self) -> Result<oneshot::Receiver<()>, String> {
        let (sender, ready) = oneshot::channel();
        if self.pending.is_some() {
            return Err("A VNC frame is still awaiting acknowledgement.".into());
        }
        self.pending = Some(sender);
        Ok(ready)
    }

    fn snapshot(&mut self, ticket: &str) -> Result<&mut Snapshot, String> {
        self.transfer
            .as_mut()
            .filter(|snapshot| snapshot.ticket == ticket)
            .ok_or_else(|| "This VNC session transfer has ended.".into())
    }
}

impl Session {
    fn new(owner: WindowOwner, channel: Channel<Response>) -> Self {
        Self {
            binding: Mutex::new(Binding {
                owner,
                channel,
                pending: None,
                transfer: None,
            }),
            drained: Condvar::new(),
            resumed: Notify::new(),
            cancel: CancellationToken::new(),
            write_error: OnceLock::new(),
            wire: OnceLock::new(),
        }
    }

    fn binding(&self) -> Result<MutexGuard<'_, Binding>, String> {
        self.binding.lock().map_err(|error| error.to_string())
    }

    fn wire(&self) -> Result<&(FrameSize, AsyncMutex<OwnedWriteHalf>), String> {
        self.wire
            .get()
            .ok_or_else(|| "The VNC session is still connecting.".into())
    }

    fn stop(&self, binding: &mut Binding) {
        self.cancel.cancel();
        binding.pending = None;
        binding.transfer = None;
        self.drained.notify_all();
    }

    async fn send(&self, label: Option<&str>, bytes: &[u8]) -> Result<(), String> {
        let (_, writer) = self.wire()?;
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(SESSION_CLOSED.into()),
            result = timeout(WRITE_TIMEOUT, async {
                let mut writer = writer.lock().await;
                if let Some(label) = label {
                    let binding = self.binding()?;
                    binding.authorize(label)?;
                    if binding.transfer.is_some() {
                        return Err("The VNC session is moving to another window.".into());
                    }
                }
                writer.write_all(bytes).await.map_err(|error|
                    self.fail_write(format!("Could not send VNC data: {error}")))
            }) => match result {
                Ok(result) => result,
                Err(_) => Err(self.fail_write("Sending VNC data timed out.".into())),
            },
        }
    }

    fn fail_write(&self, error: String) -> String {
        let error = self.write_error.get_or_init(|| error);
        self.cancel.cancel();
        error.clone()
    }
}

#[derive(Clone, Default)]
pub(crate) struct VncSessions(Arc<Mutex<HashMap<String, Arc<Session>>>>);

impl VncSessions {
    fn insert(&self, id: String, session: Arc<Session>) -> Result<(), String> {
        let mut sessions = self.0.lock().map_err(|error| error.to_string())?;
        if !session.binding()?.owner.is_alive() {
            return Err(SESSION_CLOSED.into());
        }
        if sessions.len() >= MAX_SESSIONS {
            return Err("The VNC session limit has been reached.".into());
        }
        match sessions.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(session);
                Ok(())
            }
            Entry::Occupied(_) => Err("A VNC session already uses this ID.".into()),
        }
    }

    fn get(&self, id: &str) -> Result<Option<Arc<Session>>, String> {
        let sessions = self.0.lock().map_err(|error| error.to_string())?;
        Ok(sessions.get(id).cloned())
    }

    fn remove(&self, id: &str, session: &Arc<Session>) -> Result<(), String> {
        let mut sessions = self.0.lock().map_err(|error| error.to_string())?;
        if sessions
            .get(id)
            .is_some_and(|current| Arc::ptr_eq(current, session))
        {
            sessions.remove(id);
        }
        Ok(())
    }

    pub(crate) fn close_all(&self) -> Result<(), String> {
        for (_, session) in self.0.lock().map_err(|error| error.to_string())?.drain() {
            let mut binding = session.binding()?;
            session.stop(&mut binding);
        }
        Ok(())
    }

    pub(crate) fn close_all_for_window(&self, label: &str) -> Result<(), String> {
        let mut sessions = self.0.lock().map_err(|error| error.to_string())?;
        let mut closed = Vec::new();
        for (id, session) in &*sessions {
            let mut binding = session.binding()?;
            if binding.owner.label == label {
                session.stop(&mut binding);
                closed.push(id.clone());
            }
        }
        for id in closed {
            sessions.remove(&id);
        }
        Ok(())
    }

    pub(crate) fn prepare_transfer(
        &self,
        id: &str,
        label: &str,
        ticket: &str,
    ) -> Result<VncTransfer, String> {
        let session = self.get(id)?.ok_or(SESSION_CLOSED)?;
        let (_, writer) = session.wire()?;
        let writer = writer.blocking_lock();
        let mut binding = session.binding()?;
        binding.authorize(label)?;
        if session.cancel.is_cancelled() {
            return Err(SESSION_CLOSED.into());
        }
        if binding.transfer.is_some() {
            return Err("This VNC session is already moving to another window.".into());
        }
        binding.transfer = Some(Snapshot {
            ticket: ticket.into(),
            pixels: Vec::new(),
            read: 0,
            target: None,
        });
        drop(writer); // A write started before the pause must finish before the source captures its screen.
        let deadline = Instant::now() + PAUSE_TIMEOUT;
        while binding.pending.is_some()
            && binding.owner.is_alive()
            && !session.cancel.is_cancelled()
        {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                binding.transfer = None;
                session.resumed.notify_one();
                return Err("The VNC window has not finished drawing its last update.".into());
            }
            binding = session
                .drained
                .wait_timeout(binding, remaining)
                .map_err(|error| error.to_string())?
                .0;
        }
        if !binding.owner.is_alive() || session.cancel.is_cancelled() {
            binding.transfer = None;
            return Err(SESSION_CLOSED.into());
        }
        drop(binding);
        Ok(VncTransfer(session))
    }
}

pub(crate) struct VncTransfer(Arc<Session>);

impl VncTransfer {
    pub(crate) fn owner_alive(&self) -> Result<bool, String> {
        Ok(!self.0.cancel.is_cancelled() && self.0.binding()?.owner.is_alive())
    }

    pub(crate) fn cancel(&self, ticket: &str) -> Result<(), String> {
        let mut binding = self.0.binding()?;
        if self.0.cancel.is_cancelled() {
            return Ok(());
        }
        binding.snapshot(ticket)?;
        binding.transfer = None;
        self.0.resumed.notify_one();
        Ok(())
    }

    pub(crate) fn claim(
        &self,
        ticket: &str,
        target: WindowOwner,
        channel: Channel<Response>,
    ) -> Result<FrameSize, String> {
        let (size, _) = self.0.wire()?;
        let mut binding = self.0.binding()?;
        if self.0.cancel.is_cancelled() || !binding.owner.is_alive() || !target.is_alive() {
            return Err(SESSION_CLOSED.into());
        }
        let snapshot = binding.snapshot(ticket)?;
        if snapshot.target.is_some() || snapshot.pixels.len() != size.frame_bytes() {
            return Err("The VNC snapshot is incomplete or has already been claimed.".into());
        }
        snapshot.target = Some((target, channel));
        Ok(*size)
    }

    pub(crate) fn commit(
        &self,
        ticket: &str,
        notify_source: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut binding = self.0.binding()?;
        if self.0.cancel.is_cancelled() || !binding.owner.is_alive() {
            return Err(SESSION_CLOSED.into());
        }
        let snapshot = binding.snapshot(ticket)?;
        if snapshot.read != snapshot.pixels.len() {
            return Err("The destination has not finished reading the VNC snapshot.".into());
        }
        let (target, channel) = snapshot
            .target
            .as_ref()
            .filter(|(owner, _)| owner.is_alive())
            .cloned()
            .ok_or("The destination VNC window is unavailable.")?;
        notify_source()?;
        binding.owner = target;
        binding.channel = channel;
        binding.transfer = None;
        self.0.resumed.notify_one();
        Ok(())
    }
}

#[tauri::command]
pub(crate) fn write_vnc_transfer_frame(
    window: WebviewWindow,
    sessions: State<'_, VncSessions>,
    windows: State<'_, SessionWindows>,
    request: Request<'_>,
) -> Result<(), String> {
    windows.check_transfer_access()?;
    let header = |name| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .ok_or("Missing or invalid VNC snapshot request header.")
    };
    let id = header("session-id")?;
    let ticket = header("transfer-id")?;
    let offset = header("frame-offset")?
        .parse::<usize>()
        .map_err(|_| "The VNC snapshot offset is invalid.")?;
    let InvokeBody::Raw(pixels) = request.body() else {
        return Err("The VNC snapshot requires raw pixels.".into());
    };
    let session = sessions.get(id)?.ok_or(SESSION_CLOSED)?;
    session.write_snapshot(window.label(), ticket, offset, pixels)
}

#[tauri::command]
pub(crate) fn read_vnc_transfer_frame(
    window: WebviewWindow,
    sessions: State<'_, VncSessions>,
    windows: State<'_, SessionWindows>,
    id: String,
    transfer_id: String,
    offset: usize,
) -> Result<Response, String> {
    windows.check_transfer_access()?;
    let session = sessions.get(&id)?.ok_or(SESSION_CLOSED)?;
    session
        .read_snapshot(window.label(), &transfer_id, offset)
        .map(Response::new)
}

impl Session {
    fn write_snapshot(
        &self,
        label: &str,
        ticket: &str,
        offset: usize,
        pixels: &[u8],
    ) -> Result<(), String> {
        let (size, _) = self.wire()?;
        let mut binding = self.binding()?;
        binding.authorize(label)?;
        if self.cancel.is_cancelled() || binding.pending.is_some() {
            return Err("The VNC snapshot is unavailable.".into());
        }
        let snapshot = binding.snapshot(ticket)?;
        if snapshot.target.is_some()
            || offset != snapshot.pixels.len()
            || offset >= size.frame_bytes()
            || pixels.len() != size.snapshot_chunk(offset)
        {
            return Err("The VNC snapshot chunk is out of sequence or the wrong size.".into());
        }
        if offset == 0 {
            snapshot
                .pixels
                .try_reserve_exact(size.frame_bytes())
                .map_err(|error| error.to_string())?;
        }
        snapshot.pixels.extend_from_slice(pixels);
        Ok(())
    }

    fn read_snapshot(&self, label: &str, ticket: &str, offset: usize) -> Result<Vec<u8>, String> {
        let (size, _) = self.wire()?;
        let mut binding = self.binding()?;
        if self.cancel.is_cancelled() || !binding.owner.is_alive() {
            return Err(SESSION_CLOSED.into());
        }
        let snapshot = binding.snapshot(ticket)?;
        if !snapshot
            .target
            .as_ref()
            .is_some_and(|(owner, _)| owner.label == label && owner.is_alive())
        {
            return Err("This window did not claim the VNC snapshot.".into());
        }
        if offset != snapshot.read || offset >= size.frame_bytes() {
            return Err("The VNC snapshot chunk is out of sequence.".into());
        }
        snapshot.read += size.snapshot_chunk(offset);
        Ok(snapshot.pixels[offset..snapshot.read].to_vec())
    }
}

#[tauri::command]
pub(crate) async fn start_vnc_session(
    window: WebviewWindow,
    sessions: State<'_, VncSessions>,
    id: String,
    host: Host,
    expected_directory: Option<PathBuf>,
    password: Option<String>,
    on_event: Channel<Response>,
) -> Result<FrameSize, String> {
    let password = password.map(Zeroizing::new);
    if host.protocol != HostProtocol::Vnc || host.port == 0 {
        return Err("Select a VNC host with a valid port.".into());
    }
    uuid::Uuid::parse_str(&id).map_err(|_| "Invalid VNC session ID.")?;
    validate_hostname(&host.hostname)?;
    if password.as_ref().is_some_and(|value| {
        value.is_empty()
            || value.len() > 16
            || value.chars().count() > 8
            || value
                .chars()
                .any(|character| character == '\0' || u32::from(character) > 255)
    }) {
        return Err("Enter 1–8 VNC password characters from the Latin-1 character set.".into());
    }
    if window.label() != "main" {
        return Err("Open VNC sessions from the main window.".into());
    }
    let app = window.app_handle().clone();
    let owner = app.state::<SessionWindows>().owner(window.label())?;
    let session = Arc::new(Session::new(owner, on_event));
    let first_ack = session.binding()?.expect_ack()?;
    sessions.insert(id.clone(), Arc::clone(&session))?;
    let start = async move {
        let start_app = app.clone();
        let start_directory = expected_directory.clone();
        tokio::task::spawn_blocking(move || {
            authorize_session_start(&start_app, start_directory.as_deref())
        })
        .await
        .map_err(|error| error.to_string())??;
        let mut stream = TcpStream::connect((unbracket(&host.hostname), host.port))
            .await
            .map_err(|error| format!("Could not reach the VNC host: {error}"))?;
        stream
            .set_nodelay(true)
            .map_err(|error| error.to_string())?;
        let size = handshake(&mut stream, password.as_ref().map(|value| value.as_str())).await?;
        drop(password);
        tokio::task::spawn_blocking(move || {
            authorize_session_start(&app, expected_directory.as_deref())
        })
        .await
        .map_err(|error| error.to_string())??;
        Ok((size, stream))
    };
    let started = tokio::select! {
        biased;
        _ = session.cancel.cancelled() => Err(SESSION_CLOSED.into()),
        result = timeout(START_TIMEOUT, start) => match result {
            Ok(result) => result,
            Err(_) => Err("The VNC connection timed out.".into()),
        },
    };
    let (size, stream) = match started {
        Ok(connection) => connection,
        Err(error) => {
            sessions.remove(&id, &session)?;
            return Err(error);
        }
    };
    let (reader, writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    if session.wire.set((size, AsyncMutex::new(writer))).is_err() {
        sessions.remove(&id, &session)?;
        return Err("The VNC session has already started.".into());
    }
    let sessions = sessions.inner().clone();
    tokio::spawn(async move {
        let result = tokio::select! {
            biased;
            _ = session.cancel.cancelled() => session.write_error.get().cloned().map(Err),
            result = async {
                wait_for_ack(first_ack).await?;
                receive_updates(&mut reader, size, &session).await
            } => Some(result),
        };
        let finish = || {
            let mut binding = session.binding()?;
            let deliver_close = binding.owner.is_alive()
                && (!session.cancel.is_cancelled() || session.write_error.get().is_some());
            session.stop(&mut binding);
            if let Some(result) = result.filter(|_| deliver_close) {
                let mut event = vec![CLOSED];
                if let Err(error) = result {
                    event.extend_from_slice(error.as_bytes());
                }
                binding
                    .channel
                    .send(Response::new(event))
                    .map_err(|error| error.to_string())?;
            }
            Ok::<(), String>(())
        };
        if let Err(error) = finish() {
            eprintln!("Could not close the VNC window binding: {error}");
        }
        if let Err(error) = sessions.remove(&id, &session) {
            eprintln!("VNC session cleanup failed: {error}");
        }
    });
    Ok(size)
}

#[tauri::command]
pub(crate) fn ack_vnc_session(
    window: WebviewWindow,
    sessions: State<'_, VncSessions>,
    id: String,
) -> Result<(), String> {
    if let Some(session) = sessions.get(&id)? {
        let mut binding = session.binding()?;
        binding.authorize(window.label())?;
        if let Some(ready) = binding.pending.take() {
            session.drained.notify_all();
            ready.send(()).map_err(|_| SESSION_CLOSED.to_owned())?;
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn write_vnc_session(
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    sessions: State<'_, VncSessions>,
    id: String,
    input: Input,
) -> Result<(), String> {
    windows.check_input(window.label())?;
    let session = sessions.get(&id)?.ok_or(SESSION_CLOSED)?;
    let (size, _) = session.wire()?;
    let label = Some(window.label());
    match input {
        Input::Key { keysym, down } => {
            let [a, b, c, d] = keysym.to_be_bytes();
            session
                .send(label, &[4, u8::from(down), 0, 0, a, b, c, d])
                .await
        }
        Input::Pointer { x, y, buttons } => {
            if x >= size.width || y >= size.height {
                return Err("The pointer lies outside the VNC desktop.".into());
            }
            let [x1, x2] = x.to_be_bytes();
            let [y1, y2] = y.to_be_bytes();
            session.send(label, &[5, buttons, x1, x2, y1, y2]).await
        }
    }
}

#[tauri::command]
pub(crate) fn close_vnc_session(
    window: WebviewWindow,
    sessions: State<'_, VncSessions>,
    id: String,
) -> Result<(), String> {
    if let Some(session) = sessions.get(&id)? {
        let mut binding = session.binding()?;
        binding.authorize(window.label())?;
        session.stop(&mut binding);
        drop(binding);
        sessions.remove(&id, &session)?;
    }
    Ok(())
}

fn network_error(error: std::io::Error) -> String {
    format!("VNC network error: {error}")
}

async fn handshake(
    wire: &mut (impl AsyncRead + AsyncWrite + Unpin),
    password: Option<&str>,
) -> Result<FrameSize, String> {
    let mut banner = [0; 12];
    wire.read_exact(&mut banner).await.map_err(network_error)?;
    let version = match &banner {
        b"RFB 003.003\n" => 3,
        b"RFB 003.007\n" => 7,
        b"RFB 003.008\n" => 8,
        _ => {
            return Err(
                "The server does not use a supported RFB version (3.3, 3.7, or 3.8).".into(),
            )
        }
    };
    wire.write_all(&banner).await.map_err(network_error)?;
    let security = if version == 3 {
        wire.read_u32().await.map_err(network_error)?
    } else {
        let count = wire.read_u8().await.map_err(network_error)?;
        let mut types = [0; u8::MAX as usize];
        let types = &mut types[..usize::from(count)];
        wire.read_exact(types).await.map_err(network_error)?;
        if types.contains(&2) {
            if password.is_none() {
                return Err(PASSWORD_REQUIRED.into());
            }
            wire.write_u8(2).await.map_err(network_error)?;
            2
        } else if types.contains(&1) {
            if password.is_some() {
                return Err(PASSWORD_UNSUPPORTED.into());
            }
            wire.write_u8(1).await.map_err(network_error)?;
            1
        } else if count == 0 {
            0
        } else {
            return Err(
                "The server requires a VNC authentication method that Termfaro does not support."
                    .into(),
            );
        }
    };
    match security {
        0 => return Err("The server refused the VNC connection during negotiation.".into()),
        1 if password.is_some() => return Err(PASSWORD_UNSUPPORTED.into()),
        1 => (),
        2 => {
            let password = password.ok_or(PASSWORD_REQUIRED)?;
            let mut challenge = [0; 16];
            wire.read_exact(&mut challenge)
                .await
                .map_err(network_error)?;
            let response = vnc_response(password, challenge);
            wire.write_all(&*response).await.map_err(network_error)?;
        }
        _ => {
            return Err(
                "The server requires a VNC authentication method that Termfaro does not support."
                    .into(),
            )
        }
    }
    if (version == 8 || security == 2) && wire.read_u32().await.map_err(network_error)? != 0 {
        return Err(if security == 2 {
            PASSWORD_INVALID
        } else {
            "The server refused the VNC connection."
        }
        .into());
    }

    wire.write_u8(1).await.map_err(network_error)?; // Request a shared desktop.
    let width = wire.read_u16().await.map_err(network_error)?;
    let height = wire.read_u16().await.map_err(network_error)?;
    if !(1..=MAX_DIMENSION).contains(&width)
        || !(1..=MAX_DIMENSION).contains(&height)
        || u32::from(width) * u32::from(height) > MAX_PIXELS
    {
        return Err("The VNC desktop dimensions exceed the supported range.".into());
    }
    let mut pixel_format = [0; 16];
    wire.read_exact(&mut pixel_format)
        .await
        .map_err(network_error)?;
    let title_length = wire.read_u32().await.map_err(network_error)?;
    discard_text(wire, title_length).await?;

    // True color, 32 bits per pixel, little-endian R, G, B and padding.
    wire.write_all(&[
        0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0,
    ])
    .await
    .map_err(network_error)?;
    wire.write_all(&[2, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0])
        .await
        .map_err(network_error)?;
    Ok(FrameSize { width, height })
}

fn vnc_response(password: &str, challenge: [u8; 16]) -> Zeroizing<[u8; 16]> {
    // RFB's legacy password scheme numbers each DES key byte's bits in reverse order.
    let mut key = Zeroizing::new([0u8; 8]);
    for (byte, character) in key.iter_mut().zip(password.chars()) {
        *byte = (character as u8).reverse_bits();
    }
    let cipher = Des::new_from_slice(&*key).expect("DES key has a fixed length of 8 bytes");
    let mut response = Zeroizing::new(challenge);
    for chunk in response.as_chunks_mut::<8>().0 {
        let mut block = Block::<Des>::default();
        block.copy_from_slice(chunk);
        cipher.encrypt_block(&mut block);
        chunk.copy_from_slice(&block);
    }
    response
}

async fn discard_text(wire: &mut (impl AsyncRead + Unpin), length: u32) -> Result<(), String> {
    if length > MAX_TEXT {
        return Err("The VNC server sent an oversized text field.".into());
    }
    let mut remaining = length as usize;
    let mut bytes = [0; 4096];
    while remaining != 0 {
        let length = remaining.min(bytes.len());
        wire.read_exact(&mut bytes[..length])
            .await
            .map_err(network_error)?;
        remaining -= length;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Rect {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
}

impl Rect {
    fn check(self, size: FrameSize) -> Result<(), String> {
        if self.width == 0
            || self.height == 0
            || u32::from(self.x) + u32::from(self.width) > u32::from(size.width)
            || u32::from(self.y) + u32::from(self.height) > u32::from(size.height)
        {
            return Err("A VNC rectangle lies outside the desktop.".into());
        }
        Ok(())
    }

    fn append_header(self, bytes: &mut Vec<u8>, encoding: u8) {
        bytes.push(encoding);
        for value in [self.x, self.y, self.width, self.height] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
    }
}

async fn wait_for_ack(ready: oneshot::Receiver<()>) -> Result<(), String> {
    match timeout(START_TIMEOUT, ready).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) | Err(_) => Err("The VNC window stopped receiving updates.".into()),
    }
}

async fn deliver_frame(session: &Session, bytes: Vec<u8>) -> Result<(), String> {
    let ready = loop {
        let waiting = {
            let mut binding = session.binding()?;
            if !binding.owner.is_alive() {
                return Err(SESSION_CLOSED.into());
            }
            if binding.transfer.is_none() {
                let ready = binding.expect_ack()?;
                binding
                    .channel
                    .send(Response::new(bytes))
                    .map_err(|error| error.to_string())?;
                break ready;
            }
            session.resumed.notified()
        };
        waiting.await;
    };
    wait_for_ack(ready).await
}

async fn receive_updates(
    wire: &mut (impl AsyncRead + Unpin),
    size: FrameSize,
    session: &Session,
) -> Result<(), String> {
    let [w1, w2] = size.width.to_be_bytes();
    let [h1, h2] = size.height.to_be_bytes();
    let mut request = [3, 0, 0, 0, 0, 0, w1, w2, h1, h2];
    session.send(None, &request).await?;
    request[1] = 1; // Request only changes after the first full update.
    let mut message = [0];
    while wire.read(&mut message).await.map_err(network_error)? != 0 {
        match message[0] {
            0 => {
                wire.read_u8().await.map_err(network_error)?;
                let count = wire.read_u16().await.map_err(network_error)?;
                for _ in 0..count {
                    receive_rect(wire, size, session).await?;
                }
                session.send(None, &request).await?;
            }
            2 => (), // Bell.
            3 => {
                let mut padding = [0; 3];
                wire.read_exact(&mut padding).await.map_err(network_error)?;
                let length = wire.read_u32().await.map_err(network_error)?;
                discard_text(wire, length).await?;
            }
            _ => return Err("The server sent an unsupported VNC message.".into()),
        }
    }
    Ok(())
}

async fn receive_rect(
    wire: &mut (impl AsyncRead + Unpin),
    size: FrameSize,
    session: &Session,
) -> Result<(), String> {
    let rect = Rect {
        x: wire.read_u16().await.map_err(network_error)?,
        y: wire.read_u16().await.map_err(network_error)?,
        width: wire.read_u16().await.map_err(network_error)?,
        height: wire.read_u16().await.map_err(network_error)?,
    };
    rect.check(size)?;
    match wire.read_i32().await.map_err(network_error)? {
        0 => {
            let row_bytes = usize::from(rect.width) * 4;
            let rows_per_chunk = MAX_FRAME_BYTES / row_bytes;
            let mut rows_left = usize::from(rect.height);
            let mut y = rect.y;
            while rows_left != 0 {
                let rows = rows_left.min(rows_per_chunk);
                let mut bytes = Vec::with_capacity(9 + row_bytes * rows);
                Rect {
                    y,
                    height: rows as u16,
                    ..rect
                }
                .append_header(&mut bytes, RAW);
                bytes.resize(9 + row_bytes * rows, 0);
                let pixels = &mut bytes[9..];
                wire.read_exact(pixels).await.map_err(network_error)?;
                for alpha in pixels.iter_mut().skip(3).step_by(4) {
                    *alpha = 255;
                }
                deliver_frame(session, bytes).await?;
                rows_left -= rows;
                y += rows as u16;
            }
        }
        1 => {
            let x = wire.read_u16().await.map_err(network_error)?;
            let y = wire.read_u16().await.map_err(network_error)?;
            Rect { x, y, ..rect }.check(size)?;
            let mut bytes = Vec::with_capacity(13);
            rect.append_header(&mut bytes, COPY_RECT);
            bytes.extend_from_slice(&x.to_be_bytes());
            bytes.extend_from_slice(&y.to_be_bytes());
            deliver_frame(session, bytes).await?;
        }
        _ => return Err("The server sent an unsupported VNC rectangle encoding.".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::ipc::InvokeResponseBody;
    use tokio::{io::duplex, net::TcpListener, sync::mpsc};

    fn frame_channel() -> (Channel<Response>, mpsc::UnboundedReceiver<Vec<u8>>) {
        let (sent, received) = mpsc::unbounded_channel();
        let channel = Channel::<Response>::new(move |body| {
            let InvokeResponseBody::Raw(bytes) = body else {
                panic!("Expected raw IPC bytes")
            };
            sent.send(bytes).unwrap();
            Ok(())
        });
        (channel, received)
    }

    #[tokio::test]
    async fn transfer_waits_for_source_ack_and_preserves_snapshot_and_pending_pixels() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let wire = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (_, writer) = wire.into_split();
        let (source, mut source_frames) = frame_channel();
        let session = Arc::new(Session::new(WindowOwner::new("main".into()), source));
        assert!(session
            .wire
            .set((
                FrameSize {
                    width: 2,
                    height: 1
                },
                AsyncMutex::new(writer)
            ))
            .is_ok());
        let sessions = VncSessions::default();
        sessions
            .insert("desktop".into(), Arc::clone(&session))
            .unwrap();

        let drawing = Arc::clone(&session);
        let first = tokio::spawn(async move { deliver_frame(&drawing, vec![RAW, 11]).await });
        assert_eq!(
            timeout(Duration::from_secs(2), source_frames.recv())
                .await
                .unwrap()
                .unwrap(),
            [RAW, 11]
        );
        let moving = sessions.clone();
        let preparing = tokio::task::spawn_blocking(move || {
            moving.prepare_transfer("desktop", "main", "ticket")
        });
        timeout(Duration::from_secs(2), async {
            while session.binding().unwrap().transfer.is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(!preparing.is_finished());
        session
            .binding()
            .unwrap()
            .pending
            .take()
            .unwrap()
            .send(())
            .unwrap();
        session.drained.notify_all();
        first.await.unwrap().unwrap();
        let transfer = preparing.await.unwrap().unwrap();

        let drawing = Arc::clone(&session);
        let next = tokio::spawn(async move { deliver_frame(&drawing, vec![COPY_RECT, 22]).await });
        let (target, mut target_frames) = frame_channel();
        let owner = WindowOwner::new("session-1".into());
        assert!(transfer
            .claim("ticket", owner.clone(), target.clone())
            .is_err());
        let pixels = [11, 10, 9, 255, 22, 21, 20, 255];
        session
            .write_snapshot("main", "ticket", 0, &pixels)
            .unwrap();
        transfer.claim("ticket", owner.clone(), target).unwrap();
        assert!(session.read_snapshot("other", "ticket", 0).is_err());
        assert!(transfer
            .commit("ticket", || panic!("Partial snapshot cannot be committed"))
            .is_err());
        assert_eq!(
            session.read_snapshot("session-1", "ticket", 0).unwrap(),
            pixels
        );
        assert_eq!(
            transfer
                .commit("ticket", || Err("Notification failed".into()))
                .unwrap_err(),
            "Notification failed"
        );
        assert_eq!(session.binding().unwrap().owner.label, "main");
        assert!(matches!(
            source_frames.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        assert!(matches!(
            target_frames.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));

        transfer.commit("ticket", || Ok(())).unwrap();
        assert_eq!(
            timeout(Duration::from_secs(2), target_frames.recv())
                .await
                .unwrap()
                .unwrap(),
            [COPY_RECT, 22]
        );
        assert!(session.binding().unwrap().authorize("main").is_err());
        assert!(session.binding().unwrap().transfer.is_none());
        sessions.close_all_for_window("main").unwrap();
        assert!(!session.cancel.is_cancelled());
        session
            .binding()
            .unwrap()
            .pending
            .take()
            .unwrap()
            .send(())
            .unwrap();
        next.await.unwrap().unwrap();
        sessions.close_all_for_window("session-1").unwrap();
        assert!(session.cancel.is_cancelled());
    }

    async fn server_init(wire: &mut (impl AsyncRead + AsyncWrite + Unpin)) {
        assert_eq!(wire.read_u8().await.unwrap(), 1);
        let mut init = [0; 28];
        init[1] = 3;
        init[3] = 2;
        init[23] = 4;
        init[24..].copy_from_slice(b"Test");
        wire.write_all(&init).await.unwrap();
        let mut options = [0; 32];
        wire.read_exact(&mut options).await.unwrap();
        assert_eq!(
            options,
            [
                0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0, 2, 0, 0, 2, 0,
                0, 0, 1, 0, 0, 0, 0
            ]
        );
    }

    #[tokio::test]
    async fn none_security_uses_each_protocol_versions_handshake() {
        for version in [3, 7, 8] {
            let (mut client, mut server) = duplex(128);
            let scenario = tokio::spawn(async move {
                let banner = format!("RFB 003.00{version}\n");
                server.write_all(banner.as_bytes()).await.unwrap();
                let mut accepted = [0; 12];
                server.read_exact(&mut accepted).await.unwrap();
                assert_eq!(accepted.as_slice(), banner.as_bytes());
                if version == 3 {
                    server.write_u32(1).await.unwrap();
                } else {
                    server.write_all(&[1, 1]).await.unwrap();
                    assert_eq!(server.read_u8().await.unwrap(), 1);
                    if version == 8 {
                        server.write_u32(0).await.unwrap();
                    }
                }
                server_init(&mut server).await;
            });
            let size = timeout(Duration::from_secs(2), handshake(&mut client, None))
                .await
                .unwrap()
                .unwrap();
            assert_eq!((size.width, size.height), (3, 2));
            scenario.await.unwrap();
        }
    }

    #[tokio::test]
    async fn password_required_and_rejected_are_distinct() {
        for password in [None, Some("password")] {
            let (mut client, mut server) = duplex(128);
            let scenario = tokio::spawn(async move {
                server.write_all(b"RFB 003.008\n").await.unwrap();
                let mut accepted = [0; 12];
                server.read_exact(&mut accepted).await.unwrap();
                server.write_all(&[2, 1, 2]).await.unwrap();
                if password.is_some() {
                    assert_eq!(server.read_u8().await.unwrap(), 2);
                    server
                        .write_all(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15])
                        .await
                        .unwrap();
                    let mut response = [0; 16];
                    server.read_exact(&mut response).await.unwrap();
                    // Independently generated by OpenSSL DES-ECB with key 0e86ceceeef64e26.
                    assert_eq!(
                        response,
                        [
                            0xb8, 0x66, 0x92, 0x41, 0x25, 0xc8, 0xee, 0xbb, 0x9d, 0xeb, 0xc1, 0xdb,
                            0x61, 0xc5, 0x38, 0xe2
                        ]
                    );
                    server.write_u32(1).await.unwrap();
                }
            });
            let error = timeout(Duration::from_secs(2), handshake(&mut client, password))
                .await
                .unwrap()
                .unwrap_err();
            let expected = if password.is_some() {
                PASSWORD_INVALID
            } else {
                PASSWORD_REQUIRED
            };
            assert_eq!(error, expected);
            scenario.await.unwrap();
        }
    }

    #[tokio::test]
    async fn password_retry_does_not_accept_no_authentication() {
        for (banner, security) in [
            (b"RFB 003.003\n", &[0, 0, 0, 1][..]),
            (b"RFB 003.008\n", &[1, 1][..]),
        ] {
            let (mut client, mut server) = duplex(128);
            let scenario = tokio::spawn(async move {
                server.write_all(banner).await.unwrap();
                let mut accepted = [0; 12];
                server.read_exact(&mut accepted).await.unwrap();
                server.write_all(security).await.unwrap();
                let mut auth_reply = [0];
                assert_eq!(server.read(&mut auth_reply).await.unwrap(), 0);
            });
            let error = timeout(
                Duration::from_secs(2),
                handshake(&mut client, Some("password")),
            )
            .await
            .unwrap()
            .unwrap_err();
            assert_eq!(error, PASSWORD_UNSUPPORTED);
            drop(client);
            scenario.await.unwrap();
        }
    }

    #[tokio::test]
    async fn framebuffer_loopback_delivers_raw_and_copy_rect_and_rejects_invalid_source() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut wire = listener.accept().await.unwrap().0;
            let mut request = [0; 10];
            wire.read_exact(&mut request).await.unwrap();
            assert_eq!(request, [3, 0, 0, 0, 0, 0, 0, 3, 0, 2]);
            wire.write_all(&[
                0, 0, 0, 2, // FramebufferUpdate, 2 rectangles.
                0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 12, 34, 56, 0, // Raw pixel.
                0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, // Copy to (1, 0).
            ])
            .await
            .unwrap();
            wire.read_exact(&mut request).await.unwrap();
            assert_eq!(request, [3, 1, 0, 0, 0, 0, 0, 3, 0, 2]);
            wire.write_all(&[
                0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 3, 0,
                0, // Invalid source (3, 0).
            ])
            .await
            .unwrap();
        });
        let stream = TcpStream::connect(address).await.unwrap();
        let (mut reader, writer) = stream.into_split();
        let size = FrameSize {
            width: 3,
            height: 2,
        };
        let (channel, mut received) = frame_channel();
        let session = Arc::new(Session::new(WindowOwner::new("main".into()), channel));
        assert!(session.wire.set((size, AsyncMutex::new(writer))).is_ok());
        let active = Arc::clone(&session);
        let client = tokio::spawn(async move { receive_updates(&mut reader, size, &active).await });
        for expected in [
            vec![0, 0, 0, 0, 0, 0, 1, 0, 1, 12, 34, 56, 255],
            vec![1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0],
        ] {
            let frame = timeout(Duration::from_secs(2), received.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(frame, expected);
            assert!(matches!(
                received.try_recv(),
                Err(mpsc::error::TryRecvError::Empty)
            ));
            session
                .binding()
                .unwrap()
                .pending
                .take()
                .unwrap()
                .send(())
                .unwrap();
        }
        let error = timeout(Duration::from_secs(2), client)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(error, "A VNC rectangle lies outside the desktop.");
        server.await.unwrap();
    }
}
