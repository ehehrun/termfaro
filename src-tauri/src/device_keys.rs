use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tauri::Manager;
use zeroize::Zeroizing;

pub(crate) fn directory(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let local = app
        .path()
        .app_local_data_dir()
        .map_err(|error| error.to_string())?;
    let mut name = local
        .file_name()
        .ok_or("本机应用目录没有名称。")?
        .to_os_string();
    name.push(".security");
    Ok(local.with_file_name(name).join("device-keys"))
}

pub(crate) fn check_private_directory(path: &Path) -> Result<(), String> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| format!("本机密钥目录不可用：{error}"))?;
    if !metadata.file_type().is_dir() {
        return Err("本机密钥目录必须是普通文件夹，不能是符号链接。".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 || metadata.uid() != unsafe { libc::geteuid() } {
            return Err("本机密钥目录只允许当前系统用户访问（0700）。".into());
        }
    }
    Ok(())
}

pub(crate) fn ensure_directory(root: &Path) -> Result<(), String> {
    let security = root.parent().ok_or("本机密钥目录没有父路径。")?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match fs::symlink_metadata(security) {
        Ok(_) => check_private_directory(security)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            builder
                .create(security)
                .map_err(|error| format!("无法建立本机安全目录：{error}"))?;
            check_private_directory(security)?;
        }
        Err(error) => return Err(error.to_string()),
    }
    match fs::symlink_metadata(root) {
        Ok(_) => return check_private_directory(root),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    builder
        .recursive(false)
        .create(root)
        .map_err(|error| format!("无法建立本机密钥目录：{error}"))?;
    check_private_directory(root)?;
    #[cfg(unix)]
    for directory in [
        security,
        security.parent().ok_or("本机安全目录没有父路径。")?,
    ] {
        fs::File::open(directory)
            .and_then(|file| file.sync_all())
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn key_path(root: &Path, id: &str) -> Result<PathBuf, String> {
    let parsed = uuid::Uuid::parse_str(id).map_err(|_| "本机密钥标识无效。")?;
    if parsed.to_string() != id {
        return Err("本机密钥标识必须是原始 UUID。".into());
    }
    Ok(root.join(format!("{id}.key")))
}

pub(crate) fn validate_data_directory(root: &Path, data: &Path) -> Result<(), String> {
    let root = resolved_path(root.parent().ok_or("本机密钥目录没有父路径。")?)?;
    let data = resolved_path(data)?;
    if data.starts_with(&root) || root.starts_with(&data) {
        return Err("数据目录与本机密钥目录必须分开，请选择其他数据目录。".into());
    }
    Ok(())
}

pub(crate) fn resolved_path(path: &Path) -> Result<PathBuf, String> {
    let mut existing = path;
    let mut missing = Vec::new();
    let mut resolved = loop {
        match fs::canonicalize(existing) {
            Ok(path) => break path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(existing.file_name().ok_or("本机密钥路径无效。")?);
                existing = existing.parent().ok_or("本机密钥路径无效。")?;
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    for component in missing.into_iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}

pub(crate) fn create(root: &Path, key: &[u8; 32]) -> Result<String, String> {
    ensure_directory(root)?;
    let id = uuid::Uuid::new_v4().to_string();
    let destination = key_path(root, &id)?;
    let mut temporary = tempfile::NamedTempFile::new_in(root).map_err(|error| error.to_string())?;
    temporary
        .write_all(key)
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    temporary
        .persist_noclobber(&destination)
        .map_err(|error| format!("无法保存本机密钥：{}", error.error))?;
    #[cfg(unix)]
    if let Err(error) = fs::File::open(root).and_then(|file| file.sync_all()) {
        return Err(match fs::remove_file(&destination) {
            Ok(()) => error.to_string(),
            Err(cleanup) => format!("{error}；未提交的本机密钥无法清理：{cleanup}"),
        });
    }
    Ok(id)
}

pub(crate) fn remove(root: &Path, id: &str) -> Result<(), String> {
    check_private_directory(root)?;
    fs::remove_file(key_path(root, id)?).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    fs::File::open(root)
        .and_then(|file| file.sync_all())
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) fn read(root: &Path, id: &str) -> Result<Zeroizing<[u8; 32]>, String> {
    check_private_directory(root.parent().ok_or("本机密钥目录没有父路径。")?)?;
    check_private_directory(root)?;
    let path = key_path(root, id)?;
    if !fs::symlink_metadata(&path)
        .map_err(|error| format!("本机密钥不可用，原加密数据不会被覆盖：{error}"))?
        .file_type()
        .is_file()
    {
        return Err("本机密钥必须是普通文件，不能是符号链接。".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options
        .open(path)
        .map_err(|error| format!("无法读取本机密钥：{error}"))?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.file_type().is_file() || metadata.len() != 32 {
        return Err("本机密钥格式损坏，原加密数据不会被覆盖。".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.nlink() != 1
        {
            return Err("本机密钥只允许当前系统用户访问（0600），且不能是硬链接。".into());
        }
    }
    let mut key = Zeroizing::new([0_u8; 32]);
    file.read_exact(key.as_mut())
        .map_err(|error| error.to_string())?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_keys_are_random_private_and_separate_from_business_data() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("security/device-keys");
        let first = crate::crypto::random_key();
        let second = crate::crypto::random_key();
        let first_id = create(&root, &first).unwrap();
        let second_id = create(&root, &second).unwrap();
        assert_ne!(first_id, second_id);
        assert_ne!(first.as_ref(), second.as_ref());
        assert_eq!(read(&root, &first_id).unwrap().as_ref(), first.as_ref());
        assert_eq!(read(&root, &second_id).unwrap().as_ref(), second.as_ref());
        assert!(validate_data_directory(&root, &temporary.path().join("data")).is_ok());
        for data in [
            root.clone(),
            root.join("child"),
            temporary.path().to_path_buf(),
        ] {
            assert!(validate_data_directory(&root, &data).is_err());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&root).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(key_path(&root, &first_id).unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn missing_damaged_or_redirected_keys_are_never_replaced() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("security/device-keys");
        let id = create(&root, &crate::crypto::random_key()).unwrap();
        let path = key_path(&root, &id).unwrap();
        assert!(read(&root, "../secret").is_err());
        for bytes in [vec![1; 31], vec![1; 33], Vec::new()] {
            fs::write(&path, &bytes).unwrap();
            assert!(read(&root, &id).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        fs::remove_file(&path).unwrap();
        assert!(read(&root, &id).is_err());
        assert!(!path.exists());
        #[cfg(unix)]
        {
            let outside = temporary.path().join("outside");
            fs::write(&outside, [9; 32]).unwrap();
            std::os::unix::fs::symlink(&outside, &path).unwrap();
            assert!(read(&root, &id).is_err());
            assert_eq!(fs::read(outside).unwrap(), [9; 32]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn shared_permissions_and_linked_roots_do_not_expose_device_keys() {
        use std::os::unix::fs::PermissionsExt;
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("security/device-keys");
        let key = crate::crypto::random_key();
        let id = create(&root, &key).unwrap();
        let path = key_path(&root, &id).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read(&root, &id).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(read(&root, &id).is_err());
        assert!(create(&root, &key).is_err());

        let linked = temporary.path().join("linked-security");
        let outside = temporary.path().join("outside");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, &linked).unwrap();
        assert!(create(&linked.join("device-keys"), &key).is_err());
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let moved = temporary.path().join("moved");
        fs::rename(&root, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &root).unwrap();
        assert!(read(&root, &id).is_err());
        assert!(create(&root, &key).is_err());
    }
}
