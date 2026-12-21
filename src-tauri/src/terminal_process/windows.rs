use portable_pty::Child;
use std::{io, os::windows::io::RawHandle};

fn terminate_handle(handle: RawHandle) -> io::Result<()> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn TerminateProcess(process: RawHandle, exit_code: u32) -> i32;
    }
    // portable-pty 0.9.0 discards WinChild::kill errors and reverses the native success test.
    if unsafe { TerminateProcess(handle, 1) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(crate) fn terminate(child: &mut dyn Child) -> Result<(), String> {
    let handle = child
        .as_raw_handle()
        .ok_or("PTY process handle is unavailable")?;
    terminate_handle(handle).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    #[test]
    fn invalid_process_handle_reports_the_native_failure() {
        assert_eq!(
            terminate_handle(std::ptr::null_mut())
                .unwrap_err()
                .raw_os_error(),
            Some(6)
        );
    }

    #[test]
    fn real_pty_child_terminates_and_can_be_reaped() {
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut child = pair
            .slave
            .spawn_command(CommandBuilder::new("cmd.exe"))
            .unwrap();
        drop(pair.slave);
        assert!(child.try_wait().unwrap().is_none());
        terminate(child.as_mut()).unwrap();
        assert_eq!(child.wait().unwrap().exit_code(), 1);
    }
}
