use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[cfg(all(target_os = "windows", feature = "single-file", not(debug_assertions)))]
mod assets {
    include!(concat!(env!("OUT_DIR"), "/ssh_embedded.rs"));
}

#[cfg(all(target_os = "windows", feature = "single-file", not(debug_assertions)))]
pub(super) fn initialize(local: &Path) -> Result<PathBuf, String> {
    // The packaging check reads this provenance marker, including in LTO builds.
    std::hint::black_box(assets::MARKER);
    materialize(local, assets::MANIFEST, assets::FILES)
}

fn plain(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !metadata.file_type().is_symlink()
}

fn check_directory(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("内置 SSH 缓存目录不可用：{}：{error}", path.display()))?;
    if !plain(&metadata) || !metadata.is_dir() {
        return Err(format!("内置 SSH 缓存必须是普通目录：{}", path.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 || metadata.uid() != unsafe { libc::geteuid() } {
            return Err("内置 SSH 缓存目录只允许当前系统用户访问（0700）。".into());
        }
    }
    Ok(())
}

fn create_directory(path: &Path) -> Result<(), String> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder
        .create(path)
        .map_err(|error| format!("无法建立内置 SSH 缓存目录：{error}"))?;
    check_directory(path)
}

fn verify(directory: &Path, files: &[(&str, &[u8])]) -> Result<(), String> {
    check_directory(directory)?;
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if !files.iter().any(|(name, _)| entry.file_name() == *name) {
            return Err(format!(
                "内置 SSH 缓存包含额外文件，不会修改缓存：{}",
                entry.path().display()
            ));
        }
    }
    let mut buffer = [0; 64 * 1024];
    for (name, expected) in files {
        let path = directory.join(name);
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let mut file = options
            .open(&path)
            .map_err(|error| format!("内置 SSH 缓存文件不可用：{name}：{error}"))?;
        let metadata = file.metadata().map_err(|error| error.to_string())?;
        if !plain(&metadata) || !metadata.is_file() {
            return Err(format!("内置 SSH 缓存组件必须是普通文件：{name}"));
        }
        if metadata.len() != expected.len() as u64 {
            return Err(format!("内置 SSH 缓存组件损坏，不会覆盖：{name}"));
        }
        for expected in expected.chunks(buffer.len()) {
            file.read_exact(&mut buffer[..expected.len()])
                .map_err(|error| format!("无法校验内置 SSH 缓存：{name}：{error}"))?;
            if buffer[..expected.len()] != *expected {
                return Err(format!("内置 SSH 缓存组件损坏，不会覆盖：{name}"));
            }
        }
        if file
            .read(&mut buffer[..1])
            .map_err(|error| error.to_string())?
            != 0
        {
            return Err(format!("内置 SSH 缓存组件在校验期间改变：{name}"));
        }
    }
    Ok(())
}

fn cleanup_failed_preparation(staging: tempfile::TempDir, error: String) -> String {
    match staging.close() {
        Ok(()) => error,
        Err(cleanup) => format!("{error}；无法清理未提交的内置 SSH 缓存：{cleanup}"),
    }
}

fn materialize(local: &Path, manifest: &[u8], files: &[(&str, &[u8])]) -> Result<PathBuf, String> {
    fs::create_dir_all(local).map_err(|error| error.to_string())?;
    let root = local.join("ssh-runtime");
    match fs::symlink_metadata(&root) {
        Ok(_) => check_directory(&root)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => create_directory(&root)?,
        Err(error) => return Err(error.to_string()),
    }
    let directory = root.join(format!("{:x}", Sha256::digest(manifest)));
    match fs::symlink_metadata(&directory) {
        Ok(_) => {
            verify(&directory, files)?;
            return Ok(directory);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    let mut preparation = tempfile::Builder::new();
    preparation.prefix(".prepare-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        preparation.permissions(fs::Permissions::from_mode(0o700));
    }
    let staging = preparation
        .tempdir_in(&root)
        .map_err(|error| format!("无法准备内置 SSH 缓存：{error}"))?;
    let result = (|| {
        for (name, bytes) in files {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(staging.path().join(name))
                .map_err(|error| format!("无法准备内置 SSH 组件：{name}：{error}"))?;
            file.write_all(bytes)
                .and_then(|()| file.sync_all())
                .map_err(|error| format!("无法写入内置 SSH 组件：{name}：{error}"))?;
        }
        verify(staging.path(), files)?;
        fs::rename(staging.path(), &directory)
            .map_err(|error| format!("无法提交内置 SSH 缓存：{error}"))
    })();
    if let Err(error) = result {
        return Err(cleanup_failed_preparation(staging, error));
    }
    let _ = staging.keep();
    Ok(directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &[u8] = br#"{"schemaVersion":1,"platform":"win32","arch":"x64"}"#;
    const FILES: &[(&str, &[u8])] = &[
        ("runtime.json", MANIFEST),
        ("ssh.exe", b"SSH client fixture"),
        ("scp.exe", b"SCP client fixture"),
        ("sftp.exe", b"SFTP client fixture"),
        ("ssh-keygen.exe", b"Keygen fixture"),
        ("libcrypto.dll", b"Crypto dependency fixture"),
        ("LICENSE.txt", b"Upstream license fixture"),
    ];

    #[test]
    fn cold_cache_is_complete_and_hot_cache_reuses_files_without_writes() {
        let root = tempfile::tempdir().unwrap();
        let local = root.path().join("Termfaro 用户 app files");
        fs::create_dir(&local).unwrap();
        fs::write(local.join("business.tto"), b"untouched ciphertext").unwrap();
        let large = vec![0x4b; 128 * 1024 + 13];
        let mut files = FILES.to_vec();
        files[1] = ("ssh.exe", &large);
        let directory = materialize(&local, MANIFEST, &files).unwrap();
        let old_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
        for (name, expected) in &files {
            assert_eq!(fs::read(directory.join(name)).unwrap(), *expected);
            fs::OpenOptions::new()
                .write(true)
                .open(directory.join(name))
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(old_time))
                .unwrap();
        }
        assert_eq!(materialize(&local, MANIFEST, &files).unwrap(), directory);
        for (name, _) in files {
            assert_eq!(
                fs::metadata(directory.join(name))
                    .unwrap()
                    .modified()
                    .unwrap(),
                old_time
            );
        }
        assert_eq!(fs::read_dir(local.join("ssh-runtime")).unwrap().count(), 1);
        assert_eq!(
            fs::read(local.join("business.tto")).unwrap(),
            b"untouched ciphertext"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(directory.join("ssh.exe"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn damaged_missing_nonregular_or_extra_files_are_not_repaired() {
        for defect in ["changed", "missing", "directory", "extra"] {
            let local = tempfile::tempdir().unwrap();
            let directory = materialize(local.path(), MANIFEST, FILES).unwrap();
            let file = directory.join("ssh.exe");
            match defect {
                "changed" => fs::write(&file, b"SSH client changed").unwrap(),
                "missing" => fs::remove_file(&file).unwrap(),
                "directory" => {
                    fs::remove_file(&file).unwrap();
                    fs::create_dir(&file).unwrap();
                }
                "extra" => fs::write(directory.join("unexpected.dll"), b"preserve").unwrap(),
                _ => unreachable!(),
            }
            assert!(
                materialize(local.path(), MANIFEST, FILES).is_err(),
                "{defect}"
            );
            match defect {
                "changed" => assert_eq!(fs::read(&file).unwrap(), b"SSH client changed"),
                "missing" => assert!(!file.exists()),
                "directory" => assert!(file.is_dir()),
                "extra" => assert_eq!(
                    fs::read(directory.join("unexpected.dll")).unwrap(),
                    b"preserve"
                ),
                _ => unreachable!(),
            }
            assert_eq!(fs::read(directory.join("runtime.json")).unwrap(), MANIFEST);
            assert_eq!(
                fs::read_dir(local.path().join("ssh-runtime"))
                    .unwrap()
                    .count(),
                1
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_cache_files_and_version_directories_are_rejected() {
        for directory_link in [false, true] {
            let local = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            let directory = materialize(local.path(), MANIFEST, FILES).unwrap();
            if directory_link {
                fs::remove_dir_all(&directory).unwrap();
                std::os::unix::fs::symlink(outside.path(), &directory).unwrap();
            } else {
                let expected = FILES[1].1;
                let source = outside.path().join("ssh.exe");
                fs::write(&source, expected).unwrap();
                fs::remove_file(directory.join("ssh.exe")).unwrap();
                std::os::unix::fs::symlink(&source, directory.join("ssh.exe")).unwrap();
            }
            assert!(materialize(local.path(), MANIFEST, FILES).is_err());
            assert!(fs::symlink_metadata(if directory_link {
                directory
            } else {
                directory.join("ssh.exe")
            })
            .unwrap()
            .file_type()
            .is_symlink());
        }
    }

    #[test]
    fn a_new_manifest_uses_another_version_without_removing_the_old_runtime() {
        let local = tempfile::tempdir().unwrap();
        let first = materialize(local.path(), MANIFEST, FILES).unwrap();
        let other_manifest =
            br#"{"schemaVersion":1,"platform":"win32","arch":"x64","openssh":"next"}"#;
        let mut other_files = FILES.to_vec();
        other_files[0] = ("runtime.json", other_manifest);
        let second = materialize(local.path(), other_manifest, &other_files).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(first.join("runtime.json")).unwrap(), MANIFEST);
        assert_eq!(
            fs::read(second.join("runtime.json")).unwrap(),
            other_manifest
        );
        assert_eq!(materialize(local.path(), MANIFEST, FILES).unwrap(), first);
    }

    #[test]
    fn a_write_failure_removes_only_its_uncommitted_stage() {
        let local = tempfile::tempdir().unwrap();
        let files: &[(&str, &[u8])] = &[
            ("runtime.json", MANIFEST),
            ("ssh.exe", b"partial preparation"),
            ("ssh.exe/scp.exe", b"cannot write below a regular file"),
        ];
        assert!(materialize(local.path(), MANIFEST, files).is_err());
        assert_eq!(
            fs::read_dir(local.path().join("ssh-runtime"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn cleanup_failure_retains_the_original_error_and_unexpected_replacement() {
        let local = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(local.path()).unwrap();
        let path = staging.path().to_path_buf();
        fs::remove_dir(&path).unwrap();
        fs::write(&path, b"unexpected replacement").unwrap();
        let original = fs::write(path.join("ssh.exe"), b"data")
            .unwrap_err()
            .to_string();
        let error = cleanup_failed_preparation(staging, original.clone());
        assert!(error.contains(&original));
        assert!(error.contains("无法清理"));
        assert_eq!(fs::read(path).unwrap(), b"unexpected replacement");
    }
}
