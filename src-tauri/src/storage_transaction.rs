use crate::{storage, storage_files};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, io::ErrorKind, path::Path};

pub(crate) const JOURNAL: &str = ".termfaro-rekey.json";
pub(crate) const PREFIX: &str = ".termfaro-rekey-";
pub(crate) const LEGACY_JOURNAL: &str = ".termato-rekey.json";
pub(crate) const LEGACY_PREFIX: &str = ".termato-rekey-";
const PROTECTION: &str = "storage-protection.json";
const REQUIRED: &str = "storage-protection.required";
const FILES: [&str; 8] = [
    storage_files::WORKSPACE,
    storage_files::CREDENTIALS,
    storage_files::VAULT,
    storage_files::PREFERENCES,
    storage_files::CONNECTION_LOGS,
    storage_files::HEALTH_SCAN_HISTORY,
    REQUIRED,
    PROTECTION,
];
const RECOVERY_FILES: [&str; 12] = [
    storage_files::WORKSPACE,
    storage_files::CREDENTIALS,
    storage_files::VAULT,
    storage_files::PREFERENCES,
    storage_files::CONNECTION_LOGS,
    storage_files::HEALTH_SCAN_HISTORY,
    storage_files::LEGACY_ALL[0],
    storage_files::LEGACY_ALL[1],
    storage_files::LEGACY_ALL[2],
    storage_files::LEGACY_ALL[3],
    REQUIRED,
    PROTECTION,
];
const FILE_LIMIT: usize = 12 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Prepared,
    Committed,
    RolledBack,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Journal {
    version: u32,
    transaction: String,
    phase: Phase,
    old_files: Vec<String>,
    new_files: Vec<String>,
    old_protection: Option<String>,
    new_protection: String,
}

fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

fn regular_file(path: &Path) -> Result<(), String> {
    if !fs::symlink_metadata(path)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_file()
    {
        return Err(format!("事务文件必须是普通文件：{}", path.display()));
    }
    Ok(())
}

fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    regular_file(path)?;
    storage::read_limited(path, limit)
}

fn regular_directory(path: &Path) -> Result<(), String> {
    if !fs::symlink_metadata(path)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_dir()
    {
        return Err(format!("事务目录不能是符号链接：{}", path.display()));
    }
    Ok(())
}

pub(crate) fn private_directory(path: &Path) -> Result<(), String> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path).map_err(|error| error.to_string())
}

fn sync(directory: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        fs::File::open(directory)
            .and_then(|file| file.sync_all())
            .map_err(|error| error.to_string())
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}

fn validate_names(names: &[String], allowed: &[&str]) -> Result<(), String> {
    let mut unique = HashSet::new();
    for name in names {
        if !allowed.contains(&name.as_str()) || !unique.insert(name) {
            return Err("数据保护事务包含未知或重复文件名。".into());
        }
    }
    Ok(())
}

fn validate(journal: &Journal) -> Result<(), String> {
    if journal.version != 1 {
        return Err("不支持的数据保护事务版本。".into());
    }
    let prefix = if journal.transaction.starts_with(PREFIX) {
        PREFIX
    } else if journal.transaction.starts_with(LEGACY_PREFIX) {
        LEGACY_PREFIX
    } else {
        return Err("数据保护事务目录无效。".into());
    };
    let suffix = journal.transaction.strip_prefix(prefix).unwrap();
    let id = uuid::Uuid::parse_str(suffix).map_err(|_| "数据保护事务标识无效。")?;
    if journal.transaction != format!("{prefix}{id}") {
        return Err("数据保护事务目录无效。".into());
    }
    validate_names(&journal.old_files, &RECOVERY_FILES)?;
    validate_names(&journal.new_files, &RECOVERY_FILES)?;
    let mut names = journal.old_files.iter().chain(&journal.new_files);
    let legacy = names
        .clone()
        .any(|name| storage_files::LEGACY_ALL.contains(&name.as_str()));
    let current = names.any(|name| storage_files::ALL.contains(&name.as_str()));
    if legacy && current {
        return Err("数据保护事务不能混用旧版与当前文件名。".into());
    }
    if journal.old_files.iter().any(|name| {
        (storage_files::ALL.contains(&name.as_str())
            || storage_files::LEGACY_ALL.contains(&name.as_str()))
            && !journal.new_files.contains(name)
    }) {
        return Err("事务不能保留未重新加密的旧业务文件。".into());
    }
    if !journal.new_files.iter().any(|name| name == PROTECTION)
        || !journal.new_files.iter().any(|name| name == REQUIRED)
        || journal.old_files.iter().any(|name| name == PROTECTION)
            != journal.old_protection.is_some()
        || journal.old_files.iter().any(|name| name == REQUIRED) != journal.old_protection.is_some()
        || journal.new_protection.len() > 16384
        || journal
            .old_protection
            .as_ref()
            .is_some_and(|protection| protection.len() > 16384)
    {
        return Err("数据保护事务的保护元信息不完整或不一致。".into());
    }
    Ok(())
}

fn save_journal(directory: &Path, journal: &Journal) -> Result<(), String> {
    let bytes = serde_json::to_vec(journal).map_err(|error| error.to_string())?;
    storage::atomic_write(&directory.join(JOURNAL), &bytes)
}

fn current_protection(directory: &Path) -> Result<Option<String>, String> {
    let path = directory.join(PROTECTION);
    if !exists(&path)? {
        return Ok(None);
    }
    String::from_utf8(read_file(&path, 16384)?)
        .map(Some)
        .map_err(|_| "事务保护元信息需要 UTF-8 文本。".into())
}

fn cleanup_transaction(directory: &Path, journal: &Journal) -> Result<(), String> {
    let transaction = directory.join(&journal.transaction);
    if exists(&transaction)? {
        regular_directory(&transaction)?;
        for (group, names) in [("old", &journal.old_files), ("new", &journal.new_files)] {
            let group = transaction.join(group);
            if !exists(&group)? {
                continue;
            }
            regular_directory(&group)?;
            for name in names {
                let path = group.join(name);
                if exists(&path)? {
                    regular_file(&path)?;
                    fs::remove_file(&path).map_err(|error| error.to_string())?;
                }
            }
            fs::remove_dir(&group)
                .map_err(|error| format!("事务目录包含未清理或无关文件，已保留：{error}"))?;
        }
        fs::remove_dir(&transaction)
            .map_err(|error| format!("事务目录包含无关文件，已保留：{error}"))?;
    }
    Ok(())
}

fn cleanup(directory: &Path, journal: &Journal) -> Result<(), String> {
    cleanup_transaction(directory, journal)?;
    fs::remove_file(directory.join(JOURNAL)).map_err(|error| error.to_string())?;
    sync(directory)
}

fn rollback(directory: &Path, journal: &Journal) -> Result<(), String> {
    let backup = directory.join(&journal.transaction).join("old");
    regular_directory(&backup)?;
    // Check every backup before replacing any root file; incomplete backups cannot be used.
    for name in &journal.old_files {
        regular_file(&backup.join(name))?;
    }
    if let Some(expected) = &journal.old_protection {
        if read_file(&backup.join(PROTECTION), 16384)?.as_slice() != expected.as_bytes() {
            return Err("事务保护备份与记录不一致。".into());
        }
        if !read_file(&backup.join(REQUIRED), 0)?.is_empty() {
            return Err("事务保护标记备份无效。".into());
        }
    }
    for name in RECOVERY_FILES {
        let destination = directory.join(name);
        if journal.old_files.iter().any(|old| old == name) {
            let bytes = read_file(&backup.join(name), FILE_LIMIT)?;
            storage::atomic_write(&destination, &bytes)?;
        } else if journal.new_files.iter().any(|new| new == name) && exists(&destination)? {
            regular_file(&destination)?;
            fs::remove_file(&destination).map_err(|error| error.to_string())?;
        }
    }
    sync(directory)
}

fn ensure_committed_files(directory: &Path, journal: &Journal) -> Result<(), String> {
    for name in &journal.new_files {
        let destination = directory.join(name);
        if !exists(&destination)? {
            let staged_directory = directory.join(&journal.transaction).join("new");
            regular_directory(&staged_directory)?;
            let staged = staged_directory.join(name);
            let bytes = read_file(&staged, FILE_LIMIT)?;
            storage::atomic_write(&destination, &bytes)?;
        }
        regular_file(&destination)?;
        if name == REQUIRED
            && fs::metadata(&destination)
                .map_err(|error| error.to_string())?
                .len()
                != 0
        {
            return Err("事务保护标记内容无效。".into());
        }
    }
    Ok(())
}

fn migrate_legacy_journal(directory: &Path) -> Result<(), String> {
    let legacy = directory.join(LEGACY_JOURNAL);
    if !exists(&legacy)? {
        return Ok(());
    }
    let bytes = read_file(&legacy, 65536)?;
    let journal: Journal =
        serde_json::from_slice(&bytes).map_err(|_| "旧版数据保护事务记录损坏，未改动原文件。")?;
    validate(&journal)?;
    let current = directory.join(JOURNAL);
    if exists(&current)? {
        if read_file(&current, 65536)? != bytes {
            return Err("新旧数据保护事务记录冲突，未改动原文件。".into());
        }
    } else {
        use std::io::Write;
        let mut temporary =
            tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        temporary
            .write_all(&bytes)
            .and_then(|()| temporary.as_file().sync_all())
            .map_err(|error| format!("无法迁移旧版数据保护事务记录：{error}"))?;
        temporary
            .persist_noclobber(&current)
            .map_err(|error| format!("无法保存迁移后的事务记录：{}", error.error))?;
    }
    sync(directory)?;
    if read_file(&legacy, 65536)? != bytes || read_file(&current, 65536)? != bytes {
        return Err("迁移期间数据保护事务记录已变化，旧记录仍保留。".into());
    }
    fs::remove_file(&legacy).map_err(|error| error.to_string())?;
    sync(directory)
}

pub(crate) fn recover(directory: &Path) -> Result<Option<String>, String> {
    migrate_legacy_journal(directory)?;
    let journal_path = directory.join(JOURNAL);
    if !exists(&journal_path)? {
        return Ok(None);
    }
    let mut journal: Journal = serde_json::from_slice(&read_file(&journal_path, 65536)?)
        .map_err(|_| "数据保护事务记录损坏，未改动原文件。")?;
    validate(&journal)?;
    let transaction = directory.join(&journal.transaction);
    if exists(&transaction)? {
        regular_directory(&transaction)?;
    }
    let current = current_protection(directory)?;
    let committed = current.as_deref() == Some(&journal.new_protection);
    let original = current == journal.old_protection;
    let same_protection = journal.old_protection.as_deref() == Some(&journal.new_protection);
    match journal.phase {
        Phase::Prepared if committed && !same_protection => {
            ensure_committed_files(directory, &journal)?;
            journal.phase = Phase::Committed;
            if let Err(error) = save_journal(directory, &journal) {
                return Ok(Some(format!("新保护已提交，但事务状态尚未同步：{error}")));
            }
        }
        Phase::Prepared if original => {
            rollback(directory, &journal)?;
            journal.phase = Phase::RolledBack;
            if let Err(error) = save_journal(directory, &journal) {
                return Ok(Some(format!("旧数据已恢复，但事务状态尚未同步：{error}")));
            }
        }
        Phase::Committed if committed => ensure_committed_files(directory, &journal)?,
        Phase::RolledBack if original => {}
        _ => return Err("数据保护事务与当前保护设置不匹配，未继续写入。".into()),
    }
    match cleanup(directory, &journal) {
        Ok(()) => Ok(None),
        Err(error) => Ok(Some(format!(
            "数据保护事务已恢复，但加密备份尚未清理完成：{error}"
        ))),
    }
}

fn prepare(directory: &Path, files: &[(&str, Vec<u8>)]) -> Result<Journal, String> {
    let new_files: Vec<String> = files.iter().map(|(name, _)| (*name).into()).collect();
    validate_names(&new_files, &FILES)?;
    for name in storage_files::LEGACY_ALL {
        if exists(&directory.join(name))? {
            return Err("请先完成旧版数据文件名迁移，再更改数据保护。".into());
        }
    }
    let new_protection = files
        .iter()
        .find(|(name, _)| *name == PROTECTION)
        .ok_or("事务缺少新的保护设置。")?;
    let marker = files
        .iter()
        .find(|(name, _)| *name == REQUIRED)
        .ok_or("事务缺少新的保护标记。")?;
    if !marker.1.is_empty() || new_protection.1.len() > 16384 {
        return Err("事务保护设置或标记无效。".into());
    }
    let new_protection =
        String::from_utf8(new_protection.1.clone()).map_err(|_| "事务保护设置需要 UTF-8 文本。")?;
    let old_protection = current_protection(directory)?;
    if exists(&directory.join(REQUIRED))? {
        read_file(&directory.join(REQUIRED), 0)?;
    }
    let mut old_files = Vec::new();
    for name in FILES {
        if exists(&directory.join(name))? {
            regular_file(&directory.join(name))?;
            old_files.push(name.into());
        }
    }
    let journal = Journal {
        version: 1,
        transaction: format!("{PREFIX}{}", uuid::Uuid::new_v4()),
        phase: Phase::Prepared,
        old_files,
        new_files,
        old_protection,
        new_protection,
    };
    validate(&journal)?;
    let transaction = directory.join(&journal.transaction);
    private_directory(&transaction)?;
    let staged = (|| {
        private_directory(&transaction.join("old"))?;
        private_directory(&transaction.join("new"))?;
        for name in &journal.old_files {
            let bytes = read_file(&directory.join(name), FILE_LIMIT)?;
            storage::atomic_write(&transaction.join("old").join(name), &bytes)?;
        }
        for (name, bytes) in files {
            if bytes.len() > FILE_LIMIT {
                return Err("事务文件超过大小限制。".into());
            }
            storage::atomic_write(&transaction.join("new").join(name), bytes)?;
        }
        sync(&transaction)?;
        sync(directory)
    })();
    if let Err(error) = staged {
        // No root journal exists yet, so only this newly created directory is ours.
        cleanup_transaction(directory, &journal)
            .map_err(|cleanup| format!("{error}；临时备份清理失败：{cleanup}"))?;
        return Err(error);
    }
    Ok(journal)
}

pub(crate) fn commit(
    directory: &Path,
    files: &[(&str, Vec<u8>)],
) -> Result<Option<String>, String> {
    if let Some(warning) = recover(directory)? {
        return Err(format!("请先处理上次数据保护变更：{warning}"));
    }
    let mut journal = prepare(directory, files)?;
    let same_protection = journal.old_protection.as_deref() == Some(&journal.new_protection);
    let write_result: Result<(), String> = (|| {
        save_journal(directory, &journal)?;
        for name in FILES {
            if let Some((_, bytes)) = files.iter().find(|(file, _)| *file == name) {
                storage::atomic_write(&directory.join(name), bytes)?;
            }
        }
        if same_protection {
            // A merge keeps its protector, so only the durable journal phase commits its files.
            journal.phase = Phase::Committed;
            save_journal(directory, &journal)?;
        }
        Ok(())
    })();
    if !exists(&directory.join(JOURNAL))? {
        // A journal write failed before its rename. No root data was touched.
        let error = write_result.err().unwrap();
        cleanup_transaction(directory, &journal)
            .map_err(|cleanup| format!("{error}；临时备份清理失败：{cleanup}"))?;
        return Err(error);
    }
    let committed = if same_protection {
        let persisted: Journal =
            serde_json::from_slice(&read_file(&directory.join(JOURNAL), 65536)?)
                .map_err(|_| "数据保护事务记录损坏，未改动原文件。")?;
        validate(&persisted)?;
        persisted.phase == Phase::Committed
    } else {
        current_protection(directory)?.as_deref() == Some(&journal.new_protection)
    };
    let recovered = recover(directory);
    if committed {
        return Ok(match (write_result, recovered) {
            (Ok(()), Ok(warning)) => warning,
            (Err(error), Ok(None)) => Some(format!(
                "本地数据已提交；提交后的同步曾失败，数据已恢复一致：{error}"
            )),
            (Err(error), Ok(Some(warning))) => Some(format!("本地数据已提交：{error}；{warning}")),
            (_, Err(error)) => Some(format!("本地数据已提交，但事务恢复／清理需要重试：{error}")),
        });
    }
    match (write_result, recovered) {
        (Err(error), Ok(None)) => Err(error),
        (Err(error), Ok(Some(warning))) => Err(format!("{error}；{warning}")),
        (Err(error), Err(recovery)) => Err(format!("{error}；事务恢复失败：{recovery}")),
        (Ok(()), _) => Err("本地数据事务未提交，事务已停止。".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto;
    use zeroize::Zeroizing;

    struct Fixture {
        directory: tempfile::TempDir,
        data_files: Vec<&'static str>,
        old_key: Zeroizing<[u8; 32]>,
        new_key: Zeroizing<[u8; 32]>,
        new_files: Vec<(&'static str, Vec<u8>)>,
    }

    fn fixture() -> Fixture {
        fixture_named(storage_files::ALL)
    }

    fn fixture_named<const N: usize>(data_files: [&'static str; N]) -> Fixture {
        let data_files = data_files.to_vec();
        let directory = tempfile::tempdir().unwrap();
        let old_key = crypto::random_key();
        let new_key = crypto::random_key();
        for name in &data_files {
            storage::atomic_write(
                &directory.path().join(name),
                &crypto::seal_local(format!("old {name}").as_bytes(), &old_key).unwrap(),
            )
            .unwrap();
        }
        let old_protection = format!(
            r#"{{"protection":"keychain","version":1,"account":"storage-key-{}"}}"#,
            uuid::Uuid::new_v4()
        );
        storage::atomic_write(
            &directory.path().join(PROTECTION),
            old_protection.as_bytes(),
        )
        .unwrap();
        storage::atomic_write(&directory.path().join(REQUIRED), b"").unwrap();
        storage::atomic_write(&directory.path().join("unrelated.txt"), b"keep user data").unwrap();
        let new_protection = format!(
            r#"{{"protection":"keychain","version":1,"account":"storage-key-{}"}}"#,
            uuid::Uuid::new_v4()
        );
        let mut new_files: Vec<(&str, Vec<u8>)> = data_files
            .iter()
            .map(|name| {
                (
                    *name,
                    crypto::seal_local(format!("new {name}").as_bytes(), &new_key).unwrap(),
                )
            })
            .collect();
        new_files.push((REQUIRED, Vec::new()));
        new_files.push((PROTECTION, new_protection.into_bytes()));
        Fixture {
            directory,
            data_files,
            old_key,
            new_key,
            new_files,
        }
    }

    fn assert_key_generation(fixture: &Fixture, new: bool) {
        let (correct, wrong, generation) = if new {
            (&fixture.new_key, &fixture.old_key, "new")
        } else {
            (&fixture.old_key, &fixture.new_key, "old")
        };
        for name in &fixture.data_files {
            let bytes = fs::read(fixture.directory.path().join(name)).unwrap();
            assert_eq!(
                crypto::open_local(&bytes, correct).unwrap().as_slice(),
                format!("{generation} {name}").as_bytes()
            );
            assert!(crypto::open_local(&bytes, wrong).is_err());
        }
        assert_eq!(
            fs::read(fixture.directory.path().join("unrelated.txt")).unwrap(),
            b"keep user data"
        );
    }

    fn write_new_files(fixture: &Fixture) {
        for (name, bytes) in &fixture.new_files {
            storage::atomic_write(&fixture.directory.path().join(name), bytes).unwrap();
        }
    }

    fn stage_legacy_journal(fixture: &Fixture, phase: Phase) -> Journal {
        assert_eq!(fixture.data_files, storage_files::LEGACY_ALL);
        let journal = Journal {
            version: 1,
            transaction: format!("{PREFIX}{}", uuid::Uuid::new_v4()),
            phase,
            old_files: storage_files::LEGACY_ALL
                .into_iter()
                .chain([REQUIRED, PROTECTION])
                .map(str::to_owned)
                .collect(),
            new_files: fixture
                .new_files
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect(),
            old_protection: current_protection(fixture.directory.path()).unwrap(),
            new_protection: String::from_utf8(
                fixture
                    .new_files
                    .iter()
                    .find(|(name, _)| *name == PROTECTION)
                    .unwrap()
                    .1
                    .clone(),
            )
            .unwrap(),
        };
        validate(&journal).unwrap();
        let transaction = fixture.directory.path().join(&journal.transaction);
        private_directory(&transaction).unwrap();
        private_directory(&transaction.join("old")).unwrap();
        private_directory(&transaction.join("new")).unwrap();
        for name in &journal.old_files {
            let bytes = fs::read(fixture.directory.path().join(name)).unwrap();
            storage::atomic_write(&transaction.join("old").join(name), &bytes).unwrap();
        }
        for (name, bytes) in &fixture.new_files {
            storage::atomic_write(&transaction.join("new").join(name), bytes).unwrap();
        }
        save_journal(fixture.directory.path(), &journal).unwrap();
        journal
    }

    fn stage_legacy_brand_journal(fixture: &Fixture) -> Journal {
        let mut journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        let staged = fixture.directory.path().join(&journal.transaction);
        journal.transaction = journal.transaction.replacen(PREFIX, LEGACY_PREFIX, 1);
        fs::rename(&staged, fixture.directory.path().join(&journal.transaction)).unwrap();
        storage::atomic_write(
            &fixture.directory.path().join(LEGACY_JOURNAL),
            &serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
        journal
    }

    #[test]
    fn legacy_brand_journals_recover_partial_and_committed_ciphertexts() {
        for committed in [false, true] {
            let fixture = fixture();
            let mut journal = stage_legacy_brand_journal(&fixture);
            if committed {
                write_new_files(&fixture);
                journal.phase = Phase::Committed;
                storage::atomic_write(
                    &fixture.directory.path().join(LEGACY_JOURNAL),
                    &serde_json::to_vec(&journal).unwrap(),
                )
                .unwrap();
            } else {
                for (name, bytes) in &fixture.new_files[..2] {
                    storage::atomic_write(&fixture.directory.path().join(name), bytes).unwrap();
                }
            }
            assert!(recover(fixture.directory.path()).unwrap().is_none());
            assert_key_generation(&fixture, committed);
            assert!(!fixture.directory.path().join(JOURNAL).exists());
            assert!(!fixture.directory.path().join(LEGACY_JOURNAL).exists());
            assert!(!fixture.directory.path().join(journal.transaction).exists());
            assert!(recover(fixture.directory.path()).unwrap().is_none());
        }
    }

    #[test]
    fn identical_brand_journals_resume_after_copy_but_conflicting_records_remain_unchanged() {
        for identical in [false, true] {
            let fixture = fixture();
            stage_legacy_brand_journal(&fixture);
            let legacy_path = fixture.directory.path().join(LEGACY_JOURNAL);
            let legacy = fs::read(&legacy_path).unwrap();
            let current = if identical {
                legacy.clone()
            } else {
                b"independent current transaction".to_vec()
            };
            storage::atomic_write(&fixture.directory.path().join(JOURNAL), &current).unwrap();
            let result = recover(fixture.directory.path());
            if identical {
                assert!(result.unwrap().is_none());
                assert!(!legacy_path.exists());
                assert!(!fixture.directory.path().join(JOURNAL).exists());
            } else {
                assert!(result.unwrap_err().contains("冲突"));
                assert_eq!(fs::read(&legacy_path).unwrap(), legacy);
                assert_eq!(
                    fs::read(fixture.directory.path().join(JOURNAL)).unwrap(),
                    current
                );
            }
            assert_key_generation(&fixture, false);
        }
    }

    #[test]
    fn malformed_legacy_brand_journal_stops_before_creating_a_new_record() {
        let fixture = fixture();
        storage::atomic_write(&fixture.directory.path().join(LEGACY_JOURNAL), b"invalid").unwrap();
        assert!(recover(fixture.directory.path()).is_err());
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert_eq!(
            fs::read(fixture.directory.path().join(LEGACY_JOURNAL)).unwrap(),
            b"invalid"
        );
        assert_key_generation(&fixture, false);
    }

    #[test]
    fn old_enc_prepared_transaction_rolls_back_before_name_migration() {
        let fixture = fixture_named(storage_files::LEGACY_ALL);
        let originals: Vec<_> = storage_files::LEGACY_ALL
            .iter()
            .map(|name| fs::read(fixture.directory.path().join(name)).unwrap())
            .collect();
        let journal = stage_legacy_journal(&fixture, Phase::Prepared);
        for (name, bytes) in &fixture.new_files[..2] {
            storage::atomic_write(&fixture.directory.path().join(name), bytes).unwrap();
        }
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_key_generation(&fixture, false);
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert!(!fixture.directory.path().join(journal.transaction).exists());
        storage_files::migrate(fixture.directory.path()).unwrap();
        for (name, expected) in storage_files::ALL.into_iter().zip(originals) {
            assert_eq!(
                fs::read(fixture.directory.path().join(name)).unwrap(),
                expected
            );
        }
        for name in storage_files::LEGACY_ALL {
            assert!(!fixture.directory.path().join(name).exists());
        }
    }

    #[test]
    fn previous_five_payload_transactions_recover_without_creating_health_history() {
        let previous = [
            storage_files::WORKSPACE,
            storage_files::CREDENTIALS,
            storage_files::VAULT,
            storage_files::PREFERENCES,
            storage_files::CONNECTION_LOGS,
        ];
        for committed in [false, true] {
            let fixture = fixture_named(previous);
            let mut journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
            save_journal(fixture.directory.path(), &journal).unwrap();
            if committed {
                write_new_files(&fixture);
                journal.phase = Phase::Committed;
                save_journal(fixture.directory.path(), &journal).unwrap();
            } else {
                let (name, bytes) = &fixture.new_files[0];
                storage::atomic_write(&fixture.directory.path().join(name), bytes).unwrap();
            }
            assert!(recover(fixture.directory.path()).unwrap().is_none());
            assert_key_generation(&fixture, committed);
            assert!(!fixture
                .directory
                .path()
                .join(storage_files::HEALTH_SCAN_HISTORY)
                .exists());
            assert!(!fixture.directory.path().join(JOURNAL).exists());
        }
    }

    #[test]
    fn old_enc_committed_transaction_finishes_before_name_migration() {
        let fixture = fixture_named(storage_files::LEGACY_ALL);
        let journal = stage_legacy_journal(&fixture, Phase::Committed);
        write_new_files(&fixture);
        fs::remove_file(fixture.directory.path().join(storage_files::LEGACY_ALL[0])).unwrap();
        let transaction = fixture.directory.path().join(&journal.transaction);
        fs::remove_file(transaction.join("old").join(storage_files::LEGACY_ALL[1])).unwrap();
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_key_generation(&fixture, true);
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert!(!transaction.exists());
        storage_files::migrate(fixture.directory.path()).unwrap();
        for (name, legacy) in storage_files::ALL
            .into_iter()
            .zip(storage_files::LEGACY_ALL)
        {
            let bytes = fs::read(fixture.directory.path().join(name)).unwrap();
            assert_eq!(
                crypto::open_local(&bytes, &fixture.new_key)
                    .unwrap()
                    .as_slice(),
                format!("new {legacy}").as_bytes()
            );
            assert!(!fixture.directory.path().join(legacy).exists());
        }
    }

    #[test]
    fn old_enc_rolled_back_transaction_cleans_up_partial_backups() {
        let fixture = fixture_named(storage_files::LEGACY_ALL);
        let journal = stage_legacy_journal(&fixture, Phase::RolledBack);
        let transaction = fixture.directory.path().join(&journal.transaction);
        fs::remove_file(transaction.join("old").join(storage_files::LEGACY_ALL[0])).unwrap();
        fs::remove_file(transaction.join("new").join(storage_files::LEGACY_ALL[1])).unwrap();
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_key_generation(&fixture, false);
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert!(!transaction.exists());
        assert!(recover(fixture.directory.path()).unwrap().is_none());
    }

    #[test]
    fn recovery_rejects_mixed_layout_and_unrekeyed_legacy_data_before_writes() {
        let fixture = fixture_named(storage_files::LEGACY_ALL);
        let mut journal = stage_legacy_journal(&fixture, Phase::Prepared);
        journal.new_files[0] = storage_files::WORKSPACE.to_owned();
        save_journal(fixture.directory.path(), &journal).unwrap();
        assert!(recover(fixture.directory.path())
            .unwrap_err()
            .contains("混用"));
        assert_key_generation(&fixture, false);
        assert!(!fixture
            .directory
            .path()
            .join(storage_files::WORKSPACE)
            .exists());
        journal.new_files.remove(0);
        save_journal(fixture.directory.path(), &journal).unwrap();
        assert!(recover(fixture.directory.path())
            .unwrap_err()
            .contains("未重新加密"));
        assert_key_generation(&fixture, false);
    }

    #[test]
    fn new_commits_reject_old_names_and_unmigrated_files_before_staging() {
        let fixture = fixture_named(storage_files::LEGACY_ALL);
        assert!(commit(fixture.directory.path(), &fixture.new_files).is_err());
        assert_key_generation(&fixture, false);
        assert_eq!(
            fs::read_dir(fixture.directory.path()).unwrap().count(),
            fixture.data_files.len() + 3
        );

        let fixture = self::fixture();
        let legacy_bytes = crypto::seal_local(b"legacy data", &fixture.old_key).unwrap();
        storage::atomic_write(
            &fixture.directory.path().join(storage_files::LEGACY_ALL[0]),
            &legacy_bytes,
        )
        .unwrap();
        assert!(commit(fixture.directory.path(), &fixture.new_files)
            .unwrap_err()
            .contains("文件名迁移"));
        assert_key_generation(&fixture, false);
        assert_eq!(
            fs::read(fixture.directory.path().join(storage_files::LEGACY_ALL[0])).unwrap(),
            legacy_bytes
        );
        assert_eq!(
            fs::read_dir(fixture.directory.path()).unwrap().count(),
            fixture.data_files.len() + 4
        );
    }

    fn same_protection_fixture() -> Fixture {
        let mut fixture = fixture();
        fixture.new_key = fixture.old_key.clone();
        for (name, bytes) in &mut fixture.new_files {
            if *name == PROTECTION {
                *bytes = fs::read(fixture.directory.path().join(PROTECTION)).unwrap();
            } else if fixture.data_files.contains(name) {
                *bytes =
                    crypto::seal_local(format!("new {name}").as_bytes(), &fixture.old_key).unwrap();
            }
        }
        fixture
    }

    fn assert_same_key_generation(fixture: &Fixture, generation: &str) {
        for name in &fixture.data_files {
            let bytes = fs::read(fixture.directory.path().join(name)).unwrap();
            assert_eq!(
                crypto::open_local(&bytes, &fixture.old_key)
                    .unwrap()
                    .as_slice(),
                format!("{generation} {name}").as_bytes()
            );
        }
        let (_, protector) = fixture
            .new_files
            .iter()
            .find(|(name, _)| *name == PROTECTION)
            .unwrap();
        assert_eq!(
            fs::read(fixture.directory.path().join(PROTECTION)).unwrap(),
            *protector
        );
        assert_eq!(
            fs::read(fixture.directory.path().join("unrelated.txt")).unwrap(),
            b"keep user data"
        );
    }

    #[test]
    fn same_protection_partial_prepared_merge_restores_every_old_file() {
        let fixture = same_protection_fixture();
        let original: Vec<Vec<u8>> = FILES
            .iter()
            .map(|name| fs::read(fixture.directory.path().join(name)).unwrap())
            .collect();
        let journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        for (name, bytes) in &fixture.new_files[..2] {
            storage::atomic_write(&fixture.directory.path().join(name), bytes).unwrap();
        }
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        for (name, expected) in FILES.iter().zip(original) {
            assert_eq!(
                fs::read(fixture.directory.path().join(name)).unwrap(),
                expected
            );
        }
        assert_same_key_generation(&fixture, "old");
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert!(!fixture.directory.path().join(journal.transaction).exists());
    }

    #[test]
    fn same_protection_fully_written_prepared_merge_still_rolls_back() {
        let fixture = same_protection_fixture();
        let journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        write_new_files(&fixture);
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_same_key_generation(&fixture, "old");
        assert!(recover(fixture.directory.path()).unwrap().is_none());
    }

    #[test]
    fn same_protection_committed_merge_survives_interrupted_cleanup() {
        let fixture = same_protection_fixture();
        let mut journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        write_new_files(&fixture);
        journal.phase = Phase::Committed;
        save_journal(fixture.directory.path(), &journal).unwrap();
        let transaction = fixture.directory.path().join(&journal.transaction);
        fs::remove_file(transaction.join("old").join(storage_files::CREDENTIALS)).unwrap();
        fs::remove_file(transaction.join("new").join(storage_files::WORKSPACE)).unwrap();
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_same_key_generation(&fixture, "new");
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert!(!transaction.exists());
    }

    #[test]
    fn same_protection_commit_preserves_the_key_and_protector_and_is_recoverable() {
        let fixture = same_protection_fixture();
        assert!(commit(fixture.directory.path(), &fixture.new_files)
            .unwrap()
            .is_none());
        assert_same_key_generation(&fixture, "new");
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert_eq!(
            fs::read_dir(fixture.directory.path()).unwrap().count(),
            fixture.data_files.len() + 3
        );
    }

    #[test]
    fn commit_replaces_all_ciphertext_and_removes_only_transaction_files() {
        let fixture = fixture();
        assert!(commit(fixture.directory.path(), &fixture.new_files)
            .unwrap()
            .is_none());
        assert_key_generation(&fixture, true);
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert_eq!(
            fs::read_dir(fixture.directory.path()).unwrap().count(),
            fixture.data_files.len() + 3
        );
    }

    #[test]
    fn interrupted_before_protection_commit_restores_all_old_ciphertext() {
        let fixture = fixture();
        let journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        for (name, bytes) in &fixture.new_files[..2] {
            storage::atomic_write(&fixture.directory.path().join(name), bytes).unwrap();
        }
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_key_generation(&fixture, false);
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert!(!fixture.directory.path().join(journal.transaction).exists());
    }

    #[test]
    fn interrupted_after_protection_commit_keeps_the_new_key_generation() {
        let fixture = fixture();
        let journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        write_new_files(&fixture);
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_key_generation(&fixture, true);
        assert!(!fixture.directory.path().join(JOURNAL).exists());
        assert!(!fixture.directory.path().join(journal.transaction).exists());
    }

    #[test]
    fn interrupted_cleanup_does_not_need_already_removed_backups() {
        let fixture = fixture();
        let mut journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        write_new_files(&fixture);
        journal.phase = Phase::Committed;
        save_journal(fixture.directory.path(), &journal).unwrap();
        let transaction = fixture.directory.path().join(&journal.transaction);
        fs::remove_file(transaction.join("old").join(storage_files::CREDENTIALS)).unwrap();
        fs::remove_file(transaction.join("new").join(storage_files::WORKSPACE)).unwrap();
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_key_generation(&fixture, true);
        assert!(!transaction.exists());
    }

    #[test]
    fn cleanup_preserves_unrelated_files_and_returns_a_committed_warning() {
        let fixture = fixture();
        let journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        write_new_files(&fixture);
        let unrelated = fixture
            .directory
            .path()
            .join(&journal.transaction)
            .join("new/notes.txt");
        fs::write(&unrelated, b"preserve unrelated content").unwrap();
        assert!(recover(fixture.directory.path()).unwrap().is_some());
        assert_eq!(fs::read(&unrelated).unwrap(), b"preserve unrelated content");
        assert_key_generation(&fixture, true);
        fs::remove_file(unrelated).unwrap();
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert_key_generation(&fixture, true);
    }

    #[test]
    fn legacy_rollback_removes_new_metadata_and_restores_absent_files() {
        let fixture = fixture();
        fs::remove_file(fixture.directory.path().join(PROTECTION)).unwrap();
        fs::remove_file(fixture.directory.path().join(REQUIRED)).unwrap();
        fs::remove_file(fixture.directory.path().join(storage_files::VAULT)).unwrap();
        let journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        for (name, bytes) in &fixture.new_files {
            if *name != PROTECTION {
                storage::atomic_write(&fixture.directory.path().join(name), bytes).unwrap();
            }
        }
        assert!(recover(fixture.directory.path()).unwrap().is_none());
        assert!(!fixture.directory.path().join(PROTECTION).exists());
        assert!(!fixture.directory.path().join(REQUIRED).exists());
        assert!(!fixture.directory.path().join(storage_files::VAULT).exists());
        let bytes = fs::read(fixture.directory.path().join(storage_files::WORKSPACE)).unwrap();
        assert!(crypto::open_local(&bytes, &fixture.old_key).is_ok());
        assert!(crypto::open_local(&bytes, &fixture.new_key).is_err());
    }

    #[test]
    fn untrusted_journal_paths_and_file_names_are_rejected_without_writes() {
        let fixture = fixture();
        let mut journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        let transaction = journal.transaction.clone();
        journal.transaction = "../../outside".into();
        save_journal(fixture.directory.path(), &journal).unwrap();
        assert!(recover(fixture.directory.path()).is_err());
        assert_key_generation(&fixture, false);
        journal.transaction = transaction;
        journal.old_files.push("../../escape.enc".into());
        save_journal(fixture.directory.path(), &journal).unwrap();
        assert!(recover(fixture.directory.path()).is_err());
        assert_key_generation(&fixture, false);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_transaction_directory_is_rejected_without_touching_its_target() {
        let fixture = fixture();
        let journal = prepare(fixture.directory.path(), &fixture.new_files).unwrap();
        save_journal(fixture.directory.path(), &journal).unwrap();
        let transaction = fixture.directory.path().join(&journal.transaction);
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("do-not-touch"), b"keep").unwrap();
        let old = transaction.join("old");
        for name in FILES {
            fs::remove_file(old.join(name)).unwrap();
        }
        fs::remove_dir(&old).unwrap();
        std::os::unix::fs::symlink(outside.path(), &old).unwrap();
        assert!(recover(fixture.directory.path()).is_err());
        assert_eq!(
            fs::read(outside.path().join("do-not-touch")).unwrap(),
            b"keep"
        );
        assert_key_generation(&fixture, false);
    }
}
