const LEGACY_IDENTIFIERS: [&str; 2] = ["termato.kodify.vip", "app.termato.desktop"];
const RUNNING: &str = "请先退出旧版 Termfaro／Termato，再重新启动以迁移已有数据。";

#[cfg(any(target_os = "macos", all(test, unix)))]
fn socket_path(identifier: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!(
        "/tmp/{}_si.sock",
        identifier.replace(['.', '-'], "_")
    ))
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn socket_is_running(path: &std::path::Path) -> Result<bool, String> {
    use std::{
        fs,
        io::{ErrorKind, Write},
        os::unix::{fs::FileTypeExt, net::UnixStream},
    };

    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_socket() => {}
        Ok(_) => {
            return Err(format!(
                "旧版进程检测路径不是普通套接字：{}",
                path.display()
            ))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("无法检查旧版进程：{error}")),
    }
    let mut stream = match UnixStream::connect(path) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(false);
        }
        Err(error) => return Err(format!("无法确认旧版是否已退出：{error}；{RUNNING}")),
    };
    // The old plugin calls its argument handler only after read_to_string succeeds.
    // An invalid UTF-8 frame detects its listener without activating its windows.
    stream
        .write_all(&[0xff])
        .map_err(|error| format!("检测到旧版进程，但检测消息发送失败：{error}；{RUNNING}"))?;
    Ok(true)
}

#[cfg(target_os = "macos")]
pub(crate) fn require_closed() -> Result<(), String> {
    for identifier in LEGACY_IDENTIFIERS {
        if socket_is_running(&socket_path(identifier))? {
            return Err(RUNNING.into());
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub(crate) fn require_closed() -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND},
        System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    };

    for identifier in LEGACY_IDENTIFIERS {
        let name: Vec<u16> = format!("{identifier}-sim")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let handle = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
        if !handle.is_null() {
            if unsafe { CloseHandle(handle) } == 0 {
                let error = std::io::Error::last_os_error();
                return Err(format!(
                    "检测到旧版进程，但检测句柄释放失败：{error}；{RUNNING}"
                ));
            }
            return Err(RUNNING.into());
        }
        let error = unsafe { GetLastError() };
        if error != ERROR_FILE_NOT_FOUND {
            let error = std::io::Error::from_raw_os_error(error as i32);
            return Err(format!("无法确认旧版是否已退出：{error}；{RUNNING}"));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn require_closed() -> Result<(), String> {
    use gio::{glib::variant::ToVariant, BusType, Cancellable, DBusCallFlags};

    let bus = gio::bus_get_sync(BusType::Session, Cancellable::NONE)
        .map_err(|error| format!("无法连接会话总线以检查旧版进程：{error}"))?;
    for identifier in LEGACY_IDENTIFIERS {
        let name = format!("{identifier}.SingleInstance");
        let reply = bus
            .call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameHasOwner",
                Some(&(name.as_str(),).to_variant()),
                None,
                DBusCallFlags::NONE,
                1_000,
                Cancellable::NONE,
            )
            .map_err(|error| format!("无法确认旧版是否已退出：{error}；{RUNNING}"))?;
        let (running,) = reply
            .get::<(bool,)>()
            .ok_or("旧版进程检测响应无效，尚未迁移数据。")?;
        if running {
            return Err(RUNNING.into());
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, io::Read, os::unix::net::UnixListener};

    #[test]
    fn names_match_both_original_single_instance_identifiers() {
        assert_eq!(
            socket_path(LEGACY_IDENTIFIERS[0]),
            std::path::Path::new("/tmp/termato_kodify_vip_si.sock")
        );
        assert_eq!(
            socket_path(LEGACY_IDENTIFIERS[1]),
            std::path::Path::new("/tmp/app_termato_desktop_si.sock")
        );
    }

    #[test]
    fn active_listener_receives_a_non_activating_frame() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("active.sock");
        let listener = UnixListener::bind(&path).unwrap();
        assert!(socket_is_running(&path).unwrap());
        let (mut stream, _) = listener.accept().unwrap();
        let mut frame = String::new();
        assert_eq!(
            stream.read_to_string(&mut frame).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert!(path.exists());
    }

    #[test]
    fn missing_or_stale_socket_is_inactive_without_removing_any_path() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.sock");
        assert!(!socket_is_running(&missing).unwrap());
        assert!(!missing.exists());
        let path = directory.path().join("stale.sock");
        drop(UnixListener::bind(&path).unwrap());
        assert!(!socket_is_running(&path).unwrap());
        assert!(path.exists());
    }

    #[test]
    fn unexpected_file_or_symlink_is_reported_and_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("ordinary-file");
        fs::write(&file, b"keep original content").unwrap();
        assert!(socket_is_running(&file).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"keep original content");
        let link = directory.path().join("socket-link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(socket_is_running(&link).is_err());
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
    }
}
