use super::{config_value, connection_args, ConnectionArgs};
use crate::{
    askpass::AuthBridge,
    jumpserver::{Gateway, GatewayKey, Gateways},
    models::Host,
    ssh_runtime,
};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Barrier},
    thread,
    time::{Duration, Instant},
};

pub(super) fn fixture() -> (PathBuf, Host, GatewayKey) {
    let directory = PathBuf::from(
        std::env::var_os("TERMFARO_TEST_FIXTURE").expect("Use scripts/transport-smoke.mjs"),
    );
    let hostname = "127.0.0.1".to_owned();
    let port = std::env::var("TERMFARO_TEST_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let username = std::env::var("TERMFARO_TEST_USER").unwrap();
    let identity_file = directory.join("client_key").to_str().unwrap().to_owned();
    let host = Host {
        protocol: Default::default(),
        id: "jumpserver-loopback".into(),
        name: "JumpServer transport fixture".into(),
        hostname: hostname.clone(),
        port,
        username: username.clone(),
        group: String::new(),
        tags: Vec::new(),
        identity_file: identity_file.clone(),
        credential_id: None,
        jumpserver: None,
        jumpserver_menu: Some(true),
        proxy_jump: String::new(),
        note: String::new(),
        startup_command: None,
        idle_timeout_minutes: None,
        favorite: false,
        theme: None,
        created_at: None,
        last_used_at: None,
        icon: None,
        detected_icon: None,
    };
    let key = GatewayKey {
        directory: directory.clone(),
        hostname,
        port,
        username,
        credential_id: None,
        identity_digest: Sha256::digest(std::fs::read(identity_file).unwrap()).into(),
        proxy_jump: String::new(),
        trust_args: vec![format!(
            "UserKnownHostsFile={}",
            config_value(directory.join("known_hosts").to_str().unwrap())
        )],
    };
    (directory, host, key)
}

fn authenticated_count(directory: &Path) -> usize {
    std::fs::read_to_string(directory.join("sshd.log"))
        .unwrap()
        .lines()
        .filter(|line| line.contains("Accepted publickey for "))
        .count()
}

pub(super) fn start_gateway(
    gateway: Arc<Gateway>,
    host: &Host,
    directory: &Path,
) -> thread::JoinHandle<Result<(), String>> {
    let ConnectionArgs {
        args,
        target,
        user_config,
    } = connection_args(host, "-p").unwrap();
    let auth = Arc::new(
        AuthBridge::start(|prompt| {
            Err(format!(
                "The loopback key-auth fixture unexpectedly requested authentication: {}",
                prompt.prompt
            ))
        })
        .unwrap(),
    );
    let mut command = Command::new(ssh_runtime::program("ssh").unwrap());
    command
        .env("PATH", ssh_runtime::directory().unwrap())
        .args([
            "-o",
            "ControlMaster=yes",
            "-o",
            &gateway.control_option().unwrap(),
            "-o",
            "ControlPersist=no",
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
            "-N",
            "-T",
        ])
        .args(args)
        .args(["--", &target]);
    auth.configure(&mut command).unwrap();
    thread::spawn(move || gateway.run(command, auth, None, user_config))
}

struct PtyChannel {
    _master: Box<dyn MasterPty + Send>,
    reader: Box<dyn Read + Send>,
    writer: Option<Box<dyn Write + Send>>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    output: Vec<u8>,
}

impl PtyChannel {
    fn open(gateway: &Gateway) -> Self {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 100,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let fd = pair.master.as_raw_fd().unwrap();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        assert!(flags >= 0);
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
            0
        );
        let mut command = CommandBuilder::new("ssh");
        command.env("PATH", ssh_runtime::directory().unwrap());
        command.env("TERM", "xterm-256color");
        command.args(gateway.channel_args().unwrap());
        let reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        Self {
            _master: pair.master,
            reader,
            writer: Some(writer),
            child,
            output: Vec::new(),
        }
    }

    fn send(&mut self, command: &str) {
        let writer = self.writer.as_mut().unwrap();
        writer.write_all(command.as_bytes()).unwrap();
        writer.write_all(b"\r").unwrap();
        writer.flush().unwrap();
    }

    fn read_until(&mut self, marker: &str) {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            self.read_available();
            if self
                .output
                .windows(marker.len())
                .any(|bytes| bytes == marker.as_bytes())
            {
                return;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "Independent SSH channel ended before {marker}: {}",
                String::from_utf8_lossy(&self.output)
            );
            assert!(
                Instant::now() < deadline,
                "Independent SSH channel did not produce {marker}: {}",
                String::from_utf8_lossy(&self.output)
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn read_available(&mut self) {
        let mut buffer = [0; 4096];
        loop {
            match self.reader.read(&mut buffer) {
                Ok(0) => return,
                Ok(length) => self.output.extend_from_slice(&buffer[..length]),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) if error.raw_os_error() == Some(libc::EIO) => {
                    return;
                }
                Err(error) => panic!("Could not read independent SSH PTY: {error}"),
            }
        }
    }

    fn wait_ended(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while self.child.try_wait().unwrap().is_none() {
            self.read_available();
            assert!(
                Instant::now() < deadline,
                "SSH channel survived a closed gateway"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn close(&mut self) -> Result<(), String> {
        self.writer.take();
        if self
            .child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_none()
        {
            self.child.kill().map_err(|error| error.to_string())?;
        }
        self.child.wait().map_err(|error| error.to_string())?;
        Ok(())
    }
}

impl Drop for PtyChannel {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            eprintln!("Could not close the test SSH channel: {error}");
        }
    }
}

#[test]
#[ignore = "Run scripts/transport-smoke.mjs with a disposable local sshd"]
fn one_authenticated_gateway_keeps_concurrent_a_b_channels_independent() {
    let (directory, host, key) = fixture();
    let accepted = authenticated_count(&directory);
    let gateways = Arc::new(Gateways::default());
    let start = Arc::new(Barrier::new(3));
    let reserve = |id: &'static str| {
        let gateways = gateways.clone();
        let start = start.clone();
        let key = key.clone();
        thread::spawn(move || {
            start.wait();
            gateways.reserve(key, id).unwrap()
        })
    };
    let first = reserve("loopback-a");
    let second = reserve("loopback-b");
    start.wait();
    let (a, created_a) = first.join().unwrap();
    let (b, created_b) = second.join().unwrap();
    assert_ne!(created_a, created_b);
    assert!(Arc::ptr_eq(&a.gateway, &b.gateway));
    let (a, b) = if created_a { (a, b) } else { (b, a) };
    let gateway = a.gateway.clone();
    let control_path = gateway.control_path();
    let worker = start_gateway(gateway.clone(), &host, &directory);
    gateway.wait_ready(a.id()).unwrap();
    gateway.wait_ready(b.id()).unwrap();
    gateway.check().unwrap();
    let mut channel_a = PtyChannel::open(&gateway);
    let mut channel_b = PtyChannel::open(&gateway);
    channel_a.send("stty -echo; export TERMFARO_TEST_CHANNEL=A; printf '\\n%s%s:%s\\n' TERMFARO_ CHANNEL \"$TERMFARO_TEST_CHANNEL\"");
    channel_b.send("stty -echo; export TERMFARO_TEST_CHANNEL=B; printf '\\n%s%s:%s\\n' TERMFARO_ CHANNEL \"$TERMFARO_TEST_CHANNEL\"");
    channel_a.read_until("TERMFARO_CHANNEL:A");
    channel_b.read_until("TERMFARO_CHANNEL:B");
    assert!(!String::from_utf8_lossy(&channel_a.output).contains("TERMFARO_CHANNEL:B"));
    assert!(!String::from_utf8_lossy(&channel_b.output).contains("TERMFARO_CHANNEL:A"));
    assert_eq!(authenticated_count(&directory), accepted + 1);
    channel_a.close().unwrap();
    drop(channel_a);
    a.release().unwrap();
    gateway.check().unwrap();
    let (c, created_c) = gateways.reserve(key, "later-c").unwrap();
    assert!(!created_c);
    assert!(Arc::ptr_eq(&gateway, &c.gateway));
    gateway.wait_ready(c.id()).unwrap();
    let mut channel_c = PtyChannel::open(&c.gateway);
    channel_c.send("stty -echo; export TERMFARO_TEST_CHANNEL=C; printf '\\n%s%s:%s\\n' TERMFARO_ LATER \"$TERMFARO_TEST_CHANNEL\"");
    channel_c.read_until("TERMFARO_LATER:C");
    assert_eq!(authenticated_count(&directory), accepted + 1);
    channel_c.close().unwrap();
    drop(channel_c);
    c.release().unwrap();
    gateway.check().unwrap();
    channel_b.send("printf '\\n%s%s:%s\\n' TERMFARO_ SURVIVING \"$TERMFARO_TEST_CHANNEL\"");
    channel_b.read_until("TERMFARO_SURVIVING:B");
    assert_eq!(authenticated_count(&directory), accepted + 1);
    channel_b.close().unwrap();
    drop(channel_b);
    b.release().unwrap();
    worker.join().unwrap().unwrap();
    assert!(!control_path.exists());
}

#[test]
#[ignore = "Run scripts/transport-smoke.mjs with a disposable local sshd"]
fn gateway_disconnect_ends_all_channels_without_another_authentication() {
    let (directory, host, key) = fixture();
    let accepted = authenticated_count(&directory);
    let gateways = Gateways::default();
    let (a, created) = gateways.reserve(key.clone(), "disconnect-a").unwrap();
    assert!(created);
    let (b, created) = gateways.reserve(key, "disconnect-b").unwrap();
    assert!(!created);
    let gateway = a.gateway.clone();
    let control_path = gateway.control_path();
    let worker = start_gateway(gateway.clone(), &host, &directory);
    gateway.wait_ready(a.id()).unwrap();
    gateway.wait_ready(b.id()).unwrap();
    let mut channel_a = PtyChannel::open(&gateway);
    let mut channel_b = PtyChannel::open(&gateway);
    channel_a.send("stty -echo; printf '\\n%s%s\\n' TERMFARO_ READY_A");
    channel_b.send("stty -echo; printf '\\n%s%s\\n' TERMFARO_ READY_B");
    channel_a.read_until("TERMFARO_READY_A");
    channel_b.read_until("TERMFARO_READY_B");
    let result = Command::new(ssh_runtime::program("ssh").unwrap())
        .args([
            "-F",
            "/dev/null",
            "-o",
            &gateway.control_option().unwrap(),
            "-O",
            "exit",
            "--",
            "termfaro-jumpserver.invalid",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    channel_a.wait_ended();
    channel_b.wait_ended();
    assert!(worker.join().unwrap().is_err());
    assert!(gateway.check().is_err());
    assert!(gateway.wait_ready(a.id()).is_err());
    assert_eq!(authenticated_count(&directory), accepted + 1);
    a.release().unwrap();
    b.release().unwrap();
    assert!(!control_path.exists());
}

#[test]
#[ignore = "Run scripts/transport-smoke.mjs with a disposable local sshd"]
fn selected_gateway_with_missing_socket_cannot_fall_back_to_a_network_connection() {
    let (directory, host, key) = fixture();
    let gateways = Gateways::default();
    let (lease, created) = gateways.reserve(key, "missing-control-socket").unwrap();
    assert!(created);
    let gateway = lease.gateway.clone();
    let worker = start_gateway(gateway.clone(), &host, &directory);
    gateway.wait_ready(lease.id()).unwrap();
    let mut channel = PtyChannel::open(&gateway);
    channel.send(
        "stty -echo; export TERMFARO_TEST_CHANNEL=A; printf '\\n%s%s\\n' TERMFARO_ SOCKET_READY",
    );
    channel.read_until("TERMFARO_SOCKET_READY");
    let channel_args = gateway.channel_args().unwrap();
    std::fs::remove_file(gateway.control_path()).unwrap();
    assert!(gateway.check().is_err());
    // A reachable local destination makes accidental network fallback observable.
    let canary = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    canary.set_nonblocking(true).unwrap();
    let mut child = Command::new(ssh_runtime::program("ssh").unwrap())
        .env("PATH", ssh_runtime::directory().unwrap())
        .args([
            "-o",
            "Hostname=127.0.0.1",
            "-p",
            &canary.local_addr().unwrap().port().to_string(),
        ])
        .args(channel_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let result = loop {
        match canary.accept() {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            result => {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("A selected mux failure attempted a new network connection: {result:?}");
            }
        }
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("The fail-closed slave did not terminate");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(!result.success());
    assert!(
        matches!(canary.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
    channel.send("printf '\\n%s%s:%s\\n' TERMFARO_ RETAINED \"$TERMFARO_TEST_CHANNEL\"");
    channel.read_until("TERMFARO_RETAINED:A");
    channel.close().unwrap();
    drop(channel);
    lease.release().unwrap();
    worker.join().unwrap().unwrap();
}
