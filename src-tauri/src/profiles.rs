use crate::{crypto, device_keys, models::Workspace, profile_items, storage};
use base64::{engine::general_purpose::STANDARD, Engine};
use p256::{ecdh::diffie_hellman, elliptic_curve::sec1::ToEncodedPoint, PublicKey, SecretKey};
use rand::rngs::OsRng;
use ring::hkdf;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use tauri::{AppHandle, Manager, WebviewWindow};
use uuid::Uuid;
use zeroize::Zeroizing;

const DEFAULT_ID: &str = "default";
const DEFAULT_NAME: &str = "默认空间";
// This namespace also contains existing profile keys, trust files and inboxes.
const LEGACY_PROFILE_DIRECTORY: &str = ".termato-profiles-v1";
const INBOX_PRIVATE_KEY_V1: &[u8] = b"Termato profile inbox private key v1";
const INBOX_MESSAGE_V1: &[u8] = b"Termato profile inbox message v1";
const REGISTRY: &str = "profiles.json";
const MAX_PROFILES: usize = 64;
const MAX_REGISTRY_BYTES: usize = 64 * 1024;
const MAX_INBOX_ITEMS: usize = 32;
const MESSAGE_HEADER: &[u8] = b"TTO-PROFILE-INBOX\x01";
const PUBLIC_KEY_BYTES: usize = 33;
static TRUST_DIRECTORY: OnceLock<Option<PathBuf>> = OnceLock::new();

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NamedProfile {
    id: String,
    name: String,
    inbox_public_key: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Registry {
    version: u8,
    active_id: String,
    profiles: Vec<NamedProfile>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    switch_pending: bool,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: 1,
            active_id: DEFAULT_ID.into(),
            profiles: Vec::new(),
            switch_pending: false,
        }
    }
}

#[derive(Default)]
pub(crate) struct Profiles(OnceLock<Result<ActiveProfiles, String>>);

struct ActiveProfiles {
    root: PathBuf,
    id: String,
    registry: Mutex<Registry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProfileList {
    active_id: String,
    profiles: Vec<ProfileSummary>,
}

#[derive(Serialize)]
struct ProfileSummary {
    id: String,
    name: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct InboxMessage {
    from: String,
    items: profile_items::ProfileItems,
}

#[derive(Serialize)]
pub(crate) struct InboxSummary {
    id: String,
    from: String,
    hosts: usize,
    snippets: usize,
    credentials: usize,
}

#[derive(Serialize)]
pub(crate) struct AcceptedItems {
    workspace: Workspace,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<String>,
}

pub(crate) fn root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join(LEGACY_PROFILE_DIRECTORY))
}

fn parse_id(id: &str) -> Result<Uuid, String> {
    Uuid::parse_str(id)
        .ok()
        .filter(|value| value.to_string() == id)
        .ok_or_else(|| "用户空间或收件标识无效。".into())
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 160
        || name != name.trim()
        || name.chars().any(char::is_control)
        || name == DEFAULT_NAME
    {
        return Err("请输入有效的用户空间名称（1–160 字节）。".into());
    }
    Ok(())
}

fn public_key(bytes: &[u8]) -> Result<PublicKey, String> {
    if bytes.len() != PUBLIC_KEY_BYTES {
        return Err("收件公钥长度无效。".into());
    }
    PublicKey::from_sec1_bytes(bytes).map_err(|_| "收件公钥无效。".into())
}

fn registry_public_key(encoded: &str) -> Result<PublicKey, String> {
    public_key(&STANDARD.decode(encoded).map_err(|_| "收件公钥编码无效。")?)
}

fn read_regular(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    if !fs::symlink_metadata(path)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_file()
    {
        return Err("用户空间文件必须是普通文件。".into());
    }
    storage::read_limited(path, limit)
}

fn read_registry(root: &Path) -> Result<Registry, String> {
    match fs::symlink_metadata(root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Registry::default()),
        Err(error) => return Err(error.to_string()),
        Ok(_) => device_keys::check_private_directory(root)?,
    }
    let path = root.join(REGISTRY);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Registry::default()),
        Err(error) => return Err(error.to_string()),
        Ok(_) => {}
    }
    let registry: Registry = serde_json::from_slice(&read_regular(&path, MAX_REGISTRY_BYTES)?)
        .map_err(|error| format!("用户空间列表损坏：{error}"))?;
    if registry.version != 1 || registry.profiles.len() > MAX_PROFILES {
        return Err("用户空间列表版本或数量无效。".into());
    }
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    for profile in &registry.profiles {
        parse_id(&profile.id)?;
        validate_name(&profile.name)?;
        registry_public_key(&profile.inbox_public_key)?;
        if !names.insert(profile.name.to_lowercase()) || !ids.insert(profile.id.as_str()) {
            return Err("用户空间名称或标识重复。".into());
        }
    }
    if registry.active_id != DEFAULT_ID && !ids.contains(registry.active_id.as_str()) {
        return Err("当前用户空间不在列表中。".into());
    }
    Ok(registry)
}

fn active_profiles<'a>(app: &AppHandle, state: &'a Profiles) -> Result<&'a ActiveProfiles, String> {
    state
        .0
        .get_or_init(|| {
            let root = root(app)?;
            let registry = read_registry(&root)?;
            let id = registry.active_id.clone();
            Ok(ActiveProfiles {
                root,
                id,
                registry: Mutex::new(registry),
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn profile_directory(root: &Path, id: &str) -> Result<PathBuf, String> {
    let directory = root.join(id);
    device_keys::check_private_directory(root)?;
    device_keys::check_private_directory(&directory)?;
    Ok(directory)
}

pub(crate) fn initialize(app: &AppHandle) -> Result<bool, String> {
    let state = app.state::<Profiles>();
    let active = active_profiles(app, &state)?;
    let directory = (active.id != DEFAULT_ID).then(|| active.root.join(&active.id).join("trust"));
    TRUST_DIRECTORY
        .set(directory)
        .map_err(|_| "用户空间 SSH 信任目录已初始化。")?;
    let mut registry = active
        .registry
        .lock()
        .map_err(|_| "用户空间列表锁不可用。")?;
    if !registry.switch_pending {
        return Ok(true);
    }
    // Tauri relaunches with the old process arguments, including a prior file-open request.
    registry.switch_pending = false;
    commit_registry(&active.root, &registry)?;
    Ok(false)
}

pub(crate) fn storage_directory(app: &AppHandle) -> Result<Option<PathBuf>, String> {
    #[cfg(test)]
    if app.try_state::<Profiles>().is_none() {
        return Ok(None);
    }
    let state = app.state::<Profiles>();
    let active = active_profiles(app, &state)?;
    if active.id == DEFAULT_ID {
        return Ok(None);
    }
    let directory = profile_directory(&active.root, &active.id)?.join("data");
    device_keys::check_private_directory(&directory)?;
    Ok(Some(directory))
}

pub(crate) fn require_unlocked(app: &AppHandle) -> Result<(), String> {
    if storage_directory(app)?.is_some() {
        storage::with_unlocked_storage(app, |_, _| Ok(()))?;
    }
    Ok(())
}

pub(crate) fn trust_paths() -> Result<Option<[PathBuf; 2]>, String> {
    let directory = match TRUST_DIRECTORY.get() {
        Some(directory) => directory,
        #[cfg(test)]
        None => return Ok(None),
        #[cfg(not(test))]
        None => return Err("用户空间 SSH 信任目录尚未初始化。".into()),
    };
    let Some(directory) = directory else {
        return Ok(None);
    };
    device_keys::check_private_directory(directory)?;
    let paths = [
        directory.join("known_hosts"),
        directory.join("known_hosts2"),
    ];
    for path in &paths {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_file() => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return Err("用户空间 SSH 信任文件必须是普通文件。".into()),
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(Some(paths))
}

fn create_directory(path: &Path, recursive: bool) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|error| error.to_string())?;
    device_keys::check_private_directory(path)
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn commit_registry(root: &Path, registry: &Registry) -> Result<(), String> {
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(|error| error.to_string())?;
    serde_json::to_writer(&mut file, registry).map_err(|error| error.to_string())?;
    file.as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    file.persist(root.join(REGISTRY))
        .map_err(|error| error.error.to_string())?;
    // The registry already points at the new profile after rename; never roll it back by deleting its data.
    if let Err(error) = sync_directory(root) {
        eprintln!("Termfaro profile registry sync: {error}");
    }
    Ok(())
}

fn describe(active: &ActiveProfiles, registry: &Registry) -> ProfileList {
    ProfileList {
        active_id: active.id.clone(),
        profiles: std::iter::once(ProfileSummary {
            id: DEFAULT_ID.into(),
            name: DEFAULT_NAME.into(),
        })
        .chain(registry.profiles.iter().map(|profile| ProfileSummary {
            id: profile.id.clone(),
            name: profile.name.clone(),
        }))
        .collect(),
    }
}

fn main_window(window: &WebviewWindow) -> Result<AppHandle, String> {
    if window.label() != "main" {
        return Err("请在 Termfaro 主窗口管理用户空间。".into());
    }
    Ok(window.app_handle().clone())
}

fn inbox_private_key(key: &[u8; 32], recipient: Uuid) -> Result<SecretKey, String> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, recipient.as_bytes()).extract(key);
    let mut scalar = Zeroizing::new([0_u8; 32]);
    prk.expand(&[INBOX_PRIVATE_KEY_V1], hkdf::HKDF_SHA256)
        .map_err(|_| "无法派生用户空间收件密钥。")?
        .fill(scalar.as_mut())
        .map_err(|_| "无法派生用户空间收件密钥。")?;
    SecretKey::from_slice(scalar.as_ref()).map_err(|_| "无法生成用户空间收件私钥。".into())
}

#[tauri::command]
pub(crate) async fn list_profiles(window: WebviewWindow) -> Result<ProfileList, String> {
    let app = main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Profiles>();
        let active = active_profiles(&app, &state)?;
        let registry = active
            .registry
            .lock()
            .map_err(|_| "用户空间列表锁不可用。")?;
        Ok(describe(active, &registry))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn create_profile(
    window: WebviewWindow,
    name: String,
    password: String,
) -> Result<ProfileList, String> {
    let app = main_window(&window)?;
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        validate_name(&name)?;
        storage::with_unlocked_storage(&app, |_, _| Ok(()))?;
        let state = app.state::<Profiles>();
        let active = active_profiles(&app, &state)?;
        let mut registry = active
            .registry
            .lock()
            .map_err(|_| "用户空间列表锁不可用。")?;
        if registry.active_id != active.id {
            return Err("正在切换用户空间。".into());
        }
        if registry.profiles.len() >= MAX_PROFILES {
            return Err("用户空间数量已达上限。".into());
        }
        if registry
            .profiles
            .iter()
            .any(|profile| profile.name.to_lowercase() == name.to_lowercase())
        {
            return Err("该用户空间名称已存在。".into());
        }
        create_directory(&active.root, true)?;
        let id = Uuid::new_v4();
        let key = crypto::random_key();
        let public = inbox_private_key(&key, id)?.public_key();
        let id = id.to_string();
        let directory = active.root.join(&id);
        create_directory(&directory, false)?;
        let result = (|| {
            let data = directory.join("data");
            create_directory(&data, false)?;
            create_directory(&directory.join("inbox"), false)?;
            create_directory(&directory.join("trust"), false)?;
            storage::create_password_profile_storage(&data, &key, &password)?;
            sync_directory(&directory).map_err(|error| error.to_string())?;
            sync_directory(&active.root).map_err(|error| error.to_string())?;
            registry.profiles.push(NamedProfile {
                id,
                name,
                inbox_public_key: STANDARD.encode(public.to_encoded_point(true).as_bytes()),
            });
            if let Err(error) = commit_registry(&active.root, &registry) {
                registry.profiles.pop();
                return Err(error);
            }
            Ok(describe(active, &registry))
        })();
        if result.is_err() {
            if let Err(error) = fs::remove_dir_all(&directory) {
                return result
                    .map_err(|original| format!("{original}；未完成的空间无法清理：{error}"));
            }
        }
        result
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn switch_profile(window: WebviewWindow, id: String) -> Result<(), String> {
    let app = main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Profiles>();
        let active = active_profiles(&app, &state)?;
        let mut registry = active
            .registry
            .lock()
            .map_err(|_| "用户空间列表锁不可用。")?;
        if registry.active_id != active.id {
            return Err("正在切换用户空间。".into());
        }
        if id == active.id {
            return Ok(());
        }
        if id != DEFAULT_ID && !registry.profiles.iter().any(|profile| profile.id == id) {
            return Err("找不到目标用户空间。".into());
        }
        registry.active_id = id;
        registry.switch_pending = true;
        if let Err(error) = commit_registry(&active.root, &registry) {
            registry.active_id.clone_from(&active.id);
            registry.switch_pending = false;
            return Err(error);
        }
        drop(registry);
        app.request_restart();
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn message_key(
    secret: &SecretKey,
    peer: &PublicKey,
    recipient: Uuid,
    message: Uuid,
    ephemeral_key: &[u8],
    recipient_key: &[u8],
) -> Result<Zeroizing<[u8; 32]>, String> {
    let shared = diffie_hellman(secret.to_nonzero_scalar(), peer.as_affine());
    let prk =
        hkdf::Salt::new(hkdf::HKDF_SHA256, recipient.as_bytes()).extract(shared.raw_secret_bytes());
    let mut key = Zeroizing::new([0_u8; 32]);
    prk.expand(
        &[
            INBOX_MESSAGE_V1,
            message.as_bytes(),
            ephemeral_key,
            recipient_key,
        ],
        hkdf::HKDF_SHA256,
    )
    .map_err(|_| "无法派生收件加密密钥。")?
    .fill(key.as_mut())
    .map_err(|_| "无法派生收件加密密钥。")?;
    Ok(key)
}

fn seal_message(
    plaintext: &[u8],
    peer: &PublicKey,
    recipient: Uuid,
    id: Uuid,
) -> Result<Vec<u8>, String> {
    if plaintext.len() > crypto::MAX_WORKSPACE_BYTES {
        return Err("发送的资源超过 8 MiB，请减少选择。".into());
    }
    let secret = SecretKey::random(&mut OsRng);
    let ephemeral = secret.public_key().to_encoded_point(true);
    let receiver = peer.to_encoded_point(true);
    let key = message_key(
        &secret,
        peer,
        recipient,
        id,
        ephemeral.as_bytes(),
        receiver.as_bytes(),
    )?;
    let mut bytes = MESSAGE_HEADER.to_vec();
    bytes.extend_from_slice(ephemeral.as_bytes());
    bytes.extend(crypto::seal_local(plaintext, &key)?);
    Ok(bytes)
}

fn open_message(
    bytes: &[u8],
    secret: &SecretKey,
    recipient: Uuid,
    id: Uuid,
) -> Result<Zeroizing<Vec<u8>>, String> {
    let body = bytes
        .strip_prefix(MESSAGE_HEADER)
        .ok_or("收件格式或版本无效。")?;
    let (peer, ciphertext) = body
        .split_at_checked(PUBLIC_KEY_BYTES)
        .ok_or("收件格式不完整。")?;
    let receiver = secret.public_key().to_encoded_point(true);
    let key = message_key(
        secret,
        &public_key(peer)?,
        recipient,
        id,
        peer,
        receiver.as_bytes(),
    )?;
    crypto::open_local(ciphertext, &key)
}

fn inbox_at(root: &Path, id: &str) -> Result<PathBuf, String> {
    let path = profile_directory(root, id)?.join("inbox");
    device_keys::check_private_directory(&path)?;
    Ok(path)
}

fn inbox_ids(inbox: &Path) -> Result<Vec<String>, String> {
    let mut ids = Vec::new();
    for entry in fs::read_dir(inbox).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".tto")) else {
            continue;
        };
        parse_id(id)?;
        ids.push(id.to_owned());
        if ids.len() > MAX_INBOX_ITEMS {
            return Err("收件箱超过容量限制。".into());
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

fn read_message(
    inbox: &Path,
    id: &str,
    recipient: Uuid,
    secret: &SecretKey,
) -> Result<InboxMessage, String> {
    let message_id = parse_id(id)?;
    let bytes = read_regular(
        &inbox.join(format!("{id}.tto")),
        crypto::MAX_ARCHIVE_BYTES + MESSAGE_HEADER.len() + PUBLIC_KEY_BYTES,
    )?;
    let plaintext = open_message(&bytes, secret, recipient, message_id)?;
    serde_json::from_slice(&plaintext).map_err(|error| format!("收件内容损坏：{error}"))
}

#[tauri::command]
pub(crate) async fn send_profile_items(
    window: WebviewWindow,
    id: String,
    host_ids: Vec<String>,
    snippet_ids: Vec<String>,
    include_credentials: bool,
) -> Result<(), String> {
    let app = main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let recipient = parse_id(&id)?;
        let state = app.state::<Profiles>();
        let active = active_profiles(&app, &state)?;
        let registry = active
            .registry
            .lock()
            .map_err(|_| "用户空间列表锁不可用。")?;
        if registry.active_id != active.id {
            return Err("正在切换用户空间。".into());
        }
        let target = registry
            .profiles
            .iter()
            .find(|profile| profile.id == id && profile.id != active.id)
            .ok_or("请选择另一个有密码保护的用户空间。")?;
        let from = if active.id == DEFAULT_ID {
            DEFAULT_NAME.to_owned()
        } else {
            registry
                .profiles
                .iter()
                .find(|profile| profile.id == active.id)
                .ok_or("找不到当前用户空间。")?
                .name
                .clone()
        };
        let inbox = inbox_at(&active.root, &id)?;
        if inbox_ids(&inbox)?.len() >= MAX_INBOX_ITEMS {
            return Err("目标空间的收件箱已满。".into());
        }
        let items = storage::with_unlocked_storage(&app, |directory, key| {
            profile_items::collect(directory, key, &host_ids, &snippet_ids, include_credentials)
        })?;
        let message = Uuid::new_v4();
        let plaintext = Zeroizing::new(
            serde_json::to_vec(&InboxMessage { from, items }).map_err(|error| error.to_string())?,
        );
        let encrypted = seal_message(
            &plaintext,
            &registry_public_key(&target.inbox_public_key)?,
            recipient,
            message,
        )?;
        let mut file =
            tempfile::NamedTempFile::new_in(&inbox).map_err(|error| error.to_string())?;
        file.write_all(&encrypted)
            .map_err(|error| error.to_string())?;
        file.as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        file.persist_noclobber(inbox.join(format!("{message}.tto")))
            .map_err(|error| error.error.to_string())?;
        if let Err(error) = sync_directory(&inbox) {
            eprintln!("Termfaro profile inbox sync: {error}");
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn list_profile_inbox(window: WebviewWindow) -> Result<Vec<InboxSummary>, String> {
    let app = main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Profiles>();
        let active = active_profiles(&app, &state)?;
        if active.id == DEFAULT_ID {
            return Ok(Vec::new());
        }
        let recipient = parse_id(&active.id)?;
        let inbox = inbox_at(&active.root, &active.id)?;
        storage::with_unlocked_storage(&app, |_, key| {
            let secret = inbox_private_key(key, recipient)?;
            inbox_ids(&inbox)?
                .into_iter()
                .map(|id| {
                    let message = read_message(&inbox, &id, recipient, &secret)?;
                    let (hosts, snippets, credentials) = message.items.counts();
                    Ok(InboxSummary {
                        id,
                        from: message.from,
                        hosts,
                        snippets,
                        credentials,
                    })
                })
                .collect()
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn remove_message(inbox: &Path, id: &str) -> Result<(), String> {
    parse_id(id)?;
    fs::remove_file(inbox.join(format!("{id}.tto"))).map_err(|error| error.to_string())?;
    sync_directory(inbox).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn accept_profile_items(
    window: WebviewWindow,
    id: String,
) -> Result<AcceptedItems, String> {
    let app = main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Profiles>();
        let active = active_profiles(&app, &state)?;
        let recipient = parse_id(&active.id)?;
        let inbox = inbox_at(&active.root, &active.id)?;
        storage::with_unlocked_storage(&app, |directory, key| {
            let secret = inbox_private_key(key, recipient)?;
            let message = read_message(&inbox, &id, recipient, &secret)?;
            crate::mobile_transfer::invalidate_context()?;
            let (workspace, mut warning) = profile_items::accept(directory, key, message.items)?;
            if let Err(error) = remove_message(&inbox, &id) {
                let cleanup = format!("资源已接收，但无法清理收件：{error}");
                warning = Some(match warning {
                    Some(warning) => format!("{warning}；{cleanup}"),
                    None => cleanup,
                });
            }
            Ok(AcceptedItems { workspace, warning })
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn discard_profile_items(window: WebviewWindow, id: String) -> Result<(), String> {
    let app = main_window(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Profiles>();
        let active = active_profiles(&app, &state)?;
        parse_id(&active.id)?;
        let inbox = inbox_at(&active.root, &active.id)?;
        storage::with_unlocked_storage(&app, |_, _| remove_message(&inbox, &id))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_rename_profile_key_and_encrypted_inbox_preserve_original_fields() {
        // Fixed Node.js P-256/HKDF/AES-GCM vector uses the original version-1 domains and envelope.
        let recipient = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
        let id = Uuid::parse_str("00000000-0000-4000-8000-000000000002").unwrap();
        let private = inbox_private_key(&[0x42; 32], recipient).unwrap();
        assert_eq!(
            STANDARD.encode(private.to_bytes()),
            "d4w8LYgb20Z5x0Sf7HiN0FhWQifPEZ4fEI9ZqlBmHJM="
        );
        assert_eq!(
            STANDARD.encode(private.public_key().to_encoded_point(true).as_bytes()),
            "AgzfyPZFWD216LaLTFobbTqqVgyaenaG8m2HAXF9D1ma"
        );
        let bytes = STANDARD.decode(concat!(
            "VFRPLVBST0ZJTEUtSU5CT1gBAlkat3HrvP1tnLkJTRBlKK3Rpp1EwsH2J/CJ7Fi5xhrfeyJmb3JtYXQiOiJ0ZXJtYXRvLWxv",
            "Y2FsIiwidmVyc2lvbiI6MSwibm9uY2UiOiJBQUVDQXdRRkJnY0lDUW9MIiwiY2lwaGVydGV4dCI6InN6WVFScFVSTXhKVDNQ",
            "NUFUNmtoNCtjTUZSRDdoWFVPWG1ZR3l0Q3lIdzNoVzByMWNZbVhTNFhnZU1PZFM2bXl1V25HVnhhV1poOHV5WDdUdVFXNnNO",
            "bDVoclMrOGtIL2pNeUZibnNDdHJDL2lCMzBMRUJlOVFza1l1OG1hZUIzK24zMjNMekp6Rlh3cFZ2NFIybGdEOFRUY2pzOS85",
            "eWJuWDYwOTJ5Q0JEN28wSWFPeWhQbEVwSkdiQkhNQkd5dk5nWVdWWk1GOGd4Zjk4VjBiSUtOSGdteGcrN09NOUFUNXY5bk9G",
            "VkFKYzdpZE1rcXI5WmxTaCthenpyRXB0dVcyWVZvWmRaYjhLY2VPYVJSMVlMdHZUTlpuMTRnYk40cE9DOUpKaFhJY1REUlhG",
            "dnE2dWNWUWtVVHNYUUtmTEdYTitGN2lFL0J2Zy8xbklybWpzYmlWZ0ZYUWF5Y3RYUm5kU3FYSGd1SmxtRGEyVkx0Sk4zNnNQ",
            "cjV0Ly9SNnNuOFM4TG5YUXJveFBpWFB0RWdoVmtQYUFoaG9Ib3gwSWlmNGNkWnlCU0UrZHIwWEpMWmpqcHAvemI4OEorMEh6",
            "d1lwMjR5bk0yMUtTV1UrUkEvNC9UcWZxV2RMZjVITkd0V29LQUpYb1RaenI1aDJtSGNoMzNkNWpoVmlRRytQN3pDU2hwbmVz",
            "aXhaUkcxYS96MkF2QzZXaEdzSEJmTTFLb2dZNmFmVW9xanYyVm44blk1VEw3dko2c09tVUR4Ym5DZjV4QW1sT2Nqd1JvSFBY",
            "cEF5ZWNEQmE0UzhTekx2MGVPTUwxUjBFTjNSbUd3WVdQS2pmZjRldjAvNEtqQjJHbnVkY05BbWxQSDNqb29RSlJ4c3BVN1h6",
            "anhCUUxDRFNicEtkUS9Zc2NmdU1wa0o1UzRlMldOYzh2Rit2Nlc4bFZhYnJjNFBLSEZ4ek9HeHhxb3ltVjJWaHJrQlpsUHNl",
            "RmpWMGM9In0=",
        )).unwrap();
        let original = r#"{"from":"旧空间","items":{"workspace":{"version":1,"hosts":[{"id":"host-old","name":"Existing host","hostname":"host.test","port":22,"username":"alice","group":"","tags":[],"identityFile":"","credentialId":"password-old","proxyJump":"","note":"","favorite":false}],"snippets":[{"id":"snippet-old","name":"原片段","command":"pwd","group":""}],"tunnels":[]},"credentials":{"version":1,"credentials":[{"kind":"password","id":"password-old","name":"Existing password","username":"alice"}],"passwords":{"password-old":"keep-password"}}}}"#;
        let plaintext = open_message(&bytes, &private, recipient, id).unwrap();
        assert_eq!(plaintext.as_slice(), original.as_bytes());
        let decoded: InboxMessage = serde_json::from_slice(&plaintext).unwrap();
        assert_eq!(decoded.from, "旧空间");
        assert_eq!(decoded.items.counts(), (1, 1, 1));
        assert_eq!(
            serde_json::to_value(&decoded).unwrap(),
            serde_json::from_str::<serde_json::Value>(original).unwrap()
        );
    }

    #[test]
    fn inbox_message_requires_recipient_key_and_binds_message_and_space_ids() {
        let id = Uuid::new_v4();
        let recipient = Uuid::new_v4();
        let private = inbox_private_key(&crypto::random_key(), recipient).unwrap();
        let other = inbox_private_key(&crypto::random_key(), recipient).unwrap();
        let plaintext = b"password and internal hostname";
        let mut bytes = seal_message(plaintext, &private.public_key(), recipient, id).unwrap();
        assert!(!bytes.windows(plaintext.len()).any(|part| part == plaintext));
        assert_eq!(
            open_message(&bytes, &private, recipient, id)
                .unwrap()
                .as_slice(),
            plaintext
        );
        assert!(open_message(&bytes, &other, recipient, id).is_err());
        assert!(open_message(&bytes, &private, Uuid::new_v4(), id).is_err());
        assert!(open_message(&bytes, &private, recipient, Uuid::new_v4()).is_err());
        bytes[MESSAGE_HEADER.len()] ^= 1;
        assert!(open_message(&bytes, &private, recipient, id).is_err());
    }

    #[test]
    fn invalid_registry_never_selects_the_default_space() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("profiles");
        assert_eq!(read_registry(&root).unwrap().active_id, DEFAULT_ID);
        create_directory(&root, false).unwrap();
        fs::write(
            root.join(REGISTRY),
            br#"{"version":1,"activeId":"../other","profiles":[]}"#,
        )
        .unwrap();
        assert!(read_registry(&root).is_err());
    }
}
