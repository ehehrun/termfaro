use std::path::PathBuf;

#[cfg(target_os = "macos")]
pub(crate) fn process_cwd(pid: u32) -> Result<PathBuf, String> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};

    let pid = i32::try_from(pid)
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or("无法读取工作目录：终端进程 ID 无效。")?;
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written <= 0 {
        return Err(format!(
            "无法读取终端当前工作目录：{}",
            std::io::Error::last_os_error()
        ));
    }
    if written != size {
        return Err("无法读取终端当前工作目录：系统返回的目录信息不完整。".into());
    }
    // The native structure is valid only after libproc wrote the complete buffer.
    let info = unsafe { info.assume_init() };
    let mut bytes: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .into_iter()
        .flatten()
        .map(|c| c as u8)
        .collect();
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .ok_or("无法读取终端当前工作目录：系统返回的路径没有结束符。")?;
    if end == 0 {
        return Err("无法读取终端当前工作目录：系统返回了空路径。".into());
    }
    bytes.truncate(end);
    Ok(PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(target_os = "linux")]
pub(crate) fn process_cwd(pid: u32) -> Result<PathBuf, String> {
    if pid == 0 {
        return Err("无法读取工作目录：终端进程 ID 无效。".into());
    }
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .map_err(|error| format!("无法读取终端当前工作目录：{error}"))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn process_cwd(_pid: u32) -> Result<PathBuf, String> {
    Err("当前平台无法自动读取终端工作目录，请手动填写。".into())
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::process_cwd;
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Child, Command, Stdio},
    };

    struct OwnedChild(Child);

    impl Drop for OwnedChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn reads_owned_process_current_directory_after_change_and_rejects_exited_process() {
        let temporary = tempfile::tempdir().unwrap();
        let first = temporary.path().join("first 项目 # $(literal)");
        let second = temporary.path().join("second dir $HOME");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let mut child = OwnedChild(
            Command::new("/bin/sh")
                .args([
                    "-c",
                    "printf 'ready\\n'; IFS= read -r step || exit 1; cd \"$1\" || exit 1; printf 'changed\\n'; IFS= read -r step",
                    "termfaro-cwd-test",
                ])
                .arg(&second)
                .current_dir(&first)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let pid = child.0.id();
        let mut output = BufReader::new(child.0.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        assert_eq!(line, "ready\n");
        assert_eq!(process_cwd(pid).unwrap(), first.canonicalize().unwrap());

        writeln!(child.0.stdin.as_mut().unwrap(), "change").unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        assert_eq!(line, "changed\n");
        assert_eq!(process_cwd(pid).unwrap(), second.canonicalize().unwrap());

        writeln!(child.0.stdin.as_mut().unwrap(), "exit").unwrap();
        assert!(child.0.wait().unwrap().success());
        assert!(process_cwd(pid).is_err());
        assert!(process_cwd(0).is_err());
    }
}
