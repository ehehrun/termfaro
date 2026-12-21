pub(crate) const CONTROL_FLAG: &str = "--termfaro-control";
pub(crate) const START_WATCH: &str = "raw-ready";
pub(crate) const WATCH_RAW: &str = "raw-watch";

pub(crate) fn local_command() -> &'static str {
    #[cfg(unix)]
    {
        r#"/bin/sh -c 'exec "$SSH_ASKPASS" --termfaro-control raw-ready'"#
    }
    #[cfg(windows)]
    {
        // A leading IF keeps CMD from stripping the executable's opening quote.
        // OpenSSH expands %% once before CMD expands the environment variable.
        r#"if defined SSH_ASKPASS "%%SSH_ASKPASS%%" --termfaro-control raw-ready"#
    }
}

#[cfg(unix)]
pub(crate) struct RawInput {
    fd: libc::c_int,
}

#[cfg(unix)]
impl RawInput {
    pub fn new() -> Result<Self, String> {
        let input = Self {
            fd: libc::STDIN_FILENO,
        };
        input.is_raw()?;
        Ok(input)
    }

    pub fn is_raw(&self) -> Result<bool, String> {
        let mut attributes = std::mem::MaybeUninit::<libc::termios>::uninit();
        if unsafe { libc::tcgetattr(self.fd, attributes.as_mut_ptr()) } != 0 {
            return Err(format!(
                "无法读取 SSH 终端输入模式：{}",
                std::io::Error::last_os_error()
            ));
        }
        let attributes = unsafe { attributes.assume_init() };
        Ok(attributes.c_lflag & (libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN) == 0)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    #[test]
    fn real_pty_requires_all_ssh_raw_input_flags_to_clear() {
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
        let input = RawInput {
            fd: slave.as_raw_fd(),
        };
        assert!(!input.is_raw().unwrap());
        let mut mode = std::mem::MaybeUninit::<libc::termios>::uninit();
        assert_eq!(unsafe { libc::tcgetattr(input.fd, mode.as_mut_ptr()) }, 0);
        let mut mode = unsafe { mode.assume_init() };
        unsafe { libc::cfmakeraw(&mut mode) };
        for flag in [libc::ICANON, libc::ECHO, libc::ISIG, libc::IEXTEN] {
            mode.c_lflag |= flag;
            assert_eq!(
                unsafe { libc::tcsetattr(input.fd, libc::TCSANOW, &mode) },
                0
            );
            assert!(!input.is_raw().unwrap());
            mode.c_lflag &= !flag;
        }
        assert_eq!(
            unsafe { libc::tcsetattr(input.fd, libc::TCSANOW, &mode) },
            0
        );
        assert!(input.is_raw().unwrap());
    }

    #[test]
    fn invalid_terminal_descriptor_is_an_error() {
        assert!(RawInput { fd: -1 }.is_raw().is_err());
    }
}

pub(crate) fn read_setup_ack(output: &mut std::process::ChildStdout) -> Result<(), String> {
    use std::io::Read;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let mut poll = libc::pollfd {
            fd: output.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err("SSH 终端监听握手超时。".into());
            }
            let result = unsafe { libc::poll(&mut poll, 1, remaining.as_millis().max(1) as i32) };
            if result > 0 {
                break;
            }
            if result == 0 {
                return Err("SSH 终端监听握手超时。".into());
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(format!("SSH 终端监听握手失败：{error}"));
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn PeekNamedPipe(
                pipe: *mut std::ffi::c_void,
                buffer: *mut std::ffi::c_void,
                buffer_size: u32,
                read: *mut u32,
                available: *mut u32,
                left: *mut u32,
            ) -> i32;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let mut available = 0;
            if unsafe {
                PeekNamedPipe(
                    output.as_raw_handle(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut available,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(format!(
                    "SSH 终端监听握手失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if available > 0 {
                break;
            }
            if std::time::Instant::now() >= deadline {
                return Err("SSH 终端监听握手超时。".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    let mut acknowledged = [0];
    output
        .read_exact(&mut acknowledged)
        .map_err(|error| format!("SSH 终端监听握手失败：{error}"))?;
    if acknowledged != [1] {
        return Err("SSH 终端监听握手无效。".into());
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) struct RawInput {
    input: std::fs::File,
    output: std::fs::File,
}

#[cfg(windows)]
impl RawInput {
    pub fn new() -> Result<Self, String> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
        }
        // The helper is a GUI-subsystem executable. Join its parent's existing ConPTY;
        // inherited stdio alone does not establish a console association for a GUI child.
        if unsafe { AttachConsole(u32::MAX) } == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(5) {
                return Err(format!("无法附加 SSH 控制台：{error}"));
            }
        }
        let input = std::fs::OpenOptions::new()
            .read(true)
            .open("CONIN$")
            .map_err(|error| format!("无法打开 SSH 控制台输入：{error}"))?;
        let output = std::fs::OpenOptions::new()
            .read(true)
            .open("CONOUT$")
            .map_err(|error| format!("无法打开 SSH 控制台输出：{error}"))?;
        Ok(Self { input, output })
    }

    pub fn is_raw(&self) -> Result<bool, String> {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
        }
        let mut input = 0;
        let mut output = 0;
        if unsafe { GetConsoleMode(self.input.as_raw_handle(), &mut input) } == 0
            || unsafe { GetConsoleMode(self.output.as_raw_handle(), &mut output) } == 0
        {
            return Err(format!(
                "无法读取 SSH 控制台模式：{}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(input & (0x0001 | 0x0002 | 0x0004 | 0x0010) == 0
            && input & 0x0008 != 0
            && output & (0x0004 | 0x0008) == (0x0004 | 0x0008))
    }
}
