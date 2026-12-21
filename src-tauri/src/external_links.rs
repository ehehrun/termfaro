fn validate_link(link: &str) -> Result<(), String> {
    if link.len() > 16 * 1024 || link.chars().any(char::is_control) || link.trim() != link {
        return Err("链接不能包含控制字符、首尾空白或超过 16 KiB。".into());
    }
    let parsed = url::Url::parse(link).map_err(|_| "链接不是有效网址。")?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("终端链接只支持 HTTP 或 HTTPS 网址。".into());
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn browser_command(link: &str) -> std::process::Command {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("/usr/bin/open");
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(link);
    command
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn open_browser(link: &str) -> Result<(), String> {
    use std::process::Stdio;

    let status = browser_command(link)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("无法打开系统浏览器：{error}"))?;
    if !status.success() {
        return Err(format!("系统浏览器打开请求失败：{status}"));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_browser(link: &str) -> Result<(), String> {
    use std::ffi::c_void;

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, concurrency: u32) -> i32;
        fn CoUninitialize();
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            window: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> *mut c_void;
    }

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
    const SW_SHOWNORMAL: i32 = 1;
    let initialized = unsafe {
        CoInitializeEx(
            std::ptr::null_mut(),
            COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
        )
    };
    if initialized < 0 {
        return Err(format!(
            "无法初始化系统浏览器接口（Windows 错误代码 0x{:08X}）。",
            initialized as u32
        ));
    }
    let operation = [b'o' as u16, b'p' as u16, b'e' as u16, b'n' as u16, 0];
    let file: Vec<u16> = link.encode_utf16().chain(std::iter::once(0)).collect();
    // Shell handlers may use STA COM. Balance every successful initialization,
    // including S_FALSE, after ShellExecute has submitted the open request.
    let result = unsafe {
        let result = ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        CoUninitialize();
        result as isize
    };
    if result <= 32 {
        return Err(format!(
            "系统浏览器打开请求失败（Windows 错误代码 {result}）。"
        ));
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn open_browser(_link: &str) -> Result<(), String> {
    Err("当前平台不支持打开系统浏览器。".into())
}

#[tauri::command]
pub async fn open_terminal_link(url: String) -> Result<(), String> {
    validate_link(&url)?;
    #[cfg(target_os = "windows")]
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("termfaro-open-link".into())
            .spawn(move || {
                let _ = sender.send(open_browser(&url));
            })
            .map_err(|error| format!("无法启动系统浏览器接口：{error}"))?;
        receiver
            .await
            .map_err(|error| format!("系统浏览器接口未返回结果：{error}"))?
    }
    #[cfg(not(target_os = "windows"))]
    {
        tauri::async_runtime::spawn_blocking(move || open_browser(&url))
            .await
            .map_err(|error| error.to_string())?
    }
}

#[cfg(test)]
mod tests {
    use super::validate_link;

    #[test]
    fn accepts_web_links_without_rewriting_their_original_text() {
        for link in [
            "https://www.tinkercad.com/",
            "https://spline.design/",
            "https://docs.spline.design/basics/what-is-spline",
            "http://localhost:3000/path?q=a&other=(b)#section",
            "https://[::1]:8443/path?q=a%2Fb",
            "HTTPS://example.com/A%2fb?value=%23&value=two#anchor",
            "https://例子.测试/项目?q=原样&x='quote'",
            "https://example.com/path?value=$(literal)&x=`literal`",
        ] {
            assert_eq!(validate_link(link), Ok(()), "{link}");
        }
    }

    #[test]
    fn rejects_other_handlers_controls_and_invalid_addresses() {
        for link in [
            "",
            "www.example.com",
            "https://",
            "https://[invalid]/",
            "javascript:alert(1)",
            "data:text/html,anything",
            "file:///tmp/private",
            "mailto:person@example.com",
            "ssh://user@host",
            " https://example.com",
            "https://example.com ",
            "https://example.com/\nnext",
            "https://example.com/\0next",
            "https://example.com/\u{85}next",
        ] {
            assert!(validate_link(link).is_err(), "{link:?}");
        }
        assert!(validate_link(&format!("https://example.com/{}", "x".repeat(16 * 1024))).is_err());
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn forwards_one_literal_url_argument_without_a_shell_or_navigation() {
        let link = "https://example.com/project?q=a&literal=$(value)&quote='text'#anchor";
        let command = super::browser_command(link);
        #[cfg(target_os = "macos")]
        assert_eq!(command.get_program(), "/usr/bin/open");
        #[cfg(target_os = "linux")]
        assert_eq!(command.get_program(), "xdg-open");
        assert_eq!(command.get_args().collect::<Vec<_>>(), [link]);
    }
}
