use crate::{
    models::{Host, HostProtocol},
    session_windows::SessionWindows,
    storage,
    terminal::{unbracket, validate_hostname, TerminalEvent},
    terminal_events::{TerminalEvents, WindowOwner},
};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    thread::JoinHandle,
    time::Duration,
};
use tauri::{ipc::Channel, Manager, State, WebviewWindow};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MAX_SESSIONS: usize = 16;
const MAX_PENDING_OUTPUT: usize = 256 * 1024;
const MAX_INPUT: usize = 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;
const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SUPPRESS_GO_AHEAD: u8 = 3;
const TERMINAL_TYPE: u8 = 24;
const WINDOW_SIZE: u8 = 31;

#[derive(Clone, Copy)]
enum SubPayload {
    Empty,
    Send,
    Other,
}

impl SubPayload {
    fn push(self, byte: u8) -> Self {
        if matches!(self, Self::Empty) && byte == 1 {
            Self::Send
        } else {
            Self::Other
        }
    }
}

#[derive(Clone, Copy)]
enum ParseState {
    Data,
    Command,
    Option(u8),
    SubOption,
    SubData(u8, SubPayload),
    SubCommand(u8, SubPayload),
}

struct Protocol {
    state: ParseState,
    local: [bool; 256],
    remote: [bool; 256],
    after_cr: bool,
    size: (u16, u16),
}

impl Protocol {
    fn new(size: (u16, u16)) -> Self {
        Self {
            state: ParseState::Data,
            local: [false; 256],
            remote: [false; 256],
            after_cr: false,
            size,
        }
    }

    fn receive(&mut self, bytes: &[u8], output: &mut Vec<u8>, reply: &mut Vec<u8>) {
        for &byte in bytes {
            self.state = match self.state {
                ParseState::Data if byte == IAC => ParseState::Command,
                ParseState::Data => {
                    self.output_byte(byte, output);
                    ParseState::Data
                }
                ParseState::Command => match byte {
                    IAC => {
                        self.output_byte(IAC, output);
                        ParseState::Data
                    }
                    DO | DONT | WILL | WONT => ParseState::Option(byte),
                    SB => ParseState::SubOption,
                    _ => ParseState::Data,
                },
                ParseState::Option(command) => {
                    self.negotiate(command, byte, reply);
                    ParseState::Data
                }
                ParseState::SubOption => ParseState::SubData(byte, SubPayload::Empty),
                ParseState::SubData(option, payload) if byte == IAC => {
                    ParseState::SubCommand(option, payload)
                }
                ParseState::SubData(option, payload) => {
                    ParseState::SubData(option, payload.push(byte))
                }
                ParseState::SubCommand(option, payload) => match byte {
                    SE => {
                        if option == TERMINAL_TYPE
                            && self.local[usize::from(TERMINAL_TYPE)]
                            && matches!(payload, SubPayload::Send)
                        {
                            reply.extend_from_slice(&[IAC, SB, TERMINAL_TYPE, 0]);
                            reply.extend_from_slice(b"XTERM-256COLOR");
                            reply.extend_from_slice(&[IAC, SE]);
                        }
                        ParseState::Data
                    }
                    IAC => ParseState::SubData(option, payload.push(IAC)),
                    _ => ParseState::SubData(option, SubPayload::Other),
                },
            };
        }
    }

    fn output_byte(&mut self, byte: u8, output: &mut Vec<u8>) {
        let binary = self.remote[usize::from(BINARY)];
        if binary || !self.after_cr || byte != 0 {
            output.push(byte);
        }
        self.after_cr = !binary && byte == b'\r';
    }

    fn negotiate(&mut self, command: u8, option: u8, reply: &mut Vec<u8>) {
        // The server initiates negotiations. A repeated offer for an enabled option needs no reply.
        let (state, supported, enable, disable) = match command {
            DO | DONT => (
                &mut self.local[usize::from(option)],
                matches!(
                    option,
                    BINARY | SUPPRESS_GO_AHEAD | TERMINAL_TYPE | WINDOW_SIZE
                ),
                WILL,
                WONT,
            ),
            WILL | WONT => (
                &mut self.remote[usize::from(option)],
                matches!(option, BINARY | ECHO | SUPPRESS_GO_AHEAD),
                DO,
                DONT,
            ),
            _ => unreachable!(),
        };
        if command == DO || command == WILL {
            if !supported {
                reply.extend_from_slice(&[IAC, disable, option]);
            } else if !*state {
                *state = true;
                reply.extend_from_slice(&[IAC, enable, option]);
                if command == DO && option == WINDOW_SIZE {
                    self.window_size(reply);
                }
            }
        } else if *state {
            *state = false;
            reply.extend_from_slice(&[IAC, disable, option]);
        }
    }

    fn input(&self, data: &[u8]) -> Vec<u8> {
        let mut input = Vec::with_capacity(data.len());
        for (index, &byte) in data.iter().enumerate() {
            push_escaped(&mut input, byte);
            // xterm sends CR for Enter and pasted line breaks. NVT expects CR LF for Enter.
            if byte == b'\r'
                && !self.local[usize::from(BINARY)]
                && !matches!(data.get(index + 1), Some(b'\n' | 0))
            {
                input.push(b'\n');
            }
        }
        input
    }

    fn resize(&mut self, size: (u16, u16), reply: &mut Vec<u8>) {
        if size != self.size {
            self.size = size;
            if self.local[usize::from(WINDOW_SIZE)] {
                self.window_size(reply);
            }
        }
    }

    fn window_size(&self, reply: &mut Vec<u8>) {
        reply.extend_from_slice(&[IAC, SB, WINDOW_SIZE]);
        for byte in self
            .size
            .0
            .to_be_bytes()
            .into_iter()
            .chain(self.size.1.to_be_bytes())
        {
            push_escaped(reply, byte);
        }
        reply.extend_from_slice(&[IAC, SE]);
    }
}

fn push_escaped(output: &mut Vec<u8>, byte: u8) {
    output.push(byte);
    if byte == IAC {
        output.push(IAC);
    }
}

struct Wire {
    writer: TcpStream,
    protocol: Protocol,
    ended: bool,
}

impl Wire {
    fn send(&mut self, data: &[u8]) -> Result<(), String> {
        self.writer.write_all(data).map_err(|error| {
            self.ended = true;
            let _ = self.writer.shutdown(Shutdown::Both);
            format!("Telnet 写入失败：{error}")
        })
    }
}

struct TelnetSession {
    events: TerminalEvents,
    socket: TcpStream,
    wire: Mutex<Wire>,
    reader: Mutex<Option<JoinHandle<()>>>,
    _permit: OwnedSemaphorePermit,
}

impl TelnetSession {
    fn active_wire(&self) -> Result<MutexGuard<'_, Wire>, String> {
        let wire = self.wire.lock().map_err(|error| error.to_string())?;
        if wire.ended {
            return Err("Telnet 连接已经结束。".into());
        }
        Ok(wire)
    }

    fn close(&self) -> Result<(), String> {
        self.events.close()?;
        let stop = self.socket.shutdown(Shutdown::Both).or_else(|error| {
            if error.kind() == io::ErrorKind::NotConnected {
                Ok(())
            } else {
                Err(error)
            }
        });
        if let Some(reader) = self
            .reader
            .lock()
            .map_err(|error| error.to_string())?
            .take()
        {
            reader.join().map_err(|_| "Telnet 读取线程异常结束。")?;
        }
        stop.map_err(|error| format!("无法关闭 Telnet 连接：{error}"))
    }
}

type Registry = Arc<Mutex<HashMap<String, Arc<TelnetSession>>>>;

pub(crate) struct TelnetSessions {
    sessions: Registry,
    permits: Arc<Semaphore>,
}

impl Default for TelnetSessions {
    fn default() -> Self {
        Self {
            sessions: Registry::default(),
            permits: Arc::new(Semaphore::new(MAX_SESSIONS)),
        }
    }
}

impl TelnetSessions {
    pub(crate) fn prepare_transfer(
        &self,
        id: &str,
        owner: &str,
        transfer: &str,
    ) -> Result<TerminalEvents, String> {
        let session = self.get(id)?.ok_or("Telnet 连接已经结束。")?;
        let _wire = session.active_wire()?;
        session.events.pause(owner, transfer)?;
        Ok(session.events.clone())
    }

    pub(crate) fn commit_transfer(
        &self,
        id: &str,
        transfer: &str,
        owner: WindowOwner,
        channel: Channel<TerminalEvent>,
        notify: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let session = self.get(id)?.ok_or("Telnet 连接已经结束。")?;
        let _wire = session.active_wire()?;
        session.events.commit(transfer, owner, channel, notify)
    }

    fn get(&self, id: &str) -> Result<Option<Arc<TelnetSession>>, String> {
        Ok(self
            .sessions
            .lock()
            .map_err(|error| error.to_string())?
            .get(id)
            .cloned())
    }

    pub fn close_all(&self) -> Result<(), String> {
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .map_err(|error| error.to_string())?
            .drain()
            .map(|(_, session)| session)
            .collect();
        let errors: Vec<_> = sessions
            .into_iter()
            .filter_map(|session| session.close().err())
            .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }

    pub fn close_window(&self, owner: &str) -> Result<(), String> {
        let mut errors = Vec::new();
        let sessions = {
            let mut registry = self.sessions.lock().map_err(|error| error.to_string())?;
            let ids: Vec<_> = registry
                .iter()
                .filter_map(|(id, session)| match session.events.close_if_owned(owner) {
                    Ok(true) => Some(id.clone()),
                    Ok(false) => None,
                    Err(error) => {
                        errors.push(error);
                        None
                    }
                })
                .collect();
            ids.into_iter()
                .map(|id| registry.remove(&id).unwrap())
                .collect::<Vec<_>>()
        };
        errors.extend(
            sessions
                .into_iter()
                .filter_map(|session| session.close().err()),
        );
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }
}

fn start_connection(
    registry: Registry,
    stream: TcpStream,
    events: TerminalEvents,
    size: (u16, u16),
    permit: OwnedSemaphorePermit,
) -> Result<String, String> {
    stream
        .set_nonblocking(false)
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .map_err(|error| error.to_string())?;
    stream
        .set_nodelay(true)
        .map_err(|error| error.to_string())?;
    let socket = stream.try_clone().map_err(|error| error.to_string())?;
    let writer = stream.try_clone().map_err(|error| error.to_string())?;
    let session = Arc::new(TelnetSession {
        events,
        socket,
        wire: Mutex::new(Wire {
            writer,
            protocol: Protocol::new(size),
            ended: false,
        }),
        reader: Mutex::new(None),
        _permit: permit,
    });
    let id = uuid::Uuid::new_v4().to_string();
    let mut sessions = registry.lock().map_err(|error| error.to_string())?;
    if !session.events.owner_alive()? {
        return Err("Telnet 窗口已关闭。".into());
    }
    let worker_session = session.clone();
    let worker_registry = registry.clone();
    let worker_id = id.clone();
    let reader = std::thread::Builder::new()
        .name("termfaro-telnet".into())
        .spawn(move || {
            read_socket(stream, &worker_session);
            match worker_registry.lock() {
                Ok(mut sessions) => {
                    sessions.remove(&worker_id);
                }
                Err(error) => eprintln!("Could not remove closed Telnet session: {error}"),
            }
        })
        .map_err(|error| format!("无法启动 Telnet 读取线程：{error}"))?;
    *session.reader.lock().map_err(|error| error.to_string())? = Some(reader);
    sessions.insert(id.clone(), session);
    Ok(id)
}

fn read_socket(mut reader: TcpStream, session: &TelnetSession) {
    let result = (|| -> Result<(), String> {
        let mut buffer = [0; 4096];
        let mut reply = Vec::new();
        loop {
            let length = match reader.read(&mut buffer) {
                Ok(length) => length,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(format!("Telnet 读取失败：{error}")),
            };
            let mut wire = session.active_wire()?;
            if length == 0 {
                wire.ended = true;
                return if matches!(wire.protocol.state, ParseState::Data) {
                    Ok(())
                } else {
                    Err("Telnet 在协商完成前断开。".into())
                };
            }
            let mut output = Vec::with_capacity(length);
            wire.protocol
                .receive(&buffer[..length], &mut output, &mut reply);
            if !reply.is_empty() {
                wire.send(&reply)?;
                reply.clear();
            }
            drop(wire);
            if !output.is_empty() {
                session
                    .events
                    .send_bounded_output(output, MAX_PENDING_OUTPUT)?;
            }
        }
    })();
    match session.wire.lock() {
        Ok(mut wire) => wire.ended = true,
        Err(error) => eprintln!("Could not mark Telnet connection ended: {error}"),
    }
    let _ = session.socket.shutdown(Shutdown::Both);
    match session.events.owner_alive() {
        Ok(true) => {
            let mut code = 0;
            if let Err(message) = result {
                code = 1;
                if let Err(error) = session.events.send(TerminalEvent::Error { message }) {
                    eprintln!("Could not deliver Telnet error: {error}");
                }
            }
            if let Err(error) = session.events.send(TerminalEvent::Exit { code }) {
                eprintln!("Could not deliver Telnet exit: {error}");
            }
        }
        Ok(false) => {}
        Err(error) => eprintln!("Could not check Telnet owner: {error}"),
    }
}

fn dimensions(cols: u16, rows: u16) -> Result<(u16, u16), String> {
    if !(1..=1000).contains(&cols) || !(1..=1000).contains(&rows) {
        return Err("终端尺寸无效。".into());
    }
    Ok((cols, rows))
}

#[tauri::command]
pub async fn start_telnet_session(
    window: WebviewWindow,
    state: State<'_, TelnetSessions>,
    host: Host,
    expected_directory: Option<PathBuf>,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
) -> Result<String, String> {
    if host.protocol != HostProtocol::Telnet || host.port == 0 {
        return Err("需要有效的 Telnet 主机和端口。".into());
    }
    validate_hostname(&host.hostname)?;
    let size = dimensions(cols, rows)?;
    let label = window.label().to_owned();
    if label != "main" {
        return Err("请在主窗口打开 Telnet 连接。".into());
    }
    let app = window.app_handle().clone();
    let owner = app.state::<SessionWindows>().owner(&label)?;
    let events = TerminalEvents::new(owner, on_event);
    let permit = state
        .permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| "Telnet 连接数已达到上限。")?;
    let start_app = app.clone();
    let start_directory = expected_directory.clone();
    tauri::async_runtime::spawn_blocking(move || {
        storage::authorize_session_start(&start_app, start_directory.as_deref())
    })
    .await
    .map_err(|error| error.to_string())??;
    let stream = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio::net::TcpStream::connect((unbracket(&host.hostname), host.port)),
    )
    .await
    .map_err(|_| "Telnet 连接超时。")?
    .map_err(|error| format!("无法连接 Telnet 主机：{error}"))?
    .into_std()
    .map_err(|error| error.to_string())?;
    let registry = state.sessions.clone();
    tauri::async_runtime::spawn_blocking(move || {
        storage::authorize_session_start(&app, expected_directory.as_deref())?;
        start_connection(registry, stream, events, size, permit)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn write_telnet_session(
    window: WebviewWindow,
    state: State<'_, TelnetSessions>,
    id: String,
    data: String,
) -> Result<(), String> {
    if data.len() > MAX_INPUT {
        return Err("Telnet 输入不能超过 1 MiB。".into());
    }
    let session = state.get(&id)?.ok_or("Telnet 连接已经结束。")?;
    let owner = window.label().to_owned();
    let access = window
        .app_handle()
        .state::<SessionWindows>()
        .inner()
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut wire = session.active_wire()?;
        access.check_input(&owner)?;
        session.events.authorize(&owner, true)?;
        let input = wire.protocol.input(data.as_bytes());
        wire.send(&input)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn resize_telnet_session(
    window: WebviewWindow,
    state: State<'_, TelnetSessions>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let size = dimensions(cols, rows)?;
    let session = state.get(&id)?.ok_or("Telnet 连接已经结束。")?;
    let owner = window.label().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let mut wire = session.active_wire()?;
        session.events.authorize(&owner, true)?;
        let mut reply = Vec::new();
        wire.protocol.resize(size, &mut reply);
        wire.send(&reply)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn ack_telnet_session(
    window: WebviewWindow,
    state: State<'_, TelnetSessions>,
    id: String,
    bytes: usize,
) -> Result<(), String> {
    if let Some(session) = state.get(&id)? {
        session.events.acknowledge(window.label(), bytes)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn close_telnet_session(
    window: WebviewWindow,
    state: State<'_, TelnetSessions>,
    id: String,
) -> Result<(), String> {
    let session = {
        let mut sessions = state.sessions.lock().map_err(|error| error.to_string())?;
        if let Some(session) = sessions.get(&id) {
            if !session.events.close_if_owned(window.label())? {
                return Err("此会话已不属于当前窗口。".into());
            }
        }
        sessions.remove(&id)
    };
    if let Some(session) = session {
        tauri::async_runtime::spawn_blocking(move || session.close())
            .await
            .map_err(|error| error.to_string())??;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, sync::mpsc};

    fn event_channel() -> (Channel<TerminalEvent>, mpsc::Receiver<serde_json::Value>) {
        let (send, receive) = mpsc::channel();
        let channel = Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                panic!("Expected Telnet JSON event")
            };
            let value: serde_json::Value = serde_json::from_str(&body).unwrap();
            send.send(value)
                .map_err(|error| io::Error::other(error.to_string()).into())
        });
        (channel, receive)
    }

    #[test]
    fn parses_fragmented_negotiation_without_leaking_control_bytes() {
        let mut protocol = Protocol::new((80, 24));
        let mut output = Vec::new();
        let mut replies = Vec::new();
        let stream = [
            b'a',
            IAC,
            WILL,
            ECHO,
            IAC,
            WILL,
            ECHO,
            IAC,
            DO,
            TERMINAL_TYPE,
            IAC,
            SB,
            TERMINAL_TYPE,
            1,
            IAC,
            SE,
            IAC,
            DO,
            WINDOW_SIZE,
            IAC,
            DO,
            42,
            IAC,
            SB,
            42,
            b'n',
            IAC,
            IAC,
            b'o',
            IAC,
            SE,
            b'\r',
            0,
            IAC,
            IAC,
            b'b',
        ];
        for byte in stream {
            protocol.receive(&[byte], &mut output, &mut replies);
        }
        let mut expected = vec![
            IAC,
            DO,
            ECHO,
            IAC,
            WILL,
            TERMINAL_TYPE,
            IAC,
            SB,
            TERMINAL_TYPE,
            0,
        ];
        expected.extend_from_slice(b"XTERM-256COLOR");
        expected.extend_from_slice(&[
            IAC,
            SE,
            IAC,
            WILL,
            WINDOW_SIZE,
            IAC,
            SB,
            WINDOW_SIZE,
            0,
            80,
            0,
            24,
            IAC,
            SE,
            IAC,
            WONT,
            42,
        ]);
        assert_eq!(replies, expected);
        assert_eq!(output, [b'a', b'\r', IAC, b'b']);
        assert!(matches!(protocol.state, ParseState::Data));
    }

    #[test]
    fn binary_negotiation_controls_each_direction_and_can_be_disabled() {
        let mut protocol = Protocol::new((80, 24));
        let mut output = Vec::new();
        let mut replies = Vec::new();
        assert_eq!(
            protocol.input(b"a\rb\r\nc\r\0\xFF"),
            b"a\r\nb\r\nc\r\0\xFF\xFF"
        );
        protocol.receive(&[IAC, WILL, BINARY, b'\r', 0], &mut output, &mut replies);
        assert_eq!(output, b"\r\0");
        assert_eq!(protocol.input(b"\r"), b"\r\n");
        protocol.receive(&[IAC, DO, BINARY], &mut output, &mut replies);
        assert_eq!(protocol.input(b"\r\xFF"), b"\r\xFF\xFF");
        protocol.receive(
            &[IAC, DONT, BINARY, IAC, WONT, BINARY],
            &mut output,
            &mut replies,
        );
        assert_eq!(protocol.input(b"\r"), b"\r\n");
        assert_eq!(
            replies,
            [IAC, DO, BINARY, IAC, WILL, BINARY, IAC, WONT, BINARY, IAC, DONT, BINARY]
        );
    }

    #[test]
    fn loopback_negotiates_window_size_streams_bytes_and_closes_with_its_owner() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let (channel, receive) = event_channel();
        let events = TerminalEvents::testing(channel);
        let sessions = TelnetSessions::default();
        let id = start_connection(
            sessions.sessions.clone(),
            tcp,
            events,
            (80, 24),
            sessions.permits.clone().try_acquire_owned().unwrap(),
        )
        .unwrap();
        let session = sessions.get(&id).unwrap().unwrap();

        peer.write_all(&[IAC, DO, WINDOW_SIZE]).unwrap();
        let mut initial = [0; 12];
        peer.read_exact(&mut initial).unwrap();
        assert_eq!(
            initial,
            [
                IAC,
                WILL,
                WINDOW_SIZE,
                IAC,
                SB,
                WINDOW_SIZE,
                0,
                80,
                0,
                24,
                IAC,
                SE
            ]
        );
        let banner = b"login: ";
        peer.write_all(banner).unwrap();
        assert!(session.events.acknowledge("not-owner", 7).is_err());
        let mut output = Vec::new();
        while output.len() < banner.len() {
            let event = receive.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(event["type"], "output");
            let chunk: Vec<u8> = serde_json::from_value(event["data"].clone()).unwrap();
            session.events.acknowledge("main", chunk.len()).unwrap();
            output.extend(chunk);
        }
        assert_eq!(output, banner);
        {
            let mut wire = session.wire.lock().unwrap();
            let mut bytes = wire.protocol.input(b"user\r");
            wire.protocol.resize((255, 30), &mut bytes);
            wire.send(&bytes).unwrap();
        }
        let mut input = [0; 16];
        peer.read_exact(&mut input).unwrap();
        assert_eq!(&input[..6], b"user\r\n");
        assert_eq!(
            input[6..],
            [IAC, SB, WINDOW_SIZE, 0, IAC, IAC, 0, 30, IAC, SE]
        );

        sessions.close_window("not-owner").unwrap();
        assert!(sessions.get(&id).unwrap().is_some());
        sessions.close_window("main").unwrap();
        assert!(sessions.get(&id).unwrap().is_none());
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn loopback_handoff_preserves_socket_and_routes_buffered_bytes_to_each_owner() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let (source, source_events) = event_channel();
        let sessions = TelnetSessions::default();
        let id = start_connection(
            sessions.sessions.clone(),
            tcp,
            TerminalEvents::testing(source),
            (80, 24),
            sessions.permits.clone().try_acquire_owned().unwrap(),
        )
        .unwrap();
        let session = sessions.get(&id).unwrap().unwrap();
        peer.write_all(&[IAC, DO, BINARY]).unwrap();
        let mut binary = [0; 3];
        peer.read_exact(&mut binary).unwrap();
        assert_eq!(binary, [IAC, WILL, BINARY]);
        peer.write_all(b"A").unwrap();
        assert_eq!(
            source_events.recv_timeout(Duration::from_secs(2)).unwrap()["data"],
            serde_json::json!([65])
        );

        std::thread::scope(|thread| {
            let prepare = thread.spawn(|| sessions.prepare_transfer(&id, "main", "outgoing"));
            assert!(source_events
                .recv_timeout(Duration::from_millis(20))
                .is_err());
            session.events.acknowledge("main", 1).unwrap();
            assert_eq!(
                source_events.recv_timeout(Duration::from_secs(2)).unwrap(),
                serde_json::json!({"type":"transferPaused","transferId":"outgoing"})
            );
            prepare.join().unwrap().unwrap();
        });
        peer.write_all(b"B").unwrap();
        let (target, target_events) = event_channel();
        sessions
            .commit_transfer(
                &id,
                "outgoing",
                WindowOwner::new("session-telnet".into()),
                target,
                || Ok(()),
            )
            .unwrap();
        sessions.close_window("main").unwrap();
        assert!(session.events.authorize("main", true).is_err());
        assert_eq!(
            target_events.recv_timeout(Duration::from_secs(2)).unwrap()["data"],
            serde_json::json!([66])
        );
        assert!(source_events.try_recv().is_err());
        session.events.acknowledge("session-telnet", 1).unwrap();

        sessions
            .prepare_transfer(&id, "session-telnet", "returning")
            .unwrap();
        assert_eq!(
            target_events.recv_timeout(Duration::from_secs(2)).unwrap()["transferId"],
            "returning"
        );
        peer.write_all(b"C").unwrap();
        let (returned, returned_events) = event_channel();
        sessions
            .commit_transfer(
                &id,
                "returning",
                WindowOwner::new("main".into()),
                returned,
                || Ok(()),
            )
            .unwrap();
        sessions.close_window("session-telnet").unwrap();
        assert!(session.events.authorize("session-telnet", true).is_err());
        assert_eq!(
            returned_events
                .recv_timeout(Duration::from_secs(2))
                .unwrap()["data"],
            serde_json::json!([67])
        );
        assert!(target_events.try_recv().is_err());
        session.events.acknowledge("main", 1).unwrap();

        {
            let mut wire = session.active_wire().unwrap();
            session.events.authorize("main", false).unwrap();
            let input = wire.protocol.input(b"same socket\r");
            wire.send(&input).unwrap();
        }
        let mut input = [0; 12];
        peer.read_exact(&mut input).unwrap();
        assert_eq!(&input, b"same socket\r");
        sessions.close_window("main").unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }
}
