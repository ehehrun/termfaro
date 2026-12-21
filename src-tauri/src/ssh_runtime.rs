use std::path::{Path, PathBuf};
#[cfg(not(debug_assertions))]
use std::sync::OnceLock;
#[cfg(not(debug_assertions))]
use tauri::Manager;

#[cfg(any(
    test,
    all(target_os = "windows", feature = "single-file", not(debug_assertions))
))]
mod embedded;

const PROGRAMS: [&str; 4] = ["ssh", "scp", "sftp", "ssh-keygen"];
#[cfg(not(debug_assertions))]
static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

fn tool_path(directory: &Path, name: &str) -> Result<PathBuf, String> {
    if !PROGRAMS.contains(&name) {
        return Err("不支持的内置 SSH 组件。".into());
    }
    #[cfg(windows)]
    let file = directory.join(format!("{name}.exe"));
    #[cfg(not(windows))]
    let file = directory.join(name);
    let metadata = std::fs::symlink_metadata(&file)
        .map_err(|error| format!("Termfaro 内置 {name} 不可用：{error}。请使用完整的应用包。"))?;
    if !metadata.file_type().is_file() {
        return Err(format!("Termfaro 内置 {name} 必须是应用包内的普通文件。"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(format!(
                "Termfaro 内置 {name} 没有执行权限，请使用完整的应用包。"
            ));
        }
    }
    Ok(file)
}

pub(crate) fn initialize(app: &tauri::AppHandle) -> Result<(), String> {
    #[cfg(debug_assertions)]
    let directory = {
        let _ = app;
        directory()?
    };
    #[cfg(all(
        not(debug_assertions),
        not(all(target_os = "windows", feature = "single-file"))
    ))]
    let directory = app
        .path()
        .resource_dir()
        .map_err(|error| error.to_string())?
        .join("ssh");
    #[cfg(all(target_os = "windows", feature = "single-file", not(debug_assertions)))]
    let directory = embedded::initialize(
        &app.path()
            .app_local_data_dir()
            .map_err(|error| error.to_string())?,
    )?;
    for name in PROGRAMS {
        tool_path(&directory, name)?;
    }
    #[cfg(not(debug_assertions))]
    DIRECTORY
        .set(directory)
        .map_err(|_| "内置 SSH 组件已经初始化。")?;
    Ok(())
}

pub(crate) fn directory() -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/ssh"))
    }
    #[cfg(not(debug_assertions))]
    {
        DIRECTORY
            .get()
            .cloned()
            .ok_or_else(|| "内置 SSH 组件尚未初始化。".into())
    }
}

pub(crate) fn program(name: &str) -> Result<PathBuf, String> {
    tool_path(&directory()?, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_bundled_tool_never_resolves_a_system_program() {
        let directory = tempfile::tempdir().unwrap();
        assert!(tool_path(directory.path(), "ssh").is_err());
        assert!(tool_path(directory.path(), "../ssh").is_err());
        assert!(tool_path(directory.path(), "/usr/bin/ssh").is_err());
    }

    #[test]
    fn resolves_only_bundled_regular_executable_files_even_with_spaces() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Termfaro app files");
        std::fs::create_dir(&root).unwrap();
        #[cfg(windows)]
        let file = root.join("ssh.exe");
        #[cfg(not(windows))]
        let file = root.join("ssh");
        std::fs::write(&file, b"test executable").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(tool_path(&root, "ssh").is_err());
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert_eq!(tool_path(&root, "ssh").unwrap(), file);
        assert!(tool_path(&root, "scp").is_err());
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(tool_path(&root, "ssh").is_err());
    }

    #[test]
    fn bundled_client_runs_without_system_search_paths() {
        let output = std::process::Command::new(program("ssh").unwrap())
            .env("PATH", directory().unwrap())
            .arg("-V")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("OpenSSH_"));
    }
}
