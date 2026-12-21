use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD, Engine};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const MAX_WORKSPACE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ARCHIVE_BYTES: usize = 12 * 1024 * 1024;
const ARCHIVE_AAD: &[u8] = b"Termfaro archive v1 | argon2id m=65536 t=3 p=1 | AES-256-GCM";
const LOCAL_AAD: &[u8] = b"Termfaro local workspace v1 | AES-256-GCM";
const STORAGE_KEY_AAD: &[u8] = b"Termfaro storage key v1 | argon2id m=65536 t=3 p=1 | AES-256-GCM";
// Authenticated legacy envelopes retain their original domain separation.
const LEGACY_ARCHIVE_AAD: &[u8] = b"Termato archive v1 | argon2id m=65536 t=3 p=1 | AES-256-GCM";
const LEGACY_LOCAL_AAD: &[u8] = b"Termato local workspace v1 | AES-256-GCM";
const LEGACY_STORAGE_KEY_AAD: &[u8] =
    b"Termato storage key v1 | argon2id m=65536 t=3 p=1 | AES-256-GCM";
const KDF: &str = "argon2id-v1.3-m65536-t3-p1";
const AUTH_TAG_BYTES: usize = 16;
const MAX_PASSWORD_BYTES: usize = 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    format: String,
    version: u32,
    kdf: String,
    salt: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalEnvelope {
    format: String,
    version: u32,
    nonce: String,
    ciphertext: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyEnvelope {
    format: String,
    version: u32,
    kdf: String,
    salt: String,
    nonce: String,
    ciphertext: String,
}

pub fn seal_storage_key(key: &[u8; 32], password: &str) -> Result<KeyEnvelope, String> {
    validate_sync_password(password)?;
    seal_key_envelope(key, password)
}

pub(crate) fn seal_profile_key(key: &[u8; 32], password: &str) -> Result<KeyEnvelope, String> {
    if password.chars().take(6).count() < 6 {
        return Err("空间密码至少需要 6 个字符。".into());
    }
    if password.len() > MAX_PASSWORD_BYTES {
        return Err("密码太长，请缩短后重试。".into());
    }
    seal_key_envelope(key, password)
}

fn seal_key_envelope(key: &[u8; 32], password: &str) -> Result<KeyEnvelope, String> {
    let mut salt = [0_u8; 16];
    OsRng.fill_bytes(&mut salt);
    let wrapping_key = derive_key(password, &salt)?;
    let (nonce, ciphertext) = encrypt(key, &wrapping_key, STORAGE_KEY_AAD)?;
    Ok(KeyEnvelope {
        format: "termfaro-storage-key".into(),
        version: 1,
        kdf: KDF.into(),
        salt: STANDARD.encode(salt),
        nonce,
        ciphertext,
    })
}

pub fn open_storage_key(
    envelope: &KeyEnvelope,
    password: &str,
) -> Result<Zeroizing<[u8; 32]>, String> {
    validate_open_passphrase(password)?;
    open_key_envelope(envelope, password)
}

pub(crate) fn open_profile_key(
    envelope: &KeyEnvelope,
    password: &str,
) -> Result<Zeroizing<[u8; 32]>, String> {
    if password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
        return Err("空间密码不正确。".into());
    }
    // Previous versions allowed fewer Unicode characters if their UTF-8 encoding was long enough.
    open_key_envelope(envelope, password)
}

fn open_key_envelope(
    envelope: &KeyEnvelope,
    password: &str,
) -> Result<Zeroizing<[u8; 32]>, String> {
    if envelope.version != 1 || envelope.kdf != KDF {
        return Err("不支持的主密码保护格式／版本。".into());
    }
    let aad = match envelope.format.as_str() {
        "termfaro-storage-key" => STORAGE_KEY_AAD,
        "termato-storage-key" => LEGACY_STORAGE_KEY_AAD,
        _ => return Err("不支持的主密码保护格式／版本。".into()),
    };
    let salt = decode::<16>(&envelope.salt, "salt")?;
    let wrapping_key = derive_key(password, &salt)?;
    let plaintext = decrypt(&envelope.nonce, &envelope.ciphertext, &wrapping_key, aad)?;
    if plaintext.len() != 32 {
        return Err("主密码保护中的数据密钥长度无效。".into());
    }
    let mut key = Zeroizing::new([0_u8; 32]);
    key.copy_from_slice(&plaintext);
    Ok(key)
}

pub fn random_key() -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0_u8; 32]);
    OsRng.fill_bytes(key.as_mut());
    key
}

fn validate_passphrase(password: &str) -> Result<(), String> {
    if !(12..=MAX_PASSWORD_BYTES).contains(&password.len()) {
        return Err("加密口令需要 12–1024 个 UTF-8 字节。".into());
    }
    Ok(())
}

pub(crate) fn validate_sync_password(password: &str) -> Result<(), String> {
    if !(8..=32).contains(&password.chars().take(33).count()) {
        return Err("加密口令需为 8–32 个字符。".into());
    }
    Ok(())
}

fn validate_open_passphrase(password: &str) -> Result<(), String> {
    // New sync archives allow eight-character passwords; older envelopes retain their original limit.
    if !(8..=MAX_PASSWORD_BYTES).contains(&password.len()) {
        return Err("解密口令需为 8–1024 个 UTF-8 字节。".into());
    }
    Ok(())
}

fn derive_key(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    let params = Params::new(65536, 3, 1, Some(32)).map_err(|e| e.to_string())?;
    let mut key = Zeroizing::new([0_u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|e| format!("无法派生加密密钥：{e}"))?;
    Ok(key)
}

fn decode<const N: usize>(value: &str, field: &str) -> Result<[u8; N], String> {
    if base64::encoded_len(N, true) != Some(value.len()) {
        return Err(format!("{field} 长度无效。"));
    }
    STANDARD
        .decode(value)
        .map_err(|_| format!("{field} 编码无效。"))?
        .try_into()
        .map_err(|_| format!("{field} 长度无效。"))
}

fn encrypt(plaintext: &[u8], key: &[u8; 32], aad: &[u8]) -> Result<(String, String), String> {
    if plaintext.len() > MAX_WORKSPACE_BYTES {
        return Err("工作区超过 8 MiB 限制。".into());
    }
    let mut nonce = [0_u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| "无法加密工作区。".to_string())?;
    Ok((STANDARD.encode(nonce), STANDARD.encode(ciphertext)))
}

fn decode_ciphertext(ciphertext: &str) -> Result<Vec<u8>, String> {
    if ciphertext.len() > MAX_ARCHIVE_BYTES {
        return Err("密文超过大小限制。".into());
    }
    let ciphertext = STANDARD
        .decode(ciphertext)
        .map_err(|_| "密文编码无效。".to_string())?;
    if ciphertext.len() < AUTH_TAG_BYTES {
        return Err("密文缺少完整的认证标签。".into());
    }
    if ciphertext.len() > MAX_WORKSPACE_BYTES + AUTH_TAG_BYTES {
        return Err("密文超过大小限制。".into());
    }
    Ok(ciphertext)
}

fn decrypt(
    nonce: &str,
    ciphertext: &str,
    key: &[u8; 32],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, String> {
    let nonce = decode::<12>(nonce, "nonce")?;
    let ciphertext = decode_ciphertext(ciphertext)?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ciphertext,
                aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| "无法解密：口令不正确，或文件已损坏／被修改。".into())
}

pub fn seal_archive(plaintext: &[u8], password: &str) -> Result<Archive, String> {
    validate_passphrase(password)?;
    seal_archive_payload(plaintext, password)
}

pub(crate) fn seal_sync_archive(plaintext: &[u8], password: &str) -> Result<Archive, String> {
    validate_sync_password(password)?;
    seal_archive_payload(plaintext, password)
}

fn seal_archive_payload(plaintext: &[u8], password: &str) -> Result<Archive, String> {
    let mut salt = [0_u8; 16];
    OsRng.fill_bytes(&mut salt);
    let key = derive_key(password, &salt)?;
    let (nonce, ciphertext) = encrypt(plaintext, &key, ARCHIVE_AAD)?;
    Ok(Archive {
        format: "termfaro".into(),
        version: 1,
        kdf: KDF.into(),
        salt: STANDARD.encode(salt),
        nonce,
        ciphertext,
    })
}

fn validate_archive(archive: &Archive) -> Result<[u8; 16], String> {
    if !matches!(archive.format.as_str(), "termfaro" | "termato")
        || archive.version != 1
        || archive.kdf != KDF
    {
        return Err("不支持的 Termfaro 备份格式／版本。".into());
    }
    decode::<16>(&archive.salt, "salt")
}

pub(crate) fn read_import_archive(bytes: &[u8]) -> Result<Archive, String> {
    let archive: Archive = serde_json::from_slice(bytes).map_err(|error| {
        if serde_json::from_slice::<LocalEnvelope>(bytes).is_ok_and(|envelope| {
            matches!(envelope.format.as_str(), "termfaro-local" | "termato-local")
        }) {
            return "这是 Termfaro 本地数据文件，请通过数据目录设置使用。".to_string();
        }
        format!("备份格式错误：{error}")
    })?;
    validate_archive(&archive)?;
    decode::<12>(&archive.nonce, "nonce")?;
    decode_ciphertext(&archive.ciphertext)?;
    Ok(archive)
}

pub fn open_archive(archive: &Archive, password: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    let salt = validate_archive(archive)?;
    validate_open_passphrase(password)?;
    let key = derive_key(password, &salt)?;
    let aad = if archive.format == "termfaro" {
        ARCHIVE_AAD
    } else {
        LEGACY_ARCHIVE_AAD
    };
    decrypt(&archive.nonce, &archive.ciphertext, &key, aad)
}

pub fn seal_local(plaintext: &[u8], key: &[u8; 32]) -> Result<Vec<u8>, String> {
    let (nonce, ciphertext) = encrypt(plaintext, key, LOCAL_AAD)?;
    serde_json::to_vec(&LocalEnvelope {
        format: "termfaro-local".into(),
        version: 1,
        nonce,
        ciphertext,
    })
    .map_err(|e| e.to_string())
}

pub fn open_local(bytes: &[u8], key: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>, String> {
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err("本地工作区超过大小限制。".into());
    }
    let envelope: LocalEnvelope =
        serde_json::from_slice(bytes).map_err(|e| format!("本地工作区格式错误：{e}"))?;
    if envelope.version != 1 {
        return Err("不支持的本地工作区版本。".into());
    }
    let aad = match envelope.format.as_str() {
        "termfaro-local" => LOCAL_AAD,
        "termato-local" => LEGACY_LOCAL_AAD,
        _ => return Err("不支持的本地工作区版本。".into()),
    };
    decrypt(&envelope.nonce, &envelope.ciphertext, key, aad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_unlock_preserves_existing_passwords_with_fewer_unicode_characters() {
        let key = random_key();
        let legacy_password = "原来的密钥";
        let legacy_envelope = seal_key_envelope(&key, legacy_password).unwrap();
        assert!(seal_profile_key(&key, legacy_password).is_err());
        assert!(seal_storage_key(&key, legacy_password).is_err());
        assert_eq!(
            *open_storage_key(&legacy_envelope, legacy_password).unwrap(),
            *key
        );
        assert_eq!(
            *open_profile_key(&legacy_envelope, legacy_password).unwrap(),
            *key
        );
        assert!(seal_storage_key(&key, "Abc123").is_err());
        assert!(seal_archive(b"test", "Abc123").is_err());
    }

    #[test]
    fn storage_key_envelope_is_domain_separated_from_archives() {
        let password = "independent data protection";
        let key = random_key();
        let envelope = seal_storage_key(&key, password).unwrap();
        assert_eq!(
            open_storage_key(&envelope, password).unwrap().as_ref(),
            key.as_ref()
        );
        let mut encoded = serde_json::to_value(&envelope).unwrap();
        encoded["format"] = "termato".into();
        let archive: Archive = serde_json::from_value(encoded).unwrap();
        assert!(open_archive(&archive, password).is_err());
    }

    #[test]
    fn storage_key_rejects_unknown_parameters_before_deriving_a_key() {
        let envelope: KeyEnvelope = serde_json::from_str(r#"{"format":"termato-storage-key","version":1,"kdf":"argon2id-m9999999999","salt":"","nonce":"","ciphertext":""}"#).unwrap();
        assert!(open_storage_key(&envelope, "a sufficiently long password")
            .unwrap_err()
            .contains("版本"));
    }

    #[test]
    fn archive_roundtrip_rejects_wrong_password_and_tampering() {
        let password = "correct horse tomato battery";
        let archive = seal_archive(b"private connection metadata", password).unwrap();
        assert_eq!(
            open_archive(&archive, password).unwrap().as_slice(),
            b"private connection metadata"
        );
        assert!(open_archive(&archive, "different password").is_err());
        let mut encoded = serde_json::to_value(&archive).unwrap();
        encoded["ciphertext"] = serde_json::Value::String(STANDARD.encode(b"modified"));
        let modified = serde_json::from_value(encoded).unwrap();
        assert!(open_archive(&modified, password).is_err());
    }

    #[test]
    fn sync_password_rules_count_unicode_characters_without_normalizing() {
        for password in [
            "Abc12345".to_string(),
            "x".repeat(32),
            "密钥同步口令八字".to_string(),
            "😀".repeat(32),
            " 123456 ".to_string(),
        ] {
            validate_sync_password(&password).unwrap();
        }
        for password in [
            String::new(),
            "Abc1234".to_string(),
            "密".repeat(7),
            "x".repeat(33),
            "😀".repeat(33),
        ] {
            assert!(validate_sync_password(&password)
                .unwrap_err()
                .contains("8–32"));
        }
    }

    #[test]
    fn sync_archives_and_new_master_keys_accept_the_same_password_boundaries() {
        let key = random_key();
        let plaintext = b"original workspace fields";
        for password in ["Abc12345".to_string(), "😀".repeat(32)] {
            let archive = seal_sync_archive(plaintext, &password).unwrap();
            assert_eq!(archive.format, "termfaro");
            assert_eq!(archive.version, 1);
            assert_eq!(archive.kdf, KDF);
            let parsed = read_import_archive(&serde_json::to_vec(&archive).unwrap()).unwrap();
            assert_eq!(
                open_archive(&parsed, &password).unwrap().as_slice(),
                plaintext
            );
            let envelope = seal_storage_key(&key, &password).unwrap();
            assert_eq!(*open_storage_key(&envelope, &password).unwrap(), *key);
        }
        assert!(seal_storage_key(&key, &"x".repeat(33)).is_err());
        assert!(seal_sync_archive(plaintext, &"x".repeat(33)).is_err());
    }

    #[test]
    fn sync_archive_preserves_password_spaces_and_authenticates_every_byte() {
        let password = " Abc12345 ";
        let archive = seal_sync_archive(b"private metadata", password).unwrap();
        assert_eq!(
            open_archive(&archive, password).unwrap().as_slice(),
            b"private metadata"
        );
        assert!(open_archive(&archive, "Abc12346").is_err());
        assert!(open_archive(&archive, password.trim()).is_err());
        let mut tampered = archive;
        let mut ciphertext = STANDARD.decode(&tampered.ciphertext).unwrap();
        ciphertext[0] ^= 1;
        tampered.ciphertext = STANDARD.encode(ciphertext);
        assert!(open_archive(&tampered, password).is_err());
    }

    #[test]
    fn legacy_long_passwords_still_open_archives_and_master_keys() {
        let password = "x".repeat(MAX_PASSWORD_BYTES);
        let plaintext = b"legacy workspace";
        let archive = seal_archive(plaintext, &password).unwrap();
        assert_eq!(
            open_archive(&archive, &password).unwrap().as_slice(),
            plaintext
        );
        let key = random_key();
        let envelope = seal_key_envelope(&key, &password).unwrap();
        assert_eq!(*open_storage_key(&envelope, &password).unwrap(), *key);
        assert!(seal_storage_key(&key, &password).is_err());
        assert!(open_storage_key(&envelope, &"x".repeat(MAX_PASSWORD_BYTES + 1)).is_err());
    }

    #[test]
    fn ordinary_archive_export_retains_its_existing_password_contract() {
        assert!(seal_archive(b"test", "Abc12345").is_err());
        assert!(seal_archive(b"test", "12345678901").is_err());
        let archive = seal_archive(b"test", "twelve bytes").unwrap();
        assert_eq!(
            open_archive(&archive, "twelve bytes").unwrap().as_slice(),
            b"test"
        );
        assert!(seal_archive(b"test", &"x".repeat(MAX_PASSWORD_BYTES + 1)).is_err());
    }

    #[test]
    fn archive_rejects_untrusted_kdf_before_allocating_work() {
        let malicious = r#"{"format":"termato","version":1,"kdf":"argon2id-m99999999999","salt":"","nonce":"","ciphertext":""}"#;
        let archive: Archive = serde_json::from_str(malicious).unwrap();
        assert!(open_archive(&archive, "sufficient password")
            .unwrap_err()
            .contains("版本"));
    }

    #[test]
    fn local_encryption_is_randomized_and_authenticated() {
        let key = random_key();
        let first = seal_local(b"test workspace", &key).unwrap();
        let second = seal_local(b"test workspace", &key).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            open_local(&first, &key).unwrap().as_slice(),
            b"test workspace"
        );
        assert!(open_local(&first, &random_key()).is_err());
        assert!(!String::from_utf8(first).unwrap().contains("test workspace"));
    }

    #[test]
    fn legacy_envelope_domains_remain_readable_and_new_writes_use_the_new_name() {
        let password = "legacy data protection password";
        let salt = [0x51; 16];
        let wrapping_key = derive_key(password, &salt).unwrap();
        let key = [0x72; 32];
        let plaintext = b"old workspace with original fields";
        let (nonce, ciphertext) = encrypt(
            plaintext,
            &wrapping_key,
            b"Termato archive v1 | argon2id m=65536 t=3 p=1 | AES-256-GCM",
        )
        .unwrap();
        let archive = Archive {
            format: "termato".into(),
            version: 1,
            kdf: KDF.into(),
            salt: STANDARD.encode(salt),
            nonce,
            ciphertext,
        };
        assert_eq!(
            open_archive(&archive, password).unwrap().as_slice(),
            plaintext
        );
        let legacy_import = read_import_archive(&serde_json::to_vec(&archive).unwrap()).unwrap();
        assert_eq!(
            open_archive(&legacy_import, password).unwrap().as_slice(),
            plaintext
        );
        let mut mislabeled = archive;
        mislabeled.format = "termfaro".into();
        assert!(open_archive(&mislabeled, password).is_err());

        let (nonce, ciphertext) =
            encrypt(plaintext, &key, b"Termato local workspace v1 | AES-256-GCM").unwrap();
        let local = serde_json::to_vec(&LocalEnvelope {
            format: "termato-local".into(),
            version: 1,
            nonce,
            ciphertext,
        })
        .unwrap();
        assert_eq!(open_local(&local, &key).unwrap().as_slice(), plaintext);
        assert!(read_import_archive(&local)
            .err()
            .unwrap()
            .contains("本地数据文件"));
        let (nonce, ciphertext) = encrypt(
            &key,
            &wrapping_key,
            b"Termato storage key v1 | argon2id m=65536 t=3 p=1 | AES-256-GCM",
        )
        .unwrap();
        let envelope = KeyEnvelope {
            format: "termato-storage-key".into(),
            version: 1,
            kdf: KDF.into(),
            salt: STANDARD.encode(salt),
            nonce,
            ciphertext,
        };
        assert_eq!(
            open_storage_key(&envelope, password).unwrap().as_ref(),
            &key
        );
        assert_eq!(
            open_profile_key(&envelope, password).unwrap().as_ref(),
            &key
        );

        assert_eq!(
            seal_archive(plaintext, password).unwrap().format,
            "termfaro"
        );
        assert_eq!(
            seal_storage_key(&key, password).unwrap().format,
            "termfaro-storage-key"
        );
        let written: LocalEnvelope =
            serde_json::from_slice(&seal_local(plaintext, &key).unwrap()).unwrap();
        assert_eq!(written.format, "termfaro-local");
    }
}
