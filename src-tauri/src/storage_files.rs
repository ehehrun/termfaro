use crate::{crypto, storage};
use std::{fs, io::Write, path::Path};

pub(crate) const WORKSPACE: &str = "a15b20ae-fd03-4171-b4f6-5f5a358fbb2c.tto";
pub(crate) const CREDENTIALS: &str = "3c5c1213-0219-4a85-a156-f21bcc7426f4.tto";
pub(crate) const VAULT: &str = "66217d60-22b1-404f-bc64-8db4fb7bb13e.tto";
pub(crate) const PREFERENCES: &str = "67e8b219-3eae-4720-a2f3-34aee8ec00e1.tto";
pub(crate) const CONNECTION_LOGS: &str = "74c4abb4-850c-49bf-8aa1-502c429d1789.tto";
pub(crate) const HEALTH_SCAN_HISTORY: &str = "ce481c09-9c87-4a0e-82bb-09295556b0c6.tto";
pub(crate) const ALL: [&str; 6] = [
    WORKSPACE,
    CREDENTIALS,
    VAULT,
    PREFERENCES,
    CONNECTION_LOGS,
    HEALTH_SCAN_HISTORY,
];
pub(crate) const LEGACY_ALL: [&str; 4] = [
    "workspace.enc",
    "credentials.enc",
    "vault.enc",
    "preferences.enc",
];

fn regular_file(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.file_type().is_file() {
                return Err(format!("数据文件必须是普通文件：{}", path.display()));
            }
            if metadata.len() > crypto::MAX_ARCHIVE_BYTES as u64 {
                return Err(format!("数据文件超过 12 MiB 限制：{}", path.display()));
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

fn read_if_present(path: &Path) -> Result<Option<Vec<u8>>, String> {
    if regular_file(path)? {
        storage::read_limited(path, crypto::MAX_ARCHIVE_BYTES).map(Some)
    } else {
        Ok(None)
    }
}

fn sync_directory(directory: &Path) -> Result<(), String> {
    #[cfg(unix)]
    fs::File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("无法同步数据目录：{error}"))?;
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let directory = path.parent().ok_or("数据文件没有父目录。")?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|error| format!("无法写入新数据文件：{error}"))?;
    temporary
        .persist_noclobber(path)
        .map_err(|error| format!("无法保存新数据文件：{}", error.error))?;
    sync_directory(directory)
}

pub(crate) fn migrate(directory: &Path) -> Result<(), String> {
    let mut has_legacy = false;
    for name in LEGACY_ALL {
        has_legacy |= regular_file(&directory.join(name))?;
    }
    if !has_legacy {
        return Ok(());
    }

    // Check every pair before the first write, so a later conflict cannot partially rename a store.
    for (legacy, current) in LEGACY_ALL.into_iter().zip(ALL) {
        let old = read_if_present(&directory.join(legacy))?;
        let new = read_if_present(&directory.join(current))?;
        if let (Some(old), Some(new)) = (old, new) {
            if old != new {
                return Err(format!("新旧数据文件内容冲突，原文件未改变：{legacy}"));
            }
        }
    }

    for (legacy, current) in LEGACY_ALL.into_iter().zip(ALL) {
        let source = directory.join(legacy);
        let destination = directory.join(current);
        let Some(bytes) = read_if_present(&source)? else {
            continue;
        };
        match read_if_present(&destination)? {
            Some(existing) if existing != bytes => {
                return Err(format!("新旧数据文件内容冲突，旧文件仍保留：{legacy}"));
            }
            Some(_) => sync_directory(directory)?,
            None => write_new(&destination, &bytes)?,
        }
        // Deleting an older path is authorized only while both paths still hold these exact bytes.
        if read_if_present(&source)?.as_deref() != Some(bytes.as_slice())
            || read_if_present(&destination)?.as_deref() != Some(bytes.as_slice())
        {
            return Err(format!("迁移期间数据文件已变化，旧文件未移除：{legacy}"));
        }
        fs::remove_file(&source)
            .map_err(|error| format!("无法移除旧数据文件 {legacy}，可重试迁移：{error}"))?;
        sync_directory(directory)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ciphertexts(directory: &Path) -> Vec<Vec<u8>> {
        let key = crypto::random_key();
        LEGACY_ALL
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let plaintext = format!("{{\"original\":\"文件 # {index} 原文\"}}");
                let bytes = crypto::seal_local(plaintext.as_bytes(), &key).unwrap();
                fs::write(directory.join(name), &bytes).unwrap();
                assert_eq!(
                    crypto::open_local(&bytes, &key).unwrap().as_slice(),
                    plaintext.as_bytes()
                );
                bytes
            })
            .collect()
    }

    #[test]
    fn migrates_all_ciphertexts_verbatim_and_repeated_calls_do_not_rewrite_them() {
        let directory = tempfile::tempdir().unwrap();
        let originals = ciphertexts(directory.path());
        migrate(directory.path()).unwrap();
        for ((legacy, current), original) in LEGACY_ALL.into_iter().zip(ALL).zip(&originals) {
            assert!(!directory.path().join(legacy).exists());
            assert_eq!(fs::read(directory.path().join(current)).unwrap(), *original);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(directory.path().join(current))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o600
                );
            }
        }
        migrate(directory.path()).unwrap();
        for (current, original) in ALL.into_iter().zip(originals) {
            assert_eq!(fs::read(directory.path().join(current)).unwrap(), original);
        }
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 4);
    }

    #[test]
    fn empty_directories_and_missing_categories_never_create_placeholder_files() {
        let directory = tempfile::tempdir().unwrap();
        migrate(directory.path()).unwrap();
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
        fs::write(
            directory.path().join(LEGACY_ALL[2]),
            b"opaque original ciphertext",
        )
        .unwrap();
        migrate(directory.path()).unwrap();
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        assert_eq!(
            fs::read(directory.path().join(VAULT)).unwrap(),
            b"opaque original ciphertext"
        );
        assert!(migrate(&directory.path().join("not-created")).is_ok());
        assert!(!directory.path().join("not-created").exists());
    }

    #[test]
    fn interrupted_migration_resumes_from_new_only_and_identical_dual_names() {
        let directory = tempfile::tempdir().unwrap();
        let originals = ciphertexts(directory.path());
        fs::rename(
            directory.path().join(LEGACY_ALL[0]),
            directory.path().join(ALL[0]),
        )
        .unwrap();
        fs::write(directory.path().join(ALL[1]), &originals[1]).unwrap();
        migrate(directory.path()).unwrap();
        for ((legacy, current), original) in LEGACY_ALL.into_iter().zip(ALL).zip(originals) {
            assert!(!directory.path().join(legacy).exists());
            assert_eq!(fs::read(directory.path().join(current)).unwrap(), original);
        }
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 4);
    }

    #[test]
    fn a_conflict_in_the_last_pair_stops_before_any_write() {
        let directory = tempfile::tempdir().unwrap();
        let originals = ciphertexts(directory.path());
        fs::write(
            directory.path().join(PREFERENCES),
            b"different valid-looking destination",
        )
        .unwrap();
        assert!(migrate(directory.path()).unwrap_err().contains("冲突"));
        for (legacy, original) in LEGACY_ALL.into_iter().zip(originals) {
            assert_eq!(fs::read(directory.path().join(legacy)).unwrap(), original);
        }
        for current in &ALL[..3] {
            assert!(!directory.path().join(current).exists());
        }
        assert_eq!(
            fs::read(directory.path().join(PREFERENCES)).unwrap(),
            b"different valid-looking destination"
        );
    }

    #[test]
    fn destination_collision_does_not_overwrite_or_leave_a_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join(WORKSPACE);
        fs::write(&target, b"concurrently-created destination").unwrap();
        assert!(write_new(&target, b"old ciphertext").is_err());
        assert_eq!(
            fs::read(target).unwrap(),
            b"concurrently-created destination"
        );
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn oversized_source_or_destination_fails_the_whole_preflight() {
        for name in [LEGACY_ALL[3], PREFERENCES] {
            let directory = tempfile::tempdir().unwrap();
            fs::write(directory.path().join(LEGACY_ALL[0]), b"original source").unwrap();
            fs::File::create(directory.path().join(name))
                .unwrap()
                .set_len(crypto::MAX_ARCHIVE_BYTES as u64 + 1)
                .unwrap();
            assert!(migrate(directory.path()).unwrap_err().contains("12 MiB"));
            assert_eq!(
                fs::read(directory.path().join(LEGACY_ALL[0])).unwrap(),
                b"original source"
            );
            assert!(!directory.path().join(WORKSPACE).exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_and_fifo_are_rejected_before_any_file_is_moved() {
        use std::{
            ffi::CString,
            os::unix::{ffi::OsStrExt, fs::symlink},
        };
        for (name, fifo) in [
            (LEGACY_ALL[3], false),
            (PREFERENCES, false),
            (LEGACY_ALL[3], true),
        ] {
            let directory = tempfile::tempdir().unwrap();
            fs::write(directory.path().join(LEGACY_ALL[0]), b"original source").unwrap();
            let path = directory.path().join(name);
            if fifo {
                let path = CString::new(path.as_os_str().as_bytes()).unwrap();
                assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            } else {
                symlink("missing-target", &path).unwrap();
            }
            assert!(migrate(directory.path()).unwrap_err().contains("普通文件"));
            assert!(!directory.path().join(WORKSPACE).exists());
            assert_eq!(
                fs::read(directory.path().join(LEGACY_ALL[0])).unwrap(),
                b"original source"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn unwritable_directory_keeps_the_old_file_and_can_retry() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join(LEGACY_ALL[0]);
        fs::write(&source, b"original ciphertext").unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let result = migrate(directory.path());
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original ciphertext");
        assert!(!directory.path().join(WORKSPACE).exists());
        migrate(directory.path()).unwrap();
        assert!(!source.exists());
        assert_eq!(
            fs::read(directory.path().join(WORKSPACE)).unwrap(),
            b"original ciphertext"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_unlink_leaves_identical_dual_names_and_retries_without_overwriting() {
        use std::os::fd::AsRawFd;
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join(LEGACY_ALL[0]);
        fs::write(&source, b"original ciphertext").unwrap();
        let file = fs::File::open(&source).unwrap();
        assert_eq!(
            unsafe { libc::fchflags(file.as_raw_fd(), libc::UF_IMMUTABLE) },
            0
        );
        let result = migrate(directory.path());
        assert_eq!(unsafe { libc::fchflags(file.as_raw_fd(), 0) }, 0);
        assert!(result.unwrap_err().contains("无法移除旧数据文件"));
        assert_eq!(fs::read(&source).unwrap(), b"original ciphertext");
        assert_eq!(
            fs::read(directory.path().join(WORKSPACE)).unwrap(),
            b"original ciphertext"
        );
        migrate(directory.path()).unwrap();
        assert!(!source.exists());
        assert_eq!(
            fs::read(directory.path().join(WORKSPACE)).unwrap(),
            b"original ciphertext"
        );
    }
}
