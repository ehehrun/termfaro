use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tauri::Manager;

const LEGACY_DIRECTORY: &str = "app.termato.desktop";
const DIRECTORY: &str = "termfaro.kodify.vip";
const JOURNAL: &str = ".termfaro-package-migration-v1.json";
const COMPLETE: &str = ".package-identity-v1";
const COMPLETE_BYTES: &[u8] = b"termfaro.kodify.vip\n";
const JOURNAL_LIMIT: usize = 65536;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectoryMove {
    source: PathBuf,
    destination: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u8,
    moves: Vec<DirectoryMove>,
}

struct Migration {
    data: PathBuf,
    journal_path: PathBuf,
    journal: Journal,
    published: bool,
    committed: bool,
}

fn is_directory(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(true),
        Ok(_) => Err(format!(
            "应用迁移路径必须是普通文件夹，不能是符号链接：{}",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("无法检查应用迁移路径 {}：{error}", path.display())),
    }
}

fn read_file(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => {
            crate::storage::read_limited(path, limit).map(Some)
        }
        Ok(_) => Err(format!(
            "应用迁移记录必须是普通文件，不能是符号链接：{}",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn sync_directory(directory: &Path) -> Result<(), String> {
    #[cfg(unix)]
    fs::File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("无法同步应用迁移目录 {}：{error}", directory.display()))?;
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("应用迁移记录没有父目录。")?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|error| format!("无法保存应用迁移记录：{error}"))?;
    temporary
        .persist_noclobber(path)
        .map_err(|error| format!("应用迁移记录已有冲突或无法保存：{}", error.error))?;
    sync_directory(parent)
}

fn candidates(data_base: &Path, local_base: &Path) -> Vec<DirectoryMove> {
    let data = DirectoryMove {
        source: data_base.join(LEGACY_DIRECTORY),
        destination: data_base.join(DIRECTORY),
    };
    let local = DirectoryMove {
        source: local_base.join(LEGACY_DIRECTORY),
        destination: local_base.join(DIRECTORY),
    };
    let security = DirectoryMove {
        source: local_base.join(format!("{LEGACY_DIRECTORY}.security")),
        destination: local_base.join(format!("{DIRECTORY}.security")),
    };
    let mut moves = vec![data];
    if local != moves[0] {
        moves.push(local);
    }
    moves.push(security);
    moves
}

fn validate_journal(journal: &Journal, expected: &[DirectoryMove]) -> Result<(), String> {
    if journal.version != 1 || journal.moves.is_empty() || journal.moves.len() > expected.len() {
        return Err("应用迁移记录的版本或目录数量无效，原数据未改变。".into());
    }
    for (index, movement) in journal.moves.iter().enumerate() {
        if !expected.contains(movement) || journal.moves[..index].contains(movement) {
            return Err("应用迁移记录包含未知或重复目录，原数据未改变。".into());
        }
    }
    Ok(())
}

fn prepare(data_base: &Path, local_base: &Path) -> Result<Option<Migration>, String> {
    let data = data_base.join(DIRECTORY);
    let journal_path = local_base.join(JOURNAL);
    let expected = candidates(data_base, local_base);
    for movement in &expected {
        is_directory(&movement.destination)?;
    }
    let journal_bytes = read_file(&journal_path, JOURNAL_LIMIT)?;
    let marker = read_file(&data.join(COMPLETE), COMPLETE_BYTES.len())?;
    let committed = match marker {
        Some(bytes) if bytes == COMPLETE_BYTES => true,
        Some(_) => return Err("应用包标识迁移完成记录无效，未继续访问数据。".into()),
        None => false,
    };
    let (journal, published) = match journal_bytes {
        Some(bytes) => {
            let journal: Journal = serde_json::from_slice(&bytes)
                .map_err(|error| format!("应用包标识迁移记录损坏，未继续访问数据：{error}"))?;
            validate_journal(&journal, &expected)?;
            (journal, true)
        }
        None if committed => return Ok(None),
        None => {
            let mut moves = Vec::new();
            for movement in &expected {
                let source = is_directory(&movement.source)?;
                let destination = is_directory(&movement.destination)?;
                if source && destination {
                    return Err(format!(
                        "新旧应用目录同时存在，不会合并或覆盖：{} / {}",
                        movement.source.display(),
                        movement.destination.display()
                    ));
                }
                if source {
                    moves.push(movement.clone());
                }
            }
            if moves.is_empty() {
                return Ok(None);
            }
            (Journal { version: 1, moves }, false)
        }
    };
    for movement in &journal.moves {
        let source = is_directory(&movement.source)?;
        let destination = is_directory(&movement.destination)?;
        if committed {
            if !destination {
                return Err("已完成应用迁移的目标目录缺失，未继续访问数据。".into());
            }
        } else if source == destination {
            return Err(format!(
                "应用迁移目录状态冲突或目录缺失，不会覆盖或新建替代数据：{} / {}",
                movement.source.display(),
                movement.destination.display()
            ));
        }
    }
    if !committed {
        for movement in &expected {
            if !journal.moves.contains(movement) && is_directory(&movement.source)? {
                return Err("应用迁移期间出现了另一旧目录，未合并或覆盖该目录。".into());
            }
        }
        let locator_root = if is_directory(&expected[0].source)? {
            &expected[0].source
        } else {
            &data
        };
        crate::storage::validate_identity_locator(locator_root)?;
    }
    Ok(Some(Migration {
        data,
        journal_path,
        journal,
        published,
        committed,
    }))
}

#[cfg(unix)]
fn rename_directory(source: &Path, destination: &Path) -> Result<(), String> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source_c =
        CString::new(source.as_os_str().as_bytes()).map_err(|_| "应用迁移路径包含空字符。")?;
    let destination_c =
        CString::new(destination.as_os_str().as_bytes()).map_err(|_| "应用迁移路径包含空字符。")?;
    #[cfg(target_os = "macos")]
    let result =
        unsafe { libc::renamex_np(source_c.as_ptr(), destination_c.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source_c.as_ptr(),
            libc::AT_FDCWD,
            destination_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result != 0 {
        return Err(format!(
            "无法原子迁移应用目录 {} → {}：{}",
            source.display(),
            destination.display(),
            std::io::Error::last_os_error()
        ));
    }
    sync_directory(destination.parent().ok_or("应用迁移目录没有父路径。")?)
}

#[cfg(windows)]
fn rename_directory(source: &Path, destination: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    let source_w: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination_w: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileExW(
            source_w.as_ptr(),
            destination_w.as_ptr(),
            windows_sys::Win32::Storage::FileSystem::MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(format!(
            "无法原子迁移应用目录 {} → {}：{}",
            source.display(),
            destination.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

impl Migration {
    fn finish(self) -> Result<(), String> {
        if !self.committed {
            if !self.published {
                let parent = self
                    .journal_path
                    .parent()
                    .ok_or("应用迁移记录没有父目录。")?;
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                let bytes = serde_json::to_vec(&self.journal).map_err(|error| error.to_string())?;
                if bytes.len() > JOURNAL_LIMIT {
                    return Err("应用迁移记录超过大小限制，原目录未改变。".into());
                }
                write_new(&self.journal_path, &bytes)?;
            }
            for movement in &self.journal.moves {
                if is_directory(&movement.source)? {
                    if is_directory(&movement.destination)? {
                        return Err("应用迁移期间目标目录已出现，未覆盖任一目录。".into());
                    }
                    rename_directory(&movement.source, &movement.destination)?;
                } else if !is_directory(&movement.destination)? {
                    return Err("应用迁移期间目录已移除，未新建替代数据。".into());
                }
            }
            for movement in &self.journal.moves {
                crate::storage::migrate_identity_locator(
                    &self.data,
                    &movement.source,
                    &movement.destination,
                )?;
            }
            if !is_directory(&self.data)? {
                fs::create_dir_all(self.data.parent().ok_or("应用数据目录没有父路径。")?)
                    .map_err(|error| error.to_string())?;
                crate::storage_transaction::private_directory(&self.data)?;
                sync_directory(self.data.parent().ok_or("应用数据目录没有父路径。")?)?;
            }
            write_new(&self.data.join(COMPLETE), COMPLETE_BYTES)?;
        }
        let bytes =
            read_file(&self.journal_path, JOURNAL_LIMIT)?.ok_or("应用迁移记录在完成前已移除。")?;
        let saved: Journal =
            serde_json::from_slice(&bytes).map_err(|_| "应用迁移记录在完成前已改变。")?;
        if saved.version != self.journal.version || saved.moves != self.journal.moves {
            return Err("应用迁移记录在完成前已改变，未移除该记录。".into());
        }
        fs::remove_file(&self.journal_path).map_err(|error| error.to_string())?;
        sync_directory(
            self.journal_path
                .parent()
                .ok_or("应用迁移记录没有父目录。")?,
        )
    }
}

pub(crate) fn migrate(app: &tauri::AppHandle) -> Result<(), String> {
    let paths = app.path();
    let data = paths.data_dir().map_err(|error| error.to_string())?;
    let local = paths.local_data_dir().map_err(|error| error.to_string())?;
    if let Some(migration) = prepare(&data, &local)? {
        if !migration.committed {
            crate::legacy_instance::require_closed()?;
        }
        migration.finish()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(separate: bool) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data-base");
        let local = if separate {
            temporary.path().join("local-base")
        } else {
            data.clone()
        };
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&local).unwrap();
        (temporary, data, local)
    }

    fn seed(data: &Path, local: &Path) -> Vec<u8> {
        let bytes =
            crate::crypto::seal_local("主机原字段与凭据引用".as_bytes(), &[42; 32]).unwrap();
        let old = data.join(LEGACY_DIRECTORY);
        fs::create_dir_all(old.join("data")).unwrap();
        fs::write(
            old.join("data").join(crate::storage_files::WORKSPACE),
            &bytes,
        )
        .unwrap();
        fs::write(
            old.join("data-directory.json"),
            serde_json::to_vec(&serde_json::json!({
                "directory": old.join("data"), "legacyDirectory": old,
            }))
            .unwrap(),
        )
        .unwrap();
        let old_local = local.join(LEGACY_DIRECTORY);
        fs::create_dir_all(old_local.join("font-assets")).unwrap();
        fs::write(
            old_local.join("font-assets/sample.ttf"),
            b"original font bytes",
        )
        .unwrap();
        let security = local.join(format!("{LEGACY_DIRECTORY}.security"));
        fs::create_dir_all(security.join("device-keys")).unwrap();
        fs::write(security.join("device-keys/original.key"), [42; 32]).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&security, fs::Permissions::from_mode(0o700)).unwrap();
            fs::set_permissions(
                security.join("device-keys/original.key"),
                fs::Permissions::from_mode(0o600),
            )
            .unwrap();
        }
        bytes
    }

    fn publish(migration: &Migration) {
        write_new(
            &migration.journal_path,
            &serde_json::to_vec(&migration.journal).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn migrates_shared_and_separate_os_roots_without_changing_ciphertexts_or_device_keys() {
        for separate in [false, true] {
            let (_temporary, data, local) = roots(separate);
            let ciphertext = seed(&data, &local);
            let migration = prepare(&data, &local).unwrap().unwrap();
            assert_eq!(migration.journal.moves.len(), if separate { 3 } else { 2 });
            migration.finish().unwrap();
            let current = data.join(DIRECTORY);
            let saved =
                fs::read(current.join("data").join(crate::storage_files::WORKSPACE)).unwrap();
            assert_eq!(saved, ciphertext);
            assert_eq!(
                crate::crypto::open_local(&saved, &[42; 32])
                    .unwrap()
                    .as_slice(),
                "主机原字段与凭据引用".as_bytes()
            );
            assert_eq!(
                fs::read(
                    local
                        .join(format!("{DIRECTORY}.security"))
                        .join("device-keys/original.key")
                )
                .unwrap(),
                [42; 32]
            );
            assert_eq!(
                fs::read(local.join(DIRECTORY).join("font-assets/sample.ttf")).unwrap(),
                b"original font bytes"
            );
            let locator: serde_json::Value =
                serde_json::from_slice(&fs::read(current.join("data-directory.json")).unwrap())
                    .unwrap();
            assert_eq!(
                locator["directory"],
                serde_json::to_value(current.join("data")).unwrap()
            );
            assert_eq!(
                locator["legacyDirectory"],
                serde_json::to_value(&current).unwrap()
            );
            assert_eq!(fs::read(current.join(COMPLETE)).unwrap(), COMPLETE_BYTES);
            assert!(!data.join(LEGACY_DIRECTORY).exists());
            assert!(!local.join(JOURNAL).exists());
            assert!(prepare(&data, &local).unwrap().is_none());
        }
    }

    #[test]
    fn custom_locator_paths_and_external_files_remain_verbatim() {
        let (temporary, data, local) = roots(true);
        seed(&data, &local);
        let external = temporary.path().join("external user storage");
        fs::create_dir(&external).unwrap();
        fs::write(external.join("user-data.tto"), b"external encrypted bytes").unwrap();
        let bytes = format!(
            "{{ \"directory\": {}, \"legacyDirectory\": {} }}\n",
            serde_json::to_string(&external).unwrap(),
            serde_json::to_string(&external).unwrap()
        );
        fs::write(
            data.join(LEGACY_DIRECTORY).join("data-directory.json"),
            &bytes,
        )
        .unwrap();
        prepare(&data, &local).unwrap().unwrap().finish().unwrap();
        assert_eq!(
            fs::read(data.join(DIRECTORY).join("data-directory.json")).unwrap(),
            bytes.as_bytes()
        );
        assert_eq!(
            fs::read(external.join("user-data.tto")).unwrap(),
            b"external encrypted bytes"
        );
    }

    #[test]
    fn resumes_after_each_directory_move_and_after_a_partial_locator_rewrite() {
        for moved in 0..=3 {
            let (_temporary, data, local) = roots(true);
            seed(&data, &local);
            let migration = prepare(&data, &local).unwrap().unwrap();
            publish(&migration);
            for movement in migration.journal.moves.iter().take(moved) {
                rename_directory(&movement.source, &movement.destination).unwrap();
            }
            if moved == 3 {
                let first = &migration.journal.moves[0];
                crate::storage::migrate_identity_locator(
                    &migration.data,
                    &first.source,
                    &first.destination,
                )
                .unwrap();
            }
            prepare(&data, &local).unwrap().unwrap().finish().unwrap();
            assert!(!local.join(JOURNAL).exists());
            assert_eq!(
                fs::read(
                    local
                        .join(format!("{DIRECTORY}.security"))
                        .join("device-keys/original.key")
                )
                .unwrap(),
                [42; 32]
            );
            assert!(prepare(&data, &local).unwrap().is_none());
        }
    }

    #[test]
    fn preflights_all_conflicts_and_invalid_locators_before_the_first_move() {
        for invalid_locator in [false, true] {
            let (_temporary, data, local) = roots(true);
            let ciphertext = seed(&data, &local);
            if invalid_locator {
                fs::write(
                    data.join(LEGACY_DIRECTORY).join("data-directory.json"),
                    b"invalid",
                )
                .unwrap();
            } else {
                fs::create_dir_all(local.join(DIRECTORY)).unwrap();
                fs::write(
                    local.join(DIRECTORY).join("independent"),
                    b"keep canonical data",
                )
                .unwrap();
            }
            assert!(prepare(&data, &local).is_err());
            assert_eq!(
                fs::read(
                    data.join(LEGACY_DIRECTORY)
                        .join("data")
                        .join(crate::storage_files::WORKSPACE)
                )
                .unwrap(),
                ciphertext
            );
            assert!(!data.join(DIRECTORY).exists());
            assert!(!local.join(JOURNAL).exists());
            assert!(local.join(format!("{LEGACY_DIRECTORY}.security")).exists());
        }
    }

    #[test]
    fn interrupted_migration_never_replaces_a_missing_moved_directory_with_an_empty_store() {
        let (_temporary, data, local) = roots(true);
        seed(&data, &local);
        let migration = prepare(&data, &local).unwrap().unwrap();
        publish(&migration);
        let original = &migration.journal.moves[0];
        let retained = data.join("user retained original");
        fs::rename(&original.source, &retained).unwrap();
        assert!(prepare(&data, &local).is_err());
        assert!(!original.destination.exists());
        assert!(local.join(JOURNAL).exists());
        assert!(retained
            .join("data")
            .join(crate::storage_files::WORKSPACE)
            .exists());
    }

    #[test]
    fn completion_marker_prevents_reimporting_a_later_old_namespace() {
        let (_temporary, data, local) = roots(false);
        let ciphertext = seed(&data, &local);
        prepare(&data, &local).unwrap().unwrap().finish().unwrap();
        fs::create_dir(data.join(LEGACY_DIRECTORY)).unwrap();
        fs::write(
            data.join(LEGACY_DIRECTORY).join("later data"),
            b"keep separate",
        )
        .unwrap();
        assert!(prepare(&data, &local).unwrap().is_none());
        assert_eq!(
            fs::read(
                data.join(DIRECTORY)
                    .join("data")
                    .join(crate::storage_files::WORKSPACE)
            )
            .unwrap(),
            ciphertext
        );
        assert_eq!(
            fs::read(data.join(LEGACY_DIRECTORY).join("later data")).unwrap(),
            b"keep separate"
        );
    }

    #[test]
    fn committed_marker_allows_only_journal_cleanup_after_an_interrupted_completion() {
        let (_temporary, data, local) = roots(false);
        seed(&data, &local);
        let migration = prepare(&data, &local).unwrap().unwrap();
        let journal_bytes = serde_json::to_vec(&migration.journal).unwrap();
        migration.finish().unwrap();
        write_new(&local.join(JOURNAL), &journal_bytes).unwrap();
        fs::create_dir(data.join(LEGACY_DIRECTORY)).unwrap();
        let resumed = prepare(&data, &local).unwrap().unwrap();
        assert!(resumed.committed);
        resumed.finish().unwrap();
        assert!(!local.join(JOURNAL).exists());
        assert!(data.join(LEGACY_DIRECTORY).exists());
    }

    #[test]
    fn malformed_or_foreign_journals_cannot_move_any_user_directory() {
        for foreign in [false, true] {
            let (_temporary, data, local) = roots(false);
            seed(&data, &local);
            let bytes = if foreign {
                serde_json::to_vec(&Journal {
                    version: 1,
                    moves: vec![DirectoryMove {
                        source: data.join("unrelated"),
                        destination: data.join("other"),
                    }],
                })
                .unwrap()
            } else {
                b"not a migration".to_vec()
            };
            fs::write(local.join(JOURNAL), &bytes).unwrap();
            assert!(prepare(&data, &local).is_err());
            assert!(data.join(LEGACY_DIRECTORY).exists());
            assert!(!data.join(DIRECTORY).exists());
            assert_eq!(fs::read(local.join(JOURNAL)).unwrap(), bytes);
        }
    }

    #[test]
    #[cfg(unix)]
    fn symlinked_sources_destinations_and_completion_records_are_rejected() {
        use std::os::unix::fs::symlink;
        for kind in ["source", "destination", "marker"] {
            let (temporary, data, local) = roots(false);
            let external = temporary.path().join("outside");
            fs::create_dir(&external).unwrap();
            match kind {
                "source" => symlink(&external, data.join(LEGACY_DIRECTORY)).unwrap(),
                "destination" => {
                    seed(&data, &local);
                    symlink(&external, data.join(DIRECTORY)).unwrap();
                }
                _ => {
                    fs::create_dir(data.join(DIRECTORY)).unwrap();
                    fs::write(external.join("marker"), COMPLETE_BYTES).unwrap();
                    symlink(external.join("marker"), data.join(DIRECTORY).join(COMPLETE)).unwrap();
                }
            }
            assert!(prepare(&data, &local).is_err());
            assert!(!local.join(JOURNAL).exists());
        }
    }
}
