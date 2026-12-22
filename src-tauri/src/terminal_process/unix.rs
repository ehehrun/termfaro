use portable_pty::{Child, MasterPty};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

type PtyMaster = Mutex<Option<Box<dyn MasterPty + Send>>>;

pub(crate) fn terminate(child: &mut dyn Child, master: &PtyMaster) -> Result<(), String> {
    // portable-pty creates a session leader. A foreground job can own a separate group.
    let pid = child.process_id().ok_or("PTY process ID is unavailable")? as i32;
    if pid <= 1 {
        return Err("Invalid PTY process group".into());
    }
    let foreground = master
        .lock()
        .map_err(|error| error.to_string())
        .map(|master| master.as_ref().and_then(|pty| pty.process_group_leader()));
    let mut errors = Vec::new();
    match foreground {
        Ok(Some(group)) if group > 1 && group != pid => {
            if unsafe { libc::kill(-group, libc::SIGKILL) } != 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ESRCH) {
                    errors.push(format!("无法停止终端前台进程组：{error}"));
                }
            }
        }
        Err(error) => errors.push(error),
        _ => {}
    }
    if unsafe { libc::kill(-pid, libc::SIGKILL) } == 0 {
        // Do not send portable-pty's additional SIGHUP to a process already exiting.
        child
            .wait()
            .map_err(|error| format!("无法回收终端进程：{error}"))?;
    } else {
        let error = std::io::Error::last_os_error();
        // Darwin can lose the signal target before waitpid exposes the exit.
        // Observe only this child. Never signal a second time or assume it exited.
        let deadline = Instant::now() + Duration::from_millis(250);
        while child.try_wait().map_err(|err| err.to_string())?.is_none() {
            if !matches!(error.raw_os_error(), Some(libc::EPERM | libc::ESRCH))
                || Instant::now() >= deadline
            {
                errors.push(format!("无法停止终端进程组：{error}"));
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};
    use std::io::Read;

    fn sleeping_child() -> (Box<dyn Child + Send + Sync>, PtyMaster) {
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args(["-c", "printf ready; exec sleep 60"]);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let mut ready = [0; 5];
        reader.read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"ready");
        (child, Mutex::new(Some(pair.master)))
    }

    #[test]
    fn real_pty_child_terminates_and_can_be_reaped() {
        let (mut child, master) = sleeping_child();
        assert!(child.try_wait().unwrap().is_none());
        terminate(child.as_mut(), &master).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn pty_shutdown_racing_with_an_in_progress_exit_waits_for_reaping() {
        // Unlike waitid(WNOWAIT), this hits the interval before waitpid can see the exit.
        for _ in 0..12 {
            let (mut child, master) = sleeping_child();
            let pid = child.process_id().unwrap() as i32;
            assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
            std::thread::sleep(Duration::from_micros(20));
            terminate(child.as_mut(), &master).unwrap();
            assert!(child.try_wait().unwrap().is_some());
        }
    }

    #[test]
    fn failed_group_signal_does_not_count_as_a_live_child_exiting() {
        // An ordinary child inherits our group, so no group has its PID.
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("10")
            .spawn()
            .unwrap();
        let result = terminate(&mut child, &Mutex::new(None));
        let still_running = child.try_wait().unwrap().is_none();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(still_running);
        assert!(result.unwrap_err().contains("无法停止终端进程组"));
    }

    #[test]
    fn pty_exiting_between_the_live_check_and_cleanup_is_reaped() {
        let (mut child, master) = sleeping_child();
        assert!(child.try_wait().unwrap().is_none());
        let pid = child.process_id().unwrap();
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
        // Leave the exited process unreaped, as when a mux master closes its last channel.
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        assert_eq!(
            unsafe {
                libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOWAIT,
                )
            },
            0
        );
        let cleanup = terminate(child.as_mut(), &master);
        assert!(!child.wait().unwrap().success());
        cleanup.unwrap();
    }

    #[test]
    fn foreground_lookup_failure_is_reported_after_terminating_the_child() {
        let (mut child, master) = sleeping_child();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = master.lock().unwrap();
            panic!("poison foreground lookup");
        }));
        assert!(terminate(child.as_mut(), &master)
            .unwrap_err()
            .contains("poison"));
        assert!(!child.wait().unwrap().success());
    }
}
