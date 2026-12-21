use crate::{
    crypto,
    keychain_store::{self, NativeSecrets, Secrets},
    models::{Credential, Host},
    ssh_runtime, storage, storage_files,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tauri::Manager;
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct CredentialStore {
    pub(crate) version: u32,
    pub(crate) credentials: Vec<Credential>,
    pub(crate) passwords: HashMap<String, Zeroizing<String>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub(crate) private_keys: HashMap<String, Zeroizing<String>>,
}

impl Default for CredentialStore {
    fn default() -> Self {
        Self {
            version: 1,
            credentials: Vec::new(),
            passwords: HashMap::new(),
            private_keys: HashMap::new(),
        }
    }
}

fn validate_credential(credential: &Credential) -> Result<(), String> {
    let (id, name, username) = match credential {
        Credential::SshKey {
            id, name, username, ..
        }
        | Credential::Password { id, name, username } => (id, name, username),
    };
    if id.is_empty()
        || id.len() > 128
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    {
        return Err("凭据 id 需要 1–128 个字母、数字、点、下划线或连字符。".into());
    }
    if name.trim().is_empty() || name.len() > 160 || name.chars().any(char::is_control) {
        return Err("凭据名称不能为空、包含控制字符或超过 160 字节。".into());
    }
    if matches!(credential, Credential::Password { .. }) && username.is_empty() {
        return Err("密码凭据需要填写用户名。".into());
    }
    if username.len() > 256 || username.chars().any(char::is_control) {
        return Err("凭据用户名不能超过 256 字节或包含控制字符。".into());
    }
    if let Credential::SshKey {
        identity_file,
        public_key,
        stored_private_key,
        ..
    } = credential
    {
        if *stored_private_key && !identity_file.is_empty() {
            return Err("粘贴私钥与私钥文件路径不能同时使用。".into());
        }
        if !stored_private_key
            && (identity_file.is_empty()
                || identity_file.len() > 4096
                || identity_file.chars().any(char::is_control)
                || (!Path::new(identity_file).is_absolute() && !identity_file.starts_with("~/"))
                || identity_file.contains('%')
                || identity_file.contains("${"))
        {
            return Err("请选择不含控制字符或 OpenSSH 变量的绝对私钥路径（也可使用 ~/）。".into());
        }
        if let Some(public_key) = public_key {
            validate_public_key(public_key)?;
        }
    }
    Ok(())
}

fn validate_public_key(public_key: &str) -> Result<(), String> {
    if public_key.len() > 16384 {
        return Err("公钥文本不能超过 16 KiB。".into());
    }
    let public_key = public_key.trim_end_matches(['\r', '\n']);
    if public_key.contains("PRIVATE KEY") || public_key.chars().any(char::is_control) {
        return Err("仅接受单行 OpenSSH 公钥文本，不接受私钥内容。".into());
    }
    let mut fields = public_key.split_whitespace();
    let algorithm = fields.next().ok_or("请输入 OpenSSH 公钥文本。")?;
    if !(algorithm.starts_with("ssh-")
        || algorithm.starts_with("ecdsa-")
        || algorithm.starts_with("sk-"))
    {
        return Err("请输入 OpenSSH 公钥文本。".into());
    }
    let bytes = STANDARD
        .decode(fields.next().ok_or("公钥缺少编码内容。")?)
        .map_err(|_| "公钥编码无效。")?;
    let encoded_length = bytes.get(..4).ok_or("公钥编码无效。")?;
    let length = u32::from_be_bytes(encoded_length.try_into().unwrap()) as usize;
    if length != algorithm.len()
        || bytes.get(4..4 + algorithm.len()) != Some(algorithm.as_bytes())
        || bytes.len() <= 4 + algorithm.len()
    {
        return Err("公钥类型与编码内容不匹配。".into());
    }
    Ok(())
}

fn validate_password(password: &str) -> Result<(), String> {
    if password.is_empty() || password.len() > 1022 || password.contains(['\0', '\r', '\n']) {
        return Err("密码不能为空、超过 1022 字节或包含换行、NUL。".into());
    }
    Ok(())
}

fn validate_private_key_text(private_key: &str) -> Result<(), String> {
    const HEADERS: [&str; 6] = [
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "-----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN EC PRIVATE KEY-----",
        "-----BEGIN DSA PRIVATE KEY-----",
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN ENCRYPTED PRIVATE KEY-----",
    ];
    if private_key.len() > 65536
        || private_key.contains('\0')
        || !HEADERS.iter().any(|header| private_key.starts_with(header))
    {
        return Err("请输入不超过 64 KiB 的 OpenSSH 或 PEM 私钥文本。".into());
    }
    Ok(())
}

fn validate_store(store: &CredentialStore) -> Result<(), String> {
    if store.version != 1 {
        return Err("不支持的本地凭据版本。".into());
    }
    if store.credentials.len() > 10000 {
        return Err("本地凭据不能超过 10000 项。".into());
    }
    let mut ids = HashSet::new();
    let mut password_ids = HashSet::new();
    let mut private_key_ids = HashSet::new();
    for credential in &store.credentials {
        validate_credential(credential)?;
        if !ids.insert(credential.id()) {
            return Err("本地凭据包含重复 id。".into());
        }
        if matches!(credential, Credential::Password { .. }) {
            let password = store
                .passwords
                .get(credential.id())
                .ok_or("密码凭据缺少已保存的密码。")?;
            validate_password(password)?;
            password_ids.insert(credential.id());
        }
        if matches!(
            credential,
            Credential::SshKey {
                stored_private_key: true,
                ..
            }
        ) {
            let private_key = store
                .private_keys
                .get(credential.id())
                .ok_or("SSH 凭据缺少已保存的私钥。")?;
            validate_private_key_text(private_key)?;
            private_key_ids.insert(credential.id());
        }
    }
    if store.passwords.len() != password_ids.len()
        || store
            .passwords
            .keys()
            .any(|id| !password_ids.contains(id.as_str()))
    {
        return Err("本地凭据包含没有对应密码条目的秘密。".into());
    }
    if store.private_keys.len() != private_key_ids.len()
        || store
            .private_keys
            .keys()
            .any(|id| !private_key_ids.contains(id.as_str()))
    {
        return Err("本地凭据包含没有对应密钥条目的私钥。".into());
    }
    Ok(())
}

fn store_from_bytes(plaintext: &[u8]) -> Result<CredentialStore, String> {
    if plaintext.len() > crypto::MAX_WORKSPACE_BYTES {
        return Err("凭据超过 8 MiB 限制。".into());
    }
    let store = serde_json::from_slice(plaintext).map_err(|_| "本地凭据格式错误。")?;
    validate_store(&store)?;
    Ok(store)
}

pub(crate) fn validate_credentials_bytes(plaintext: &[u8]) -> Result<(), String> {
    store_from_bytes(plaintext).map(|_| ())
}

fn read_store(path: &Path, key: &[u8; 32]) -> Result<CredentialStore, String> {
    if !path.try_exists().map_err(|error| error.to_string())? {
        return Ok(CredentialStore::default());
    }
    let encrypted = storage::read_limited(path, crypto::MAX_ARCHIVE_BYTES)?;
    store_from_bytes(&crypto::open_local(&encrypted, key)?)
}

fn write_store(path: &Path, store: &CredentialStore, key: &[u8; 32]) -> Result<(), String> {
    let plaintext = encode_store(store)?;
    storage::atomic_write(path, &crypto::seal_local(&plaintext, key)?)
}

fn encode_store(store: &CredentialStore) -> Result<Zeroizing<Vec<u8>>, String> {
    validate_store(store)?;
    let plaintext =
        Zeroizing::new(serde_json::to_vec(store).map_err(|_| "无法编码凭据。".to_string())?);
    if plaintext.len() > crypto::MAX_WORKSPACE_BYTES {
        return Err("凭据超过 8 MiB 限制。".into());
    }
    Ok(plaintext)
}

fn read_selected_store(
    directory: &Path,
    key: &[u8; 32],
    selected: &storage::CredentialStorage,
    secrets: &mut impl Secrets,
) -> Result<CredentialStore, String> {
    match selected {
        storage::CredentialStorage::File => {
            read_store(&directory.join(storage_files::CREDENTIALS), key)
        }
        storage::CredentialStorage::Keychain { id } => {
            store_from_bytes(&keychain_store::read(id, secrets)?)
        }
    }
}

pub(crate) fn transfer_credentials(
    directory: &Path,
    key: &[u8; 32],
    ids: &[String],
) -> Result<CredentialStore, String> {
    select_transfer_credentials(
        directory,
        key,
        ids,
        "文件引用型 SSH 凭据不能直接传到手机；请先将私钥导入已有凭据库，再重新选择。",
    )
}

pub(crate) fn profile_transfer_credentials(
    directory: &Path,
    key: &[u8; 32],
    ids: &[String],
) -> Result<CredentialStore, String> {
    select_transfer_credentials(
        directory,
        key,
        ids,
        "文件引用型 SSH 凭据需要先将私钥导入凭据库，才能发送到其他空间。",
    )
}

fn is_file_reference(credential: &Credential) -> bool {
    matches!(
        credential,
        Credential::SshKey {
            stored_private_key: false,
            ..
        }
    )
}

fn select_transfer_credentials(
    directory: &Path,
    key: &[u8; 32],
    ids: &[String],
    file_reference_error: &str,
) -> Result<CredentialStore, String> {
    if ids.is_empty() {
        return Ok(CredentialStore::default());
    }
    let selected = storage::credential_storage(directory, key)?;
    let mut store = read_selected_store(directory, key, &selected, &mut NativeSecrets)?;
    let selected: HashSet<_> = ids.iter().map(String::as_str).collect();
    store
        .credentials
        .retain(|item| selected.contains(item.id()));
    if store.credentials.len() != ids.len() {
        return Err("选中的凭据已删除或重复，请重新选择。".into());
    }
    if store.credentials.iter().any(is_file_reference) {
        return Err(file_reference_error.into());
    }
    store
        .passwords
        .retain(|id, _| selected.contains(id.as_str()));
    store
        .private_keys
        .retain(|id, _| selected.contains(id.as_str()));
    validate_store(&store)?;
    Ok(store)
}

pub(crate) fn merge_profile_credentials(
    directory: &Path,
    key: &[u8; 32],
    source: CredentialStore,
) -> Result<Option<Vec<u8>>, String> {
    validate_store(&source)?;
    if source.credentials.is_empty() {
        return Ok(None);
    }
    if source.credentials.iter().any(is_file_reference) {
        return Err("接收的凭据包含本地私钥文件引用。".into());
    }
    if storage::credential_storage(directory, key)? != storage::CredentialStorage::File {
        return Err("接收凭据需要使用文件凭据存储。".into());
    }
    let path = directory.join(storage_files::CREDENTIALS);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.file_type().is_file() => {
            return Err("凭据数据必须是普通文件，不能是符号链接。".into());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    let mut target = read_store(&path, key)?;
    if merge_credential_records(&mut target, source, "接收的凭据")? == 0 {
        return Ok(None);
    }
    crypto::seal_local(&encode_store(&target)?, key).map(Some)
}

fn write_selected_store(
    directory: &Path,
    key: &[u8; 32],
    selected: &storage::CredentialStorage,
    store: &CredentialStore,
    secrets: &mut impl Secrets,
) -> Result<(), String> {
    match selected {
        storage::CredentialStorage::File => {
            write_store(&directory.join(storage_files::CREDENTIALS), store, key)
        }
        storage::CredentialStorage::Keychain { id } => {
            keychain_store::write(id, &encode_store(store)?, secrets)
        }
    }
}

pub(crate) enum RecoveredCredentials {
    Unchanged,
    File {
        encrypted: Vec<u8>,
        added: usize,
    },
    Keychain {
        id: String,
        bytes: Zeroizing<Vec<u8>>,
        added: usize,
    },
}

fn prepare_recovered_credentials_with(
    source_directory: &Path,
    source_key: &[u8; 32],
    source_hosts: &[Host],
    target_directory: &Path,
    target_key: &[u8; 32],
    secrets: &mut impl Secrets,
) -> Result<RecoveredCredentials, String> {
    let source_selection = storage::credential_storage(source_directory, source_key)?;
    let source = read_selected_store(source_directory, source_key, &source_selection, secrets)?;
    let source_ids: HashSet<&str> = source.credentials.iter().map(Credential::id).collect();
    for host in source_hosts {
        if let Some(id) = &host.credential_id {
            if !source_ids.contains(id.as_str()) {
                return Err(format!(
                    "旧主机 {} 引用的凭据 {id} 在旧凭据库中不存在；不会绑定当前同 id 凭据。",
                    host.name
                ));
            }
        }
    }
    let target_selection = storage::credential_storage(target_directory, target_key)?;
    let mut target = read_selected_store(target_directory, target_key, &target_selection, secrets)?;
    let added = merge_credential_records(&mut target, source, "旧凭据")?;
    if added == 0 {
        return Ok(RecoveredCredentials::Unchanged);
    }
    let bytes = encode_store(&target)?;
    match target_selection {
        storage::CredentialStorage::File => Ok(RecoveredCredentials::File {
            encrypted: crypto::seal_local(&bytes, target_key)?,
            added,
        }),
        storage::CredentialStorage::Keychain { id } => {
            Ok(RecoveredCredentials::Keychain { id, bytes, added })
        }
    }
}

fn merge_credential_records(
    target: &mut CredentialStore,
    mut source: CredentialStore,
    label: &str,
) -> Result<usize, String> {
    let existing: HashMap<String, usize> = target
        .credentials
        .iter()
        .enumerate()
        .map(|(index, credential)| (credential.id().to_owned(), index))
        .collect();
    let mut added = 0;
    for credential in source.credentials {
        let id = credential.id();
        if let Some(index) = existing.get(id) {
            if target.credentials[*index] != credential
                || target.passwords.get(id) != source.passwords.get(id)
                || target.private_keys.get(id) != source.private_keys.get(id)
            {
                return Err(format!(
                    "{label} {id} 与当前凭据的内容不同；不会覆盖或修改其 id。"
                ));
            }
            continue;
        }
        if let Some(password) = source.passwords.remove(id) {
            target.passwords.insert(id.to_owned(), password);
        }
        if let Some(private_key) = source.private_keys.remove(id) {
            target.private_keys.insert(id.to_owned(), private_key);
        }
        target.credentials.push(credential);
        added += 1;
    }
    Ok(added)
}

// Recovery is planned under the storage lock, before the caller writes any workspace changes.
pub(crate) fn prepare_recovered_credentials(
    source_directory: &Path,
    source_key: &[u8; 32],
    source_hosts: &[Host],
    target_directory: &Path,
    target_key: &[u8; 32],
) -> Result<RecoveredCredentials, String> {
    prepare_recovered_credentials_with(
        source_directory,
        source_key,
        source_hosts,
        target_directory,
        target_key,
        &mut NativeSecrets,
    )
}

fn commit_recovered_keychain_with(
    id: &str,
    bytes: &[u8],
    secrets: &mut impl Secrets,
) -> Result<(), String> {
    keychain_store::write(id, bytes, secrets)?;
    let stored = keychain_store::read(id, secrets)
        .map_err(|error| format!("系统凭据已写入，但导入验证失败：{error}"))?;
    if stored.as_slice() != bytes {
        return Err("系统凭据已写入，但读取内容与导入内容不同；旧数据恢复入口仍保留。".into());
    }
    Ok(())
}

pub(crate) fn commit_recovered_keychain(id: &str, bytes: &[u8]) -> Result<(), String> {
    commit_recovered_keychain_with(id, bytes, &mut NativeSecrets)
}

#[cfg(test)]
pub(crate) fn read_credentials_file(
    path: &Path,
    key: &[u8; 32],
) -> Result<Vec<Credential>, String> {
    Ok(read_store(path, key)?.credentials)
}

#[cfg(test)]
fn list_credentials_at(path: &Path) -> Result<Vec<Credential>, String> {
    if !path.try_exists().map_err(|error| error.to_string())? {
        return Ok(Vec::new());
    }
    storage::with_unlocked_key(|key| read_credentials_file(path, key))
}

#[tauri::command]
pub async fn list_credentials(app: tauri::AppHandle) -> Result<Vec<Credential>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            let selected = storage::credential_storage(directory, key)?;
            Ok(read_selected_store(directory, key, &selected, &mut NativeSecrets)?.credentials)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CredentialStorageChoice {
    File,
    Keychain,
}

#[derive(Serialize)]
pub struct CredentialStorageInfo {
    storage: CredentialStorageChoice,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<String>,
}

fn storage_choice(selected: &storage::CredentialStorage) -> CredentialStorageChoice {
    match selected {
        storage::CredentialStorage::File => CredentialStorageChoice::File,
        storage::CredentialStorage::Keychain { .. } => CredentialStorageChoice::Keychain,
    }
}

#[tauri::command]
pub async fn get_credentials_storage(
    app: tauri::AppHandle,
) -> Result<CredentialStorageInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            Ok(CredentialStorageInfo {
                storage: storage_choice(&storage::credential_storage(directory, key)?),
                warning: None,
            })
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn remove_selected_store(
    directory: &Path,
    selected: &storage::CredentialStorage,
    secrets: &mut impl Secrets,
) -> Result<(), String> {
    match selected {
        storage::CredentialStorage::File => {
            match fs::remove_file(directory.join(storage_files::CREDENTIALS)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error.to_string()),
            }
            #[cfg(unix)]
            fs::File::open(directory)
                .and_then(|file| file.sync_all())
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        storage::CredentialStorage::Keychain { id } => keychain_store::delete(id, secrets),
    }
}

fn switch_storage(
    directory: &Path,
    key: &[u8; 32],
    choice: CredentialStorageChoice,
    secrets: &mut impl Secrets,
    commit: impl FnOnce(&Path, &[u8; 32], &storage::CredentialStorage) -> Result<(), String>,
) -> Result<CredentialStorageInfo, String> {
    let source = storage::credential_storage(directory, key)?;
    if storage_choice(&source) == choice {
        return Ok(CredentialStorageInfo {
            storage: choice,
            warning: None,
        });
    }
    let store = read_selected_store(directory, key, &source, secrets)?;
    let target = match choice {
        CredentialStorageChoice::File => {
            match fs::symlink_metadata(directory.join(storage_files::CREDENTIALS)) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
                Ok(_) => {
                    return Err("目录中已有未启用的凭据文件，请先确认其内容；不会覆盖。".into())
                }
            }
            write_store(&directory.join(storage_files::CREDENTIALS), &store, key)?;
            storage::CredentialStorage::File
        }
        CredentialStorageChoice::Keychain => storage::CredentialStorage::Keychain {
            id: keychain_store::create(&encode_store(&store)?, secrets)?,
        },
    };
    // The provider selection is committed only after its complete credential payload is readable.
    let verification = read_selected_store(directory, key, &target, secrets).and_then(|verified| {
        if verified == store {
            Ok(())
        } else {
            Err("目标凭据库校验失败，原存储选择未改变。".into())
        }
    });
    if let Err(error) = verification {
        return Err(match remove_selected_store(directory, &target, secrets) {
            Ok(()) => error,
            Err(cleanup) => format!("{error}；未启用的目标凭据无法清理：{cleanup}"),
        });
    }
    let mut warning = None;
    if let Err(error) = commit(directory, key, &target) {
        match storage::credential_storage(directory, key) {
            Ok(actual) if actual == target => {
                warning = Some(format!("凭据存储已切换，但设置同步失败：{error}"));
            }
            Ok(actual) if actual == source => {
                return Err(match remove_selected_store(directory, &target, secrets) {
                    Ok(()) => error,
                    Err(cleanup) => format!("{error}；未启用的目标凭据无法清理：{cleanup}"),
                });
            }
            _ => {
                return Err(format!(
                    "{error}；无法确认当前存储选择，两个凭据副本均已保留。"
                ))
            }
        }
    }
    if let Err(error) = remove_selected_store(directory, &source, secrets) {
        let cleanup = format!("凭据存储已切换，但原副本清理失败：{error}");
        warning = Some(match warning {
            Some(warning) => format!("{warning}；{cleanup}"),
            None => cleanup,
        });
    }
    Ok(CredentialStorageInfo {
        storage: choice,
        warning,
    })
}

#[tauri::command]
pub async fn set_credentials_storage(
    app: tauri::AppHandle,
    storage: CredentialStorageChoice,
) -> Result<CredentialStorageInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if storage == CredentialStorageChoice::Keychain
            && crate::profiles::storage_directory(&app)?.is_some()
        {
            return Err("用户空间的凭据固定保存在其加密文件中。".into());
        }
        storage::with_unlocked_storage(&app, |directory, key| {
            crate::mobile_transfer::invalidate_context()?;
            switch_storage(
                directory,
                key,
                storage,
                &mut NativeSecrets,
                storage::set_credential_storage,
            )
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn runtime_key_directory(directory: &Path) -> Result<std::path::PathBuf, String> {
    let path = directory.join("runtime-keys");
    match fs::create_dir(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("无法创建临时私钥目录：{error}")),
    }
    if !fs::symlink_metadata(&path)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_dir()
    {
        return Err("临时私钥目录必须是本机目录，不能是符号链接。".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    Ok(path)
}

fn private_key_file(directory: &Path, private_key: &str) -> Result<tempfile::TempPath, String> {
    let mut file = tempfile::Builder::new()
        .prefix("identity-")
        .tempfile_in(runtime_key_directory(directory)?)
        .map_err(|error| format!("无法创建临时私钥文件：{error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    // OpenSSH's private-key reader rejects CRLF; the encrypted source stays verbatim.
    let contents = Zeroizing::new(private_key.replace("\r\n", "\n"));
    file.write_all(contents.as_bytes())
        .map_err(|error| format!("无法写入临时私钥：{error}"))?;
    if !contents.ends_with('\n') {
        file.write_all(b"\n")
            .map_err(|error| format!("无法写入临时私钥：{error}"))?;
    }
    // Win32 OpenSSH reads with _wfopen_s, which denies an open writer.
    // Keep the cleanup lease without retaining the writable file handle.
    Ok(file.into_temp_path())
}

fn validate_private_key_file(path: &Path) -> Result<(), String> {
    let mut child = Command::new(ssh_runtime::program("ssh-keygen")?)
        .args(["-l", "-P", "", "-f"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("LC_ALL", "C")
        .env("PATH", ssh_runtime::directory()?)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("SSH_ASKPASS")
        .spawn()
        .map_err(|error| format!("无法启动内置私钥校验工具：{error}"))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err("私钥格式无效或加密格式无法离线验证。支持加密 OpenSSH 与未加密 PEM；加密 PEM 请转换为 OpenSSH 或引用原文件。".into())
                };
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            result => {
                let kill_result = child.kill();
                let wait_result = child.wait();
                kill_result
                    .and(wait_result.map(|_| ()))
                    .map_err(|_| "私钥校验进程清理失败。")?;
                return match result {
                    Ok(None) => Err("私钥格式校验超时。".into()),
                    Err(_) => Err("无法读取私钥格式校验结果。".into()),
                    Ok(Some(_)) => unreachable!(),
                };
            }
        }
    }
}

fn cleanup_runtime_key_directory(directory: &Path) -> Result<(), String> {
    let path = directory.join("runtime-keys");
    if !path.try_exists().map_err(|error| error.to_string())? {
        return Ok(());
    }
    if !fs::symlink_metadata(&path)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_dir()
    {
        return Err("临时私钥目录必须是本机目录，不能是符号链接。".into());
    }
    for entry in fs::read_dir(&path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.file_name().to_string_lossy().starts_with("identity-") {
            fs::remove_file(entry.path())
                .map_err(|error| format!("无法清理上次运行的临时私钥：{error}"))?;
        }
    }
    Ok(())
}

pub fn cleanup_runtime_keys(app: &tauri::AppHandle) -> Result<(), String> {
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    cleanup_runtime_key_directory(&directory)
}

#[tauri::command]
pub async fn read_private_key_file() -> Result<Option<Zeroizing<String>>, String> {
    let selected = rfd::AsyncFileDialog::new()
        .set_title("选择 SSH 私钥文件")
        .pick_file()
        .await;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let path = selected.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || read_private_key_path(&path).map(Some))
        .await
        .map_err(|error| error.to_string())?
}

fn read_private_key_path(path: &Path) -> Result<Zeroizing<String>, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(65537)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > 65536 {
        return Err("私钥文件不能超过 64 KiB。".into());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "私钥文件需要 UTF-8 文本。")?;
    validate_private_key_text(text)?;
    Ok(Zeroizing::new(text.to_owned()))
}

#[tauri::command]
pub async fn read_public_key_file() -> Result<Option<String>, String> {
    let selected = rfd::AsyncFileDialog::new()
        .set_title("选择 SSH 公钥文件")
        .add_filter("SSH 公钥", &["pub"])
        .pick_file()
        .await;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let path = selected.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || read_public_key_path(&path).map(Some))
        .await
        .map_err(|error| error.to_string())?
}

fn read_public_key_path(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(16385)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > 16384 {
        return Err("公钥文件不能超过 16 KiB。".into());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "公钥文件需要 UTF-8 文本。")?;
    let public_key = text.trim_end_matches(['\r', '\n']);
    validate_public_key(public_key)?;
    Ok(public_key.to_owned())
}

fn update_credential(
    mut store: CredentialStore,
    credential: Credential,
    password: Option<Zeroizing<String>>,
    private_key: Option<Zeroizing<String>>,
    runtime_directory: &Path,
) -> Result<CredentialStore, String> {
    validate_credential(&credential)?;
    match &credential {
        Credential::Password { id, .. } => {
            if private_key.is_some() {
                return Err("密码凭据不能附带私钥。".into());
            }
            store.private_keys.remove(id);
            match password {
                Some(password) => {
                    validate_password(&password)?;
                    store.passwords.insert(id.clone(), password);
                }
                None if !store.passwords.contains_key(id) => {
                    return Err("新建密码凭据时需要输入密码。".into());
                }
                None => {}
            }
        }
        Credential::SshKey {
            id,
            stored_private_key,
            ..
        } => {
            if password.is_some() {
                return Err("SSH 密钥凭据不能附带密码。".into());
            }
            store.passwords.remove(id);
            if *stored_private_key {
                match private_key {
                    Some(private_key) => {
                        validate_private_key_text(&private_key)?;
                        let file = private_key_file(runtime_directory, &private_key)?;
                        validate_private_key_file(&file)?;
                        file.close().map_err(|_| "无法删除私钥校验临时文件。")?;
                        store.private_keys.insert(id.clone(), private_key);
                    }
                    None if !store.private_keys.contains_key(id) => {
                        return Err("新建粘贴密钥凭据时需要输入私钥。".into());
                    }
                    None => {}
                }
            } else {
                if private_key.is_some() {
                    return Err("私钥文件路径与粘贴内容不能同时保存。".into());
                }
                store.private_keys.remove(id);
            }
        }
    }
    match store
        .credentials
        .iter()
        .position(|entry| entry.id() == credential.id())
    {
        Some(index) => store.credentials[index] = credential,
        None => store.credentials.push(credential),
    }
    validate_store(&store)?;
    Ok(store)
}

#[cfg(test)]
fn save_credential_file(
    path: &Path,
    credential: Credential,
    password: Option<Zeroizing<String>>,
    private_key: Option<Zeroizing<String>>,
    key: &[u8; 32],
    runtime_directory: &Path,
) -> Result<Vec<Credential>, String> {
    let store = update_credential(
        read_store(path, key)?,
        credential,
        password,
        private_key,
        runtime_directory,
    )?;
    write_store(path, &store, key)?;
    Ok(store.credentials)
}

#[tauri::command]
pub async fn save_credential(
    app: tauri::AppHandle,
    credential: Credential,
    password: Option<String>,
    private_key: Option<String>,
) -> Result<Vec<Credential>, String> {
    let password = password.map(Zeroizing::new);
    let private_key = private_key.map(Zeroizing::new);
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            let runtime = storage::local_runtime_root(&app)?;
            crate::mobile_transfer::invalidate_context()?;
            let selected = storage::credential_storage(directory, key)?;
            let mut secrets = NativeSecrets;
            let store = update_credential(
                read_selected_store(directory, key, &selected, &mut secrets)?,
                credential,
                password,
                private_key,
                &runtime,
            )?;
            write_selected_store(directory, key, &selected, &store, &mut secrets)?;
            Ok(store.credentials)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn remove_credential(
    store: &mut CredentialStore,
    directory: &Path,
    id: &str,
    key: &[u8; 32],
) -> Result<(), String> {
    let index = store
        .credentials
        .iter()
        .position(|entry| entry.id() == id)
        .ok_or("凭据不存在。")?;
    let workspace_path = directory.join(storage_files::WORKSPACE);
    if workspace_path
        .try_exists()
        .map_err(|error| error.to_string())?
    {
        let encrypted = storage::read_limited(&workspace_path, crypto::MAX_ARCHIVE_BYTES)?;
        let workspace = storage::workspace_from_bytes(&crypto::open_local(&encrypted, key)?)?;
        if workspace
            .hosts
            .iter()
            .any(|host| host.credential_id.as_deref() == Some(id))
        {
            return Err("仍有主机引用此凭据，请先修改这些主机的认证配置。".into());
        }
    }
    store.credentials.remove(index);
    store.passwords.remove(id);
    store.private_keys.remove(id);
    Ok(())
}

#[cfg(test)]
fn delete_credential_file(
    directory: &Path,
    id: &str,
    key: &[u8; 32],
) -> Result<Vec<Credential>, String> {
    let path = directory.join(storage_files::CREDENTIALS);
    let mut store = read_store(&path, key)?;
    remove_credential(&mut store, directory, id, key)?;
    write_store(&path, &store, key)?;
    Ok(store.credentials)
}

#[tauri::command]
pub async fn delete_credential(
    app: tauri::AppHandle,
    id: String,
) -> Result<Vec<Credential>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            let selected = storage::credential_storage(directory, key)?;
            let mut secrets = NativeSecrets;
            let mut store = read_selected_store(directory, key, &selected, &mut secrets)?;
            crate::mobile_transfer::invalidate_context()?;
            remove_credential(&mut store, directory, &id, key)?;
            write_selected_store(directory, key, &selected, &store, &mut secrets)?;
            Ok(store.credentials)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

pub struct ResolvedHost {
    pub host: Host,
    pub password: Option<Zeroizing<String>>,
    pub credential_directory: Option<PathBuf>,
    pub private_key_file: Option<tempfile::TempPath>,
    pub credential_name: Option<String>,
    pub origin_directory: Result<Option<PathBuf>, String>,
}

fn freeze_menu_identity(resolved: &mut ResolvedHost, runtime: &Path) -> Result<(), String> {
    if resolved.host.jumpserver_menu != Some(true)
        || resolved.private_key_file.is_some()
        || resolved.host.identity_file.is_empty()
    {
        return Ok(());
    }
    crate::terminal::validate_host(&resolved.host)?;
    let selected = if let Some(relative) = resolved.host.identity_file.strip_prefix("~/") {
        #[cfg(windows)]
        let home = std::env::var_os("USERPROFILE");
        #[cfg(not(windows))]
        let home = std::env::var_os("HOME");
        PathBuf::from(home.ok_or("无法解析 ~/ 私钥路径，请选择绝对路径。")?).join(relative)
    } else {
        PathBuf::from(&resolved.host.identity_file)
    };
    if !fs::metadata(&selected)
        .map_err(|error| format!("无法读取网关私钥：{error}"))?
        .is_file()
    {
        return Err("网关私钥路径必须是文件。".into());
    }
    // OpenSSH loads these companions too; leasing only the key must not drop its certificate.
    let certificate_error =
        "JumpServer 交互菜单暂不支持带 SSH 证书的私钥，请使用普通 SSH 或资产直连。";
    for suffix in ["-cert", "-cert.pub"] {
        let mut companion = selected.as_os_str().to_os_string();
        companion.push(suffix);
        if Path::new(&companion)
            .try_exists()
            .map_err(|error| format!("无法检查网关证书：{error}"))?
        {
            return Err(certificate_error.into());
        }
    }
    let mut public = selected.as_os_str().to_os_string();
    public.push(".pub");
    match fs::metadata(&public) {
        Ok(metadata) => {
            if !metadata.is_file() {
                return Err("网关公钥路径必须是文件。".into());
            }
            let file =
                fs::File::open(&public).map_err(|error| format!("无法检查网关公钥：{error}"))?;
            let mut bytes = Vec::new();
            file.take(16385)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("无法检查网关公钥：{error}"))?;
            if bytes.len() > 16384 {
                return Err("网关公钥文件不能超过 16 KiB。".into());
            }
            if bytes.split(|byte| *byte == b'\n').any(|line| {
                line.split(|byte| byte.is_ascii_whitespace())
                    .find(|word| !word.is_empty())
                    .is_some_and(|algorithm| algorithm.ends_with(b"-cert-v01@openssh.com"))
            }) {
                return Err(certificate_error.into());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("无法检查网关公钥：{error}")),
    }
    let private_key =
        read_private_key_path(&selected).map_err(|error| format!("无法读取网关私钥：{error}"))?;
    // The gateway pool fingerprints this lease and OpenSSH must read those same bytes.
    let file = private_key_file(runtime, &private_key)?;
    let path = file
        .to_str()
        .ok_or("临时私钥路径需要 UTF-8 编码。")?
        .to_owned();
    resolved.host.identity_file = path;
    resolved.private_key_file = Some(file);
    Ok(())
}

fn resolve_credential(
    store: &CredentialStore,
    host: &Host,
    id: &str,
    directory: &Path,
) -> Result<ResolvedHost, String> {
    let credential = store
        .credentials
        .iter()
        .find(|credential| credential.id() == id)
        .ok_or("此主机引用的本地凭据不存在，请重新绑定凭据。")?;
    let mut resolved = ResolvedHost {
        host: host.clone(),
        password: None,
        credential_directory: None,
        private_key_file: None,
        credential_name: Some(match credential {
            Credential::SshKey { name, .. } | Credential::Password { name, .. } => name.clone(),
        }),
        origin_directory: Ok(None),
    };
    match credential {
        Credential::SshKey {
            identity_file,
            stored_private_key,
            ..
        } => {
            if *stored_private_key {
                let private_key = store
                    .private_keys
                    .get(id)
                    .ok_or("SSH 凭据缺少已保存的私钥。")?;
                let file = private_key_file(directory, private_key)?;
                resolved.host.identity_file = file
                    .to_str()
                    .ok_or("临时私钥路径需要 UTF-8 编码。")?
                    .to_owned();
                resolved.private_key_file = Some(file);
            } else {
                resolved.host.identity_file = identity_file.clone();
            }
        }
        Credential::Password { id, username, .. } => {
            resolved.host.username = username.clone();
            resolved.host.identity_file.clear();
            let password = store
                .passwords
                .get(id)
                .ok_or("密码凭据缺少已保存的密码。")?
                .clone();
            resolved.password = Some(password);
        }
    }
    if let Some(target) = &host.jumpserver {
        resolved.host.username = target.connection_username(&resolved.host.username)?;
    }
    freeze_menu_identity(&mut resolved, directory)?;
    Ok(resolved)
}

fn read_host_credential_store(
    directory: &Path,
    key: &[u8; 32],
    expected_directory: Option<&Path>,
    secrets: &mut impl Secrets,
) -> Result<CredentialStore, String> {
    if expected_directory.is_some_and(|expected| directory != expected) {
        return Err(
            "数据目录已切换；无法从其他目录读取此会话的凭据，请在当前目录重新打开主机。".into(),
        );
    }
    let selected = storage::credential_storage(directory, key)?;
    read_selected_store(directory, key, &selected, secrets)
}

pub(crate) fn connection_log_directory(
    app: &tauri::AppHandle,
    expected_directory: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    storage::with_storage(app, |directory, key| {
        if expected_directory.is_some_and(|expected| directory != expected) {
            return Err("数据目录已切换，无法记录此连接的原始日志。".into());
        }
        Ok(key.as_ref().map(|_| directory.to_path_buf()))
    })
}

pub fn resolve_host(
    app: &tauri::AppHandle,
    host: &Host,
    expected_directory: Option<&Path>,
) -> Result<ResolvedHost, String> {
    host.validate_jumpserver_mode()?;
    host.validate_idle_timeout()?;
    host.require_ssh()?;
    let Some(id) = &host.credential_id else {
        let mut resolved = host.clone();
        if let Some(target) = &host.jumpserver {
            resolved.username = target.connection_username(&host.username)?;
        }
        let mut resolved = ResolvedHost {
            host: resolved,
            password: None,
            credential_directory: None,
            private_key_file: None,
            credential_name: None,
            origin_directory: connection_log_directory(app, expected_directory),
        };
        if host.jumpserver_menu == Some(true) && !host.identity_file.is_empty() {
            freeze_menu_identity(&mut resolved, &storage::local_runtime_root(app)?)?;
        }
        return Ok(resolved);
    };
    storage::with_unlocked_storage(app, |directory, key| {
        let runtime = storage::local_runtime_root(app)?;
        let store =
            read_host_credential_store(directory, key, expected_directory, &mut NativeSecrets)?;
        let mut resolved = resolve_credential(&store, host, id, &runtime)?;
        if resolved.password.is_some() {
            resolved.credential_directory = Some(directory.to_path_buf());
        }
        resolved.origin_directory = Ok(Some(directory.to_path_buf()));
        Ok(resolved)
    })
}

#[cfg(test)]
fn saved_password_file(
    directory: &Path,
    credential_directory: &Path,
    host: &Host,
    key: &[u8; 32],
) -> Result<Zeroizing<String>, String> {
    if directory != credential_directory {
        return Err(
            "数据目录已切换；此连接不能使用其他目录中的密码，请手动输入或重新连接。".into(),
        );
    }
    saved_password_from_store(
        &read_store(&directory.join(storage_files::CREDENTIALS), key)?,
        host,
    )
}

fn saved_password_from_store(
    store: &CredentialStore,
    host: &Host,
) -> Result<Zeroizing<String>, String> {
    let id = host
        .credential_id
        .as_ref()
        .ok_or("此主机未绑定密码凭据。")?;
    let Some(Credential::Password { username, .. }) = store
        .credentials
        .iter()
        .find(|credential| credential.id() == id)
    else {
        return Err("绑定凭据已不存在或不再是密码。".into());
    };
    let expected_username = match &host.jumpserver {
        Some(target) => target.connection_username(username)?,
        None => username.clone(),
    };
    if expected_username != host.username {
        return Err("绑定凭据的用户名已更改，请手动输入或重新连接。".into());
    }
    store
        .passwords
        .get(id)
        .cloned()
        .ok_or_else(|| "密码凭据缺少已保存的密码。".into())
}

pub fn saved_password(
    app: &tauri::AppHandle,
    host: &Host,
    credential_directory: &Path,
) -> Result<Zeroizing<String>, String> {
    storage::with_unlocked_storage(app, |directory, key| {
        if directory != credential_directory {
            return Err(
                "数据目录已切换；此连接不能使用其他目录中的密码，请手动输入或重新连接。".into(),
            );
        }
        let selected = storage::credential_storage(directory, key)?;
        saved_password_from_store(
            &read_selected_store(directory, key, &selected, &mut NativeSecrets)?,
            host,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::JumpServerTarget;
    use crate::models::Workspace;

    const FILE_KEY_PATH: &str = if cfg!(windows) {
        r"C:\nonexistent\termfaro-test-private-key"
    } else {
        "/nonexistent/termfaro-test-private-key"
    };

    #[test]
    fn device_transfer_without_credentials_does_not_access_a_provider() {
        let not_a_directory = tempfile::NamedTempFile::new().unwrap();
        let exported = transfer_credentials(not_a_directory.path(), &[0; 32], &[]).unwrap();
        assert!(exported.credentials.is_empty());
        assert!(exported.passwords.is_empty());
    }

    #[test]
    fn device_transfer_selects_original_secrets_and_refuses_file_references_without_reading_them() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let mut store = CredentialStore::default();
        for id in ["selected", "unselected"] {
            store.credentials.push(Credential::Password {
                id: id.into(),
                name: id.into(),
                username: format!("original-{id}"),
            });
            store
                .passwords
                .insert(id.into(), Zeroizing::new(format!("original-secret-{id}")));
        }
        store.credentials.push(Credential::SshKey {
            id: "file-key".into(),
            name: "File reference".into(),
            username: "root".into(),
            identity_file: directory
                .path()
                .join("missing-private-key")
                .to_str()
                .unwrap()
                .into(),
            public_key: None,
            stored_private_key: false,
        });
        let path = directory.path().join(storage_files::CREDENTIALS);
        write_store(&path, &store, &key).unwrap();
        let original = fs::read(&path).unwrap();
        let exported = transfer_credentials(directory.path(), &key, &["selected".into()]).unwrap();
        assert_eq!(exported.credentials, store.credentials[..1]);
        assert_eq!(exported.passwords.len(), 1);
        assert_eq!(
            exported.passwords["selected"].as_str(),
            "original-secret-selected"
        );
        assert!(
            transfer_credentials(directory.path(), &key, &["file-key".into()])
                .err()
                .unwrap()
                .contains("先将私钥导入")
        );
        assert!(transfer_credentials(directory.path(), &key, &["missing".into()]).is_err());
        assert_eq!(fs::read(path).unwrap(), original);
    }

    #[test]
    fn device_transfer_keeps_saved_private_key_password_and_original_credential_ids() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let private_key = generated_private_key(directory.path(), "transfer-fixture", false, false);
        fs::remove_file(directory.path().join("transfer-fixture")).unwrap();
        let mut store = CredentialStore {
            credentials: vec![
                pasted_credential(),
                password_credential(),
                Credential::Password {
                    id: "not-selected".into(),
                    name: "Not selected".into(),
                    username: "another-user".into(),
                },
            ],
            ..CredentialStore::default()
        };
        store
            .private_keys
            .insert("key-1".into(), private_key.clone());
        store.passwords.insert(
            "password-1".into(),
            Zeroizing::new("original-密码-fixture".into()),
        );
        store.passwords.insert(
            "not-selected".into(),
            Zeroizing::new("must-not-export".into()),
        );
        let path = directory.path().join(storage_files::CREDENTIALS);
        write_store(&path, &store, &key).unwrap();
        let original_ciphertext = fs::read(&path).unwrap();

        let exported = transfer_credentials(
            directory.path(),
            &key,
            &["key-1".into(), "password-1".into()],
        )
        .unwrap();
        assert_eq!(exported.credentials, store.credentials[..2]);
        assert_eq!(exported.passwords.len(), 1);
        assert_eq!(exported.private_keys.len(), 1);
        assert_eq!(
            exported.passwords["password-1"].as_str(),
            "original-密码-fixture"
        );
        assert_eq!(
            exported.private_keys["key-1"].as_bytes(),
            private_key.as_bytes()
        );
        let encoded = serde_json::to_value(&exported).unwrap();
        assert_eq!(encoded["credentials"][0]["id"], "key-1");
        assert_eq!(encoded["credentials"][0]["storedPrivateKey"], true);
        assert_eq!(encoded["credentials"][0]["identityFile"], "");
        assert_eq!(encoded["private_keys"]["key-1"], private_key.as_str());
        assert_eq!(encoded["passwords"]["password-1"], "original-密码-fixture");
        assert!(encoded["privateKeys"].is_null());
        assert_eq!(fs::read(path).unwrap(), original_ciphertext);
    }

    fn switch_storage(
        directory: &Path,
        key: &[u8; 32],
        choice: CredentialStorageChoice,
        secrets: &mut impl Secrets,
    ) -> Result<CredentialStorageInfo, String> {
        super::switch_storage(
            directory,
            key,
            choice,
            secrets,
            storage::set_credential_storage,
        )
    }

    #[test]
    fn recovery_merges_file_credentials_without_system_access_and_retries_without_rewriting() {
        use crate::keychain_store::tests::MemorySecrets;
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let source_key = crypto::random_key();
        let target_key = crypto::random_key();
        let private_key = generated_private_key(source.path(), "source-key", false, false);
        let private_key = Zeroizing::new(private_key.replace('\n', "\r\n"));
        let source_store = update_credential(
            update_credential(
                CredentialStore::default(),
                password_credential(),
                Some(Zeroizing::new("source#密码".into())),
                None,
                source.path(),
            )
            .unwrap(),
            pasted_credential(),
            None,
            Some(private_key.clone()),
            source.path(),
        )
        .unwrap();
        let target_credential = Credential::Password {
            id: "current-password".into(),
            name: "Current account".into(),
            username: "domain\\用户#01".into(),
        };
        let target_store = update_credential(
            CredentialStore::default(),
            target_credential.clone(),
            Some(Zeroizing::new("current-secret".into())),
            None,
            target.path(),
        )
        .unwrap();
        let source_path = source.path().join(storage_files::CREDENTIALS);
        let target_path = target.path().join(storage_files::CREDENTIALS);
        write_store(&source_path, &source_store, &source_key).unwrap();
        write_store(&target_path, &target_store, &target_key).unwrap();
        let original_source = fs::read(&source_path).unwrap();
        let original_target = fs::read(&target_path).unwrap();
        let mut secrets = MemorySecrets {
            deny: true,
            ..MemorySecrets::default()
        };
        let plan = prepare_recovered_credentials_with(
            source.path(),
            &source_key,
            &[],
            target.path(),
            &target_key,
            &mut secrets,
        )
        .unwrap();
        let RecoveredCredentials::File { encrypted, added } = plan else {
            panic!("Expected a file recovery plan");
        };
        assert_eq!(added, 2);
        assert_eq!(fs::read(&source_path).unwrap(), original_source);
        assert_eq!(fs::read(&target_path).unwrap(), original_target);
        let merged =
            store_from_bytes(&crypto::open_local(&encrypted, &target_key).unwrap()).unwrap();
        assert_eq!(merged.credentials[0], target_credential);
        assert_eq!(merged.credentials[1..], source_store.credentials);
        assert_eq!(
            merged.passwords["current-password"].as_str(),
            "current-secret"
        );
        assert_eq!(merged.passwords["password-1"].as_str(), "source#密码");
        assert_eq!(merged.private_keys["key-1"].as_str(), private_key.as_str());
        storage::atomic_write(&target_path, &encrypted).unwrap();
        let committed = fs::read(&target_path).unwrap();
        assert!(matches!(
            prepare_recovered_credentials_with(
                source.path(),
                &source_key,
                &[],
                target.path(),
                &target_key,
                &mut secrets,
            )
            .unwrap(),
            RecoveredCredentials::Unchanged
        ));
        assert_eq!(fs::read(&target_path).unwrap(), committed);
        assert_eq!(fs::read(&source_path).unwrap(), original_source);
        assert!(secrets.entries.is_empty());
    }

    #[test]
    fn recovery_rejects_same_id_metadata_or_secret_conflicts_before_any_write() {
        use crate::keychain_store::tests::MemorySecrets;
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let source_key = crypto::random_key();
        let target_key = crypto::random_key();
        let source_store = update_credential(
            CredentialStore::default(),
            password_credential(),
            Some(Zeroizing::new("original-secret".into())),
            None,
            source.path(),
        )
        .unwrap();
        let source_path = source.path().join(storage_files::CREDENTIALS);
        let target_path = target.path().join(storage_files::CREDENTIALS);
        write_store(&source_path, &source_store, &source_key).unwrap();
        let original_source = fs::read(&source_path).unwrap();
        for metadata_conflict in [false, true] {
            let mut credential = password_credential();
            if let Credential::Password { name, .. } = &mut credential {
                if metadata_conflict {
                    *name = "Different account name".into();
                }
            }
            let target_store = update_credential(
                CredentialStore::default(),
                credential,
                Some(Zeroizing::new(
                    if metadata_conflict {
                        "original-secret"
                    } else {
                        "different-secret"
                    }
                    .into(),
                )),
                None,
                target.path(),
            )
            .unwrap();
            write_store(&target_path, &target_store, &target_key).unwrap();
            let original_target = fs::read(&target_path).unwrap();
            let mut secrets = MemorySecrets {
                deny: true,
                ..MemorySecrets::default()
            };
            assert!(prepare_recovered_credentials_with(
                source.path(),
                &source_key,
                &[],
                target.path(),
                &target_key,
                &mut secrets,
            )
            .err()
            .unwrap()
            .contains("不会覆盖"));
            assert_eq!(fs::read(&source_path).unwrap(), original_source);
            assert_eq!(fs::read(&target_path).unwrap(), original_target);
            assert!(secrets.entries.is_empty());
        }
    }

    #[test]
    fn recovery_rejects_dangling_source_host_references_before_reading_target_credentials() {
        use crate::keychain_store::tests::MemorySecrets;
        for native_target in [false, true] {
            let source = tempfile::tempdir().unwrap();
            let target = tempfile::tempdir().unwrap();
            let source_key = crypto::random_key();
            let target_key = crypto::random_key();
            let store = update_credential(
                CredentialStore::default(),
                password_credential(),
                Some(Zeroizing::new("current-account-secret".into())),
                None,
                target.path(),
            )
            .unwrap();
            let mut secrets = MemorySecrets::default();
            let target_path = target.path().join(storage_files::CREDENTIALS);
            if native_target {
                let id =
                    keychain_store::create(&encode_store(&store).unwrap(), &mut secrets).unwrap();
                storage::set_credential_storage(
                    target.path(),
                    &target_key,
                    &storage::CredentialStorage::Keychain { id },
                )
                .unwrap();
            } else {
                write_store(&target_path, &store, &target_key).unwrap();
            }
            let target_bytes = fs::read(&target_path).ok();
            let original_native = secrets.entries.clone();
            let source_hosts = [host("password-1")];
            secrets.deny = true;
            let error = prepare_recovered_credentials_with(
                source.path(),
                &source_key,
                &source_hosts,
                target.path(),
                &target_key,
                &mut secrets,
            )
            .err()
            .unwrap();
            assert!(error.contains("在旧凭据库中不存在"));
            assert!(!source.path().join(storage_files::CREDENTIALS).exists());
            assert_eq!(fs::read(&target_path).ok(), target_bytes);
            assert_eq!(secrets.entries, original_native);

            let source_path = source.path().join(storage_files::CREDENTIALS);
            write_store(&source_path, &store, &source_key).unwrap();
            let original_source = fs::read(&source_path).unwrap();
            secrets.deny = false;
            assert!(matches!(
                prepare_recovered_credentials_with(
                    source.path(),
                    &source_key,
                    &source_hosts,
                    target.path(),
                    &target_key,
                    &mut secrets,
                )
                .unwrap(),
                RecoveredCredentials::Unchanged
            ));
            assert_eq!(fs::read(source_path).unwrap(), original_source);
            assert_eq!(fs::read(&target_path).ok(), target_bytes);
            assert_eq!(secrets.entries, original_native);
        }
    }

    #[test]
    fn recovery_uses_selected_system_provider_and_denial_keeps_both_originals() {
        use crate::keychain_store::tests::MemorySecrets;
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let source_key = crypto::random_key();
        let target_key = crypto::random_key();
        let source_store = update_credential(
            CredentialStore::default(),
            password_credential(),
            Some(Zeroizing::new("legacy-password".into())),
            None,
            source.path(),
        )
        .unwrap();
        let current = Credential::Password {
            id: "current-password".into(),
            name: "Current account".into(),
            username: "current-user".into(),
        };
        let target_store = update_credential(
            CredentialStore::default(),
            current.clone(),
            Some(Zeroizing::new("current-password".into())),
            None,
            target.path(),
        )
        .unwrap();
        let source_path = source.path().join(storage_files::CREDENTIALS);
        write_store(&source_path, &source_store, &source_key).unwrap();
        let original_source = fs::read(&source_path).unwrap();
        let mut secrets = MemorySecrets::default();
        let id =
            keychain_store::create(&encode_store(&target_store).unwrap(), &mut secrets).unwrap();
        storage::set_credential_storage(
            target.path(),
            &target_key,
            &storage::CredentialStorage::Keychain { id: id.clone() },
        )
        .unwrap();
        let original_native = secrets.entries.clone();
        let plan = prepare_recovered_credentials_with(
            source.path(),
            &source_key,
            &[],
            target.path(),
            &target_key,
            &mut secrets,
        )
        .unwrap();
        let RecoveredCredentials::Keychain {
            id: planned_id,
            bytes,
            added,
        } = plan
        else {
            panic!("Expected the selected OS provider");
        };
        assert_eq!(planned_id, id);
        assert_eq!(added, 1);
        assert_eq!(secrets.entries, original_native);
        secrets.deny = true;
        assert!(commit_recovered_keychain_with(&id, &bytes, &mut secrets).is_err());
        assert_eq!(secrets.entries, original_native);
        assert_eq!(fs::read(&source_path).unwrap(), original_source);
        assert!(!target.path().join(storage_files::CREDENTIALS).exists());
        secrets.deny = false;
        commit_recovered_keychain_with(&id, &bytes, &mut secrets).unwrap();
        let merged = store_from_bytes(&keychain_store::read(&id, &mut secrets).unwrap()).unwrap();
        assert_eq!(merged.credentials, vec![current, password_credential()]);
        assert_eq!(merged.passwords["password-1"].as_str(), "legacy-password");
        assert_eq!(
            merged.passwords["current-password"].as_str(),
            "current-password"
        );
        assert!(matches!(
            prepare_recovered_credentials_with(
                source.path(),
                &source_key,
                &[],
                target.path(),
                &target_key,
                &mut secrets,
            )
            .unwrap(),
            RecoveredCredentials::Unchanged
        ));
        assert_eq!(fs::read(&source_path).unwrap(), original_source);
        assert!(!target.path().join(storage_files::CREDENTIALS).exists());
    }

    #[test]
    fn recovery_reads_the_selected_native_source_and_never_mutates_it() {
        use crate::keychain_store::tests::MemorySecrets;
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let source_key = crypto::random_key();
        let target_key = crypto::random_key();
        let source_store = update_credential(
            CredentialStore::default(),
            password_credential(),
            Some(Zeroizing::new("native-source-secret".into())),
            None,
            source.path(),
        )
        .unwrap();
        let mut secrets = MemorySecrets::default();
        let id =
            keychain_store::create(&encode_store(&source_store).unwrap(), &mut secrets).unwrap();
        storage::set_credential_storage(
            source.path(),
            &source_key,
            &storage::CredentialStorage::Keychain { id: id.clone() },
        )
        .unwrap();
        let inactive = source.path().join(storage_files::CREDENTIALS);
        fs::write(&inactive, b"inactive file must never be read").unwrap();
        let preferences = fs::read(source.path().join(storage_files::PREFERENCES)).unwrap();
        let original_native = secrets.entries.clone();
        let plan = prepare_recovered_credentials_with(
            source.path(),
            &source_key,
            &[],
            target.path(),
            &target_key,
            &mut secrets,
        )
        .unwrap();
        let RecoveredCredentials::File { encrypted, added } = plan else {
            panic!("Expected a file recovery plan");
        };
        assert_eq!(added, 1);
        let restored =
            store_from_bytes(&crypto::open_local(&encrypted, &target_key).unwrap()).unwrap();
        assert!(restored == source_store);
        assert_eq!(secrets.entries, original_native);
        assert_eq!(
            fs::read(inactive).unwrap(),
            b"inactive file must never be read"
        );
        assert_eq!(
            fs::read(source.path().join(storage_files::PREFERENCES)).unwrap(),
            preferences
        );
        assert!(!target.path().join(storage_files::CREDENTIALS).exists());
    }

    #[test]
    fn recovery_rejects_private_key_byte_conflicts_without_normalizing() {
        use crate::keychain_store::tests::MemorySecrets;
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let source_key = crypto::random_key();
        let target_key = crypto::random_key();
        let key = "-----BEGIN OPENSSH PRIVATE KEY-----\nopaque-key-bytes\n-----END OPENSSH PRIVATE KEY-----\n";
        let mut source_store = CredentialStore::default();
        source_store.credentials.push(pasted_credential());
        source_store
            .private_keys
            .insert("key-1".into(), Zeroizing::new(key.into()));
        let mut target_store = CredentialStore::default();
        target_store.credentials.push(pasted_credential());
        target_store
            .private_keys
            .insert("key-1".into(), Zeroizing::new(key.replace('\n', "\r\n")));
        let source_path = source.path().join(storage_files::CREDENTIALS);
        let target_path = target.path().join(storage_files::CREDENTIALS);
        write_store(&source_path, &source_store, &source_key).unwrap();
        write_store(&target_path, &target_store, &target_key).unwrap();
        let original_source = fs::read(&source_path).unwrap();
        let original_target = fs::read(&target_path).unwrap();
        let mut secrets = MemorySecrets {
            deny: true,
            ..MemorySecrets::default()
        };
        assert!(prepare_recovered_credentials_with(
            source.path(),
            &source_key,
            &[],
            target.path(),
            &target_key,
            &mut secrets,
        )
        .err()
        .unwrap()
        .contains("不会覆盖"));
        assert_eq!(fs::read(source_path).unwrap(), original_source);
        assert_eq!(fs::read(target_path).unwrap(), original_target);
        assert!(secrets.entries.is_empty());
    }

    #[test]
    fn recovery_native_commit_requires_matching_readback_before_success() {
        use crate::keychain_store::tests::MemorySecrets;
        struct CorruptReadback {
            inner: MemorySecrets,
            committed: bool,
        }
        impl Secrets for CorruptReadback {
            fn read(&mut self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
                let mut bytes = self.inner.read(account)?;
                if self.committed && !account.ends_with(":manifest") {
                    bytes.as_mut().unwrap()[0] ^= 1;
                }
                Ok(bytes)
            }
            fn write(&mut self, account: &str, bytes: &[u8]) -> Result<(), String> {
                self.inner.write(account, bytes)?;
                if account.ends_with(":manifest") {
                    self.committed = true;
                }
                Ok(())
            }
            fn delete(&mut self, account: &str) -> Result<(), String> {
                self.inner.delete(account)
            }
        }
        let mut inner = MemorySecrets::default();
        let id = keychain_store::create(b"original", &mut inner).unwrap();
        let mut secrets = CorruptReadback {
            inner,
            committed: false,
        };
        assert!(
            commit_recovered_keychain_with(&id, b"recovered", &mut secrets)
                .unwrap_err()
                .contains("读取内容与导入内容不同")
        );
        assert_eq!(
            keychain_store::read(&id, &mut secrets.inner)
                .unwrap()
                .as_slice(),
            b"recovered"
        );
    }

    #[test]
    fn provider_selection_commit_failures_keep_the_payload_referenced_by_actual_preferences() {
        use crate::keychain_store::tests::MemorySecrets;
        for committed in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let key = crypto::random_key();
            let store = update_credential(
                CredentialStore::default(),
                password_credential(),
                Some(Zeroizing::new("migration-secret".into())),
                None,
                directory.path(),
            )
            .unwrap();
            write_store(
                &directory.path().join(storage_files::CREDENTIALS),
                &store,
                &key,
            )
            .unwrap();
            let original = fs::read(directory.path().join(storage_files::CREDENTIALS)).unwrap();
            let mut secrets = MemorySecrets::default();
            let result = super::switch_storage(
                directory.path(),
                &key,
                CredentialStorageChoice::Keychain,
                &mut secrets,
                |directory, key, target| {
                    if committed {
                        storage::set_credential_storage(directory, key, target)?;
                    }
                    Err("injected preferences sync failure".into())
                },
            );
            let selected = storage::credential_storage(directory.path(), &key).unwrap();
            assert!(
                read_selected_store(directory.path(), &key, &selected, &mut secrets).unwrap()
                    == store
            );
            if committed {
                assert!(result.unwrap().warning.is_some());
                assert!(matches!(
                    selected,
                    storage::CredentialStorage::Keychain { .. }
                ));
                assert!(!directory.path().join(storage_files::CREDENTIALS).exists());
            } else {
                assert!(result.is_err());
                assert_eq!(selected, storage::CredentialStorage::File);
                assert_eq!(
                    fs::read(directory.path().join(storage_files::CREDENTIALS)).unwrap(),
                    original
                );
                assert!(secrets.entries.is_empty());
            }
        }
    }

    #[test]
    fn unreadable_selection_after_commit_failure_keeps_both_credential_payloads() {
        use crate::keychain_store::tests::MemorySecrets;
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        write_store(
            &directory.path().join(storage_files::CREDENTIALS),
            &CredentialStore::default(),
            &key,
        )
        .unwrap();
        let original = fs::read(directory.path().join(storage_files::CREDENTIALS)).unwrap();
        let mut secrets = MemorySecrets::default();
        let result = super::switch_storage(
            directory.path(),
            &key,
            CredentialStorageChoice::Keychain,
            &mut secrets,
            |directory, _, _| {
                storage::atomic_write(
                    &directory.join(storage_files::PREFERENCES),
                    b"injected unreadable preferences",
                )?;
                Err("injected preferences commit failure".into())
            },
        );
        assert!(result.err().unwrap().contains("两个凭据副本均已保留"));
        assert_eq!(
            fs::read(directory.path().join(storage_files::CREDENTIALS)).unwrap(),
            original
        );
        assert_eq!(secrets.entries.len(), 2);
    }

    #[test]
    fn file_provider_never_accesses_system_secrets_and_denied_switch_keeps_the_file() {
        use crate::keychain_store::tests::MemorySecrets;
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let store = update_credential(
            CredentialStore::default(),
            password_credential(),
            Some(Zeroizing::new("local-password#01".into())),
            None,
            directory.path(),
        )
        .unwrap();
        let mut secrets = MemorySecrets {
            deny: true,
            ..MemorySecrets::default()
        };
        write_selected_store(
            directory.path(),
            &key,
            &storage::CredentialStorage::File,
            &store,
            &mut secrets,
        )
        .unwrap();
        assert_eq!(
            read_selected_store(
                directory.path(),
                &key,
                &storage::CredentialStorage::File,
                &mut secrets
            )
            .unwrap()
            .passwords["password-1"]
                .as_str(),
            "local-password#01"
        );
        let original = fs::read(directory.path().join(storage_files::CREDENTIALS)).unwrap();
        assert!(switch_storage(
            directory.path(),
            &key,
            CredentialStorageChoice::Keychain,
            &mut secrets
        )
        .is_err());
        assert_eq!(
            storage::credential_storage(directory.path(), &key).unwrap(),
            storage::CredentialStorage::File
        );
        assert_eq!(
            fs::read(directory.path().join(storage_files::CREDENTIALS)).unwrap(),
            original
        );
        assert!(secrets.entries.is_empty());
        assert!(!String::from_utf8(original)
            .unwrap()
            .contains("local-password#01"));
    }

    #[test]
    fn credential_provider_migration_preserves_fields_secrets_and_ids_in_both_directions() {
        use crate::keychain_store::tests::MemorySecrets;
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        storage::atomic_write(
            &directory.path().join(storage_files::PREFERENCES),
            &crypto::seal_local(br#"{"theme":"nord","language":"en"}"#, &key).unwrap(),
        )
        .unwrap();
        let mut store = update_credential(
            CredentialStore::default(),
            password_credential(),
            Some(Zeroizing::new("native-password#原文".into())),
            None,
            directory.path(),
        )
        .unwrap();
        write_store(
            &directory.path().join(storage_files::CREDENTIALS),
            &store,
            &key,
        )
        .unwrap();
        let mut secrets = MemorySecrets::default();
        let info = switch_storage(
            directory.path(),
            &key,
            CredentialStorageChoice::Keychain,
            &mut secrets,
        )
        .unwrap();
        assert!(info.warning.is_none());
        let selected = storage::credential_storage(directory.path(), &key).unwrap();
        let storage::CredentialStorage::Keychain { id } = &selected else {
            panic!("Expected OS backend");
        };
        assert!(!directory.path().join(storage_files::CREDENTIALS).exists());
        assert!(
            read_selected_store(directory.path(), &key, &selected, &mut secrets).unwrap() == store
        );
        assert!(
            store_from_bytes(&keychain_store::read(id, &mut secrets).unwrap()).unwrap() == store
        );
        let prefs = crypto::open_local(
            &fs::read(directory.path().join(storage_files::PREFERENCES)).unwrap(),
            &key,
        )
        .unwrap();
        let prefs: serde_json::Value = serde_json::from_slice(&prefs).unwrap();
        assert_eq!(prefs["theme"], "nord");
        assert_eq!(prefs["language"], "en");
        store = update_credential(
            store,
            password_credential(),
            Some(Zeroizing::new("updated-native-password".into())),
            None,
            directory.path(),
        )
        .unwrap();
        write_selected_store(directory.path(), &key, &selected, &store, &mut secrets).unwrap();
        let info = switch_storage(
            directory.path(),
            &key,
            CredentialStorageChoice::File,
            &mut secrets,
        )
        .unwrap();
        assert!(info.warning.is_none());
        assert_eq!(
            storage::credential_storage(directory.path(), &key).unwrap(),
            storage::CredentialStorage::File
        );
        assert!(
            read_store(&directory.path().join(storage_files::CREDENTIALS), &key).unwrap() == store
        );
        assert!(secrets.entries.is_empty());
    }

    #[test]
    fn selected_os_backend_is_authoritative_and_denial_never_reads_an_inactive_file() {
        use crate::keychain_store::tests::MemorySecrets;
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let native = update_credential(
            CredentialStore::default(),
            password_credential(),
            Some(Zeroizing::new("native-password".into())),
            None,
            directory.path(),
        )
        .unwrap();
        let local = update_credential(
            CredentialStore::default(),
            password_credential(),
            Some(Zeroizing::new("inactive-file-password".into())),
            None,
            directory.path(),
        )
        .unwrap();
        write_store(
            &directory.path().join(storage_files::CREDENTIALS),
            &local,
            &key,
        )
        .unwrap();
        let original = fs::read(directory.path().join(storage_files::CREDENTIALS)).unwrap();
        let mut secrets = MemorySecrets::default();
        let selected = storage::CredentialStorage::Keychain {
            id: keychain_store::create(&encode_store(&native).unwrap(), &mut secrets).unwrap(),
        };
        let store = read_selected_store(directory.path(), &key, &selected, &mut secrets).unwrap();
        let resolved =
            resolve_credential(&store, &host("password-1"), "password-1", directory.path())
                .unwrap();
        assert_eq!(
            saved_password_from_store(&store, &resolved.host)
                .unwrap()
                .as_str(),
            "native-password"
        );
        assert_eq!(resolved.password.unwrap().as_str(), "native-password");
        secrets.deny = true;
        assert!(read_selected_store(directory.path(), &key, &selected, &mut secrets).is_err());
        assert_eq!(
            fs::read(directory.path().join(storage_files::CREDENTIALS)).unwrap(),
            original
        );
    }

    #[cfg(unix)]
    #[test]
    fn switching_to_file_refuses_a_dangling_destination_without_changing_the_provider() {
        use crate::keychain_store::tests::MemorySecrets;
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let mut secrets = MemorySecrets::default();
        let selected = storage::CredentialStorage::Keychain {
            id: keychain_store::create(
                &encode_store(&CredentialStore::default()).unwrap(),
                &mut secrets,
            )
            .unwrap(),
        };
        storage::set_credential_storage(directory.path(), &key, &selected).unwrap();
        let file = directory.path().join(storage_files::CREDENTIALS);
        let target = directory.path().join("unrelated-missing-file");
        std::os::unix::fs::symlink(&target, &file).unwrap();
        assert!(switch_storage(
            directory.path(),
            &key,
            CredentialStorageChoice::File,
            &mut secrets
        )
        .is_err());
        assert_eq!(
            storage::credential_storage(directory.path(), &key).unwrap(),
            selected
        );
        assert!(fs::symlink_metadata(file).unwrap().file_type().is_symlink());
        assert!(!target.exists());
    }

    fn save_credential_file(
        path: &Path,
        credential: Credential,
        password: Option<Zeroizing<String>>,
        private_key: Option<Zeroizing<String>>,
        key: &[u8; 32],
    ) -> Result<Vec<Credential>, String> {
        super::save_credential_file(
            path,
            credential,
            password,
            private_key,
            key,
            path.parent().unwrap(),
        )
    }

    fn password_credential() -> Credential {
        Credential::Password {
            id: "password-1".into(),
            name: "Production password".into(),
            username: "profile_user".into(),
        }
    }

    fn key_credential() -> Credential {
        Credential::SshKey {
            id: "key-1".into(),
            name: "Local SSH key".into(),
            username: "profile_user".into(),
            identity_file: FILE_KEY_PATH.into(),
            public_key: None,
            stored_private_key: false,
        }
    }

    #[test]
    fn resolved_credential_name_is_a_frozen_snapshot_of_the_selected_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let path = directory.path().join(storage_files::CREDENTIALS);
        for (credential, secret) in [
            (
                password_credential(),
                Some(Zeroizing::new("fixture password".into())),
            ),
            (key_credential(), None),
        ] {
            let id = credential.id().to_owned();
            let original_name = match &credential {
                Credential::Password { name, .. } | Credential::SshKey { name, .. } => name.clone(),
            };
            save_credential_file(&path, credential.clone(), secret, None, &key).unwrap();
            let store = read_store(&path, &key).unwrap();
            let original = host(&id);
            let original_bytes = serde_json::to_vec(&original).unwrap();
            let resolved = resolve_credential(&store, &original, &id, directory.path()).unwrap();
            let mut renamed = credential;
            match &mut renamed {
                Credential::Password { name, .. } | Credential::SshKey { name, .. } => {
                    *name = "后来修改的名称 # 🍅".into();
                }
            }
            save_credential_file(&path, renamed, None, None, &key).unwrap();
            let latest = read_store(&path, &key).unwrap();
            assert_eq!(
                resolved.credential_name.as_deref(),
                Some(original_name.as_str())
            );
            assert_eq!(
                resolve_credential(&latest, &original, &id, directory.path())
                    .unwrap()
                    .credential_name
                    .as_deref(),
                Some("后来修改的名称 # 🍅")
            );
            assert_eq!(serde_json::to_vec(&original).unwrap(), original_bytes);
            assert_eq!(resolved.origin_directory.unwrap(), None);
        }
    }

    fn host(id: &str) -> Host {
        Host {
            protocol: Default::default(),
            id: "host-1".into(),
            name: "Server".into(),
            hostname: "example.com".into(),
            port: 22,
            username: "host_override".into(),
            group: String::new(),
            tags: vec![],
            identity_file: "/old/path".into(),
            credential_id: Some(id.into()),
            jumpserver: None,
            jumpserver_menu: None,
            proxy_jump: String::new(),
            note: String::new(),
            startup_command: None,
            idle_timeout_minutes: None,
            favorite: false,
            created_at: None,
            last_used_at: None,
            icon: None,
            detected_icon: None,
            theme: None,
        }
    }

    #[test]
    fn credential_resolution_preserves_per_host_idle_timeout() {
        let directory = tempfile::tempdir().unwrap();
        let store = update_credential(
            CredentialStore::default(),
            password_credential(),
            Some(Zeroizing::new("session-password".into())),
            None,
            directory.path(),
        )
        .unwrap();
        for minutes in [None, Some(0), Some(45)] {
            let mut original = host("password-1");
            original.idle_timeout_minutes = minutes;
            let resolved =
                resolve_credential(&store, &original, "password-1", directory.path()).unwrap();
            assert_eq!(resolved.host.idle_timeout_minutes, minutes);
            assert_eq!(
                resolved.host.idle_timeout_minutes(),
                original.idle_timeout_minutes()
            );
        }
    }

    fn pasted_credential() -> Credential {
        let mut credential = key_credential();
        if let Credential::SshKey {
            identity_file,
            stored_private_key,
            ..
        } = &mut credential
        {
            identity_file.clear();
            *stored_private_key = true;
        }
        credential
    }

    fn generated_private_key(
        directory: &Path,
        name: &str,
        pem: bool,
        encrypted: bool,
    ) -> Zeroizing<String> {
        let path = directory.join(name);
        let mut command = Command::new(ssh_runtime::program("ssh-keygen").unwrap());
        command.env("PATH", ssh_runtime::directory().unwrap());
        command.args([
            "-q",
            "-t",
            if pem { "rsa" } else { "ed25519" },
            "-a",
            "1",
            "-N",
            if encrypted { "fixture-passphrase" } else { "" },
            "-f",
        ]);
        command.arg(&path);
        if pem {
            command.args(["-b", "2048", "-m", "PEM"]);
        }
        assert!(command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success());
        // Fingerprinting must inspect the private file, never a generated .pub sidecar.
        fs::remove_file(path.with_extension("pub")).unwrap();
        Zeroizing::new(fs::read_to_string(path).unwrap())
    }

    #[test]
    fn custom_store_never_materializes_private_keys_in_the_selected_directory() {
        let directory = tempfile::tempdir().unwrap();
        let selected = directory.path().join("selected-data");
        let local = directory.path().join("local-runtime");
        fs::create_dir(&selected).unwrap();
        fs::create_dir(&local).unwrap();
        let secret = generated_private_key(directory.path(), "source-key", false, false);
        let key = crypto::random_key();
        let path = selected.join(storage_files::CREDENTIALS);
        super::save_credential_file(&path, pasted_credential(), None, Some(secret), &key, &local)
            .unwrap();
        assert!(!selected.join("runtime-keys").exists());
        assert_eq!(fs::read_dir(local.join("runtime-keys")).unwrap().count(), 0);
        let store = read_store(&path, &key).unwrap();
        let resolved = resolve_credential(&store, &host("key-1"), "key-1", &local).unwrap();
        let lease = resolved.private_key_file.as_ref().unwrap().to_path_buf();
        assert!(lease.starts_with(local.join("runtime-keys")));
        assert!(lease.exists());
        assert!(!selected.join("runtime-keys").exists());
        drop(resolved);
        assert!(!lease.exists());
    }

    #[test]
    fn jumpserver_menu_rejects_certificate_companions_without_switching_identity() {
        let source = tempfile::tempdir().unwrap();
        let runtime = tempfile::tempdir().unwrap();
        let generated = generated_private_key(source.path(), "gateway", false, false);
        generated_private_key(source.path(), "ca", false, false);
        let identity = source.path().join("gateway");
        let public_path = source.path().join("gateway.pub");
        let output = Command::new(ssh_runtime::program("ssh-keygen").unwrap())
            .args(["-y", "-f"])
            .arg(&identity)
            .env("PATH", ssh_runtime::directory().unwrap())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success());
        let public = output.stdout;
        fs::write(&public_path, &public).unwrap();
        let status = Command::new(ssh_runtime::program("ssh-keygen").unwrap())
            .args(["-s".as_ref(), source.path().join("ca").as_os_str()])
            .args(["-I", "gateway-menu-test", "-n", "host_override"])
            .arg(&public_path)
            .env("PATH", ssh_runtime::directory().unwrap())
            .env("SSH_ASKPASS_REQUIRE", "never")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let cert = fs::read(source.path().join("gateway-cert.pub")).unwrap();
        fs::remove_file(source.path().join("gateway-cert.pub")).unwrap();
        let mut original = host("key-1");
        original.credential_id = None;
        original.jumpserver_menu = Some(true);
        original.identity_file = identity.to_str().unwrap().to_owned();
        let mut resolved = ResolvedHost {
            host: original.clone(),
            password: None,
            credential_directory: None,
            private_key_file: None,
            credential_name: None,
            origin_directory: Ok(None),
        };
        for name in ["gateway-cert.pub", "gateway-cert"] {
            let companion = source.path().join(name);
            fs::write(&companion, &cert).unwrap();
            assert!(freeze_menu_identity(&mut resolved, runtime.path())
                .unwrap_err()
                .contains("SSH 证书"));
            assert_eq!(resolved.host, original);
            assert_eq!(fs::read(&identity).unwrap(), generated.as_bytes());
            assert_eq!(fs::read(&companion).unwrap(), cert);
            assert!(!runtime.path().join("runtime-keys").exists());
            resolved.host.jumpserver_menu = None;
            freeze_menu_identity(&mut resolved, runtime.path()).unwrap();
            assert_eq!(resolved.host.identity_file, original.identity_file);
            assert!(resolved.private_key_file.is_none());
            resolved.host.jumpserver_menu = Some(true);
            fs::remove_file(companion).unwrap();
        }
        fs::write(&public_path, &cert).unwrap();
        assert!(freeze_menu_identity(&mut resolved, runtime.path())
            .unwrap_err()
            .contains("SSH 证书"));
        assert_eq!(resolved.host, original);
        assert_eq!(fs::read(&public_path).unwrap(), cert);
        assert!(!runtime.path().join("runtime-keys").exists());
        fs::write(&public_path, &public).unwrap();
        freeze_menu_identity(&mut resolved, runtime.path()).unwrap();
        assert!(resolved.private_key_file.is_some());
        assert_eq!(
            fs::read(&resolved.host.identity_file).unwrap(),
            generated.as_bytes()
        );
        assert_eq!(fs::read(&public_path).unwrap(), public);
        assert_eq!(fs::read(&identity).unwrap(), generated.as_bytes());
    }

    #[test]
    fn jumpserver_menu_file_keys_freeze_exact_runtime_bytes_without_rewriting_sources() {
        let source = tempfile::tempdir().unwrap();
        let runtime = tempfile::tempdir().unwrap();
        let generated = generated_private_key(source.path(), "gateway", false, false);
        let selected = source.path().join("selected-key");
        fs::write(&selected, generated.as_bytes()).unwrap();
        let mut original = host("key-1");
        original.jumpserver_menu = Some(true);
        original.credential_id = None;
        original.identity_file = selected.to_str().unwrap().to_owned();
        let original_bytes = serde_json::to_vec(&original).unwrap();
        let mut resolved = ResolvedHost {
            host: original.clone(),
            password: None,
            credential_directory: None,
            private_key_file: None,
            credential_name: None,
            origin_directory: Ok(None),
        };
        freeze_menu_identity(&mut resolved, runtime.path()).unwrap();
        let leased = PathBuf::from(&resolved.host.identity_file);
        assert_ne!(leased, selected);
        assert_eq!(fs::read(&leased).unwrap(), generated.as_bytes());
        assert_eq!(fs::read(&selected).unwrap(), generated.as_bytes());
        assert_eq!(serde_json::to_vec(&original).unwrap(), original_bytes);
        assert!(resolved.private_key_file.is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&leased).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(leased.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
        fs::write(&selected, b"replacement after resolution").unwrap();
        assert_eq!(fs::read(&leased).unwrap(), generated.as_bytes());
        let mut credential = key_credential();
        if let Credential::SshKey { identity_file, .. } = &mut credential {
            *identity_file = selected.to_str().unwrap().to_owned();
        }
        fs::write(&selected, generated.as_bytes()).unwrap();
        let store = CredentialStore {
            credentials: vec![credential.clone()],
            ..CredentialStore::default()
        };
        let mut bound_host = original.clone();
        bound_host.credential_id = Some("key-1".into());
        let bound = resolve_credential(&store, &bound_host, "key-1", runtime.path()).unwrap();
        assert_ne!(bound.host.identity_file, original.identity_file);
        assert_eq!(
            fs::read(&bound.host.identity_file).unwrap(),
            generated.as_bytes()
        );
        assert_eq!(store.credentials, vec![credential]);
        drop(bound);
        drop(resolved);
        assert!(!leased.exists());
        assert_eq!(
            fs::read_dir(runtime.path().join("runtime-keys"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn jumpserver_menu_identity_freeze_preserves_existing_leases_passwords_and_ordinary_ssh() {
        let runtime = tempfile::tempdir().unwrap();
        let generated = generated_private_key(runtime.path(), "gateway", false, false);
        let mut store = CredentialStore {
            credentials: vec![pasted_credential(), password_credential()],
            ..CredentialStore::default()
        };
        store.private_keys.insert("key-1".into(), generated);
        store.passwords.insert(
            "password-1".into(),
            Zeroizing::new("original password".into()),
        );
        let mut menu = host("key-1");
        menu.jumpserver_menu = Some(true);
        let mut resolved = resolve_credential(&store, &menu, "key-1", runtime.path()).unwrap();
        let lease = resolved.host.identity_file.clone();
        freeze_menu_identity(&mut resolved, runtime.path()).unwrap();
        assert_eq!(resolved.host.identity_file, lease);
        assert_eq!(
            fs::read_dir(runtime.path().join("runtime-keys"))
                .unwrap()
                .count(),
            1
        );
        let mut password_host = menu.clone();
        password_host.credential_id = Some("password-1".into());
        let password =
            resolve_credential(&store, &password_host, "password-1", runtime.path()).unwrap();
        assert!(password.host.identity_file.is_empty());
        assert!(password.private_key_file.is_none());
        assert_eq!(
            password.password.as_deref().map(|value| value.as_str()),
            Some("original password")
        );
        let ordinary = resolve_credential(&store, &host("key-1"), "key-1", runtime.path()).unwrap();
        assert!(ordinary.private_key_file.is_some());
        drop(ordinary);
        let file_store = CredentialStore {
            credentials: vec![key_credential()],
            ..CredentialStore::default()
        };
        let ordinary_file =
            resolve_credential(&file_store, &host("key-1"), "key-1", runtime.path()).unwrap();
        assert_eq!(ordinary_file.host.identity_file, FILE_KEY_PATH);
        assert!(ordinary_file.private_key_file.is_none());
        assert_eq!(
            fs::read_dir(runtime.path().join("runtime-keys"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn jumpserver_menu_file_key_read_failures_do_not_create_leases_or_change_the_host() {
        let source = tempfile::tempdir().unwrap();
        let runtime = tempfile::tempdir().unwrap();
        let selected = source.path().join("selected-key");
        let mut original = host("key-1");
        original.jumpserver_menu = Some(true);
        original.identity_file = selected.to_str().unwrap().to_owned();
        let mut resolved = ResolvedHost {
            host: original.clone(),
            password: None,
            credential_directory: None,
            private_key_file: None,
            credential_name: None,
            origin_directory: Ok(None),
        };
        assert!(freeze_menu_identity(&mut resolved, runtime.path())
            .unwrap_err()
            .contains("无法读取"));
        for bytes in [vec![b'a'; 65537], vec![0xff], b"not a private key".to_vec()] {
            fs::write(&selected, bytes).unwrap();
            assert!(freeze_menu_identity(&mut resolved, runtime.path()).is_err());
            assert_eq!(resolved.host, original);
            assert!(resolved.private_key_file.is_none());
        }
        fs::remove_file(&selected).unwrap();
        fs::create_dir(&selected).unwrap();
        assert!(freeze_menu_identity(&mut resolved, runtime.path())
            .unwrap_err()
            .contains("必须是文件"));
        assert_eq!(resolved.host, original);
        assert!(!runtime.path().join("runtime-keys").exists());
    }

    #[test]
    fn pasted_private_key_is_encrypted_and_leased_only_for_the_connection_lifetime() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        let generated = generated_private_key(directory.path(), "source", false, false);
        let secret = Zeroizing::new(generated.trim_end_matches('\n').to_owned());
        let listed =
            save_credential_file(&path, pasted_credential(), None, Some(secret.clone()), &key)
                .unwrap();
        let metadata = serde_json::to_string(&listed).unwrap();
        assert!(!metadata.contains("PRIVATE KEY"));
        assert!(metadata.contains("\"storedPrivateKey\":true"));
        assert!(!String::from_utf8(fs::read(&path).unwrap())
            .unwrap()
            .contains("PRIVATE KEY"));
        let store = read_store(&path, &key).unwrap();
        assert_eq!(store.private_keys["key-1"].as_str(), secret.as_str());
        let original = host("key-1");
        let resolved = resolve_credential(&store, &original, "key-1", directory.path()).unwrap();
        let leased_path = Path::new(&resolved.host.identity_file).to_path_buf();
        assert!(leased_path.exists());
        assert_eq!(resolved.host.username, original.username);
        assert!(resolved.password.is_none());
        validate_private_key_file(resolved.private_key_file.as_ref().unwrap()).unwrap();
        assert_eq!(
            fs::read_to_string(&leased_path).unwrap(),
            format!("{}\n", secret.as_str())
        );
        let workspace = Workspace {
            hosts: vec![original],
            ..Workspace::default()
        };
        assert!(
            !std::str::from_utf8(&storage::workspace_bytes(&workspace).unwrap())
                .unwrap()
                .contains("PRIVATE KEY")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&leased_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(leased_path.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
        drop(resolved);
        assert!(!leased_path.exists());
        assert_eq!(
            fs::read_dir(directory.path().join("runtime-keys"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn real_private_key_formats_validate_without_prompting_and_crlf_source_stays_verbatim() {
        let directory = tempfile::tempdir().unwrap();
        for (name, pem, encrypted) in [
            ("openssh", false, false),
            ("openssh-locked", false, true),
            ("pem", true, false),
        ] {
            let secret = generated_private_key(directory.path(), name, pem, encrypted);
            validate_private_key_text(&secret).unwrap();
            let file = private_key_file(directory.path(), &secret).unwrap();
            validate_private_key_file(&file).unwrap();
        }
        let encrypted_pem = generated_private_key(directory.path(), "pem-locked", true, true);
        let file = private_key_file(directory.path(), &encrypted_pem).unwrap();
        assert!(validate_private_key_file(&file)
            .unwrap_err()
            .contains("加密 PEM"));
        let secret = generated_private_key(directory.path(), "crlf", false, true);
        let crlf = Zeroizing::new(secret.replace('\n', "\r\n"));
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(&path, pasted_credential(), None, Some(crlf.clone()), &key).unwrap();
        let store = read_store(&path, &key).unwrap();
        assert_eq!(store.private_keys["key-1"].as_str(), crlf.as_str());
        let resolved =
            resolve_credential(&store, &host("key-1"), "key-1", directory.path()).unwrap();
        validate_private_key_file(resolved.private_key_file.as_ref().unwrap()).unwrap();
        assert_eq!(
            fs::read_to_string(&resolved.host.identity_file).unwrap(),
            secret.as_str()
        );
    }

    #[test]
    fn pasted_private_key_edits_preserve_secret_and_source_switches_do_not_revive_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        assert!(save_credential_file(&path, pasted_credential(), None, None, &key).is_err());
        let secret = generated_private_key(directory.path(), "source", false, false);
        save_credential_file(&path, pasted_credential(), None, Some(secret.clone()), &key).unwrap();
        let mut renamed = pasted_credential();
        if let Credential::SshKey { name, .. } = &mut renamed {
            *name = "Renamed pasted identity".into();
        }
        save_credential_file(&path, renamed, None, None, &key).unwrap();
        assert_eq!(
            read_store(&path, &key).unwrap().private_keys["key-1"].as_str(),
            secret.as_str()
        );
        let original = fs::read(&path).unwrap();
        let mut conflicting = pasted_credential();
        if let Credential::SshKey { identity_file, .. } = &mut conflicting {
            *identity_file = FILE_KEY_PATH.into();
        }
        assert!(
            save_credential_file(&path, conflicting, None, Some(secret.clone()), &key).is_err()
        );
        assert!(
            save_credential_file(&path, key_credential(), None, Some(secret.clone()), &key)
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        save_credential_file(&path, key_credential(), None, None, &key).unwrap();
        assert!(read_store(&path, &key).unwrap().private_keys.is_empty());
        let after_switch = fs::read(&path).unwrap();
        assert!(save_credential_file(&path, pasted_credential(), None, None, &key).is_err());
        assert_eq!(fs::read(&path).unwrap(), after_switch);
        save_credential_file(&path, pasted_credential(), None, Some(secret), &key).unwrap();
        delete_credential_file(directory.path(), "key-1", &key).unwrap();
        assert!(read_store(&path, &key).unwrap().private_keys.is_empty());
    }

    #[test]
    fn malformed_or_oversized_private_keys_never_replace_existing_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(&path, key_credential(), None, None, &key).unwrap();
        let original = fs::read(&path).unwrap();
        for secret in [
            Zeroizing::new("ssh-ed25519 AAAA public-only".into()),
            Zeroizing::new(
                "-----BEGIN OPENSSH PRIVATE KEY-----\nnot-a-key\n-----END OPENSSH PRIVATE KEY-----"
                    .into(),
            ),
            Zeroizing::new(format!(
                "-----BEGIN OPENSSH PRIVATE KEY-----\n{}",
                "a".repeat(65536)
            )),
        ] {
            assert!(
                save_credential_file(&path, pasted_credential(), None, Some(secret), &key).is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        assert_eq!(
            fs::read_dir(directory.path().join("runtime-keys"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn startup_cleanup_removes_abandoned_leases_without_loading_credentials_or_creating_keys() {
        let directory = tempfile::tempdir().unwrap();
        cleanup_runtime_key_directory(directory.path()).unwrap();
        assert!(!directory.path().join("runtime-keys").exists());
        let abandoned = private_key_file(directory.path(), "test temporary contents")
            .unwrap()
            .keep()
            .unwrap();
        let unrelated = directory.path().join("runtime-keys").join("unrelated");
        fs::write(&unrelated, b"retain").unwrap();
        cleanup_runtime_key_directory(directory.path()).unwrap();
        assert!(!abandoned.exists());
        assert!(unrelated.exists());
        assert!(!directory.path().join(storage_files::CREDENTIALS).exists());
    }

    #[test]
    fn private_key_file_import_preserves_source_and_uses_the_existing_encrypted_store() {
        let directory = tempfile::tempdir().unwrap();
        let generated = generated_private_key(directory.path(), "source", false, false);
        let encryption_key = crypto::random_key();
        let selected = directory.path().join("selected-private-key");
        let store_path = directory.path().join(storage_files::CREDENTIALS);
        for source in [
            generated.clone(),
            Zeroizing::new(generated.replace('\n', "\r\n")),
            Zeroizing::new(generated.trim_end_matches('\n').to_owned()),
        ] {
            fs::write(&selected, source.as_bytes()).unwrap();
            let imported = read_private_key_path(&selected).unwrap();
            assert_eq!(imported.as_str(), source.as_str());
            save_credential_file(
                &store_path,
                pasted_credential(),
                None,
                Some(imported),
                &encryption_key,
            )
            .unwrap();
            let store = read_store(&store_path, &encryption_key).unwrap();
            assert_eq!(store.private_keys["key-1"].as_str(), source.as_str());
            assert_eq!(fs::read(&selected).unwrap(), source.as_bytes());
        }
    }

    #[test]
    fn private_key_file_import_rejects_invalid_files_without_writing_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let selected = directory.path().join("selected-private-key");
        assert!(read_private_key_path(&selected).is_err());
        fs::write(&selected, b"not a private key").unwrap();
        assert!(read_private_key_path(&selected).is_err());
        fs::write(&selected, b"-----BEGIN OPENSSH PRIVATE KEY-----\n\xff").unwrap();
        assert!(read_private_key_path(&selected)
            .unwrap_err()
            .contains("UTF-8"));
        fs::write(&selected, b"-----BEGIN OPENSSH PRIVATE KEY-----\n\0").unwrap();
        assert!(read_private_key_path(&selected).is_err());
        let mut oversized = b"-----BEGIN OPENSSH PRIVATE KEY-----\n".to_vec();
        oversized.resize(65537, b'a');
        fs::write(&selected, oversized).unwrap();
        assert!(read_private_key_path(&selected)
            .unwrap_err()
            .contains("64 KiB"));
        assert!(!directory.path().join(storage_files::CREDENTIALS).exists());
        assert!(!directory.path().join("runtime-keys").exists());
    }

    #[test]
    fn public_key_clipboard_and_picker_accept_only_trailing_line_endings() {
        let directory = tempfile::tempdir().unwrap();
        let encryption_key = crypto::random_key();
        let algorithm = b"ssh-ed25519";
        let mut wire = Vec::new();
        wire.extend_from_slice(&(algorithm.len() as u32).to_be_bytes());
        wire.extend_from_slice(algorithm);
        wire.extend_from_slice(&32_u32.to_be_bytes());
        wire.extend_from_slice(&[0_u8; 32]);
        let public = format!("ssh-ed25519 {} public-test", STANDARD.encode(wire));
        for suffix in ["", "\n", "\r\n"] {
            let clipboard = format!("{public}{suffix}");
            validate_public_key(&clipboard).unwrap();
            let mut credential = key_credential();
            if let Credential::SshKey { public_key, .. } = &mut credential {
                *public_key = Some(clipboard.clone());
            }
            let listed = save_credential_file(
                &directory.path().join(storage_files::CREDENTIALS),
                credential.clone(),
                None,
                None,
                &encryption_key,
            )
            .unwrap();
            assert_eq!(listed, vec![credential]);
            let path = directory.path().join("public.pub");
            fs::write(&path, clipboard).unwrap();
            assert_eq!(read_public_key_path(&path).unwrap(), public);
        }
        assert!(validate_public_key(&format!("{public}\n{public}")).is_err());
        let path = directory.path().join("incorrect.pub");
        fs::write(&path, b"-----BEGIN OPENSSH PRIVATE KEY-----\nprivate").unwrap();
        assert!(read_public_key_path(&path).is_err());
        fs::write(&path, vec![b'a'; 16385]).unwrap();
        assert!(read_public_key_path(&path).is_err());
    }

    #[test]
    fn oversized_credential_store_is_rejected_before_replacing_ciphertext() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(&path, key_credential(), None, None, &key).unwrap();
        let original = fs::read(&path).unwrap();
        let mut wire = Vec::new();
        wire.extend_from_slice(&11_u32.to_be_bytes());
        wire.extend_from_slice(b"ssh-ed25519");
        wire.extend_from_slice(&32_u32.to_be_bytes());
        wire.extend_from_slice(&[0_u8; 32]);
        let public = format!(
            "ssh-ed25519 {} {}",
            STANDARD.encode(wire),
            "x".repeat(16000)
        );
        let mut store = CredentialStore::default();
        for index in 0..600 {
            let mut credential = key_credential();
            if let Credential::SshKey { id, public_key, .. } = &mut credential {
                *id = format!("large-{index}");
                *public_key = Some(public.clone());
            }
            store.credentials.push(credential);
        }
        assert!(write_store(&path, &store, &key)
            .unwrap_err()
            .contains("8 MiB"));
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn encrypted_roundtrip_keeps_password_out_of_metadata_and_workspace() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        let password = "private-password-not-a-workspace-field";
        let listed = save_credential_file(
            &path,
            password_credential(),
            Some(Zeroizing::new(password.into())),
            None,
            &key,
        )
        .unwrap();
        assert_eq!(listed, vec![password_credential()]);
        assert_eq!(read_credentials_file(&path, &key).unwrap(), listed);
        let encrypted = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8(encrypted.clone())
            .unwrap()
            .contains(password));
        let metadata = serde_json::to_string(&listed).unwrap();
        assert!(!metadata.contains(password));
        assert_eq!(
            serde_json::to_value(&listed).unwrap()[0]["kind"],
            "password"
        );
        let stored = read_store(&path, &key).unwrap();
        assert_eq!(stored.passwords["password-1"].as_str(), password);
        let workspace = Workspace {
            hosts: vec![host("password-1")],
            ..Workspace::default()
        };
        let workspace_bytes = storage::workspace_bytes(&workspace).unwrap();
        let archive = crypto::seal_archive(&workspace_bytes, "termfaro archive password").unwrap();
        let exported = crypto::open_archive(&archive, "termfaro archive password").unwrap();
        assert!(!std::str::from_utf8(&exported).unwrap().contains(password));
        assert_eq!(storage::workspace_from_bytes(&exported).unwrap(), workspace);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn reconnect_directory_mismatch_precedes_provider_and_payload_reads() {
        use crate::keychain_store::tests::MemorySecrets;
        let original = tempfile::tempdir().unwrap();
        let current = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let mut secrets = MemorySecrets::default();
        let selected = storage::CredentialStorage::Keychain {
            id: keychain_store::create(
                &encode_store(&CredentialStore::default()).unwrap(),
                &mut secrets,
            )
            .unwrap(),
        };
        storage::set_credential_storage(current.path(), &key, &selected).unwrap();
        let native_entries = secrets.entries.clone();
        secrets.deny = true;
        assert!(read_host_credential_store(
            current.path(),
            &key,
            Some(original.path()),
            &mut secrets,
        )
        .err()
        .unwrap()
        .contains("数据目录已切换"));
        assert_eq!(secrets.entries, native_entries);

        for file in [storage_files::PREFERENCES, storage_files::CREDENTIALS] {
            fs::write(current.path().join(file), b"invalid encrypted payload").unwrap();
        }
        assert!(read_host_credential_store(
            current.path(),
            &key,
            Some(original.path()),
            &mut secrets,
        )
        .err()
        .unwrap()
        .contains("数据目录已切换"));
        for file in [storage_files::PREFERENCES, storage_files::CREDENTIALS] {
            assert_eq!(
                fs::read(current.path().join(file)).unwrap(),
                b"invalid encrypted payload"
            );
        }
    }

    #[test]
    fn reconnect_matching_directory_preserves_selected_credential_payload() {
        use crate::keychain_store::tests::MemorySecrets;
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let store = update_credential(
            update_credential(
                CredentialStore::default(),
                Credential::Password {
                    id: "password-1".into(),
                    name: "生产部署账号".into(),
                    username: "domain\\用户#01-组".into(),
                },
                Some(Zeroizing::new("original#密码".into())),
                None,
                directory.path(),
            )
            .unwrap(),
            key_credential(),
            None,
            None,
            directory.path(),
        )
        .unwrap();
        let file = directory.path().join(storage_files::CREDENTIALS);
        write_store(&file, &store, &key).unwrap();
        let original_file = fs::read(&file).unwrap();
        let mut secrets = MemorySecrets {
            deny: true,
            ..MemorySecrets::default()
        };
        assert!(
            read_host_credential_store(
                directory.path(),
                &key,
                Some(directory.path()),
                &mut secrets,
            )
            .unwrap()
                == store
        );
        assert!(secrets.entries.is_empty());

        secrets.deny = false;
        let selected = storage::CredentialStorage::Keychain {
            id: keychain_store::create(&encode_store(&store).unwrap(), &mut secrets).unwrap(),
        };
        storage::set_credential_storage(directory.path(), &key, &selected).unwrap();
        let native_entries = secrets.entries.clone();
        for expected in [Some(directory.path()), None] {
            assert!(
                read_host_credential_store(directory.path(), &key, expected, &mut secrets).unwrap()
                    == store
            );
        }
        assert_eq!(secrets.entries, native_entries);
        assert_eq!(fs::read(&file).unwrap(), original_file);
    }

    #[test]
    fn saved_password_never_crosses_directories_even_when_credential_ids_match() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let first_key = crypto::random_key();
        let second_key = crypto::random_key();
        for (directory, key, password) in [
            (first.path(), &first_key, "first directory password"),
            (second.path(), &second_key, "second directory password"),
        ] {
            save_credential_file(
                &directory.join(storage_files::CREDENTIALS),
                password_credential(),
                Some(Zeroizing::new(password.into())),
                None,
                key,
            )
            .unwrap();
        }
        let host = resolve_credential(
            &read_store(&first.path().join(storage_files::CREDENTIALS), &first_key).unwrap(),
            &host("password-1"),
            "password-1",
            first.path(),
        )
        .unwrap()
        .host;
        let original = fs::read(second.path().join(storage_files::CREDENTIALS)).unwrap();
        assert!(
            saved_password_file(second.path(), first.path(), &host, &second_key)
                .unwrap_err()
                .contains("数据目录已切换")
        );
        assert_eq!(
            fs::read(second.path().join(storage_files::CREDENTIALS)).unwrap(),
            original
        );
        assert_eq!(
            saved_password_file(first.path(), first.path(), &host, &first_key)
                .unwrap()
                .as_str(),
            "first directory password"
        );
        assert_eq!(
            saved_password_file(second.path(), second.path(), &host, &second_key)
                .unwrap()
                .as_str(),
            "second directory password"
        );
        fs::write(
            second.path().join(storage_files::CREDENTIALS),
            b"invalid file",
        )
        .unwrap();
        assert!(
            saved_password_file(second.path(), first.path(), &host, &second_key)
                .unwrap_err()
                .contains("数据目录已切换")
        );
    }

    #[test]
    fn same_directory_rekey_keeps_saved_password_available_without_retaining_old_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(
            &path,
            password_credential(),
            Some(Zeroizing::new("password survives rekey".into())),
            None,
            &key,
        )
        .unwrap();
        let host = resolve_credential(
            &read_store(&path, &key).unwrap(),
            &host("password-1"),
            "password-1",
            directory.path(),
        )
        .unwrap()
        .host;
        let plaintext = crypto::open_local(&fs::read(&path).unwrap(), &key).unwrap();
        let rotated_key = crypto::random_key();
        storage::atomic_write(
            &path,
            &crypto::seal_local(&plaintext, &rotated_key).unwrap(),
        )
        .unwrap();
        assert!(saved_password_file(directory.path(), directory.path(), &host, &key).is_err());
        assert_eq!(
            saved_password_file(directory.path(), directory.path(), &host, &rotated_key,)
                .unwrap()
                .as_str(),
            "password survives rekey"
        );
    }

    #[test]
    fn jumpserver_assets_share_one_encrypted_credential_and_follow_its_updates() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        let mut credential = password_credential();
        if let Credential::Password { username, .. } = &mut credential {
            *username = "DOMAIN\\用户#login-01".into();
        }
        save_credential_file(
            &path,
            credential.clone(),
            Some(Zeroizing::new("one shared password".into())),
            None,
            &key,
        )
        .unwrap();
        let mut first = host("password-1");
        first.hostname = "jump.example.com".into();
        first.port = 2222;
        first.jumpserver = Some(JumpServerTarget {
            asset: "10.0.0.12".into(),
            username: "root".into(),
        });
        let mut second = first.clone();
        second.id = "host-2".into();
        second.jumpserver = Some(JumpServerTarget {
            asset: "01234567-89ab-4cde-8f01-23456789abcd".into(),
            username: "DOMAIN\\应用#02".into(),
        });
        let originals = [first.clone(), second.clone()];
        let store = read_store(&path, &key).unwrap();
        let mut running = Vec::new();
        for original in &originals {
            let resolved =
                resolve_credential(&store, original, "password-1", directory.path()).unwrap();
            let mut expected = original.clone();
            let target = original.jumpserver.as_ref().unwrap();
            expected.username =
                format!("DOMAIN\\用户#login-01@{}@{}", target.username, target.asset);
            expected.identity_file.clear();
            assert_eq!(resolved.host, expected);
            assert_eq!(
                resolved.password.as_ref().unwrap().as_str(),
                "one shared password"
            );
            assert_eq!(
                saved_password_file(directory.path(), directory.path(), &resolved.host, &key)
                    .unwrap()
                    .as_str(),
                "one shared password"
            );
            running.push(resolved.host);
        }
        save_credential_file(
            &path,
            credential.clone(),
            Some(Zeroizing::new("updated shared password".into())),
            None,
            &key,
        )
        .unwrap();
        for active in &running {
            assert_eq!(
                saved_password_file(directory.path(), directory.path(), active, &key)
                    .unwrap()
                    .as_str(),
                "updated shared password"
            );
        }
        if let Credential::Password { username, .. } = &mut credential {
            *username = "new#account".into();
        }
        save_credential_file(&path, credential.clone(), None, None, &key).unwrap();
        let store = read_store(&path, &key).unwrap();
        assert_eq!(store.credentials, vec![credential]);
        assert_eq!(store.passwords.len(), 1);
        for (original, active) in originals.iter().zip(&running) {
            assert!(
                saved_password_file(directory.path(), directory.path(), active, &key)
                    .unwrap_err()
                    .contains("用户名已更改")
            );
            let resolved =
                resolve_credential(&store, original, "password-1", directory.path()).unwrap();
            let target = original.jumpserver.as_ref().unwrap();
            assert_eq!(
                resolved.host.username,
                format!("new#account@{}@{}", target.username, target.asset)
            );
            assert_eq!(
                saved_password_from_store(&store, &resolved.host)
                    .unwrap()
                    .as_str(),
                "updated shared password"
            );
        }
        assert_eq!(originals, [first, second]);
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext
            .windows(b"updated shared password".len())
            .any(|bytes| bytes == b"updated shared password"));
    }

    #[test]
    fn jumpserver_keys_use_host_login_and_ordinary_compound_credentials_stay_opaque() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(&path, key_credential(), None, None, &key).unwrap();
        let mut original = host("key-1");
        original.username = "host#login".into();
        original.jumpserver = Some(JumpServerTarget {
            asset: "10.0.0.12".into(),
            username: "root".into(),
        });
        let resolved = resolve_credential(
            &read_store(&path, &key).unwrap(),
            &original,
            "key-1",
            directory.path(),
        )
        .unwrap();
        assert_eq!(resolved.host.username, "host#login@root@10.0.0.12");
        assert!(resolved.password.is_none());
        assert_eq!(resolved.host.identity_file, FILE_KEY_PATH);

        for username in ["login#root#asset-id", "login@root@10.0.0.12"] {
            let mut credential = password_credential();
            if let Credential::Password {
                username: value, ..
            } = &mut credential
            {
                *value = username.into();
            }
            save_credential_file(
                &path,
                credential,
                Some(Zeroizing::new("legacy password".into())),
                None,
                &key,
            )
            .unwrap();
            let store = read_store(&path, &key).unwrap();
            let resolved =
                resolve_credential(&store, &host("password-1"), "password-1", directory.path())
                    .unwrap();
            assert_eq!(resolved.host.username, username);
            assert_eq!(
                saved_password_from_store(&store, &resolved.host)
                    .unwrap()
                    .as_str(),
                "legacy password"
            );
        }
    }

    #[test]
    fn password_edits_preserve_or_replace_secret_and_resolve_current_credential_username() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(
            &path,
            password_credential(),
            Some(Zeroizing::new("original password".into())),
            None,
            &key,
        )
        .unwrap();
        let edited = Credential::Password {
            id: "password-1".into(),
            name: "Renamed".into(),
            username: "DOMAIN\\用户#01-组@realm".into(),
        };
        save_credential_file(&path, edited, None, None, &key).unwrap();
        let stored = read_store(&path, &key).unwrap();
        let original = host("password-1");
        let ResolvedHost {
            host: resolved,
            password: secret,
            ..
        } = resolve_credential(&stored, &original, "password-1", directory.path()).unwrap();
        let mut expected = original.clone();
        expected.username = "DOMAIN\\用户#01-组@realm".into();
        expected.identity_file.clear();
        assert_eq!(resolved, expected);
        assert_eq!(secret.unwrap().as_str(), "original password");
        let updated = Credential::Password {
            id: "password-1".into(),
            name: "Renamed again".into(),
            username: "用户 #02-组@realm".into(),
        };
        save_credential_file(
            &path,
            updated,
            Some(Zeroizing::new("replacement password".into())),
            None,
            &key,
        )
        .unwrap();
        let stored = read_store(&path, &key).unwrap();
        assert!(saved_password_from_store(&stored, &resolved)
            .unwrap_err()
            .contains("用户名已更改"));
        let ResolvedHost {
            host: resolved,
            password: secret,
            ..
        } = resolve_credential(&stored, &original, "password-1", directory.path()).unwrap();
        expected.username = "用户 #02-组@realm".into();
        assert_eq!(resolved, expected);
        assert_eq!(secret.unwrap().as_str(), "replacement password");
        assert_eq!(
            saved_password_from_store(&stored, &resolved)
                .unwrap()
                .as_str(),
            "replacement password"
        );
        assert_eq!(original, host("password-1"));
    }

    #[test]
    fn ssh_key_resolution_uses_only_saved_path_and_keeps_other_host_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(&path, key_credential(), None, None, &key).unwrap();
        let original = host("key-1");
        let ResolvedHost {
            host: mut resolved,
            password: secret,
            ..
        } = resolve_credential(
            &read_store(&path, &key).unwrap(),
            &original,
            "key-1",
            directory.path(),
        )
        .unwrap();
        assert_eq!(resolved.identity_file, FILE_KEY_PATH);
        assert!(secret.is_none());
        resolved.identity_file = original.identity_file.clone();
        assert_eq!(resolved, original);
        assert!(matches!(
            resolve_credential(
                &read_store(&path, &key).unwrap(),
                &host("missing"),
                "missing",
                directory.path()
            ),
            Err(message) if message.contains("重新绑定")
        ));
    }

    #[test]
    fn ssh_key_username_can_be_empty_without_changing_the_host_connection_user() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        let mut credential = key_credential();
        if let Credential::SshKey { username, .. } = &mut credential {
            username.clear();
        }
        let listed = save_credential_file(&path, credential.clone(), None, None, &key).unwrap();
        assert_eq!(listed, vec![credential]);
        let stored = read_store(&path, &key).unwrap();
        assert_eq!(stored.credentials, listed);
        let original = host("key-1");
        let ResolvedHost {
            host: resolved,
            password: secret,
            ..
        } = resolve_credential(&stored, &original, "key-1", directory.path()).unwrap();
        assert_eq!(resolved.username, original.username);
        assert_eq!(resolved.username, "host_override");
        assert_eq!(resolved.identity_file, FILE_KEY_PATH);
        assert!(secret.is_none());
    }

    #[test]
    fn password_requires_username_and_both_kinds_reject_username_control_characters() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        let mut password = password_credential();
        if let Credential::Password { username, .. } = &mut password {
            username.clear();
        }
        assert!(save_credential_file(
            &path,
            password,
            Some(Zeroizing::new("saved password".into())),
            None,
            &key,
        )
        .unwrap_err()
        .contains("需要填写用户名"));
        assert!(!path.exists());
        for username in [
            "line\nbreak",
            "carriage\rreturn",
            "nul\0byte",
            "tab\tvalue",
            "\u{85}",
        ] {
            for mut credential in [key_credential(), password_credential()] {
                match &mut credential {
                    Credential::SshKey {
                        username: value, ..
                    }
                    | Credential::Password {
                        username: value, ..
                    } => {
                        *value = username.into();
                    }
                }
                assert!(validate_credential(&credential).is_err());
            }
        }
    }

    #[test]
    fn account_usernames_roundtrip_without_ascii_restrictions_or_normalization() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        for username in [
            "管理 员",
            "alice@example.com",
            r"DOMAIN\alice",
            "O'Connor",
            "name+service",
            "dev#ops-01",
            "-leading",
        ] {
            let mut credential = password_credential();
            if let Credential::Password {
                username: value, ..
            } = &mut credential
            {
                *value = username.into();
            }
            let listed = save_credential_file(
                &path,
                credential.clone(),
                Some(Zeroizing::new("test password".into())),
                None,
                &key,
            )
            .unwrap();
            assert_eq!(listed, vec![credential]);
            assert_eq!(read_store(&path, &key).unwrap().credentials, listed);
        }
        let mut credential = password_credential();
        if let Credential::Password { username, .. } = &mut credential {
            *username = "a".repeat(257);
        }
        assert!(validate_credential(&credential).is_err());
    }

    #[test]
    fn ssh_key_metadata_preserves_public_key_and_camel_case_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        let algorithm = b"ssh-ed25519";
        let mut wire = Vec::new();
        wire.extend_from_slice(&(algorithm.len() as u32).to_be_bytes());
        wire.extend_from_slice(algorithm);
        wire.extend_from_slice(&32_u32.to_be_bytes());
        wire.extend_from_slice(&[0_u8; 32]);
        let public_text = format!("ssh-ed25519 {} termfaro-public-test", STANDARD.encode(wire));
        let mut credential = key_credential();
        if let Credential::SshKey { public_key, .. } = &mut credential {
            *public_key = Some(public_text.clone());
        }
        let listed = save_credential_file(&path, credential.clone(), None, None, &key).unwrap();
        assert_eq!(listed, vec![credential]);
        let value = serde_json::to_value(&listed).unwrap();
        assert_eq!(value[0]["kind"], "sshKey");
        assert_eq!(value[0]["publicKey"], public_text);
        assert_eq!(value[0]["identityFile"], FILE_KEY_PATH);
        assert!(value[0].get("identity_file").is_none());
        assert!(validate_public_key("ssh-rsa AAAAC3NzaC1lZDI1NTE5AAAAIA==").is_err());
    }

    #[test]
    fn invalid_password_or_private_key_input_never_changes_ciphertext() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        assert!(save_credential_file(&path, password_credential(), None, None, &key).is_err());
        assert!(!path.exists());
        save_credential_file(&path, key_credential(), None, None, &key).unwrap();
        let original = std::fs::read(&path).unwrap();
        for password in ["", "line\nbreak", "nul\0byte"] {
            assert!(save_credential_file(
                &path,
                password_credential(),
                Some(Zeroizing::new(password.into())),
                None,
                &key
            )
            .is_err());
            assert_eq!(std::fs::read(&path).unwrap(), original);
        }
        assert!(save_credential_file(
            &path,
            key_credential(),
            Some(Zeroizing::new("not accepted".into())),
            None,
            &key
        )
        .is_err());
        let mut private_input = key_credential();
        if let Credential::SshKey { public_key, .. } = &mut private_input {
            *public_key = Some("-----BEGIN OPENSSH PRIVATE KEY-----".into());
        }
        assert!(save_credential_file(&path, private_input, None, None, &key).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(serde_json::from_str::<Credential>(r#"{"kind":"password","id":"x","name":"x","username":"root","password":"must not enter metadata"}"#).is_err());
    }

    #[test]
    fn wrong_key_tampering_and_unsupported_store_fail_without_overwriting() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(&path, key_credential(), None, None, &key).unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(save_credential_file(
            &path,
            password_credential(),
            Some(Zeroizing::new("password".into())),
            None,
            &crypto::random_key()
        )
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let mut envelope: serde_json::Value = serde_json::from_slice(&original).unwrap();
        envelope["ciphertext"] = serde_json::Value::String(STANDARD.encode(b"modified"));
        storage::atomic_write(&path, &serde_json::to_vec(&envelope).unwrap()).unwrap();
        assert!(read_credentials_file(&path, &key).is_err());
        for invalid in [
            r#"{"version":1,"hosts":[],"snippets":[],"tunnels":[]}"#,
            r#"{"version":2,"credentials":[],"passwords":{}}"#,
            r#"{"version":1,"credentials":[],"passwords":{"orphan":"secret"}}"#,
            r#"{"version":1,"credentials":[{"kind":"password","id":"x","name":"x","username":"root"}],"passwords":{}}"#,
            r#"{"version":1,"credentials":[{"kind":"password","id":"x","name":"x","username":"root"},{"kind":"password","id":"x","name":"x","username":"root"}],"passwords":{"x":"secret"}}"#,
        ] {
            storage::atomic_write(
                &path,
                &crypto::seal_local(invalid.as_bytes(), &key).unwrap(),
            )
            .unwrap();
            assert!(read_credentials_file(&path, &key).is_err());
        }
    }

    #[test]
    fn referenced_credentials_cannot_be_deleted_until_host_releases_reference() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let workspace_path = directory.path().join(storage_files::WORKSPACE);
        let key = crypto::random_key();
        save_credential_file(&path, key_credential(), None, None, &key).unwrap();
        let original = std::fs::read(&path).unwrap();
        let workspace = Workspace {
            hosts: vec![host("key-1")],
            ..Workspace::default()
        };
        storage::atomic_write(
            &workspace_path,
            &crypto::seal_local(&storage::workspace_bytes(&workspace).unwrap(), &key).unwrap(),
        )
        .unwrap();
        assert!(delete_credential_file(directory.path(), "key-1", &key)
            .unwrap_err()
            .contains("仍有主机引用"));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        storage::atomic_write(
            &workspace_path,
            &crypto::seal_local(
                &storage::workspace_bytes(&Workspace::default()).unwrap(),
                &key,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(delete_credential_file(directory.path(), "key-1", &key)
            .unwrap()
            .is_empty());
        assert!(read_store(&path, &key).unwrap().passwords.is_empty());
    }

    #[test]
    fn deleting_password_removes_its_metadata_and_encrypted_secret() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        let key = crypto::random_key();
        save_credential_file(
            &path,
            password_credential(),
            Some(Zeroizing::new("delete this saved password".into())),
            None,
            &key,
        )
        .unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(delete_credential_file(directory.path(), "password-1", &key)
            .unwrap()
            .is_empty());
        let after = std::fs::read(&path).unwrap();
        assert_ne!(before, after);
        let store = read_store(&path, &key).unwrap();
        assert!(store.credentials.is_empty());
        assert!(store.passwords.is_empty());
        assert!(delete_credential_file(directory.path(), "password-1", &key).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), after);
    }

    #[test]
    fn missing_store_lists_without_cached_key_and_existing_store_stays_locked() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(storage_files::CREDENTIALS);
        assert!(list_credentials_at(&path).unwrap().is_empty());
        assert!(!path.exists());
        save_credential_file(&path, key_credential(), None, None, &crypto::random_key()).unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(list_credentials_at(&path).unwrap_err().contains("尚未解锁"));
        let result: Result<(), String> =
            storage::with_unlocked_key(|_| panic!("Locked access must stop before file mutations"));
        assert!(result.unwrap_err().contains("尚未解锁"));
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}
