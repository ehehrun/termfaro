use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const SERVICE: &str = "app.termfaro.credentials";
const LEGACY_SERVICE: &str = "app.termato.credentials";
// Windows generic credentials limit each blob to 2560 bytes.
const PART_BYTES: usize = 2048;
const MAX_BYTES: usize = crate::crypto::MAX_WORKSPACE_BYTES;

pub(crate) trait Secrets {
    fn read(&mut self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String>;
    fn write(&mut self, account: &str, bytes: &[u8]) -> Result<(), String>;
    fn delete(&mut self, account: &str) -> Result<(), String>;
}

pub(crate) struct NativeSecrets;

struct ServiceSecrets(&'static str);

impl Secrets for ServiceSecrets {
    fn read(&mut self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        let entry = keyring::Entry::new(self.0, account)
            .map_err(|error| format!("无法访问系统凭据库：{error}"))?;
        match entry.get_secret() {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(format!("无法读取系统凭据库：{error}")),
        }
    }

    fn write(&mut self, account: &str, bytes: &[u8]) -> Result<(), String> {
        keyring::Entry::new(self.0, account)
            .map_err(|error| format!("无法访问系统凭据库：{error}"))?
            .set_secret(bytes)
            .map_err(|error| format!("无法保存系统凭据：{error}"))
    }

    fn delete(&mut self, account: &str) -> Result<(), String> {
        match keyring::Entry::new(self.0, account)
            .map_err(|error| format!("无法访问系统凭据库：{error}"))?
            .delete_credential()
        {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(format!("无法删除系统凭据：{error}")),
        }
    }
}

impl Secrets for NativeSecrets {
    fn read(&mut self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        let mut current = ServiceSecrets(SERVICE);
        let stored = current.read(account)?;
        if stored.is_some() {
            return Ok(stored);
        }
        let Some(id) = account.strip_suffix(":manifest") else {
            return Ok(None);
        };
        if migrate_legacy_collection(id, &mut ServiceSecrets(LEGACY_SERVICE), &mut current)? {
            return current.read(account);
        }
        Ok(None)
    }

    fn write(&mut self, account: &str, bytes: &[u8]) -> Result<(), String> {
        ServiceSecrets(SERVICE).write(account, bytes)
    }

    fn delete(&mut self, account: &str) -> Result<(), String> {
        ServiceSecrets(SERVICE).delete(account)
    }
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    generation: String,
    length: usize,
    parts: usize,
}

fn uuid(value: &str) -> Result<(), String> {
    if uuid::Uuid::parse_str(value)
        .map(|id| id.to_string())
        .as_deref()
        != Ok(value)
    {
        return Err("系统凭据库标识无效。".into());
    }
    Ok(())
}

fn manifest_account(id: &str) -> Result<String, String> {
    uuid(id)?;
    Ok(format!("{id}:manifest"))
}

fn part_account(id: &str, generation: &str, index: usize) -> String {
    format!("{id}:{generation}:{index}")
}

fn read_manifest(id: &str, secrets: &mut impl Secrets) -> Result<Option<Manifest>, String> {
    let Some(bytes) = secrets.read(&manifest_account(id)?)? else {
        return Ok(None);
    };
    if bytes.len() > 1024 {
        return Err("系统凭据索引超过大小限制。".into());
    }
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|_| "系统凭据索引格式损坏。")?;
    uuid(&manifest.generation)?;
    if manifest.version != 1
        || manifest.length == 0
        || manifest.length > MAX_BYTES
        || manifest.parts != manifest.length.div_ceil(PART_BYTES)
    {
        return Err("系统凭据索引版本或分片范围无效。".into());
    }
    Ok(Some(manifest))
}

pub(crate) fn read(id: &str, secrets: &mut impl Secrets) -> Result<Zeroizing<Vec<u8>>, String> {
    let manifest = read_manifest(id, secrets)?.ok_or("所选系统凭据库不存在。")?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(manifest.length));
    for index in 0..manifest.parts {
        let part = secrets
            .read(&part_account(id, &manifest.generation, index))?
            .ok_or("系统凭据分片缺失，原存储选择未改变。")?;
        let expected = PART_BYTES.min(manifest.length - index * PART_BYTES);
        if part.len() != expected {
            return Err("系统凭据分片长度无效。".into());
        }
        bytes.extend_from_slice(&part);
    }
    Ok(bytes)
}

fn remove_generation(
    id: &str,
    manifest: &Manifest,
    secrets: &mut impl Secrets,
) -> Result<(), String> {
    let mut errors = Vec::new();
    for index in 0..manifest.parts {
        if let Err(error) = secrets.delete(&part_account(id, &manifest.generation, index)) {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

fn migrate_legacy_collection(
    id: &str,
    legacy: &mut impl Secrets,
    current: &mut impl Secrets,
) -> Result<bool, String> {
    let Some(manifest) = read_manifest(id, legacy)? else {
        return Ok(false);
    };
    if read_manifest(id, current)?.is_some() {
        return Err("新的系统凭据命名空间已有此凭据库，不会覆盖。".into());
    }
    let bytes = read(id, legacy)?;
    let mut publishing = false;
    let result: Result<(), String> = (|| {
        for (index, part) in bytes.chunks(PART_BYTES).enumerate() {
            let account = part_account(id, &manifest.generation, index);
            current.write(&account, part)?;
            let verified = current.read(&account)?.ok_or("新系统凭据分片无法读回。")?;
            if verified.as_slice() != part {
                return Err("新系统凭据分片读回校验不一致。".into());
            }
        }
        if read_manifest(id, legacy)?.as_ref() != Some(&manifest)
            || read(id, legacy)?.as_slice() != bytes.as_slice()
        {
            return Err("旧系统凭据在迁移期间已更改，未切换到新命名空间。".into());
        }
        // Publish only after every destination part has been verified against the complete source.
        let encoded = serde_json::to_vec(&manifest).map_err(|error| error.to_string())?;
        publishing = true;
        current.write(&manifest_account(id)?, &encoded)?;
        if read(id, current)?.as_slice() != bytes.as_slice() {
            return Err("新的系统凭据库完整校验不一致。".into());
        }
        Ok(())
    })();
    if let Err(error) = result {
        if publishing {
            return Err(format!(
                "系统凭据迁移提交结果未确认：{error}；旧凭据已保留。"
            ));
        }
        return Err(match remove_generation(id, &manifest, current) {
            Ok(()) => format!("系统凭据迁移未完成：{error}；旧凭据未改变。"),
            Err(cleanup) => format!(
                "系统凭据迁移未完成：{error}；旧凭据未改变，目标临时分片清理失败：{cleanup}"
            ),
        });
    }
    let source_manifest = read_manifest(id, legacy)
        .map_err(|error| format!("系统凭据迁移已完成，但旧索引无法复核，旧记录未清理：{error}"))?;
    if source_manifest.as_ref() != Some(&manifest) {
        return Err("系统凭据迁移已完成，但旧索引随后发生变化，旧记录未清理。".into());
    }
    remove_generation(id, &manifest, legacy)
        .and_then(|()| legacy.delete(&manifest_account(id)?))
        .map_err(|error| format!("系统凭据迁移已完成，但旧记录清理失败：{error}"))?;
    Ok(true)
}

fn commit(
    id: &str,
    bytes: &[u8],
    old: Option<Manifest>,
    secrets: &mut impl Secrets,
) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err("系统凭据需要 1 字节至 8 MiB 内容。".into());
    }
    let manifest = Manifest {
        version: 1,
        generation: uuid::Uuid::new_v4().to_string(),
        length: bytes.len(),
        parts: bytes.len().div_ceil(PART_BYTES),
    };
    let mut written = 0;
    let mut committing = false;
    let result = (|| {
        for (index, part) in bytes.chunks(PART_BYTES).enumerate() {
            secrets.write(&part_account(id, &manifest.generation, index), part)?;
            written += 1;
        }
        let encoded = serde_json::to_vec(&manifest).map_err(|error| error.to_string())?;
        committing = true;
        secrets.write(&manifest_account(id)?, &encoded)
    })();
    if let Err(error) = result {
        if committing {
            return Err(format!(
                "{error}；系统索引写入结果未确认，新旧凭据分片均已保留。"
            ));
        }
        let pending = Manifest {
            parts: written,
            ..manifest
        };
        return Err(match remove_generation(id, &pending, secrets) {
            Ok(()) => error,
            Err(cleanup) => format!("{error}；未提交的系统凭据无法清理：{cleanup}"),
        });
    }
    if let Some(old) = old {
        remove_generation(id, &old, secrets)
            .map_err(|error| format!("凭据已保存，但旧系统记录清理失败：{error}"))?;
    }
    Ok(())
}

pub(crate) fn create(bytes: &[u8], secrets: &mut impl Secrets) -> Result<String, String> {
    let id = uuid::Uuid::new_v4().to_string();
    if read_manifest(&id, secrets)?.is_some() {
        return Err("新的系统凭据库标识已存在，不会覆盖。".into());
    }
    commit(&id, bytes, None, secrets)?;
    Ok(id)
}

pub(crate) fn write(id: &str, bytes: &[u8], secrets: &mut impl Secrets) -> Result<(), String> {
    let old = read_manifest(id, secrets)?.ok_or("所选系统凭据库不存在，不会重新创建。")?;
    commit(id, bytes, Some(old), secrets)
}

pub(crate) fn delete(id: &str, secrets: &mut impl Secrets) -> Result<(), String> {
    if let Some(manifest) = read_manifest(id, secrets)? {
        remove_generation(id, &manifest, secrets)?;
        secrets.delete(&manifest_account(id)?)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    pub(crate) struct MemorySecrets {
        pub(crate) entries: HashMap<String, Vec<u8>>,
        pub(crate) fail_write: Option<usize>,
        pub(crate) writes: usize,
        pub(crate) deny: bool,
        pub(crate) fail_after_write: bool,
    }

    impl Secrets for MemorySecrets {
        fn read(&mut self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
            if self.deny {
                return Err("injected OS authorization denial".into());
            }
            Ok(self.entries.get(account).cloned().map(Zeroizing::new))
        }
        fn write(&mut self, account: &str, bytes: &[u8]) -> Result<(), String> {
            assert!(bytes.len() <= 2560, "Windows CredentialBlobSize limit");
            self.writes += 1;
            if self.deny || self.fail_write == Some(self.writes) {
                return Err("injected OS write failure".into());
            }
            self.entries.insert(account.into(), bytes.to_vec());
            if self.fail_after_write && account.ends_with(":manifest") {
                return Err("injected failure after native commit".into());
            }
            Ok(())
        }
        fn delete(&mut self, account: &str) -> Result<(), String> {
            if self.deny {
                return Err("injected OS authorization denial".into());
            }
            self.entries.remove(account);
            Ok(())
        }
    }

    #[test]
    fn large_native_blobs_roundtrip_with_small_entries_and_no_old_generation() {
        let mut secrets = MemorySecrets::default();
        let bytes = vec![0x85; 65536];
        let id = create(&bytes, &mut secrets).unwrap();
        assert_eq!(read(&id, &mut secrets).unwrap().as_slice(), bytes);
        write(&id, b"updated", &mut secrets).unwrap();
        assert_eq!(read(&id, &mut secrets).unwrap().as_slice(), b"updated");
        assert_eq!(secrets.entries.len(), 2);
        delete(&id, &mut secrets).unwrap();
        assert!(secrets.entries.is_empty());
    }

    #[test]
    fn namespace_migration_copies_and_verifies_the_complete_collection_before_cleanup() {
        let mut legacy = MemorySecrets::default();
        let original = (0..65536)
            .map(|index| (index % 251) as u8)
            .collect::<Vec<_>>();
        let id = create(&original, &mut legacy).unwrap();
        let manifest = legacy.entries[&manifest_account(&id).unwrap()].clone();
        let mut current = MemorySecrets::default();
        assert!(migrate_legacy_collection(&id, &mut legacy, &mut current).unwrap());
        assert_eq!(read(&id, &mut current).unwrap().as_slice(), original);
        assert_eq!(current.entries[&manifest_account(&id).unwrap()], manifest);
        assert!(legacy.entries.is_empty());
        assert!(!migrate_legacy_collection(&id, &mut legacy, &mut current).unwrap());
    }

    #[test]
    fn namespace_migration_failures_never_remove_or_replace_the_original_collection() {
        for failing_write in [1, 2, 4] {
            let mut legacy = MemorySecrets::default();
            let original = vec![0x3a; 4097];
            let id = create(&original, &mut legacy).unwrap();
            let source = legacy.entries.clone();
            let mut current = MemorySecrets {
                fail_write: Some(failing_write),
                ..MemorySecrets::default()
            };
            assert!(migrate_legacy_collection(&id, &mut legacy, &mut current).is_err());
            assert_eq!(legacy.entries, source);
            assert_eq!(read(&id, &mut legacy).unwrap().as_slice(), original);
        }
        let mut legacy = MemorySecrets::default();
        let id = create(b"original", &mut legacy).unwrap();
        let source = legacy.entries.clone();
        let mut current = MemorySecrets {
            fail_after_write: true,
            ..MemorySecrets::default()
        };
        assert!(migrate_legacy_collection(&id, &mut legacy, &mut current)
            .unwrap_err()
            .contains("提交结果未确认"));
        assert_eq!(legacy.entries, source);
        assert_eq!(read(&id, &mut current).unwrap().as_slice(), b"original");
    }

    #[test]
    fn namespace_migration_refuses_existing_destination_without_writes() {
        let mut legacy = MemorySecrets::default();
        let id = create(b"legacy", &mut legacy).unwrap();
        let mut current = MemorySecrets::default();
        commit(&id, b"current", None, &mut current).unwrap();
        let before = current.entries.clone();
        assert!(migrate_legacy_collection(&id, &mut legacy, &mut current)
            .unwrap_err()
            .contains("不会覆盖"));
        assert_eq!(current.entries, before);
        assert_eq!(read(&id, &mut legacy).unwrap().as_slice(), b"legacy");
    }

    #[test]
    fn part_and_root_write_failures_keep_the_previous_native_snapshot() {
        for failing_write in [1, 2] {
            let mut secrets = MemorySecrets::default();
            let id = create(b"original", &mut secrets).unwrap();
            let original = secrets.entries.clone();
            secrets.fail_write = Some(secrets.writes + failing_write);
            assert!(write(&id, &vec![0x42; 2049], &mut secrets).is_err());
            assert_eq!(read(&id, &mut secrets).unwrap().as_slice(), b"original");
            assert_eq!(secrets.entries, original);
        }
    }

    #[test]
    fn unknown_root_commit_outcomes_keep_both_generations_readable() {
        for committed in [false, true] {
            let mut secrets = MemorySecrets::default();
            let id = create(b"original", &mut secrets).unwrap();
            if committed {
                secrets.fail_after_write = true;
            } else {
                secrets.fail_write = Some(secrets.writes + 3);
            }
            assert!(write(&id, &vec![0x42; 2049], &mut secrets)
                .unwrap_err()
                .contains("未确认"));
            let actual = read(&id, &mut secrets).unwrap();
            if committed {
                assert_eq!(actual.as_slice(), vec![0x42; 2049]);
            } else {
                assert_eq!(actual.as_slice(), b"original");
            }
            assert_eq!(secrets.entries.len(), 4);
        }
    }

    #[test]
    fn missing_or_malformed_native_parts_never_create_an_empty_store() {
        let mut secrets = MemorySecrets::default();
        let id = create(b"secret", &mut secrets).unwrap();
        let manifest = read_manifest(&id, &mut secrets).unwrap().unwrap();
        let part = part_account(&id, &manifest.generation, 0);
        secrets.entries.remove(&part);
        assert!(read(&id, &mut secrets).is_err());
        secrets.entries.insert(part, b"wrong size".to_vec());
        assert!(read(&id, &mut secrets).is_err());
        secrets.entries.insert(
            format!("{id}:manifest"),
            br#"{"version":1,"generation":"../escape","length":999999999,"parts":999999999}"#
                .to_vec(),
        );
        assert!(read(&id, &mut secrets).is_err());
        assert!(read("../escape", &mut secrets).is_err());
    }
}
