use crate::{
    models::{SerialCharset, SerialConnection, SerialFlowControl, SerialLineEnding, SerialParity},
    storage,
    terminal::TerminalEvent,
    terminal_events::TerminalEvents,
};
use encoding_rs::{Decoder, DecoderResult, Encoding, GB18030, SHIFT_JIS};
use serialport::{DataBits, FlowControl, Parity, SerialPort, StopBits};
use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread::JoinHandle,
    time::Duration,
};
use tauri::{ipc::Channel, Manager, State};

const MAX_INPUT: usize = 1024 * 1024;
const MAX_PENDING_OUTPUT: usize = 256 * 1024;
const READ_BYTES: usize = 4096;
const IO_TIMEOUT: Duration = Duration::from_millis(100);

type SessionMap = Arc<Mutex<HashMap<String, Arc<SerialSession>>>>;

#[derive(Default)]
struct OutputFlow {
    pending: usize,
    closed: bool,
}

struct SerialSession {
    events: TerminalEvents,
    port: Mutex<Option<Box<dyn SerialPort>>>,
    reader: Mutex<Option<JoinHandle<()>>>,
    shutdown: Mutex<()>,
    flow: Mutex<OutputFlow>,
    available: Condvar,
    charset: SerialCharset,
    line_ending: SerialLineEnding,
}

impl SerialSession {
    fn is_closed(&self) -> Result<bool, String> {
        Ok(self.flow.lock().map_err(|error| error.to_string())?.closed)
    }

    fn reserve_output(&self, bytes: usize) -> Result<bool, String> {
        let mut flow = self.flow.lock().map_err(|error| error.to_string())?;
        while flow.pending + bytes > MAX_PENDING_OUTPUT && !flow.closed {
            flow = self
                .available
                .wait(flow)
                .map_err(|error| error.to_string())?;
        }
        if flow.closed {
            return Ok(false);
        }
        flow.pending += bytes;
        Ok(true)
    }

    fn acknowledge(&self, bytes: usize) -> Result<(), String> {
        let mut flow = self.flow.lock().map_err(|error| error.to_string())?;
        if bytes > flow.pending {
            return Err("Invalid serial output acknowledgement".into());
        }
        flow.pending -= bytes;
        self.available.notify_one();
        Ok(())
    }

    #[cfg(all(test, unix))]
    fn write(&self, data: &str) -> Result<(), String> {
        self.write_owned("main", data, || Ok(()))
    }

    fn write_owned(
        &self,
        owner: &str,
        data: &str,
        check_access: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if data.len() > MAX_INPUT {
            return Err("串口输入不能超过 1 MiB。".into());
        }
        if self.is_closed()? {
            return Err("串口连接已经结束。".into());
        }
        let data = if data == "\r" {
            match self.line_ending {
                SerialLineEnding::Cr => "\r",
                SerialLineEnding::Lf => "\n",
                SerialLineEnding::Crlf => "\r\n",
            }
        } else {
            data
        };
        let bytes = encode_input(self.charset, data)?;
        let mut port = self.port.lock().map_err(|error| error.to_string())?;
        check_access()?;
        self.events.authorize(owner, true)?;
        self.write_bytes(port.as_mut().ok_or("串口连接已经结束。")?, &bytes)
    }

    fn write_bytes(&self, writer: &mut impl Write, bytes: &[u8]) -> Result<(), String> {
        let mut sent = 0;
        while sent < bytes.len() {
            if self.is_closed()? {
                return Err("串口连接已关闭，输入未完整发送；部分数据可能已经发送。".into());
            }
            match writer.write(&bytes[sent..]) {
                Ok(0) => return Err("串口写入没有取得进展；部分数据可能已经发送。".into()),
                Ok(written) => sent += written,
                Err(error)
                    if matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) =>
                {
                    continue;
                }
                Err(error) => {
                    return Err(format!("无法写入串口，部分数据可能已经发送：{error}"));
                }
            }
        }
        Ok(())
    }

    fn close(&self) -> Result<(), String> {
        // Serialize close callers through the join, so every successful close releases both handles.
        let _shutdown = self.shutdown.lock().map_err(|error| error.to_string())?;
        self.events.close()?;
        {
            let mut flow = self.flow.lock().map_err(|error| error.to_string())?;
            flow.closed = true;
            self.available.notify_all();
        }
        self.port.lock().map_err(|error| error.to_string())?.take();
        let reader = self
            .reader
            .lock()
            .map_err(|error| error.to_string())?
            .take();
        if let Some(reader) = reader {
            reader.join().map_err(|_| "串口读取线程异常结束。")?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct SerialSessions {
    sessions: SessionMap,
}

impl SerialSessions {
    pub(crate) fn commit_transfer(
        &self,
        id: &str,
        transfer: &str,
        owner: crate::terminal_events::WindowOwner,
        channel: Channel<TerminalEvent>,
        notify: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let session = self.get(id)?;
        let port = session.port.lock().map_err(|error| error.to_string())?;
        if port.is_none() || session.is_closed()? {
            return Err("串口连接已经结束。".into());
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
        let port = session.port.lock().map_err(|error| error.to_string())?;
        if port.is_none() || session.is_closed()? {
            return Err("串口连接已经结束。".into());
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

    fn get(&self, id: &str) -> Result<Arc<SerialSession>, String> {
        self.sessions
            .lock()
            .map_err(|error| error.to_string())?
            .get(id)
            .cloned()
            .ok_or_else(|| "串口连接已经结束。".into())
    }

    pub fn close_all(&self) -> Result<(), String> {
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .map_err(|error| error.to_string())?
            .drain()
            .map(|(_, session)| session)
            .collect();
        let mut errors = Vec::new();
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
}

impl Drop for SerialSessions {
    fn drop(&mut self) {
        if let Err(error) = self.close_all() {
            eprintln!("Could not close serial connections: {error}");
        }
    }
}

fn open_port(profile: &SerialConnection) -> Result<Box<dyn SerialPort>, String> {
    let data_bits = match profile.data_bits {
        5 => DataBits::Five,
        6 => DataBits::Six,
        7 => DataBits::Seven,
        8 => DataBits::Eight,
        _ => return Err("串口数据位需要为 5、6、7 或 8。".into()),
    };
    let stop_bits = match profile.stop_bits {
        1 => StopBits::One,
        2 => StopBits::Two,
        _ => return Err("串口停止位需要为 1 或 2。".into()),
    };
    let builder = serialport::new(&profile.port, profile.baud_rate)
        .data_bits(data_bits)
        .stop_bits(stop_bits)
        .parity(match profile.parity {
            SerialParity::None => Parity::None,
            SerialParity::Odd => Parity::Odd,
            SerialParity::Even => Parity::Even,
        })
        .flow_control(match profile.flow_control {
            SerialFlowControl::None => FlowControl::None,
            SerialFlowControl::Hardware => FlowControl::Hardware,
            SerialFlowControl::Software => FlowControl::Software,
        })
        .timeout(IO_TIMEOUT);
    #[cfg(unix)]
    {
        let port = builder
            .open_native()
            .map_err(|error| format!("无法打开串口：{error}"))?;
        set_nonblocking(&port)?;
        Ok(Box::new(port))
    }
    #[cfg(not(unix))]
    builder
        .open()
        .map_err(|error| format!("无法打开串口：{error}"))
}

#[cfg(unix)]
fn set_nonblocking(port: &serialport::TTYPort) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    // serialport polls before write; nonblocking mode keeps the subsequent Unix write cancellable.
    let fd = port.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(format!(
            "无法设置串口非阻塞读写：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

fn encoding(charset: SerialCharset) -> &'static Encoding {
    match charset {
        SerialCharset::Utf8 => encoding_rs::UTF_8,
        SerialCharset::Gb18030 => GB18030,
        SerialCharset::ShiftJis => SHIFT_JIS,
    }
}

fn encode_input(charset: SerialCharset, data: &str) -> Result<Vec<u8>, String> {
    let (bytes, _, unmappable) = encoding(charset).encode(data);
    if unmappable {
        return Err("输入包含所选串口字符集无法表示的字符，未发送此段输入。".into());
    }
    Ok(bytes.into_owned())
}

struct SerialDecoder {
    charset: SerialCharset,
    decoder: Decoder,
}

impl SerialDecoder {
    fn new(charset: SerialCharset) -> Self {
        Self {
            charset,
            decoder: encoding(charset).new_decoder_without_bom_handling(),
        }
    }

    fn decode(&mut self, input: &[u8]) -> Result<Vec<u8>, String> {
        // xterm already handles fragmented UTF-8 and terminal control bytes incrementally.
        if self.charset == SerialCharset::Utf8 {
            return Ok(input.to_vec());
        }
        let capacity = self
            .decoder
            .max_utf8_buffer_length_without_replacement(input.len())
            .ok_or("串口解码缓冲区超出限制。")?;
        let mut output = vec![0; capacity];
        let (result, read, written) =
            self.decoder
                .decode_to_utf8_without_replacement(input, &mut output, false);
        if result != DecoderResult::InputEmpty || read != input.len() {
            return Err("串口数据无法按所选字符集解码，请检查编码与波特率。".into());
        }
        output.truncate(written);
        Ok(output)
    }
}

fn start_connection(
    sessions: SessionMap,
    profile: SerialConnection,
    on_event: TerminalEvents,
) -> Result<String, String> {
    storage::validate_serial_connection(&profile)?;
    let mut registry = sessions.lock().map_err(|error| error.to_string())?;
    let port = open_port(&profile)?;
    spawn_reader(sessions.clone(), &mut registry, profile, port, on_event)
}

fn spawn_reader(
    sessions: SessionMap,
    registry: &mut HashMap<String, Arc<SerialSession>>,
    profile: SerialConnection,
    port: Box<dyn SerialPort>,
    on_event: TerminalEvents,
) -> Result<String, String> {
    let reader = port
        .try_clone()
        .map_err(|error| format!("无法创建串口读取句柄：{error}"))?;
    let session = Arc::new(SerialSession {
        events: on_event.clone(),
        port: Mutex::new(Some(port)),
        reader: Mutex::new(None),
        shutdown: Mutex::new(()),
        flow: Mutex::new(OutputFlow::default()),
        available: Condvar::new(),
        charset: profile.charset,
        line_ending: profile.line_ending,
    });
    let id = uuid::Uuid::new_v4().to_string();
    if !on_event.owner_alive()? {
        session.close()?;
        return Err("串口窗口已关闭。".into());
    }
    registry.insert(id.clone(), session.clone());
    let thread = {
        let session = session.clone();
        let sessions = sessions.clone();
        let id = id.clone();
        std::thread::Builder::new()
            .name("termfaro-serial".into())
            .spawn(move || read_port(reader, session, sessions, id, on_event))
    };
    match thread {
        Ok(thread) => *session.reader.lock().map_err(|error| error.to_string())? = Some(thread),
        Err(error) => {
            registry.remove(&id);
            session.close()?;
            return Err(format!("无法启动串口读取线程：{error}"));
        }
    }
    Ok(id)
}

fn read_port(
    mut reader: Box<dyn SerialPort>,
    session: Arc<SerialSession>,
    sessions: SessionMap,
    id: String,
    on_event: TerminalEvents,
) {
    let result = (|| -> Result<(), String> {
        let mut buffer = [0; READ_BYTES];
        let mut decoder = SerialDecoder::new(session.charset);
        while !session.is_closed()? {
            let read = match reader.read(&mut buffer) {
                Ok(0) => return Err("串口设备已断开。".into()),
                Ok(read) => read,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(format!("串口读取失败：{error}")),
            };
            let data = decoder.decode(&buffer[..read])?;
            if data.is_empty() {
                continue;
            }
            if !session.reserve_output(data.len())? {
                break;
            }
            on_event
                .send(TerminalEvent::Output { data })
                .map_err(|error| format!("无法交付串口输出：{error}"))?;
        }
        Ok(())
    })();
    drop(reader);
    let expected_close = match session.flow.lock() {
        Ok(mut flow) => {
            let closed = flow.closed;
            flow.closed = true;
            session.available.notify_all();
            closed
        }
        Err(error) => {
            eprintln!("Could not close serial output flow: {error}");
            false
        }
    };
    match session.port.lock() {
        Ok(mut port) => {
            port.take();
        }
        Err(error) => eprintln!("Could not release serial writer: {error}"),
    }
    let code = match result {
        Err(error) if !expected_close => {
            if let Err(delivery) = on_event.send(TerminalEvent::Error { message: error }) {
                eprintln!("Could not deliver serial error: {delivery}");
            }
            1
        }
        _ => 0,
    };
    if let Err(error) = on_event.send(TerminalEvent::Exit { code }) {
        eprintln!("Could not deliver serial exit: {error}");
    }
    match sessions.lock() {
        Ok(mut registry) => {
            registry.remove(&id);
        }
        Err(error) => eprintln!("Could not remove closed serial session: {error}"),
    }
}

#[tauri::command]
pub async fn list_serial_ports() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "linux")]
        {
            linux_serial_ports(
                std::path::Path::new("/sys/class/tty"),
                std::path::Path::new("/dev"),
            )
            .map_err(|error| format!("无法读取串口列表：{error}"))
        }
        #[cfg(not(target_os = "linux"))]
        {
            serialport::available_ports()
                .map(|ports| ports.into_iter().map(|port| port.port_name).collect())
                .map_err(|error| format!("无法读取串口列表：{error}"))
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn linux_serial_ports(
    sys_path: &std::path::Path,
    dev_path: &std::path::Path,
) -> std::io::Result<Vec<String>> {
    let mut ports = Vec::new();
    for entry in std::fs::read_dir(sys_path)? {
        let entry = entry?;
        let name = entry.file_name();
        if !name.as_encoded_bytes().starts_with(b"rfcomm") {
            match std::fs::metadata(entry.path().join("device")) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => continue,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            }
        }
        let path = dev_path.join(name);
        match std::fs::metadata(&path) {
            Ok(_) => ports.push(path.into_os_string().into_string().map_err(|_| {
                std::io::Error::new(ErrorKind::InvalidData, "串口路径不是有效 UTF-8。")
            })?),
            // The device may disappear between reading sysfs and checking its /dev node.
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(ports)
}

#[tauri::command]
pub async fn start_serial_session(
    window: tauri::WebviewWindow,
    state: State<'_, SerialSessions>,
    profile: SerialConnection,
    expected_directory: Option<PathBuf>,
    on_event: Channel<TerminalEvent>,
) -> Result<String, String> {
    let owner = window
        .app_handle()
        .state::<crate::session_windows::SessionWindows>()
        .owner(window.label())?;
    let on_event = TerminalEvents::new(owner, on_event);
    let sessions = state.sessions.clone();
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        storage::authorize_session_start(&app, expected_directory.as_deref())?;
        start_connection(sessions, profile, on_event)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn write_serial_session(
    window: tauri::WebviewWindow,
    state: State<'_, SerialSessions>,
    id: String,
    data: String,
) -> Result<(), String> {
    let session = state.get(&id)?;
    let owner = window.label().to_owned();
    let access = window
        .app_handle()
        .state::<crate::session_windows::SessionWindows>()
        .inner()
        .clone();
    access.check_input(&owner)?;
    tauri::async_runtime::spawn_blocking(move || {
        session.write_owned(&owner, &data, || access.check_input(&owner))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn ack_serial_session(
    window: tauri::WebviewWindow,
    state: State<'_, SerialSessions>,
    id: String,
    bytes: usize,
) -> Result<(), String> {
    let session = state
        .sessions
        .lock()
        .map_err(|error| error.to_string())?
        .get(&id)
        .cloned();
    if let Some(session) = session {
        session.events.acknowledge(window.label(), bytes)?;
        session.acknowledge(bytes)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn close_serial_session(
    window: tauri::WebviewWindow,
    state: State<'_, SerialSessions>,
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
            .map_err(|error| error.to_string())??;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[cfg(unix)]
    #[test]
    fn serial_linux_enumeration_reports_unavailable_sysfs_and_device_directory() {
        let root = tempfile::tempdir().unwrap();
        let sys_path = root.path().join("sys");
        let dev_path = root.path().join("dev");
        let error = linux_serial_ports(&sys_path, &dev_path).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound);

        std::fs::create_dir_all(sys_path.join("ttyUSB0/device")).unwrap();
        std::fs::write(&dev_path, b"not a directory").unwrap();
        let error = linux_serial_ports(&sys_path, &dev_path).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotADirectory);
    }

    #[cfg(unix)]
    #[test]
    fn serial_linux_enumeration_retains_devices_and_bluetooth_without_virtual_or_removed_ports() {
        let root = tempfile::tempdir().unwrap();
        let sys_path = root.path().join("sys");
        let dev_path = root.path().join("dev");
        std::fs::create_dir(&sys_path).unwrap();
        std::fs::create_dir(&dev_path).unwrap();
        for name in ["ttyUSB0", "ttyS0", "ttyACM0"] {
            std::fs::create_dir_all(sys_path.join(name).join("device")).unwrap();
        }
        for name in ["rfcomm0", "tty0"] {
            std::fs::create_dir(sys_path.join(name)).unwrap();
        }
        for name in ["ttyUSB0", "ttyS0", "rfcomm0", "tty0"] {
            std::fs::write(dev_path.join(name), []).unwrap();
        }

        let mut ports = linux_serial_ports(&sys_path, &dev_path).unwrap();
        ports.sort();
        let mut expected: Vec<_> = ["ttyUSB0", "ttyS0", "rfcomm0"]
            .into_iter()
            .map(|name| dev_path.join(name).into_os_string().into_string().unwrap())
            .collect();
        expected.sort();
        assert_eq!(ports, expected);
    }

    #[cfg(unix)]
    #[test]
    fn serial_linux_enumeration_follows_sysfs_links_and_skips_broken_links() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let sys_path = root.path().join("sys");
        let dev_path = root.path().join("dev");
        let device_path = root.path().join("devices/ttyUSB0");
        std::fs::create_dir(&sys_path).unwrap();
        std::fs::create_dir(&dev_path).unwrap();
        std::fs::create_dir_all(device_path.join("device")).unwrap();
        symlink(&device_path, sys_path.join("ttyUSB0")).unwrap();
        symlink(root.path().join("removed"), sys_path.join("ttyACM0")).unwrap();
        std::fs::write(dev_path.join("ttyUSB0"), []).unwrap();
        assert_eq!(
            linux_serial_ports(&sys_path, &dev_path).unwrap(),
            [dev_path
                .join("ttyUSB0")
                .into_os_string()
                .into_string()
                .unwrap()]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn serial_linux_enumeration_rejects_non_utf8_paths() {
        use std::os::unix::ffi::OsStringExt;

        let root = tempfile::tempdir().unwrap();
        let sys_path = root.path().join("sys");
        let dev_path = root.path().join("dev");
        let name = std::ffi::OsString::from_vec(b"ttyUSB\xff".to_vec());
        std::fs::create_dir_all(sys_path.join(&name).join("device")).unwrap();
        std::fs::create_dir(&dev_path).unwrap();
        std::fs::write(dev_path.join(name), []).unwrap();

        let error = linux_serial_ports(&sys_path, &dev_path).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
    }

    fn profile(port: String) -> SerialConnection {
        SerialConnection {
            id: "serial-test".into(),
            name: "串口回环".into(),
            group: "调试".into(),
            port,
            baud_rate: 9600,
            data_bits: 8,
            stop_bits: 1,
            parity: SerialParity::None,
            flow_control: SerialFlowControl::None,
            charset: SerialCharset::Utf8,
            line_ending: SerialLineEnding::Cr,
            local_echo: false,
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: None,
        }
    }

    fn events() -> (TerminalEvents, mpsc::Receiver<serde_json::Value>) {
        let (sender, receiver) = mpsc::channel();
        let channel = Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                panic!("Expected serial JSON");
            };
            sender
                .send(serde_json::from_str(&body).unwrap())
                .map_err(|error| std::io::Error::other(error.to_string()).into())
        });
        (TerminalEvents::testing(channel), receiver)
    }

    #[cfg(unix)]
    struct Fixture {
        sessions: SerialSessions,
        id: String,
        profile: SerialConnection,
        peer: serialport::TTYPort,
        events: mpsc::Receiver<serde_json::Value>,
    }

    #[cfg(unix)]
    impl Fixture {
        fn new(charset: SerialCharset, line_ending: SerialLineEnding) -> Self {
            let (mut peer, mut slave) = serialport::TTYPort::pair().unwrap();
            peer.set_timeout(Duration::from_secs(2)).unwrap();
            slave.set_exclusive(true).unwrap();
            set_nonblocking(&slave).unwrap();
            let mut profile = profile(slave.name().unwrap());
            profile.charset = charset;
            profile.line_ending = line_ending;
            let sessions = SerialSessions::default();
            let (channel, events) = events();
            // macOS PTYs lack the hardware baud ioctl; the real pair exercises native I/O and close.
            let id = spawn_reader(
                sessions.sessions.clone(),
                &mut sessions.sessions.lock().unwrap(),
                profile.clone(),
                Box::new(slave),
                channel,
            )
            .unwrap();
            Self {
                sessions,
                id,
                profile,
                peer,
                events,
            }
        }

        fn output(&self, length: usize) -> Vec<u8> {
            let mut bytes = Vec::new();
            while bytes.len() < length {
                let event = self.events.recv_timeout(Duration::from_secs(3)).unwrap();
                assert_eq!(event["type"], "output", "{event}");
                let data: Vec<u8> = serde_json::from_value(event["data"].clone()).unwrap();
                self.sessions
                    .get(&self.id)
                    .unwrap()
                    .acknowledge(data.len())
                    .unwrap();
                bytes.extend(data);
            }
            bytes
        }
    }

    #[cfg(unix)]
    #[test]
    fn closing_one_window_releases_its_serial_port_without_touching_a_moved_peer() {
        let first = Fixture::new(SerialCharset::Utf8, SerialLineEnding::Cr);
        let mut other = Fixture::new(SerialCharset::Utf8, SerialLineEnding::Cr);
        let first_session = first.sessions.get(&first.id).unwrap();
        let other_session = other.sessions.get(&other.id).unwrap();
        struct Cleanup(Vec<Arc<SerialSession>>);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                for session in &self.0 {
                    session.close().unwrap();
                }
            }
        }
        let _cleanup = Cleanup(vec![first_session.clone(), other_session.clone()]);
        other
            .sessions
            .prepare_transfer(&other.id, "main", "serial-transfer")
            .unwrap();
        other
            .sessions
            .commit_transfer(
                &other.id,
                "serial-transfer",
                crate::terminal_events::WindowOwner::new("session-other".into()),
                Channel::new(|_| Ok(())),
                || Ok(()),
            )
            .unwrap();
        first
            .sessions
            .sessions
            .lock()
            .unwrap()
            .insert(other.id.clone(), other_session.clone());
        first.sessions.close_window("main").unwrap();
        assert!(first_session.is_closed().unwrap());
        assert!(!other_session.is_closed().unwrap());
        assert!(Arc::ptr_eq(
            &first.sessions.get(&other.id).unwrap(),
            &other_session
        ));
        assert!(!other_session.events.close_if_owned("main").unwrap());
        other_session
            .write_owned("session-other", "kept", || Ok(()))
            .unwrap();
        let mut bytes = [0; 4];
        other.peer.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"kept");
        first.sessions.close_window("session-other").unwrap();
        assert!(other_session.is_closed().unwrap());
        assert!(first.sessions.sessions.lock().unwrap().is_empty());
    }

    #[test]
    fn serial_codec_keeps_split_multibyte_characters_and_controls() {
        for charset in [SerialCharset::Gb18030, SerialCharset::ShiftJis] {
            let original = "\x1b[32m漢字\r\n";
            let encoded = encode_input(charset, original).unwrap();
            let mut decoder = SerialDecoder::new(charset);
            let decoded: Vec<_> = encoded
                .chunks(1)
                .flat_map(|part| decoder.decode(part).unwrap())
                .collect();
            assert_eq!(decoded, original.as_bytes());
        }
        let mut decoder = SerialDecoder::new(SerialCharset::Utf8);
        assert_eq!(decoder.decode(&[0xe6]).unwrap(), [0xe6]);
        assert_eq!(decoder.decode(&[0xbc, 0xa2]).unwrap(), [0xbc, 0xa2]);
        assert!(SerialDecoder::new(SerialCharset::ShiftJis)
            .decode(&[0x81, 0x00])
            .is_err());
        assert!(encode_input(SerialCharset::ShiftJis, "a🙂b").is_err());
    }

    #[test]
    fn serial_invalid_settings_are_rejected_before_opening_a_device() {
        let sessions = SerialSessions::default();
        let mut invalid = profile("/not/a/serial/device".into());
        invalid.data_bits = 9;
        let (channel, _) = events();
        assert!(
            start_connection(sessions.sessions.clone(), invalid, channel)
                .unwrap_err()
                .contains("串口数据位")
        );
        let (channel, _) = events();
        assert!(start_connection(
            sessions.sessions.clone(),
            profile("/not/a/serial/device".into()),
            channel
        )
        .unwrap_err()
        .contains("无法打开串口"));
        assert!(sessions.sessions.lock().unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn serial_real_tty_roundtrip_preserves_utf8_fragments_and_enter_conversion() {
        let mut fixture = Fixture::new(SerialCharset::Utf8, SerialLineEnding::Crlf);
        let session = fixture.sessions.get(&fixture.id).unwrap();
        fixture.peer.write_all(&[0xe6]).unwrap();
        assert_eq!(fixture.output(1), [0xe6]);
        fixture.peer.write_all(&[0xbc, 0xa2, b'\r', b'\n']).unwrap();
        assert_eq!(fixture.output(4), [0xbc, 0xa2, b'\r', b'\n']);
        session.write("\r").unwrap();
        let mut enter = [0; 2];
        fixture.peer.read_exact(&mut enter).unwrap();
        assert_eq!(enter, *b"\r\n");
        let paste = "literal\r\npaste\x1b[31m";
        session.write(paste).unwrap();
        let mut received = vec![0; paste.len()];
        fixture.peer.read_exact(&mut received).unwrap();
        assert_eq!(received, paste.as_bytes());
        assert!(session.write(&"x".repeat(MAX_INPUT + 1)).is_err());
        assert!(session.acknowledge(1).is_err());
        session.close().unwrap();
        assert!(session.port.lock().unwrap().is_none());
        assert!(session.reader.lock().unwrap().is_none());
        assert!(session.write("closed").is_err());
        let reopened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fixture.profile.port)
            .unwrap();
        drop(reopened);
    }

    #[cfg(unix)]
    #[test]
    fn serial_real_tty_legacy_encoding_never_sends_unmappable_prefix() {
        let mut fixture = Fixture::new(SerialCharset::ShiftJis, SerialLineEnding::Lf);
        let session = fixture.sessions.get(&fixture.id).unwrap();
        let encoded = encode_input(SerialCharset::ShiftJis, "漢字").unwrap();
        fixture.peer.write_all(&encoded).unwrap();
        assert_eq!(fixture.output("漢字".len()), "漢字".as_bytes());
        session.write("漢字").unwrap();
        let mut received = vec![0; encoded.len()];
        fixture.peer.read_exact(&mut received).unwrap();
        assert_eq!(received, encoded);
        assert!(session.write("a🙂b").is_err());
        fixture
            .peer
            .set_timeout(Duration::from_millis(100))
            .unwrap();
        assert_eq!(
            fixture.peer.read(&mut [0; 1]).unwrap_err().kind(),
            ErrorKind::TimedOut
        );
        session.close().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn serial_close_wakes_backpressure_and_releases_the_reader() {
        let fixture = Fixture::new(SerialCharset::Utf8, SerialLineEnding::Cr);
        let session = fixture.sessions.get(&fixture.id).unwrap();
        assert!(session.reserve_output(MAX_PENDING_OUTPUT).unwrap());
        let waiting = session.clone();
        let (ready, started) = mpsc::channel();
        let producer = std::thread::spawn(move || {
            ready.send(()).unwrap();
            waiting.reserve_output(1).unwrap()
        });
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        session.close().unwrap();
        assert!(!producer.join().unwrap());
        assert!(session.port.lock().unwrap().is_none());
        assert!(session.reader.lock().unwrap().is_none());
        assert!(fixture.sessions.sessions.lock().unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn serial_close_cancels_a_partial_write_before_sending_the_remaining_input() {
        struct ControlledWriter<'a> {
            port: &'a mut Box<dyn SerialPort>,
            entered: mpsc::Sender<()>,
            resume: mpsc::Receiver<()>,
            written: mpsc::Sender<()>,
            return_write: mpsc::Receiver<()>,
            calls: usize,
        }
        impl Write for ControlledWriter<'_> {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                if self.calls == 0 {
                    self.entered.send(()).unwrap();
                    self.resume.recv_timeout(Duration::from_secs(3)).unwrap();
                }
                self.calls += 1;
                let result = self.port.write(&data[..1]);
                if self.calls == 1 {
                    self.written.send(()).unwrap();
                    self.return_write
                        .recv_timeout(Duration::from_secs(3))
                        .unwrap();
                }
                result
            }

            fn flush(&mut self) -> std::io::Result<()> {
                self.port.flush()
            }
        }
        let mut fixture = Fixture::new(SerialCharset::Utf8, SerialLineEnding::Cr);
        let session = fixture.sessions.get(&fixture.id).unwrap();
        let (entered, writing) = mpsc::channel();
        let (resume, resumed) = mpsc::channel();
        let (written, received) = mpsc::channel();
        let (return_write, returning) = mpsc::channel();
        let sending = session.clone();
        let writer = std::thread::spawn(move || {
            let mut port = sending.port.lock().unwrap();
            let mut controlled = ControlledWriter {
                port: port.as_mut().unwrap(),
                entered,
                resume: resumed,
                written,
                return_write: returning,
                calls: 0,
            };
            let result = sending.write_bytes(&mut controlled, b"staged input");
            (result, controlled.calls)
        });
        writing.recv_timeout(Duration::from_secs(3)).unwrap();
        let closing = session.clone();
        let closer = std::thread::spawn(move || closing.close());
        {
            let flow = session.flow.lock().unwrap();
            let (flow, _) = session
                .available
                .wait_timeout_while(flow, Duration::from_secs(3), |flow| !flow.closed)
                .unwrap();
            assert!(flow.closed);
        }
        resume.send(()).unwrap();
        received.recv_timeout(Duration::from_secs(3)).unwrap();
        let mut byte = [0; 1];
        fixture.peer.read_exact(&mut byte).unwrap();
        assert_eq!(&byte, b"s");
        return_write.send(()).unwrap();
        let (result, calls) = writer.join().unwrap();
        assert!(result.unwrap_err().contains("串口连接已关闭"));
        assert_eq!(calls, 1);
        closer.join().unwrap().unwrap();
        fixture
            .peer
            .set_timeout(Duration::from_millis(100))
            .unwrap();
        match fixture.peer.read(&mut byte) {
            Ok(0) => {}
            Err(error) if error.kind() == ErrorKind::BrokenPipe => {}
            other => panic!("Expected a closed TTY after the first byte: {other:?}"),
        }
        assert!(session.port.lock().unwrap().is_none());
        assert!(session.reader.lock().unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn serial_peer_disconnect_reports_error_and_exit_then_releases_both_handles() {
        let Fixture {
            sessions,
            id,
            peer,
            events,
            ..
        } = Fixture::new(SerialCharset::Utf8, SerialLineEnding::Cr);
        let session = sessions.get(&id).unwrap();
        drop(peer);
        let error = events.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(error["type"], "error");
        let exit = events.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(exit["type"], "exit");
        assert_eq!(exit["code"], 1);
        session.close().unwrap();
        assert!(session.port.lock().unwrap().is_none());
        assert!(session.reader.lock().unwrap().is_none());
        assert!(sessions.sessions.lock().unwrap().is_empty());
    }
}
