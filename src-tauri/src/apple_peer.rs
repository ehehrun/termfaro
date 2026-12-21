use block2::{Block, RcBlock};
use objc2::encode::{Encode, Encoding};
use std::{
    cell::Cell,
    ffi::{c_char, c_void, CStr, CString},
    future::Future,
    io,
    pin::Pin,
    ptr::{self, NonNull},
    sync::Arc,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::{mpsc, oneshot, watch, OwnedSemaphorePermit, Semaphore},
};

const CHUNK: usize = 64 * 1024;
const CANDIDATES: usize = 4;
type Native = *mut c_void;
type Configure = Block<dyn Fn(Native)>;
type StateHandler = Block<dyn Fn(i32, Native)>;
type ConnectionHandler = Block<dyn Fn(Native)>;
type RegistrationHandler = Block<dyn Fn(Native, CBool)>;
type ReceiveHandler = Block<dyn Fn(Native, Native, CBool, Native)>;
type SendHandler = Block<dyn Fn(Native)>;

#[repr(transparent)]
struct CBool(bool);

// These C blocks use C99 _Bool, not Objective-C's architecture-dependent BOOL.
unsafe impl Encode for CBool {
    const ENCODING: Encoding = Encoding::Bool;
}

// Signatures and ownership follow the installed Network.framework and dispatch headers.
#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_retain(object: Native) -> Native;
    fn nw_release(object: Native);
    static _nw_parameters_configure_protocol_disable: *const Configure;
    static _nw_parameters_configure_protocol_default_configuration: *const Configure;
    static _nw_content_context_default_message: Native;
    static _nw_content_context_final_send: Native;
    fn nw_parameters_create_secure_tcp(tls: *const Configure, tcp: *const Configure) -> Native;
    fn nw_parameters_set_include_peer_to_peer(parameters: Native, include: bool);
    fn nw_listener_create(parameters: Native) -> Native;
    fn nw_listener_set_queue(listener: Native, queue: Native);
    fn nw_listener_set_state_changed_handler(listener: Native, handler: *const StateHandler);
    fn nw_listener_set_new_connection_handler(listener: Native, handler: *const ConnectionHandler);
    fn nw_listener_set_advertised_endpoint_changed_handler(
        listener: Native,
        handler: *const RegistrationHandler,
    );
    fn nw_listener_set_advertise_descriptor(listener: Native, descriptor: Native);
    fn nw_advertise_descriptor_create_bonjour_service(
        name: *const c_char,
        service_type: *const c_char,
        domain: *const c_char,
    ) -> Native;
    fn nw_listener_start(listener: Native);
    fn nw_listener_cancel(listener: Native);
    fn nw_endpoint_get_bonjour_service_name(endpoint: Native) -> *const c_char;
    fn nw_connection_set_queue(connection: Native, queue: Native);
    fn nw_connection_set_state_changed_handler(connection: Native, handler: *const StateHandler);
    fn nw_connection_start(connection: Native);
    fn nw_connection_cancel(connection: Native);
    fn nw_connection_receive(
        connection: Native,
        minimum: u32,
        maximum: u32,
        completion: *const ReceiveHandler,
    );
    fn nw_connection_send(
        connection: Native,
        content: Native,
        context: Native,
        complete: bool,
        completion: *const SendHandler,
    );
    fn nw_error_get_error_domain(error: Native) -> i32;
    fn nw_error_get_error_code(error: Native) -> i32;
}

#[link(name = "System")]
unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: Native) -> Native;
    fn dispatch_release(object: Native);
    fn dispatch_data_create(
        buffer: *const c_void,
        size: usize,
        queue: Native,
        destructor: *const Block<dyn Fn()>,
    ) -> Native;
    fn dispatch_data_create_map(
        data: Native,
        buffer: *mut *const c_void,
        size: *mut usize,
    ) -> Native;
}

struct Object(NonNull<c_void>);

impl Object {
    unsafe fn owned(value: Native, message: &str) -> Result<Self, String> {
        NonNull::new(value)
            .map(Self)
            .ok_or_else(|| message.to_owned())
    }

    unsafe fn borrowed(value: Native) -> Self {
        // Network supplies a nonnull connection retained for the duration of its callback.
        Self(NonNull::new_unchecked(nw_retain(value)))
    }

    fn raw(&self) -> Native {
        self.0.as_ptr()
    }
}

// Network's C objects permit concurrent calls; all callbacks use one serial dispatch queue.
unsafe impl Send for Object {}
unsafe impl Sync for Object {}

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { nw_release(self.raw()) };
    }
}

struct Queue(NonNull<c_void>);

impl Queue {
    fn new() -> Result<Arc<Self>, String> {
        let raw = unsafe {
            dispatch_queue_create(
                c"vip.kodify.termfaro.peer-transfer".as_ptr(),
                ptr::null_mut(),
            )
        };
        NonNull::new(raw)
            .map(|queue| Arc::new(Self(queue)))
            .ok_or_else(|| "无法创建近距离传输队列。".into())
    }

    fn raw(&self) -> Native {
        self.0.as_ptr()
    }
}

unsafe impl Send for Queue {}
unsafe impl Sync for Queue {}

impl Drop for Queue {
    fn drop(&mut self) {
        unsafe { dispatch_release(self.raw()) };
    }
}

fn tcp_parameters() -> Result<Object, String> {
    unsafe {
        let parameters = Object::owned(
            nw_parameters_create_secure_tcp(
                _nw_parameters_configure_protocol_disable,
                _nw_parameters_configure_protocol_default_configuration,
            ),
            "无法创建近距离 TCP 参数。",
        )?;
        nw_parameters_set_include_peer_to_peer(parameters.raw(), true);
        Ok(parameters)
    }
}

fn network_error(error: Native, context: &str) -> String {
    if error.is_null() {
        return format!("{context}：系统未提供错误详情。");
    }
    let (domain, code) = unsafe {
        (
            nw_error_get_error_domain(error),
            nw_error_get_error_code(error),
        )
    };
    describe_network_error(domain, code, context)
}

fn describe_network_error(domain: i32, code: i32, context: &str) -> String {
    // Network DNS errors use dns_sd.h codes, rather than POSIX errno values.
    if domain == 2 && code == -65570 {
        return format!("{context}：系统拒绝了本地网络访问。请在“系统设置 → 隐私与安全性 → 本地网络”中允许 Termfaro，然后重新发起传输。");
    }
    if domain == 1 {
        format!("{context}：{}", io::Error::from_raw_os_error(code))
    } else {
        format!("{context}（Network domain={domain}, code={code}）。")
    }
}

fn stream_error(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}

#[derive(Clone)]
struct ListenerStatus {
    ready: bool,
    registered: bool,
    error: Option<String>,
}

impl ListenerStatus {
    fn changed(&mut self, state: i32, error: Native) {
        match state {
            2 => self.ready = true,
            1 | 3 if self.error.is_none() => {
                self.error = Some(network_error(error, "近距离传输监听失败"));
            }
            4 if self.error.is_none() => {
                self.error = Some("近距离传输监听已取消。".into());
            }
            _ => {}
        }
    }
}

pub(crate) struct PeerListener {
    listener: Object,
    _queue: Arc<Queue>,
    incoming: mpsc::Receiver<PeerStream>,
    status: watch::Receiver<ListenerStatus>,
}

impl PeerListener {
    pub async fn bind(service_name: &str) -> Result<Self, String> {
        if service_name.len() != 35
            || !service_name.starts_with("tf-")
            || !service_name[3..]
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("近距离传输服务标识无效。".into());
        }
        let mut listener = Self::create(Some(service_name))?;
        listener.wait_bound().await?;
        Ok(listener)
    }

    fn create(service_name: Option<&str>) -> Result<Self, String> {
        let queue = Queue::new()?;
        let parameters = tcp_parameters()?;
        #[cfg(test)]
        if service_name.is_none() {
            let endpoint = unsafe {
                Object::owned(
                    nw_endpoint_create_host(c"127.0.0.1".as_ptr(), c"0".as_ptr()),
                    "test endpoint",
                )?
            };
            unsafe { nw_parameters_set_local_endpoint(parameters.raw(), endpoint.raw()) };
        }
        let listener = unsafe {
            Object::owned(
                nw_listener_create(parameters.raw()),
                "无法创建近距离传输监听器。",
            )?
        };
        let (incoming, receiver) = mpsc::channel(CANDIDATES);
        let (updates, status) = watch::channel(ListenerStatus {
            ready: false,
            registered: service_name.is_none(),
            error: None,
        });
        let candidates = Arc::new(Semaphore::new(CANDIDATES));
        let state_updates = updates.clone();
        let state_handler = RcBlock::new(move |state: i32, error: Native| {
            state_updates.send_modify(|status| status.changed(state, error));
        });
        let connection_queue = queue.clone();
        let connections = RcBlock::new(move |connection: Native| {
            let Ok(permit) = candidates.clone().try_acquire_owned() else {
                unsafe {
                    nw_connection_set_queue(connection, connection_queue.raw());
                    nw_connection_start(connection);
                    nw_connection_cancel(connection);
                }
                return;
            };
            let stream = PeerStream::new(
                unsafe { Object::borrowed(connection) },
                connection_queue.clone(),
                Some(permit),
            );
            // A full/closed queue drops and cancels this unclaimed connection.
            let _ = incoming.try_send(stream);
        });
        unsafe {
            nw_listener_set_queue(listener.raw(), queue.raw());
            nw_listener_set_state_changed_handler(listener.raw(), &*state_handler);
            nw_listener_set_new_connection_handler(listener.raw(), &*connections);
        }
        let result = Self {
            listener,
            _queue: queue,
            incoming: receiver,
            status,
        };
        if let Some(name) = service_name {
            let name = CString::new(name).map_err(|error| error.to_string())?;
            let descriptor = unsafe {
                Object::owned(
                    nw_advertise_descriptor_create_bonjour_service(
                        name.as_ptr(),
                        c"_termfaro._tcp".as_ptr(),
                        c"local.".as_ptr(),
                    ),
                    "无法创建近距离服务公告。",
                )?
            };
            let expected = name;
            let registration = RcBlock::new(move |endpoint: Native, added: CBool| {
                let advertised = unsafe { nw_endpoint_get_bonjour_service_name(endpoint) };
                let exact = !advertised.is_null()
                    && unsafe { CStr::from_ptr(advertised) } == expected.as_c_str();
                updates.send_modify(|status| {
                    if status.error.is_some() {
                        return;
                    }
                    if !added.0 || !exact {
                        status.error =
                            Some("近距离传输服务未能按原标识注册，请重新发起传输。".into());
                    } else {
                        status.registered = true;
                    }
                });
            });
            unsafe {
                nw_listener_set_advertise_descriptor(result.listener.raw(), descriptor.raw());
                nw_listener_set_advertised_endpoint_changed_handler(
                    result.listener.raw(),
                    &*registration,
                );
            }
        }
        unsafe { nw_listener_start(result.listener.raw()) };
        Ok(result)
    }

    async fn wait_bound(&mut self) -> Result<(), String> {
        loop {
            {
                let state = self.status.borrow();
                if let Some(error) = &state.error {
                    return Err(error.clone());
                }
                if state.ready && state.registered {
                    return Ok(());
                }
            }
            self.status
                .changed()
                .await
                .map_err(|_| "近距离传输监听已结束。".to_owned())?;
        }
    }

    pub async fn accept(&mut self) -> Result<PeerStream, String> {
        loop {
            if let Some(error) = &self.status.borrow().error {
                return Err(error.clone());
            }
            tokio::select! {
                biased;
                changed = self.status.changed() => {
                    changed.map_err(|_| "近距离传输监听已结束。".to_owned())?;
                }
                connection = self.incoming.recv() => {
                    return connection.ok_or_else(|| "近距离传输连接队列已关闭。".into());
                }
            }
        }
    }
}

impl Drop for PeerListener {
    fn drop(&mut self) {
        self.incoming.close();
        unsafe {
            // Cancellation is asynchronous. Keep the handlers until Network finishes it,
            // so an already accepted flow still reaches the closed queue and is cancelled.
            nw_listener_cancel(self.listener.raw());
        }
        while let Ok(connection) = self.incoming.try_recv() {
            drop(connection);
        }
    }
}

#[derive(Clone)]
enum ConnectionStatus {
    Starting,
    Ready,
    Failed(String),
    Cancelled,
}

struct ReadChunk {
    bytes: Vec<u8>,
    eof: bool,
    error: Option<String>,
}

pub(crate) struct PeerStream {
    connection: Object,
    _queue: Arc<Queue>,
    permit: Option<OwnedSemaphorePermit>,
    status: watch::Receiver<ConnectionStatus>,
    read_pending: Option<oneshot::Receiver<io::Result<ReadChunk>>>,
    read_buffer: Vec<u8>,
    read_offset: usize,
    read_eof: bool,
    read_error: Option<String>,
    write_pending: Option<oneshot::Receiver<io::Result<()>>>,
    shutdown_started: bool,
    shutdown_complete: bool,
}

impl PeerStream {
    fn new(connection: Object, queue: Arc<Queue>, permit: Option<OwnedSemaphorePermit>) -> Self {
        let (updates, status) = watch::channel(ConnectionStatus::Starting);
        let state = RcBlock::new(move |state: i32, error: Native| match state {
            3 => {
                updates.send_replace(ConnectionStatus::Ready);
            }
            4 => {
                updates.send_replace(ConnectionStatus::Failed(network_error(
                    error,
                    "近距离连接失败",
                )));
            }
            5 => {
                updates.send_replace(ConnectionStatus::Cancelled);
            }
            _ => {}
        });
        unsafe {
            nw_connection_set_queue(connection.raw(), queue.raw());
            nw_connection_set_state_changed_handler(connection.raw(), &*state);
            nw_connection_start(connection.raw());
        }
        Self {
            connection,
            _queue: queue,
            permit,
            status,
            read_pending: None,
            read_buffer: Vec::new(),
            read_offset: 0,
            read_eof: false,
            read_error: None,
            write_pending: None,
            shutdown_started: false,
            shutdown_complete: false,
        }
    }

    fn connection_error(&self) -> Option<io::Error> {
        match &*self.status.borrow() {
            ConnectionStatus::Failed(error) => Some(stream_error(error.clone())),
            ConnectionStatus::Cancelled => Some(stream_error("近距离连接已取消。")),
            _ => None,
        }
    }

    fn receive(&mut self, maximum: usize) {
        let (send, receive) = oneshot::channel();
        // Network invokes each operation completion exactly once on our serial queue.
        let completion = Cell::new(Some(send));
        let callback = RcBlock::new(
            move |content: Native, _: Native, complete: CBool, error: Native| {
                let result = copy_content(content).map(|bytes| ReadChunk {
                    bytes,
                    eof: complete.0,
                    error: (!error.is_null()).then(|| network_error(error, "近距离读取失败")),
                });
                if let Some(send) = completion.take() {
                    let _ = send.send(result);
                }
            },
        );
        self.read_pending = Some(receive);
        unsafe {
            nw_connection_receive(self.connection.raw(), 1, maximum as u32, &*callback);
        }
    }

    fn send(&mut self, content: Native, final_send: bool) {
        let (send, receive) = oneshot::channel();
        let completion = Cell::new(Some(send));
        let callback = RcBlock::new(move |error: Native| {
            let result = if error.is_null() {
                Ok(())
            } else {
                Err(stream_error(network_error(error, "近距离发送失败")))
            };
            if let Some(send) = completion.take() {
                let _ = send.send(result);
            }
        });
        self.write_pending = Some(receive);
        unsafe {
            nw_connection_send(
                self.connection.raw(),
                content,
                if final_send {
                    _nw_content_context_final_send
                } else {
                    _nw_content_context_default_message
                },
                true,
                &*callback,
            );
        }
    }

    fn flush_pending(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let Some(pending) = &mut self.write_pending else {
            return Poll::Ready(Ok(()));
        };
        match Pin::new(pending).poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                self.write_pending = None;
                Poll::Ready(result.map_err(|_| stream_error("近距离发送任务已结束。"))?)
            }
        }
    }
}

impl AsyncRead for PeerStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if buffer.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        loop {
            if this.read_offset < this.read_buffer.len() {
                let count = buffer
                    .remaining()
                    .min(this.read_buffer.len() - this.read_offset);
                buffer.put_slice(&this.read_buffer[this.read_offset..this.read_offset + count]);
                this.read_offset += count;
                if this.read_offset == this.read_buffer.len() {
                    this.read_buffer = Vec::new();
                    this.read_offset = 0;
                }
                return Poll::Ready(Ok(()));
            }
            if let Some(error) = &this.read_error {
                return Poll::Ready(Err(stream_error(error.clone())));
            }
            if this.read_eof {
                return Poll::Ready(Ok(()));
            }
            if let Some(pending) = &mut this.read_pending {
                match Pin::new(pending).poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(result) => {
                        this.read_pending = None;
                        let chunk =
                            result.map_err(|_| stream_error("近距离读取任务已结束。"))??;
                        if chunk.bytes.is_empty() && !chunk.eof && chunk.error.is_none() {
                            return Poll::Ready(Err(stream_error("近距离连接返回了空数据。")));
                        }
                        this.read_buffer = chunk.bytes;
                        this.read_eof = chunk.eof;
                        this.read_error = chunk.error;
                    }
                }
            } else {
                if let Some(error) = this.connection_error() {
                    return Poll::Ready(Err(error));
                }
                this.receive(buffer.remaining().min(CHUNK));
            }
        }
    }
}

impl AsyncWrite for PeerStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        match this.flush_pending(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(result) => result?,
        }
        if this.shutdown_started {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "近距离发送端已关闭。",
            )));
        }
        if let Some(error) = this.connection_error() {
            return Poll::Ready(Err(error));
        }
        let count = buffer.len().min(CHUNK);
        if count == 0 {
            return Poll::Ready(Ok(0));
        }
        // The default dispatch destructor copies the bytes before this call returns.
        let content = unsafe {
            dispatch_data_create(buffer.as_ptr().cast(), count, ptr::null_mut(), ptr::null())
        };
        if content.is_null() {
            return Poll::Ready(Err(stream_error("无法分配近距离发送缓冲区。")));
        }
        this.send(content, false);
        unsafe { dispatch_release(content) };
        Poll::Ready(Ok(count))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().flush_pending(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.shutdown_complete {
            return Poll::Ready(Ok(()));
        }
        match this.flush_pending(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(result) => result?,
        }
        if !this.shutdown_started {
            this.shutdown_started = true;
            this.send(ptr::null_mut(), true);
            return this.flush_pending(cx);
        }
        this.shutdown_complete = true;
        Poll::Ready(Ok(()))
    }
}

impl Drop for PeerStream {
    fn drop(&mut self) {
        unsafe {
            nw_connection_cancel(self.connection.raw());
        }
        drop(self.permit.take());
    }
}

fn copy_content(content: Native) -> io::Result<Vec<u8>> {
    if content.is_null() {
        return Ok(Vec::new());
    }
    let mut buffer = ptr::null();
    let mut size = 0;
    let mapped = unsafe { dispatch_data_create_map(content, &mut buffer, &mut size) };
    if mapped.is_null() {
        return Err(stream_error("无法读取近距离数据缓冲区。"));
    }
    let result = if size > CHUNK || (size != 0 && buffer.is_null()) {
        Err(stream_error("近距离读取缓冲区大小无效。"))
    } else if size == 0 {
        Ok(Vec::new())
    } else {
        Ok(unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), size) }.to_vec())
    };
    unsafe { dispatch_release(mapped) };
    result
}

#[cfg(test)]
#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_listener_get_port(listener: Native) -> u16;
    fn nw_endpoint_create_host(hostname: *const c_char, port: *const c_char) -> Native;
    fn nw_parameters_set_local_endpoint(parameters: Native, endpoint: Native);
    fn nw_parameters_get_include_peer_to_peer(parameters: Native) -> bool;
    fn nw_connection_create(endpoint: Native, parameters: Native) -> Native;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn loopback_listener() -> PeerListener {
        let mut listener = PeerListener::create(None).unwrap();
        tokio::time::timeout(Duration::from_secs(3), listener.wait_bound())
            .await
            .unwrap()
            .unwrap();
        listener
    }

    fn port(listener: &PeerListener) -> u16 {
        let port = unsafe { nw_listener_get_port(listener.listener.raw()) };
        assert_ne!(port, 0);
        port
    }

    #[tokio::test]
    async fn invalid_service_is_rejected_before_any_network_resource() {
        for name in [
            "",
            "tf-short",
            "tf-fffffffffffffffffffffffffffffffG",
            "tf-服务",
        ] {
            assert!(PeerListener::bind(name).await.is_err());
        }
        let parameters = tcp_parameters().unwrap();
        assert!(unsafe { nw_parameters_get_include_peer_to_peer(parameters.raw()) });
    }

    #[test]
    fn policy_denial_identifies_the_permission_without_misreading_other_domains() {
        let error = describe_network_error(2, -65570, "近距离传输监听失败");
        assert!(error.contains("系统拒绝了本地网络访问"));
        assert!(error.contains("隐私与安全性 → 本地网络"));
        assert!(error.contains("重新发起传输"));
        for (domain, code) in [
            (1, -65570),
            (2, -65571),
            (1, libc::EPERM),
            (1, libc::EACCES),
            (2, libc::EACCES),
            (2, -65555),
            (3, -65570),
        ] {
            assert!(!describe_network_error(domain, code, "监听失败").contains("本地网络访问"));
        }
    }

    #[tokio::test]
    async fn actual_native_bind_failure_finishes_preparation_without_waiting_for_registration() {
        let occupied = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = CString::new(occupied.local_addr().unwrap().port().to_string()).unwrap();
        let parameters = tcp_parameters().unwrap();
        let endpoint = unsafe {
            Object::owned(
                nw_endpoint_create_host(c"127.0.0.1".as_ptr(), port.as_ptr()),
                "test endpoint",
            )
            .unwrap()
        };
        unsafe { nw_parameters_set_local_endpoint(parameters.raw(), endpoint.raw()) };
        let native = unsafe {
            Object::owned(nw_listener_create(parameters.raw()), "test listener").unwrap()
        };
        let queue = Queue::new().unwrap();
        let (updates, status) = watch::channel(ListenerStatus {
            ready: false,
            registered: false,
            error: None,
        });
        let observed = Arc::new(AtomicI32::new(0));
        let observed_state = observed.clone();
        let handler = RcBlock::new(move |state: i32, error: Native| {
            observed_state.store(state, Ordering::Release);
            updates.send_modify(|status| status.changed(state, error));
        });
        let reject = RcBlock::new(move |connection: Native| unsafe {
            nw_connection_cancel(connection);
        });
        unsafe {
            nw_listener_set_queue(native.raw(), queue.raw());
            nw_listener_set_state_changed_handler(native.raw(), &*handler);
            nw_listener_set_new_connection_handler(native.raw(), &*reject);
        }
        let (_, incoming) = mpsc::channel(CANDIDATES);
        let mut listener = PeerListener {
            listener: native,
            _queue: queue,
            incoming,
            status,
        };
        unsafe { nw_listener_start(listener.listener.raw()) };
        let error = tokio::time::timeout(Duration::from_secs(3), listener.wait_bound())
            .await
            .expect("native waiting/failed must finish preparation")
            .unwrap_err();
        assert!(matches!(observed.load(Ordering::Acquire), 1 | 3));
        assert!(
            error.contains(&format!("os error {}", libc::EADDRINUSE)),
            "{error}"
        );
        assert!(!listener.status.borrow().registered);
        let mut cancellation = listener.status.clone();
        drop(listener);
        tokio::time::timeout(Duration::from_secs(3), async {
            while observed.load(Ordering::Acquire) != 4 {
                cancellation.changed().await.unwrap();
            }
        })
        .await
        .expect("failed listener must finish native cancellation");
        assert_eq!(cancellation.borrow().error.as_deref(), Some(error.as_str()));
        drop(occupied);
    }

    #[tokio::test]
    async fn native_stream_preserves_large_frames_after_listener_closes_and_sends_fin() {
        let mut listener = loopback_listener().await;
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port(&listener)))
            .await
            .unwrap();
        let mut stream = listener.accept().await.unwrap();
        drop(listener);
        let payload = (0..CHUNK * 3 + 17)
            .map(|index| (index % 251) as u8)
            .collect::<Vec<_>>();
        let outgoing = payload.clone();
        let client_work = tokio::spawn(async move {
            client.write_all(&outgoing).await.unwrap();
            client.shutdown().await.unwrap();
            let mut returned = Vec::new();
            client.read_to_end(&mut returned).await.unwrap();
            returned
        });
        let mut received = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut received))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(received, payload);
        stream.write_all(&received).await.unwrap();
        stream.flush().await.unwrap();
        stream.shutdown().await.unwrap();
        let returned = tokio::time::timeout(Duration::from_secs(5), client_work)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(returned, payload);
    }

    #[tokio::test]
    async fn cancelled_read_reuses_its_native_completion_and_drop_closes_connection() {
        let mut listener = loopback_listener().await;
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port(&listener)))
            .await
            .unwrap();
        let mut stream = listener.accept().await.unwrap();
        let mut unused = [0; 64];
        assert!(
            tokio::time::timeout(Duration::from_millis(20), stream.read_exact(&mut unused))
                .await
                .is_err()
        );
        client.write_all(b"fresh").await.unwrap();
        let mut actual = [0; 5];
        tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut actual))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&actual, b"fresh");
        assert!(
            tokio::time::timeout(Duration::from_millis(20), stream.read_exact(&mut unused))
                .await
                .is_err()
        );
        drop(stream);
        let ended = tokio::time::timeout(Duration::from_secs(3), client.read(&mut unused))
            .await
            .unwrap();
        assert!(matches!(ended, Ok(0) | Err(_)));
    }

    #[tokio::test]
    async fn all_queued_and_accepted_candidates_share_one_four_connection_limit() {
        let mut listener = loopback_listener().await;
        let address = ("127.0.0.1", port(&listener));
        let mut clients = Vec::new();
        for _ in 0..CANDIDATES + 1 {
            clients.push(tokio::net::TcpStream::connect(address).await.unwrap());
        }
        tokio::time::timeout(Duration::from_secs(3), async {
            while listener.incoming.len() != CANDIDATES {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let selected = listener.accept().await.unwrap();
        let permits = selected.permit.as_ref().unwrap().semaphore().clone();
        assert_eq!(permits.available_permits(), 0);
        drop(listener);
        assert_eq!(permits.available_permits(), CANDIDATES - 1);
        drop(selected);
        assert_eq!(permits.available_permits(), CANDIDATES);
        for (index, mut client) in clients.into_iter().enumerate() {
            let mut byte = [0];
            let ended = tokio::time::timeout(Duration::from_secs(3), client.read(&mut byte))
                .await
                .unwrap_or_else(|error| {
                    panic!("candidate {index} stayed open after listener/stream drop: {error}")
                });
            assert!(matches!(ended, Ok(0) | Err(_)));
        }
    }

    #[tokio::test]
    async fn real_native_connection_failure_is_returned_to_the_reader() {
        let unused = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = CString::new(unused.local_addr().unwrap().port().to_string()).unwrap();
        drop(unused);
        let parameters = tcp_parameters().unwrap();
        let endpoint = unsafe {
            Object::owned(
                nw_endpoint_create_host(c"127.0.0.1".as_ptr(), port.as_ptr()),
                "test endpoint",
            )
            .unwrap()
        };
        let connection = unsafe {
            Object::owned(
                nw_connection_create(endpoint.raw(), parameters.raw()),
                "test connection",
            )
            .unwrap()
        };
        let mut stream = PeerStream::new(connection, Queue::new().unwrap(), None);
        let mut byte = [0];
        let error = tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut byte))
            .await
            .unwrap()
            .unwrap_err();
        assert!(!error.to_string().is_empty());
    }
}
