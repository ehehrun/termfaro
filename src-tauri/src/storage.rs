use crate::{
    crypto,
    health_scan::{HealthRunStatus, HealthScanRun},
    models::{
        HealthScanChecks, HealthScanTask, Host, HostProtocol, LocalTerminal, SavedWorkspace,
        SavedWorkspaceDirection, SavedWorkspaceNode, SerialConnection, TunnelKind, VaultConfig,
        Workspace,
    },
    session_windows::SessionWindows,
    storage_files::{
        CONNECTION_LOGS as CONNECTION_LOGS_FILE, CREDENTIALS as CREDENTIALS_FILE,
        HEALTH_SCAN_HISTORY as HEALTH_SCAN_HISTORY_FILE, PREFERENCES as PREFERENCES_FILE,
        VAULT as VAULT_FILE, WORKSPACE as WORKSPACE_FILE,
    },
    terminal_events::WindowOwner,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::Manager;
use zeroize::Zeroizing;

struct StorageState {
    directory: Option<PathBuf>,
    key: Option<Zeroizing<[u8; 32]>>,
}

static STORAGE_LOCK: Mutex<StorageState> = Mutex::new(StorageState {
    directory: None,
    key: None,
});

struct WorkspaceImport {
    id: String,
    archive: crypto::Archive,
    owner: WindowOwner,
}

#[derive(Serialize)]
pub struct WorkspaceImportFile {
    id: String,
    name: String,
}

static WORKSPACE_IMPORT: Mutex<Option<WorkspaceImport>> = Mutex::new(None);
const DATA_FILES: [&str; 6] = crate::storage_files::ALL;
const LOCATOR: &str = "data-directory.json";
const PROTECTION_FILE: &str = "storage-protection.json";
const PROTECTION_REQUIRED: &str = "storage-protection.required";
const MAX_PREFERENCES_BYTES: usize = 256 * 1024;
const MAX_PREFERENCES_WITH_SESSIONS_BYTES: usize = 768 * 1024;
const MAX_PREFERENCES_FILE_BYTES: usize = 1030 * 1024;
const MAX_RESTORED_SESSIONS: usize = 128;
const MAX_SESSION_TITLE_BYTES: usize = 2048;
const THEME_STYLE_KEYS: [&str; 36] = [
    "--background",
    "--sidebar",
    "--surface",
    "--surface-raised",
    "--canvas",
    "--foreground",
    "--secondary",
    "--tertiary",
    "--line",
    "--accent",
    "--on-accent",
    "--accent-soft",
    "--hover",
    "--danger",
    "--danger-soft",
    "--success",
    "--warning",
    "--terminal-selection",
    "--ansi-black",
    "--ansi-red",
    "--ansi-green",
    "--ansi-yellow",
    "--ansi-blue",
    "--ansi-magenta",
    "--ansi-cyan",
    "--ansi-white",
    "--ansi-bright-black",
    "--ansi-bright-red",
    "--ansi-bright-green",
    "--ansi-bright-yellow",
    "--ansi-bright-blue",
    "--ansi-bright-magenta",
    "--ansi-bright-cyan",
    "--ansi-bright-white",
    "--focus",
    "--modal-backdrop",
];

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ProtectionMode {
    Unconfigured,
    Local,
    Keychain,
    Password,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum AppTheme {
    #[default]
    System,
    #[serde(alias = "termato-dark")]
    TermfaroDark,
    GraphiteLight,
    GraphiteDark,
    Nord,
    Dracula,
    SolarizedLight,
    OneDark,
    FlexokiDark,
    FlexokiLight,
    EverforestDark,
    EverforestLight,
    KanagawaWave,
    KanagawaDragon,
    KanagawaLotus,
    RosePine,
    RosePineMoon,
    RosePineDawn,
    CatppuccinMocha,
    CatppuccinLatte,
    GruvboxDarkSoft,
    GruvboxLightSoft,
    SolarizedDark,
    TokyoNight,
    Monokai,
    GithubLight,
    VscodeDarkModern,
    VscodeLightModern,
    VscodeAbyss,
    VscodeKimbieDark,
    VscodeQuietLight,
    VscodeHighContrast,
    VscodeRed,
    #[serde(untagged)]
    Custom(CustomTheme),
}

impl AppTheme {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Self::Custom(theme) = self {
            theme.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeColorScheme {
    Light,
    Dark,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomTheme {
    id: String,
    name: String,
    color_scheme: ThemeColorScheme,
    style: BTreeMap<String, String>,
}

impl CustomTheme {
    fn validate(&self) -> Result<(), String> {
        let id = self
            .id
            .strip_prefix("custom:")
            .ok_or("自定义主题 ID 无效。")?;
        if uuid::Uuid::parse_str(id)
            .map(|value| value.to_string())
            .as_deref()
            != Ok(id)
        {
            return Err("自定义主题 ID 需要 custom: 和标准小写 UUID。".into());
        }
        checked_string(&self.name, "主题名称", 160, true)?;
        if self.name.chars().any(char::is_control) {
            return Err("主题名称不能包含控制字符。".into());
        }
        if self.style.len() != THEME_STYLE_KEYS.len()
            || !THEME_STYLE_KEYS
                .iter()
                .all(|key| self.style.contains_key(*key))
        {
            return Err("自定义主题必须包含完整的 36 项配色，不能包含未知字段。".into());
        }
        for (key, value) in &self.style {
            let valid = is_hex_color(value, false)
                || (key == "--modal-backdrop"
                    && (is_hex_color(value, true) || is_backdrop_rgb(value)));
            if !valid {
                return Err(format!(
                    "主题配色 {key} 无效，请使用 #RRGGBB；遮罩可包含透明度。"
                ));
            }
        }
        Ok(())
    }
}

fn is_hex_color(value: &str, alpha: bool) -> bool {
    (value.len() == 7 || (alpha && value.len() == 9))
        && value.starts_with('#')
        && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}

fn is_backdrop_rgb(value: &str) -> bool {
    let Some(inner) = value
        .strip_prefix("rgb(")
        .and_then(|value| value.strip_suffix(')'))
    else {
        return false;
    };
    let Some((channels, alpha)) = inner.split_once(" / ") else {
        return false;
    };
    let Some(alpha) = alpha.strip_suffix('%') else {
        return false;
    };
    let valid_integer = |value: &str, max: u8| {
        !value.is_empty()
            && value.len() <= 3
            && value.bytes().all(|byte| byte.is_ascii_digit())
            && value.parse::<u8>().is_ok_and(|value| value <= max)
    };
    let mut channels = channels.split(' ');
    (0..3).all(|_| {
        channels
            .next()
            .is_some_and(|value| valid_integer(value, 255))
    }) && channels.next().is_none()
        && valid_integer(alpha, 100)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
pub enum Language {
    #[serde(rename = "system")]
    System,
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en")]
    En,
    #[serde(rename = "zh-Hant")]
    ZhHant,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "ko")]
    Ko,
    #[serde(rename = "bo")]
    Bo,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum CredentialStorage {
    #[default]
    File,
    Keychain {
        id: String,
    },
}

impl CredentialStorage {
    fn is_file(&self) -> bool {
        matches!(self, Self::File)
    }

    fn validate(&self) -> Result<(), String> {
        if let Self::Keychain { id } = self {
            if uuid::Uuid::parse_str(id)
                .map(|value| value.to_string())
                .as_deref()
                != Ok(id.as_str())
            {
                return Err("系统凭据存储标识无效。".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Appearance {
    #[default]
    System,
    Day,
    Night,
}

impl Appearance {
    fn is_system(&self) -> bool {
        *self == Self::System
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MouseHighlightSettings {
    pub(crate) enabled: bool,
    pub(crate) color: String,
    pub(crate) opacity: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<f64>,
}

impl MouseHighlightSettings {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !self.color.strip_prefix('#').is_some_and(|color| {
            color.len() == 6 && color.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return Err("鼠标高亮颜色需为 #RRGGBB 格式。".into());
        }
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err("鼠标高亮透明度需为 0–1。".into());
        }
        if let Some(size) = self.size {
            if !size.is_finite() || !(16.0..=96.0).contains(&size) || size.fract() != 0.0 {
                return Err("鼠标高亮大小需为 16–96 的整数。".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiPreferences {
    theme: AppTheme,
    #[serde(default, skip_serializing_if = "Appearance::is_system")]
    appearance: Appearance,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    custom_themes: Vec<CustomTheme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app_font: Option<crate::fonts::FontSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal_font: Option<crate::fonts::FontSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language: Option<Language>,
    #[serde(default, skip_serializing_if = "CredentialStorage::is_file")]
    credential_storage: CredentialStorage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_restore: Option<SessionRestore>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cloud_sync_folders: Option<crate::cloud_sync::CloudSyncFolders>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    cloud_sync_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mouse_highlight: Option<MouseHighlightSettings>,
}

impl UiPreferences {
    fn check_size(&self, size: usize) -> Result<(), String> {
        if self.session_restore.is_none() && size > MAX_PREFERENCES_BYTES {
            return Err("外观设置超过大小限制。".into());
        }
        if size > MAX_PREFERENCES_WITH_SESSIONS_BYTES {
            return Err("本地会话和外观设置超过大小限制。".into());
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        self.theme.validate()?;
        if self.custom_themes.len() > 100 {
            return Err("自定义主题最多保存 100 个方案。".into());
        }
        let mut ids = HashSet::new();
        for theme in &self.custom_themes {
            theme.validate()?;
            if !ids.insert(&theme.id) {
                return Err("自定义主题包含重复 ID。".into());
            }
        }
        for selection in self.app_font.iter().chain(self.terminal_font.iter()) {
            selection.validate()?;
        }
        self.credential_storage.validate()?;
        if let Some(folders) = &self.cloud_sync_folders {
            folders.validate()?;
        }
        if let Some(highlight) = &self.mouse_highlight {
            highlight.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionRestore {
    groups: Vec<SessionRestoreGroup>,
    sessions: Vec<SessionRestoreEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionRestoreGroup {
    id: String,
    root: SessionRestoreNode,
    focused_key: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum SessionRestoreNode {
    Leaf {
        session_key: String,
    },
    Split {
        id: String,
        direction: SavedWorkspaceDirection,
        ratio: f64,
        first: Box<Self>,
        second: Box<Self>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionRestoreEntry {
    key: String,
    title: String,
    request: SessionRestoreRequest,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum SessionRestoreRequest {
    Ssh {
        host: Host,
    },
    Telnet {
        host: Host,
    },
    Vnc {
        host: Host,
    },
    Local {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<LocalTerminal>,
    },
    Serial {
        profile: SerialConnection,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRestoreState {
    directory: String,
    snapshot: Option<SessionRestore>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "protection", rename_all = "lowercase", deny_unknown_fields)]
enum StorageProtection {
    Local {
        version: u32,
        id: String,
    },
    Keychain {
        version: u32,
        account: String,
    },
    Password {
        version: u32,
        envelope: crypto::KeyEnvelope,
    },
}

impl StorageProtection {
    fn mode(&self) -> ProtectionMode {
        match self {
            Self::Local { .. } => ProtectionMode::Local,
            Self::Keychain { .. } => ProtectionMode::Keychain,
            Self::Password { .. } => ProtectionMode::Password,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DirectoryLocator {
    directory: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_directory: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirectoryInfo {
    directory: String,
    default_directory: String,
    protection: ProtectionMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    legacy_directory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<String>,
}
// Only legacy master-key import/recovery accesses this pre-rename service.
const LEGACY_MASTER_SERVICE: &str = "app.termato.desktop";
const KEY_ACCOUNT: &str = "workspace-encryption-key-v1";

fn checked_string(value: &str, field: &str, max: usize, required: bool) -> Result<(), String> {
    if value.len() > max || value.contains('\0') || (required && value.trim().is_empty()) {
        return Err(format!("{field} 不能为空、包含 NUL 或超过 {max} 字节。"));
    }
    Ok(())
}

fn validate_connection_times(
    created_at: Option<u64>,
    last_used_at: Option<u64>,
) -> Result<(), String> {
    if created_at
        .into_iter()
        .chain(last_used_at)
        .any(|time| time > 8_640_000_000_000_000)
    {
        return Err("连接时间戳超出支持范围。".into());
    }
    Ok(())
}

pub fn validate_local_terminal(terminal: &LocalTerminal) -> Result<(), String> {
    validate_connection_times(terminal.created_at, terminal.last_used_at)?;
    if let Some(theme) = &terminal.theme {
        theme.validate()?;
    }
    checked_string(&terminal.id, "id", 128, true)?;
    checked_string(&terminal.name, "本地终端名称", 160, true)?;
    checked_string(&terminal.group, "本地终端分组", 160, false)?;
    checked_string(&terminal.working_directory, "工作目录", 4096, false)?;
    if terminal.working_directory.chars().any(char::is_control) {
        return Err("工作目录不能包含控制字符。".into());
    }
    checked_string(&terminal.startup_command, "启动命令", 65536, false)
}

pub fn validate_serial_connection(connection: &SerialConnection) -> Result<(), String> {
    validate_connection_times(connection.created_at, connection.last_used_at)?;
    if let Some(theme) = &connection.theme {
        theme.validate()?;
    }
    checked_string(&connection.id, "id", 128, true)?;
    checked_string(&connection.name, "串口连接名称", 160, true)?;
    checked_string(&connection.group, "串口连接分组", 160, false)?;
    checked_string(&connection.port, "串口设备", 4096, true)?;
    if connection.port.chars().any(char::is_control) {
        return Err("串口设备不能包含控制字符。".into());
    }
    if connection.baud_rate == 0 {
        return Err("串口波特率必须大于 0。".into());
    }
    if !matches!(connection.data_bits, 5..=8) {
        return Err("串口数据位需要为 5、6、7 或 8。".into());
    }
    if !matches!(connection.stop_bits, 1 | 2) {
        return Err("串口停止位需要为 1 或 2。".into());
    }
    Ok(())
}

impl SessionRestore {
    fn validate(&self) -> Result<(), String> {
        if self.sessions.len() > MAX_RESTORED_SESSIONS || self.groups.len() > self.sessions.len() {
            return Err(format!("最多可恢复 {MAX_RESTORED_SESSIONS} 个会话。"));
        }
        let mut unused = HashSet::new();
        for session in &self.sessions {
            checked_string(&session.key, "会话标识", 128, true)?;
            checked_string(&session.title, "会话名称", MAX_SESSION_TITLE_BYTES, true)?;
            if !unused.insert(session.key.as_str()) {
                return Err("待恢复会话包含重复标识。".into());
            }
            match &session.request {
                SessionRestoreRequest::Ssh { host } => {
                    validate_restored_host(host, HostProtocol::Ssh)?
                }
                SessionRestoreRequest::Telnet { host } => {
                    validate_restored_host(host, HostProtocol::Telnet)?
                }
                SessionRestoreRequest::Vnc { host } => {
                    validate_restored_host(host, HostProtocol::Vnc)?
                }
                SessionRestoreRequest::Local {
                    profile: Some(profile),
                } => {
                    validate_local_terminal(profile)?;
                }
                SessionRestoreRequest::Local { profile: None } => {}
                SessionRestoreRequest::Serial { profile } => validate_serial_connection(profile)?,
            }
        }

        let mut group_ids = HashSet::new();
        let mut split_ids = HashSet::new();
        for group in &self.groups {
            checked_string(&group.id, "会话组标识", 128, true)?;
            if !group_ids.insert(group.id.as_str()) {
                return Err("待恢复会话包含重复分组标识。".into());
            }
            let focused =
                group
                    .root
                    .validate(&mut unused, &mut split_ids, &group.focused_key, 0)?;
            if !focused {
                return Err("待恢复会话组的活动面板不存在。".into());
            }
        }
        if !unused.is_empty() {
            return Err("待恢复会话缺少对应的面板。".into());
        }
        Ok(())
    }
}

impl SessionRestoreNode {
    fn validate<'a>(
        &'a self,
        unused: &mut HashSet<&str>,
        split_ids: &mut HashSet<&'a str>,
        focused: &str,
        depth: usize,
    ) -> Result<bool, String> {
        if depth > 16 {
            return Err("分屏层级不能超过 16 层。".into());
        }
        match self {
            Self::Leaf { session_key } => {
                if !unused.remove(session_key.as_str()) {
                    return Err("待恢复面板引用了不存在或重复的会话。".into());
                }
                Ok(session_key == focused)
            }
            Self::Split {
                id,
                ratio,
                first,
                second,
                ..
            } => {
                checked_string(id, "分隔条标识", 128, true)?;
                if !split_ids.insert(id.as_str()) {
                    return Err("待恢复会话包含重复分隔条标识。".into());
                }
                if !(0.15..=0.85).contains(ratio) {
                    return Err("分屏比例需要在 0.15–0.85 之间。".into());
                }
                let first_focused = first.validate(unused, split_ids, focused, depth + 1)?;
                let second_focused = second.validate(unused, split_ids, focused, depth + 1)?;
                Ok(first_focused || second_focused)
            }
        }
    }
}

fn validate_saved_workspace(saved: &SavedWorkspace) -> Result<(), String> {
    fn visit(node: &SavedWorkspaceNode, depth: usize, leaves: &mut usize) -> Result<(), String> {
        if depth > 16 {
            return Err("分屏工作区最多嵌套 16 层。".into());
        }
        match node {
            SavedWorkspaceNode::Leaf {
                profile_id, title, ..
            } => {
                checked_string(profile_id, "分屏连接引用", 128, true)?;
                checked_string(title, "分屏会话名称", 160, true)?;
                *leaves += 1;
                if *leaves > 32 {
                    return Err("分屏工作区需要包含 2–32 个面板。".into());
                }
            }
            SavedWorkspaceNode::Split {
                ratio,
                first,
                second,
                ..
            } => {
                if !ratio.is_finite() || !(0.15..=0.85).contains(ratio) {
                    return Err("分屏比例需要在 0.15–0.85 之间。".into());
                }
                visit(first, depth + 1, leaves)?;
                visit(second, depth + 1, leaves)?;
            }
        }
        Ok(())
    }
    checked_string(&saved.id, "id", 128, true)?;
    checked_string(&saved.name, "分屏工作区名称", 160, true)?;
    checked_string(&saved.group, "分屏工作区分组", 160, false)?;
    validate_connection_times(saved.created_at, saved.last_used_at)?;
    let mut leaves = 0;
    visit(&saved.root, 0, &mut leaves)?;
    if leaves < 2 {
        return Err("分屏工作区需要包含 2–32 个面板。".into());
    }
    if saved.focused_index >= leaves {
        return Err("分屏工作区的活动面板不存在。".into());
    }
    // References may outlive a removed profile; opening checks all targets before starting any.
    Ok(())
}

pub(crate) fn validate_health_scan_checks(checks: &HealthScanChecks) -> Result<(), String> {
    for threshold in [&checks.cpu, &checks.memory].into_iter().flatten() {
        if !threshold.warning.is_finite()
            || !threshold.critical.is_finite()
            || !(0.0..=100.0).contains(&threshold.warning)
            || !(0.0..=100.0).contains(&threshold.critical)
            || threshold.warning > threshold.critical
        {
            return Err("CPU 和内存阈值需要为 0–100，严重阈值不能低于预警阈值。".into());
        }
    }
    if let Some(disk) = &checks.disk {
        if !disk.warning.is_finite()
            || !disk.critical.is_finite()
            || !(0.0..=100.0).contains(&disk.warning)
            || !(0.0..=100.0).contains(&disk.critical)
            || disk.critical > disk.warning
            || disk.mounts.len() > 256
        {
            return Err(
                "磁盘可用率阈值需要为 0–100，严重阈值不能高于预警阈值；最多指定 256 个挂载点。"
                    .into(),
            );
        }
        let mut mounts = HashSet::new();
        for mount in &disk.mounts {
            checked_string(mount, "挂载点", 4096, true)?;
            if !mount.starts_with('/')
                || mount.chars().any(char::is_control)
                || !mounts.insert(mount)
            {
                return Err("挂载点需要唯一的绝对路径，不能包含控制字符。".into());
            }
        }
    }
    if let Some(docker) = &checks.docker {
        if docker.restart_warning == 0
            || docker.restart_window_seconds == 0
            || docker.restart_window_seconds > 86400
            || docker.required.len() > 1000
            || docker.ignored.len() > 1000
        {
            return Err(
                "Docker 重启阈值需要大于零、观察窗口需要为 1–86400 秒，每份容器名单最多 1000 项。"
                    .into(),
            );
        }
        for names in [&docker.required, &docker.ignored] {
            let mut unique = HashSet::new();
            for name in names {
                checked_string(name, "容器名称", 256, true)?;
                if name.starts_with('-')
                    || name.chars().any(char::is_control)
                    || !unique.insert(name)
                {
                    return Err("容器名称不能重复、以连字符开头或包含控制字符。".into());
                }
            }
        }
        if docker
            .required
            .iter()
            .any(|name| docker.ignored.contains(name))
        {
            return Err("同一容器不能同时要求运行并被忽略。".into());
        }
    }
    if let Some(nginx) = &checks.nginx {
        checked_string(&nginx.name, "Nginx 服务或容器名称", 256, true)?;
        checked_string(&nginx.url, "HTTP 检查地址", 4096, false)?;
        if nginx.name.starts_with('-')
            || nginx.name.chars().any(char::is_control)
            || !(100..=599).contains(&nginx.expected_status)
        {
            return Err(
                "Nginx 名称不能以连字符开头或包含控制字符，HTTP 状态码需要为 100–599。".into(),
            );
        }
        if !nginx.url.is_empty() {
            let url = url::Url::parse(&nginx.url).map_err(|_| "HTTP 检查地址无效。")?;
            if !matches!(url.scheme(), "http" | "https")
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
                || nginx.url.chars().any(char::is_control)
            {
                return Err(
                    "HTTP 检查地址需要完整 HTTP(S) URL，不能包含用户名、密码、片段或控制字符。"
                        .into(),
                );
            }
        }
    }
    if checks.ports.len() > 256
        || checks.ports.contains(&0)
        || checks.ports.iter().collect::<HashSet<_>>().len() != checks.ports.len()
    {
        return Err("监听端口需要为不重复的 1–65535 整数，最多 256 项。".into());
    }
    if checks.cpu.is_none()
        && checks.memory.is_none()
        && checks.disk.is_none()
        && checks.docker.is_none()
        && checks.nginx.is_none()
        && checks.ports.is_empty()
    {
        return Err("请至少选择一项健康检查。".into());
    }
    Ok(())
}

pub(crate) fn validate_health_scan_task(task: &HealthScanTask) -> Result<(), String> {
    checked_string(&task.id, "扫描任务 id", 128, true)?;
    checked_string(&task.name, "扫描任务名称", 160, true)?;
    if task.name.chars().any(char::is_control)
        || task.host_ids.is_empty()
        || task.host_ids.len() > 1000
    {
        return Err("扫描任务需要 1–1000 台主机，名称不能包含控制字符。".into());
    }
    let mut hosts = HashSet::new();
    for id in &task.host_ids {
        checked_string(id, "扫描主机 id", 128, true)?;
        if !hosts.insert(id.as_str()) {
            return Err("扫描任务包含重复主机。".into());
        }
    }
    validate_health_scan_checks(&task.checks)?;
    let mut overridden = HashSet::new();
    for item in &task.overrides {
        if !hosts.contains(item.host_id.as_str()) || !overridden.insert(&item.host_id) {
            return Err("单机检查配置需要引用本任务的唯一主机。".into());
        }
        validate_health_scan_checks(&item.checks)?;
    }
    Ok(())
}

fn validate_restored_host(host: &Host, protocol: HostProtocol) -> Result<(), String> {
    if host.protocol != protocol {
        return Err("恢复会话的协议与主机配置不符。".into());
    }
    checked_string(&host.id, "id", 128, true)?;
    validate_stored_host(host, MAX_SESSION_TITLE_BYTES)
}

fn validate_stored_host(host: &Host, name_limit: usize) -> Result<(), String> {
    host.validate_jumpserver_mode()?;
    host.validate_startup_command()?;
    host.validate_idle_timeout()?;
    validate_connection_times(host.created_at, host.last_used_at)?;
    if let Some(theme) = &host.theme {
        theme.validate()?;
    }
    checked_string(&host.name, "连接名称", name_limit, true)?;
    checked_string(&host.hostname, "主机地址", 253, true)?;
    let ssh = host.protocol.is_ssh();
    checked_string(&host.username, "用户名", 256, ssh)?;
    if !ssh {
        crate::terminal::validate_hostname(&host.hostname)?;
        if host.credential_id.is_some()
            || host.jumpserver.is_some()
            || !host.identity_file.is_empty()
            || !host.proxy_jump.is_empty()
        {
            return Err("Telnet 和 VNC 主机不能使用 SSH 凭据、私钥或跳板机。".into());
        }
    }
    if let Some(target) = &host.jumpserver {
        target.connection_username(&host.username)?;
    }
    checked_string(&host.group, "分组", 160, false)?;
    checked_string(&host.identity_file, "私钥路径", 4096, false)?;
    if host.identity_file.chars().any(char::is_control)
        || (host.identity_file.trim_start().starts_with("-----BEGIN ")
            && host.identity_file.contains("PRIVATE KEY-----"))
    {
        return Err("私钥路径只能填写文件路径，不能包含控制字符或私钥内容。".into());
    }
    if let Some(id) = &host.credential_id {
        if id.is_empty()
            || id.len() > 128
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        {
            return Err("凭据引用 id 需要 1–128 个字母、数字、点、下划线或连字符。".into());
        }
    }
    checked_string(&host.proxy_jump, "跳板机", 1024, false)?;
    checked_string(&host.note, "备注", 16384, false)?;
    if host.port == 0 {
        return Err("连接端口必须大于 0。".into());
    }
    if host.tags.len() > 32 {
        return Err("每个连接最多 32 个标签。".into());
    }
    for tag in &host.tags {
        checked_string(tag, "标签", 64, true)?;
    }
    Ok(())
}

pub fn validate_workspace(workspace: &Workspace) -> Result<(), String> {
    if workspace.version != 1 {
        return Err("不支持的工作区版本。".into());
    }
    if workspace.hosts.len() > 10000
        || workspace.groups.len() > 10000
        || workspace.local_terminals.len() > 10000
        || workspace.serial_connections.len() > 10000
        || workspace.saved_workspaces.len() > 10000
        || workspace.health_scans.len() > 10000
        || workspace.snippets.len() > 10000
        || workspace.tunnels.len() > 2000
    {
        return Err("工作区条目数量超过限制。".into());
    }
    let mut group_names = HashSet::new();
    for group in &workspace.groups {
        checked_string(&group.name, "分组名称", 160, true)?;
        if group.name.chars().any(char::is_control) {
            return Err("分组名称不能包含控制字符。".into());
        }
        if !group_names.insert(&group.name) {
            return Err("工作区包含重复分组名称。".into());
        }
        if let Some(color) = &group.color {
            if color.len() != 7
                || !color.starts_with('#')
                || !color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
            {
                return Err("分组颜色需要使用 #RRGGBB 格式。".into());
            }
        }
    }
    let mut ids = HashSet::new();
    let mut register = |id: &str| -> Result<(), String> {
        checked_string(id, "id", 128, true)?;
        if !ids.insert(id.to_owned()) {
            return Err("工作区包含重复 id。".into());
        }
        Ok(())
    };
    for terminal in &workspace.local_terminals {
        validate_local_terminal(terminal)?;
        register(&terminal.id)?;
    }
    for connection in &workspace.serial_connections {
        validate_serial_connection(connection)?;
        register(&connection.id)?;
    }
    for saved in &workspace.saved_workspaces {
        validate_saved_workspace(saved)?;
        register(&saved.id)?;
    }
    for task in &workspace.health_scans {
        validate_health_scan_task(task)?;
        register(&task.id)?;
    }
    for host in &workspace.hosts {
        register(&host.id)?;
        validate_stored_host(host, 160)?;
    }
    for snippet in &workspace.snippets {
        register(&snippet.id)?;
        checked_string(&snippet.name, "片段名称", 160, true)?;
        checked_string(&snippet.command, "片段命令", 65536, true)?;
        checked_string(&snippet.group, "片段分组", 160, false)?;
        if let Some(icon) = &snippet.icon {
            if icon.is_empty()
                || icon.len() > 64
                || icon.chars().any(|character| {
                    character.is_control() || matches!(character, '\u{2028}' | '\u{2029}')
                })
            {
                return Err("片段图标不能为空、超过 64 字节或包含控制字符、换行。".into());
            }
        }
        if let Some(host_ids) = &snippet.host_ids {
            if host_ids.len() > 10000 {
                return Err("每个命令片段最多绑定 10000 台主机。".into());
            }
            let mut referenced = HashSet::new();
            for id in host_ids {
                checked_string(id, "片段主机引用", 128, true)?;
                if id.chars().any(char::is_control) {
                    return Err("片段主机引用不能包含控制字符。".into());
                }
                if !referenced.insert(id) {
                    return Err("命令片段包含重复的主机引用。".into());
                }
            }
        }
    }
    for tunnel in &workspace.tunnels {
        register(&tunnel.id)?;
        checked_string(&tunnel.name, "隧道名称", 160, true)?;
        let host = workspace
            .hosts
            .iter()
            .find(|host| host.id == tunnel.host_id)
            .ok_or_else(|| format!("隧道 {} 引用了不存在的连接。", tunnel.name))?;
        if !host.protocol.is_ssh() {
            return Err(format!("隧道 {} 必须引用 SSH 主机。", tunnel.name));
        }
        if tunnel.listen_port == 0 {
            return Err("隧道监听端口必须大于 0。".into());
        }
        checked_string(
            &tunnel.destination_host,
            "隧道目标",
            253,
            tunnel.kind != TunnelKind::Dynamic,
        )?;
        if tunnel.kind != TunnelKind::Dynamic && tunnel.destination_port == 0 {
            return Err("隧道目标端口必须大于 0。".into());
        }
    }
    if serde_json::to_vec(workspace)
        .map_err(|e| e.to_string())?
        .len()
        > crypto::MAX_WORKSPACE_BYTES
    {
        return Err("工作区超过 8 MiB 限制。".into());
    }
    Ok(())
}

pub fn workspace_bytes(workspace: &Workspace) -> Result<Zeroizing<Vec<u8>>, String> {
    validate_workspace(workspace)?;
    serde_json::to_vec(workspace)
        .map(Zeroizing::new)
        .map_err(|e| e.to_string())
}

pub fn workspace_from_bytes(bytes: &[u8]) -> Result<Workspace, String> {
    if bytes.len() > crypto::MAX_WORKSPACE_BYTES {
        return Err("工作区超过 8 MiB 限制。".into());
    }
    let workspace: Workspace =
        serde_json::from_slice(bytes).map_err(|e| format!("工作区格式错误：{e}"))?;
    validate_workspace(&workspace)?;
    Ok(workspace)
}

fn ensure_directory(path: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|error| format!("无法建立数据目录：{error}"))
}

fn read_locator(default_directory: &Path) -> Result<Option<DirectoryLocator>, String> {
    let locator = default_directory.join(LOCATOR);
    if !file_present(&locator)? {
        return Ok(None);
    }
    if !fs::symlink_metadata(&locator)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_file()
    {
        return Err("数据目录设置必须是普通文件，不能是符号链接。".into());
    }
    let locator: DirectoryLocator = serde_json::from_slice(&read_limited(&locator, 16384)?)
        .map_err(|error| format!("数据目录设置无效：{error}"))?;
    if !locator.directory.is_absolute()
        || locator
            .legacy_directory
            .as_ref()
            .is_some_and(|directory| !directory.is_absolute())
    {
        return Err("保存的数据目录必须是绝对路径。".into());
    }
    Ok(Some(locator))
}

pub(crate) fn validate_identity_locator(default_directory: &Path) -> Result<(), String> {
    let _state = STORAGE_LOCK.lock().map_err(|_| "工作区锁不可用。")?;
    read_locator(default_directory).map(|_| ())
}

pub(crate) fn migrate_identity_locator(
    default_directory: &Path,
    legacy_root: &Path,
    current_root: &Path,
) -> Result<(), String> {
    let _state = STORAGE_LOCK.lock().map_err(|_| "工作区锁不可用。")?;
    let Some(mut locator) = read_locator(default_directory)? else {
        return Ok(());
    };
    let original = locator.clone();
    // Windows locators may use verbatim canonical paths. Resolve only managed parents;
    // custom destinations can be offline and must retain their original path bytes.
    let resolved_legacy =
        crate::device_keys::resolved_path(legacy_root.parent().ok_or("旧应用目录没有父路径。")?)?
            .join(legacy_root.file_name().ok_or("旧应用目录没有名称。")?);
    let resolved_current =
        crate::device_keys::resolved_path(current_root.parent().ok_or("新应用目录没有父路径。")?)?
            .join(current_root.file_name().ok_or("新应用目录没有名称。")?);
    for directory in
        std::iter::once(&mut locator.directory).chain(locator.legacy_directory.iter_mut())
    {
        if let Ok(relative) = directory.strip_prefix(legacy_root) {
            *directory = if relative.as_os_str().is_empty() {
                current_root.to_path_buf()
            } else {
                current_root.join(relative)
            };
        } else if let Ok(relative) = directory.strip_prefix(&resolved_legacy) {
            *directory = if relative.as_os_str().is_empty() {
                resolved_current.clone()
            } else {
                resolved_current.join(relative)
            };
        }
    }
    if locator == original {
        return Ok(());
    }
    if read_locator(default_directory)?.as_ref() != Some(&original) {
        return Err("迁移期间数据目录设置已更改，未覆盖现有设置。".into());
    }
    atomic_write(
        &default_directory.join(LOCATOR),
        &serde_json::to_vec(&locator).map_err(|error| error.to_string())?,
    )
}

fn stored_directory(default_directory: &Path) -> Result<PathBuf, String> {
    Ok(match read_locator(default_directory)? {
        Some(locator) => locator.directory,
        None => default_directory.to_path_buf(),
    })
}

fn pending_legacy_directory(default: &Path) -> Result<Option<PathBuf>, String> {
    Ok(read_locator(default)?.and_then(|locator| locator.legacy_directory))
}

fn prepare_storage_files(directory: &Path) -> Result<Option<String>, String> {
    let warning = crate::storage_transaction::recover(directory)?;
    if let Some(warning) = &warning {
        for name in crate::storage_files::LEGACY_ALL {
            if file_present(&directory.join(name))? {
                return Err(format!("{warning}；旧文件名迁移将在事务清理完成后继续。"));
            }
        }
    }
    crate::storage_files::migrate(directory)?;
    Ok(warning)
}

fn require_default_profile(app: &tauri::AppHandle) -> Result<(), String> {
    if crate::profiles::storage_directory(app)?.is_some() {
        return Err("用户空间固定使用独立数据目录和密码保护。".into());
    }
    Ok(())
}

fn reject_profile_directory(profile_root: &Path, directory: &Path) -> Result<(), String> {
    let root = crate::device_keys::resolved_path(profile_root)?;
    if crate::device_keys::resolved_path(directory)?.starts_with(root) {
        return Err("请通过用户空间切换入口打开该目录。".into());
    }
    Ok(())
}

fn select_storage_directory(
    app: &tauri::AppHandle,
    default: &Path,
    state: &mut StorageState,
) -> Result<bool, String> {
    if let Some(directory) = crate::profiles::storage_directory(app)? {
        if state
            .directory
            .as_ref()
            .is_some_and(|current| current != &directory)
        {
            return Err("当前进程的数据目录与用户空间不匹配。".into());
        }
        state.directory.get_or_insert(directory);
        return Ok(true);
    }
    let profile_root = crate::profiles::root(app)?;
    if let Some(directory) = &state.directory {
        reject_profile_directory(&profile_root, directory)?;
    } else {
        let directory = stored_directory(default)?;
        reject_profile_directory(&profile_root, &directory)?;
        validate_data_destination(default, &crate::device_keys::directory(app)?, &directory)?;
        state.directory = Some(directory);
    }
    Ok(false)
}

pub(crate) fn with_storage<T>(
    app: &tauri::AppHandle,
    operation: impl FnOnce(&Path, &mut Option<Zeroizing<[u8; 32]>>) -> Result<T, String>,
) -> Result<T, String> {
    let mut state = STORAGE_LOCK.lock().map_err(|_| "工作区锁不可用。")?;
    let default = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    let named = select_storage_directory(app, &default, &mut state)?;
    let StorageState { directory, key } = &mut *state;
    let directory = directory.as_ref().unwrap();
    if directory != &default && !directory.is_dir() {
        return Err("自定义数据目录不存在或不可用；请重新连接该目录，原设置未改变。".into());
    }
    if let Some(warning) = prepare_storage_files(directory)? {
        return Err(warning);
    }
    let protection = read_protection(directory)?;
    if named && !matches!(protection, Some(StorageProtection::Password { .. })) {
        return Err("用户空间的密码保护设置缺失或无效。".into());
    }
    operation(directory, key)
}

pub(crate) fn with_unlocked_storage<T>(
    app: &tauri::AppHandle,
    operation: impl FnOnce(&Path, &[u8; 32]) -> Result<T, String>,
) -> Result<T, String> {
    with_storage(app, |directory, cached_key| {
        require_configured_for_save(directory, cached_key)?;
        let key = cached_key.as_ref().unwrap();
        operation(directory, key)
    })
}

pub(crate) fn authorize_session_start(
    app: &tauri::AppHandle,
    expected_directory: Option<&Path>,
) -> Result<(), String> {
    let Some(expected_directory) = expected_directory else {
        return crate::profiles::require_unlocked(app);
    };
    with_unlocked_storage(app, |directory, _| {
        if directory != expected_directory {
            return Err("数据目录已切换，请从当前主机列表重新连接。".into());
        }
        Ok(())
    })
}

pub(crate) fn local_runtime_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let default = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    ensure_directory(&default)?;
    Ok(default)
}

fn file_present(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

fn has_encrypted_data(directory: &Path) -> Result<bool, String> {
    for name in DATA_FILES
        .into_iter()
        .chain(crate::storage_files::LEGACY_ALL)
    {
        if file_present(&directory.join(name))? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn has_local_data(directory: &Path) -> Result<bool, String> {
    Ok(has_encrypted_data(directory)?
        || file_present(&directory.join("vault.json"))?
        || file_present(&directory.join(PROTECTION_FILE))?
        || file_present(&directory.join(PROTECTION_REQUIRED))?)
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "文件路径没有父目录。".to_string())?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|e| format!("无法建立临时文件：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    temporary
        .write_all(bytes)
        .map_err(|e| format!("无法写入文件：{e}"))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|e| format!("无法同步文件：{e}"))?;
    temporary
        .persist(path)
        .map_err(|e| format!("无法保存文件：{}", e.error))?;
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|file| file.sync_all())
        .map_err(|e| format!("无法同步目录：{e}"))?;
    Ok(())
}

pub(crate) fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| format!("无法读取文件：{e}"))?;
    read_limited_handle(file, limit)
}

fn read_limited_handle(file: fs::File, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("文件超过大小限制。".into());
    }
    Ok(bytes)
}

pub(crate) fn validate_health_scan_history_bytes(
    plaintext: &[u8],
) -> Result<Vec<HealthScanRun>, String> {
    if plaintext.len() > crypto::MAX_WORKSPACE_BYTES {
        return Err("健康扫描历史超过 8 MiB 限制。".into());
    }
    let runs: Vec<HealthScanRun> = serde_json::from_slice(plaintext)
        .map_err(|error| format!("健康扫描历史格式错误：{error}"))?;
    if runs.len() > 100 {
        return Err("健康扫描历史超过 100 次限制。".into());
    }
    let mut ids = HashSet::new();
    for run in &runs {
        run.validate()?;
        if run.status == HealthRunStatus::Running || !ids.insert(&run.id) {
            return Err("健康扫描历史包含未结束或重复的扫描。".into());
        }
    }
    Ok(runs)
}

pub(crate) fn read_health_scan_history(
    directory: &Path,
    key: &[u8; 32],
) -> Result<Vec<HealthScanRun>, String> {
    let path = directory.join(HEALTH_SCAN_HISTORY_FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Err("健康扫描历史必须是普通数据文件，不能是符号链接。".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    }
    let encrypted = read_limited(&path, crypto::MAX_ARCHIVE_BYTES)?;
    validate_health_scan_history_bytes(&crypto::open_local(&encrypted, key)?)
}

pub(crate) fn write_health_scan_history(
    directory: &Path,
    key: &[u8; 32],
    runs: &[HealthScanRun],
) -> Result<(), String> {
    struct JsonByteCount(usize);
    impl Write for JsonByteCount {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // Callers supply oldest-first snapshots; both limits retain the same latest suffix.
    let mut keep_from = runs.len().saturating_sub(100);
    let mut lengths = Vec::with_capacity(runs.len() - keep_from);
    let mut bytes = 2;
    let mut ids = HashSet::new();
    for (index, run) in runs.iter().enumerate() {
        run.validate()?;
        if run.status == HealthRunStatus::Running || !ids.insert(&run.id) {
            return Err("健康扫描历史包含未结束或重复的扫描。".into());
        }
        if index >= keep_from {
            let mut count = JsonByteCount(0);
            serde_json::to_writer(&mut count, run).map_err(|error| error.to_string())?;
            lengths.push(count.0);
            bytes += count.0;
        }
    }
    bytes += lengths.len().saturating_sub(1);
    if lengths
        .last()
        .is_some_and(|length| length + 2 > crypto::MAX_WORKSPACE_BYTES)
    {
        return Err("最新单轮健康扫描结果超过 8 MiB，原历史未修改。".into());
    }
    for length in lengths {
        if bytes <= crypto::MAX_WORKSPACE_BYTES {
            break;
        }
        bytes -= length + 1;
        keep_from += 1;
    }
    let plaintext =
        Zeroizing::new(serde_json::to_vec(&runs[keep_from..]).map_err(|error| error.to_string())?);
    let path = directory.join(HEALTH_SCAN_HISTORY_FILE);
    if file_present(&path)?
        && !fs::symlink_metadata(&path)
            .map_err(|error| error.to_string())?
            .file_type()
            .is_file()
    {
        return Err("健康扫描历史必须是普通数据文件，不能是符号链接。".into());
    }
    atomic_write(&path, &crypto::seal_local(&plaintext, key)?)
}

fn keychain_key(account: &str, create: bool) -> Result<Zeroizing<[u8; 32]>, String> {
    let entry = keyring::Entry::new(LEGACY_MASTER_SERVICE, account)
        .map_err(|e| format!("无法访问系统凭据库：{e}"))?;
    match entry.get_secret() {
        Ok(secret) => {
            let secret = Zeroizing::new(secret);
            let mut key = Zeroizing::new([0_u8; 32]);
            if secret.len() != key.len() {
                return Err("系统凭据库中的工作区密钥长度无效。".into());
            }
            key.copy_from_slice(&secret);
            Ok(key)
        }
        Err(keyring::Error::NoEntry) if create => {
            let key = crypto::random_key();
            entry
                .set_secret(key.as_ref())
                .map_err(|e| format!("无法在系统凭据库存储密钥：{e}"))?;
            Ok(key)
        }
        Err(keyring::Error::NoEntry) => {
            Err("工作区存在，但系统凭据库中的解密密钥缺失。请恢复该凭据；原文件不会被覆盖。".into())
        }
        Err(e) => Err(format!("无法解锁系统凭据库：{e}。当前数据目录仍保持锁定。")),
    }
}

fn parse_protection(bytes: &[u8]) -> Result<StorageProtection, String> {
    let protection: StorageProtection =
        serde_json::from_slice(bytes).map_err(|_| "数据保护设置损坏或格式不受支持。")?;
    match &protection {
        StorageProtection::Local { version, id } => {
            if *version != 1
                || uuid::Uuid::parse_str(id)
                    .map(|value| value.to_string())
                    .as_deref()
                    != Ok(id.as_str())
            {
                return Err("本机数据保护的版本或密钥标识无效。".into());
            }
        }
        StorageProtection::Keychain { version, account } => {
            if *version != 1
                || !account.starts_with("storage-key-")
                || uuid::Uuid::parse_str(&account[12..]).is_err()
            {
                return Err("数据保护设置的版本或系统凭据标识无效。".into());
            }
        }
        StorageProtection::Password { version, .. } if *version != 1 => {
            return Err("不支持的主密码保护版本。".into());
        }
        StorageProtection::Password { .. } => {}
    }
    Ok(protection)
}

fn read_protection(directory: &Path) -> Result<Option<StorageProtection>, String> {
    let file = directory.join(PROTECTION_FILE);
    if !file_present(&file)? {
        if file_present(&directory.join(PROTECTION_REQUIRED))? {
            return Err(
                "数据保护设置文件缺失；请恢复原文件，不会改用系统凭据库或覆盖数据。".into(),
            );
        }
        return Ok(None);
    }
    let marker = directory.join(PROTECTION_REQUIRED);
    if !file_present(&marker)? {
        return Err("数据保护必需标记缺失；请恢复原文件，不会改用系统凭据库或覆盖数据。".into());
    }
    let metadata = fs::symlink_metadata(&marker).map_err(|error| error.to_string())?;
    if !metadata.file_type().is_file() || metadata.len() != 0 {
        return Err("数据保护标记必须是普通零字节文件。".into());
    }
    if !fs::symlink_metadata(&file)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_file()
    {
        return Err("数据保护设置必须是普通文件。".into());
    }
    parse_protection(&read_limited(&file, 16384)?).map(Some)
}

pub(crate) fn cloud_sync_app_password_envelope(
    directory: &Path,
) -> Result<crypto::KeyEnvelope, String> {
    match read_protection(directory)? {
        Some(StorageProtection::Password { envelope, .. }) => Ok(envelope),
        _ => Err("当前空间未设置应用主密码，请使用独立同步口令。".into()),
    }
}

fn unlock_profile_key(
    protection: Option<&StorageProtection>,
    password: Option<&str>,
) -> Result<Zeroizing<[u8; 32]>, String> {
    let Some(StorageProtection::Password { envelope, .. }) = protection else {
        return Err("用户空间的密码保护设置缺失或无效。".into());
    };
    crypto::open_profile_key(envelope, password.ok_or("请输入空间密码。")?)
}

fn current_protection(directory: &Path) -> Result<ProtectionMode, String> {
    match read_protection(directory)? {
        Some(protection) => Ok(protection.mode()),
        None if has_encrypted_data(directory)? || file_present(&directory.join("vault.json"))? => {
            Ok(ProtectionMode::Keychain)
        }
        None => Ok(ProtectionMode::Unconfigured),
    }
}

fn require_configured_for_save(
    directory: &Path,
    key: &Option<Zeroizing<[u8; 32]>>,
) -> Result<(), String> {
    if current_protection(directory)? == ProtectionMode::Unconfigured {
        return Err("请先在设置中选择系统凭据库或主密码保护，再保存本地数据。".into());
    }
    if key.is_none() {
        return Err("本地工作区尚未解锁，请先点击解锁。".into());
    }
    Ok(())
}

fn unlock_data_key(
    directory: &Path,
    device_keys: &Path,
    protection: Option<&StorageProtection>,
    password: Option<&str>,
    get_key: impl FnOnce(&str, bool) -> Result<Zeroizing<[u8; 32]>, String>,
) -> Result<Zeroizing<[u8; 32]>, String> {
    match protection {
        Some(StorageProtection::Local { id, .. }) => crate::device_keys::read(device_keys, id),
        Some(StorageProtection::Password { envelope, .. }) => {
            crypto::open_storage_key(envelope, password.ok_or("请输入本地数据主密码。")?)
        }
        Some(StorageProtection::Keychain { account, .. }) => get_key(account, false),
        None if current_protection(directory)? == ProtectionMode::Keychain => {
            get_key(KEY_ACCOUNT, !has_encrypted_data(directory)?)
        }
        None => Err("请先配置本地数据保护方式。".into()),
    }
}

fn store_keychain_key(account: &str, key: &[u8; 32]) -> Result<(), String> {
    keyring::Entry::new(LEGACY_MASTER_SERVICE, account)
        .map_err(|error| format!("无法访问系统凭据库：{error}"))?
        .set_secret(key)
        .map_err(|error| format!("无法在系统凭据库存储密钥：{error}"))
}

fn commit_protection(directory: &Path, bytes: &[u8]) -> Result<Option<String>, String> {
    let mut temporary =
        tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    temporary
        .write_all(bytes)
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    let marker = directory.join(PROTECTION_REQUIRED);
    let new_marker = !file_present(&marker)?;
    if new_marker {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let created = options.open(&marker).map_err(|error| error.to_string())?;
        if let Err(error) = created.sync_all().and_then(|_| sync_directory(directory)) {
            let cleanup = fs::remove_file(&marker);
            return Err(match cleanup {
                Ok(()) => error.to_string(),
                Err(cleanup) => format!("{error}；新保护标记无法清理：{cleanup}"),
            });
        }
    }
    if let Err(error) = temporary.persist(directory.join(PROTECTION_FILE)) {
        if new_marker {
            fs::remove_file(&marker)
                .map_err(|cleanup| format!("{}；新保护标记无法清理：{cleanup}", error.error))?;
        }
        return Err(format!("无法保存数据保护设置：{}", error.error));
    }
    Ok(sync_directory(directory)
        .err()
        .map(|error| format!("保护方式已更新，但目录同步失败：{error}")))
}

pub(crate) fn create_password_profile_storage(
    directory: &Path,
    key: &[u8; 32],
    password: &str,
) -> Result<(), String> {
    let metadata = fs::symlink_metadata(directory).map_err(|error| error.to_string())?;
    if !metadata.file_type().is_dir()
        || fs::read_dir(directory)
            .map_err(|error| error.to_string())?
            .next()
            .transpose()
            .map_err(|error| error.to_string())?
            .is_some()
    {
        return Err("用户空间的数据目录必须是新建的空文件夹。".into());
    }
    let protection = StorageProtection::Password {
        version: 1,
        envelope: crypto::seal_profile_key(key, password)?,
    };
    let bytes = serde_json::to_vec(&protection).map_err(|error| error.to_string())?;
    match commit_protection(directory, &bytes)? {
        Some(warning) => Err(warning),
        None => Ok(()),
    }
}

type DecryptedFile = (&'static str, Zeroizing<Vec<u8>>);

fn decrypted_local_files(directory: &Path, key: &[u8; 32]) -> Result<Vec<DecryptedFile>, String> {
    if file_present(&directory.join("vault.json"))? {
        return Err("请先解锁本地工作区，完成旧 Vault 配置的加密迁移。".into());
    }
    let mut files = Vec::new();
    for name in DATA_FILES {
        if !file_present(&directory.join(name))? {
            continue;
        }
        let bytes = regular_data_bytes(directory, name)?;
        let plaintext = crypto::open_local(&bytes, key)?;
        match name {
            WORKSPACE_FILE => {
                workspace_from_bytes(&plaintext)?;
            }
            CREDENTIALS_FILE => {
                crate::credentials::validate_credentials_bytes(&plaintext)?;
            }
            VAULT_FILE => {
                parse_vault_config(&plaintext)?;
            }
            PREFERENCES_FILE => {
                parse_preferences(&plaintext)?;
            }
            CONNECTION_LOGS_FILE => {
                crate::connection_logs::validate_bytes(&plaintext)?;
            }
            HEALTH_SCAN_HISTORY_FILE => {
                validate_health_scan_history_bytes(&plaintext)?;
            }
            _ => unreachable!(),
        }
        files.push((name, plaintext));
    }
    Ok(files)
}

fn require_empty_destination(directory: &Path) -> Result<(), String> {
    for name in DATA_FILES
        .into_iter()
        .chain(crate::storage_files::LEGACY_ALL)
        .chain(["vault.json", PROTECTION_FILE, PROTECTION_REQUIRED])
    {
        if file_present(&directory.join(name))? {
            return Err(format!("目标目录已存在 {name}，不会覆盖。"));
        }
    }
    require_no_storage_transaction(directory)
}

fn require_no_storage_transaction(directory: &Path) -> Result<(), String> {
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let name = entry.map_err(|error| error.to_string())?.file_name();
        let name = name.to_string_lossy();
        if name == crate::storage_transaction::JOURNAL
            || name == crate::storage_transaction::LEGACY_JOURNAL
            || name.starts_with(crate::storage_transaction::PREFIX)
            || name.starts_with(crate::storage_transaction::LEGACY_PREFIX)
        {
            return Err("目标目录包含未完成或保留的数据保护事务，不会覆盖或恢复该目录。".into());
        }
    }
    Ok(())
}

fn open_data_directory_at(
    target: &Path,
    default: &Path,
    state: &mut StorageState,
    commit: impl FnOnce(&Path, &[u8]) -> Result<Option<String>, String>,
) -> Result<DataDirectoryInfo, String> {
    if !target.is_absolute() {
        return Err("数据目录必须是绝对路径。".into());
    }
    let target = fs::canonicalize(target).map_err(|error| format!("目标目录不可用：{error}"))?;
    if !target.is_dir() {
        return Err("请选择文件夹作为数据目录。".into());
    }
    if state.directory.as_deref() == Some(&target) {
        return Err("该目录已是当前数据目录。".into());
    }
    require_no_storage_transaction(&target)?;
    for name in DATA_FILES
        .into_iter()
        .chain(crate::storage_files::LEGACY_ALL)
        .chain(["vault.json"])
    {
        let path = target.join(name);
        if file_present(&path)?
            && !fs::symlink_metadata(&path)
                .map_err(|error| error.to_string())?
                .file_type()
                .is_file()
        {
            return Err(format!("{name} 必须是普通数据文件，不能是符号链接。"));
        }
    }
    let mut info = directory_info(&target, default, None)?;
    let locator = serde_json::to_vec(&DirectoryLocator {
        directory: target.clone(),
        legacy_directory: pending_legacy_directory(default)?,
    })
    .map_err(|error| error.to_string())?;
    let log_warning = state.directory.as_ref().and_then(|directory| {
        crate::connection_logs::interrupt_directory(directory, state.key.as_deref())
    });
    if let Some(directory) = &state.directory {
        crate::health_scan::cancel_directory(directory)?;
        #[cfg(unix)]
        crate::jumpserver::invalidate_directory(directory)?;
    }
    info.warning = join_warnings(commit(default, &locator)?, log_warning);
    // Selecting a store does not authorize decrypting it or transferring the old store's key.
    state.directory = Some(target);
    state.key = None;
    Ok(info)
}

fn join_warnings(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first}；{second}")),
        (Some(warning), None) | (None, Some(warning)) => Some(warning),
        (None, None) => None,
    }
}

fn validate_data_destination(
    default: &Path,
    device_keys: &Path,
    data: &Path,
) -> Result<(), String> {
    crate::device_keys::validate_data_directory(device_keys, data)?;
    let data = crate::device_keys::resolved_path(data)?;
    for name in ["runtime-keys", "runtime-ssh"] {
        let runtime = crate::device_keys::resolved_path(&default.join(name))?;
        if data.starts_with(runtime) {
            return Err("应用的临时密钥目录不能作为业务数据目录。".into());
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn open_data_directory(
    app: tauri::AppHandle,
    directory: String,
) -> Result<DataDirectoryInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        require_default_profile(&app)?;
        let default = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let mut state = STORAGE_LOCK.lock().map_err(|_| "工作区锁不可用。")?;
        let profile_root = crate::profiles::root(&app)?;
        reject_profile_directory(&profile_root, Path::new(&directory))?;
        if let Some(current) = &state.directory {
            reject_profile_directory(&profile_root, current)?;
        }
        validate_data_destination(
            &default,
            &crate::device_keys::directory(&app)?,
            Path::new(&directory),
        )?;
        crate::mobile_transfer::invalidate_context()?;
        open_data_directory_at(Path::new(&directory), &default, &mut state, commit_locator)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[expect(
    clippy::too_many_arguments,
    reason = "Data and device-key roots are separate; keep filesystem and provider test seams explicit."
)]
fn configure_storage_at(
    current: &Path,
    target: &Path,
    default: &Path,
    device_keys: &Path,
    cached_key: &mut Option<Zeroizing<[u8; 32]>>,
    mode: ProtectionMode,
    password: Option<&str>,
    mut save_key: impl FnMut(&str, &[u8; 32]) -> Result<(), String>,
) -> Result<DataDirectoryInfo, String> {
    if mode == ProtectionMode::Unconfigured {
        return Err("请选择系统凭据库或主密码保护。".into());
    }
    if !target.is_absolute() {
        return Err("数据目录必须是绝对路径。".into());
    }
    if target == default {
        ensure_directory(default)?;
    }
    let target = fs::canonicalize(target).map_err(|error| format!("目标目录不可用：{error}"))?;
    if !target.is_dir() {
        return Err("请选择文件夹作为数据目录。".into());
    }
    validate_data_destination(default, device_keys, &target)?;
    let current = if current.exists() {
        fs::canonicalize(current).map_err(|error| error.to_string())?
    } else if current == default {
        current.to_path_buf()
    } else {
        return Err("当前自定义目录不可用，不能用空目录替代原数据。".into());
    };
    validate_data_destination(default, device_keys, &current)?;
    if let Some(warning) = prepare_storage_files(&current)? {
        return Err(warning);
    }
    let old = read_protection(&current)?;
    let old_mode = current_protection(&current)?;
    let old_key = match cached_key.as_ref() {
        Some(key) => key.clone(),
        None if old_mode == ProtectionMode::Unconfigured => crypto::random_key(),
        None => return Err("更改保护方式前请先解锁本地数据。".into()),
    };
    let rotate = old_mode != ProtectionMode::Unconfigured
        && (old_mode != mode
            || (mode == ProtectionMode::Password
                && password.is_some_and(|password| !password.is_empty())));
    let key = if rotate {
        crypto::random_key()
    } else {
        old_key.clone()
    };
    let mut rekeyed_files = Vec::new();
    if current != target {
        require_empty_destination(&target)?;
    } else {
        let files = decrypted_local_files(&current, &old_key)?;
        if rotate {
            for (name, plaintext) in files {
                rekeyed_files.push((name, crypto::seal_local(&plaintext, &key)?));
            }
        }
    }
    let protection = match mode {
        ProtectionMode::Local => {
            if password.is_some_and(|password| !password.is_empty()) {
                return Err("自动本机加密不使用主密码。".into());
            }
            if let Some(StorageProtection::Local { .. }) = &old {
                old.as_ref().unwrap().clone()
            } else {
                StorageProtection::Local {
                    version: 1,
                    id: crate::device_keys::create(device_keys, &key)?,
                }
            }
        }
        ProtectionMode::Password => match (password, &old) {
            (None | Some(""), Some(StorageProtection::Password { .. })) => {
                old.as_ref().unwrap().clone()
            }
            (None | Some(""), _) => return Err("请设置至少 12 个 UTF-8 字节的主密码。".into()),
            (Some(password), _) => StorageProtection::Password {
                version: 1,
                envelope: crypto::seal_storage_key(&key, password)?,
            },
        },
        ProtectionMode::Keychain => {
            if password.is_some_and(|password| !password.is_empty()) {
                return Err("系统凭据库保护不使用主密码。".into());
            }
            if let Some(StorageProtection::Keychain { .. }) = &old {
                old.as_ref().unwrap().clone()
            } else {
                let account = format!("storage-key-{}", uuid::Uuid::new_v4());
                save_key(&account, &key)?;
                StorageProtection::Keychain {
                    version: 1,
                    account,
                }
            }
        }
        ProtectionMode::Unconfigured => unreachable!(),
    };
    let created_local_id = match (&protection, &old) {
        (StorageProtection::Local { .. }, Some(StorageProtection::Local { .. })) => None,
        (StorageProtection::Local { id, .. }, _) => Some(id.as_str()),
        _ => None,
    };
    let result = (|| {
        let bytes = serde_json::to_vec(&protection).map_err(|error| error.to_string())?;
        let info = if current == target {
            let mut info = directory_info(&target, default, None)?;
            info.warning = if !rekeyed_files.is_empty() {
                rekeyed_files.push((PROTECTION_FILE, bytes));
                rekeyed_files.push((PROTECTION_REQUIRED, Vec::new()));
                match crate::storage_transaction::commit(&target, &rekeyed_files) {
                    Ok(warning) => warning,
                    Err(error) => {
                        *cached_key = None;
                        return Err(format!("{error}；请重新解锁，以确认恢复后的保护方式。"));
                    }
                }
            } else {
                commit_protection(&target, &bytes)?
            };
            info.protection = protection.mode();
            info
        } else {
            migrate_directory_with_protection(
                &current,
                &target,
                default,
                Some(&old_key),
                Some(&bytes),
                if rotate { Some(&key) } else { None },
                commit_locator,
            )?
        };
        Ok(info)
    })();
    let info = match result {
        Ok(info) => info,
        Err(error) => {
            if let Some(id) = created_local_id {
                let mut unreferenced = true;
                for directory in [&current, &target] {
                    match (
                        file_present(&directory.join(crate::storage_transaction::JOURNAL))
                            .and_then(|current| {
                                file_present(
                                    &directory.join(crate::storage_transaction::LEGACY_JOURNAL),
                                )
                                .map(|legacy| current || legacy)
                            }),
                        read_protection(directory),
                    ) {
                        (Ok(false), Ok(Some(StorageProtection::Local { id: referenced, .. })))
                            if referenced != id => {}
                        (
                            Ok(false),
                            Ok(
                                Some(
                                    StorageProtection::Password { .. }
                                    | StorageProtection::Keychain { .. },
                                )
                                | None,
                            ),
                        ) => {}
                        _ => {
                            unreferenced = false;
                        }
                    }
                }
                if unreferenced {
                    crate::device_keys::remove(device_keys, id).map_err(|cleanup| {
                        format!("{error}；未提交的本机密钥无法清理：{cleanup}")
                    })?;
                }
            }
            return Err(error);
        }
    };
    *cached_key = Some(key);
    Ok(info)
}

#[tauri::command]
pub async fn configure_storage(
    app: tauri::AppHandle,
    directory: String,
    protection: ProtectionMode,
    password: Option<String>,
) -> Result<DataDirectoryInfo, String> {
    if protection == ProtectionMode::Keychain {
        return Err("系统钥匙串只用于选择凭据的保存位置，不能作为新的应用访问锁。".into());
    }
    let password = password.map(Zeroizing::new);
    tauri::async_runtime::spawn_blocking(move || {
        require_default_profile(&app)?;
        let default = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let mut state = STORAGE_LOCK.lock().map_err(|_| "工作区锁不可用。")?;
        select_storage_directory(&app, &default, &mut state)?;
        reject_profile_directory(&crate::profiles::root(&app)?, Path::new(&directory))?;
        let current = state.directory.as_ref().unwrap().clone();
        let device_keys = crate::device_keys::directory(&app)?;
        crate::mobile_transfer::invalidate_context()?;
        let info = configure_storage_at(
            &current,
            Path::new(&directory),
            &default,
            &device_keys,
            &mut state.key,
            protection,
            password.as_deref().map(String::as_str),
            store_keychain_key,
        )?;
        state.directory = Some(PathBuf::from(&info.directory));
        Ok(info)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
pub(crate) fn with_unlocked_key<T>(
    operation: impl FnOnce(&[u8; 32]) -> Result<T, String>,
) -> Result<T, String> {
    let state = STORAGE_LOCK.lock().map_err(|_| "工作区锁不可用。")?;
    let key = state
        .key
        .as_ref()
        .ok_or("本地工作区尚未解锁，请先点击解锁。")?;
    operation(key)
}

fn load_workspace_file(
    path: &Path,
    cached_key: &mut Option<Zeroizing<[u8; 32]>>,
    get_key: impl FnOnce(bool) -> Result<Zeroizing<[u8; 32]>, String>,
) -> Result<Workspace, String> {
    let directory = path.parent().ok_or("工作区路径没有父目录。")?;
    if !has_local_data(directory)? {
        return Ok(Workspace::default());
    }
    for name in DATA_FILES.into_iter().chain(["vault.json"]) {
        if matches!(
            name,
            CREDENTIALS_FILE | CONNECTION_LOGS_FILE | HEALTH_SCAN_HISTORY_FILE
        ) {
            continue;
        }
        let file = directory.join(name);
        if file_present(&file)?
            && !fs::symlink_metadata(&file)
                .map_err(|error| error.to_string())?
                .file_type()
                .is_file()
        {
            return Err(format!("{name} 必须是普通数据文件，不能是符号链接。"));
        }
    }
    let key = match cached_key.take() {
        Some(key) => key,
        None => get_key(has_encrypted_data(directory)?)?,
    };
    let mut key_verified = false;
    let workspace = if file_present(path)? {
        let encrypted = read_limited(path, crypto::MAX_ARCHIVE_BYTES)?;
        let workspace = workspace_from_bytes(&crypto::open_local(&encrypted, &key)?)?;
        key_verified = true;
        workspace
    } else {
        Workspace::default()
    };
    let preferences_path = directory.join(PREFERENCES_FILE);
    let preferences = if file_present(&preferences_path)? {
        let encrypted = read_limited(&preferences_path, MAX_PREFERENCES_FILE_BYTES)?;
        let preferences = parse_preferences(&crypto::open_local(&encrypted, &key)?)?;
        key_verified = true;
        preferences
    } else {
        UiPreferences::default()
    };
    if preferences.credential_storage.is_file() {
        let credentials_path = directory.join(CREDENTIALS_FILE);
        if file_present(&credentials_path)? {
            if !fs::symlink_metadata(&credentials_path)
                .map_err(|error| error.to_string())?
                .file_type()
                .is_file()
            {
                return Err("凭据数据必须是普通文件，不能是符号链接。".into());
            }
            let encrypted = read_limited(&credentials_path, crypto::MAX_ARCHIVE_BYTES)?;
            crate::credentials::validate_credentials_bytes(&crypto::open_local(&encrypted, &key)?)?;
            key_verified = true;
        }
    }
    if !key_verified && file_present(&directory.join(VAULT_FILE))? {
        read_encrypted_vault(directory, &key)?;
        key_verified = true;
    }
    if !key_verified && file_present(&directory.join(CONNECTION_LOGS_FILE))? {
        crate::connection_logs::read_file(directory, &key)?;
        key_verified = true;
    }
    if !key_verified {
        read_health_scan_history(directory, &key)?;
    }
    migrate_legacy_vault(directory, &key)?;

    *cached_key = Some(key);
    Ok(workspace)
}

fn save_workspace_file(
    path: &Path,
    workspace: &Workspace,
    cached_key: &mut Option<Zeroizing<[u8; 32]>>,
    get_key: impl FnOnce(bool) -> Result<Zeroizing<[u8; 32]>, String>,
) -> Result<(), String> {
    let plaintext = workspace_bytes(workspace)?;
    if let Some(key) = cached_key.as_ref() {
        return atomic_write(path, &crypto::seal_local(&plaintext, key)?);
    }
    if has_local_data(path.parent().ok_or("工作区路径没有父目录。")?)? {
        return Err("本地工作区尚未解锁，请先点击解锁；原文件不会被覆盖。".into());
    }
    let key = get_key(false)?;
    atomic_write(path, &crypto::seal_local(&plaintext, &key)?)?;
    *cached_key = Some(key);
    Ok(())
}

#[tauri::command]
pub async fn workspace_exists(app: tauri::AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_storage(&app, |directory, _| has_local_data(directory))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn bootstrap_storage_at(
    directory: &Path,
    default: &Path,
    device_keys: &Path,
    cached_key: &mut Option<Zeroizing<[u8; 32]>>,
) -> Result<DataDirectoryInfo, String> {
    *cached_key = None;
    if directory == default {
        ensure_directory(default)?;
    } else if !directory.is_dir() {
        return Err("自定义数据目录不存在或不可用，原设置未改变。".into());
    }
    let directory = fs::canonicalize(directory).map_err(|error| error.to_string())?;
    validate_data_destination(default, device_keys, &directory)?;
    let warning = prepare_storage_files(&directory)?;
    match current_protection(&directory)? {
        ProtectionMode::Unconfigured => {
            let mut info = configure_storage_at(
                &directory,
                &directory,
                default,
                device_keys,
                cached_key,
                ProtectionMode::Local,
                None,
                |_, _| Err("自动本机加密不能访问系统凭据库。".into()),
            )?;
            if warning.is_some() {
                info.warning = warning;
            }
            Ok(info)
        }
        ProtectionMode::Local => {
            let protection = read_protection(&directory)?.unwrap();
            let key = unlock_data_key(&directory, device_keys, Some(&protection), None, |_, _| {
                Err("自动本机加密不能访问系统凭据库。".into())
            })?;
            let mut validated_key = Some(key);
            load_workspace_file(
                &directory.join(WORKSPACE_FILE),
                &mut validated_key,
                |_| unreachable!(),
            )?;
            *cached_key = validated_key;
            directory_info(&directory, default, warning)
        }
        ProtectionMode::Password | ProtectionMode::Keychain => {
            directory_info(&directory, default, warning)
        }
    }
}

fn bootstrap_current_storage_at(
    default: &Path,
    device_keys: &Path,
    state: &mut StorageState,
    commit: impl FnOnce(&Path, &[u8]) -> Result<Option<String>, String>,
) -> Result<DataDirectoryInfo, String> {
    state.key = None;
    let current = match &state.directory {
        Some(directory) => directory.clone(),
        None => stored_directory(default)?,
    };
    validate_data_destination(default, device_keys, &current)?;
    let warning = prepare_storage_files(&current)?;
    if current_protection(&current)? != ProtectionMode::Keychain {
        let mut info = bootstrap_storage_at(&current, default, device_keys, &mut state.key)?;
        if info.warning.is_none() {
            info.warning = warning;
        }
        state.directory = Some(PathBuf::from(&info.directory));
        return Ok(info);
    }
    if let Some(warning) = warning {
        return Err(warning);
    }

    let legacy = fs::canonicalize(&current).map_err(|error| error.to_string())?;
    require_no_storage_transaction(&legacy)?;
    if pending_legacy_directory(default)?
        .as_ref()
        .is_some_and(|pending| pending != &legacy)
    {
        return Err("已有另一处待恢复旧数据，请先处理系统设置中的恢复记录。".into());
    }
    for name in DATA_FILES.into_iter().chain(["vault.json"]) {
        if file_present(&legacy.join(name))?
            && !fs::symlink_metadata(legacy.join(name))
                .map_err(|error| error.to_string())?
                .file_type()
                .is_file()
        {
            return Err(format!("旧版 {name} 必须是普通数据文件，原文件未改变。"));
        }
    }

    let target = legacy.join("data");
    match fs::symlink_metadata(&target) {
        Ok(metadata) if !metadata.file_type().is_dir() => {
            return Err("旧版兼容数据目录必须是普通文件夹，不能是符号链接。".into());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ensure_directory(&target)?,
        Err(error) => return Err(error.to_string()),
    }
    if current_protection(&target)? == ProtectionMode::Keychain {
        return Err("旧版兼容数据目录已被另一处旧数据占用，未覆盖任何文件。".into());
    }
    if current_protection(&target)? == ProtectionMode::Unconfigured
        && fs::read_dir(&target)
            .map_err(|error| error.to_string())?
            .next()
            .is_some()
    {
        return Err("旧版兼容数据目录包含其他文件，未作为空库覆盖。".into());
    }
    let mut key = None;
    let mut info = bootstrap_storage_at(&target, default, device_keys, &mut key)?;
    let locator = serde_json::to_vec(&DirectoryLocator {
        directory: PathBuf::from(&info.directory),
        legacy_directory: Some(legacy.clone()),
    })
    .map_err(|error| error.to_string())?;
    let warning = commit(default, &locator)?;
    if warning.is_some() {
        info.warning = warning;
    }
    info.legacy_directory = Some(
        legacy
            .to_str()
            .ok_or("旧数据目录需要 UTF-8 路径。")?
            .to_owned(),
    );
    state.directory = Some(PathBuf::from(&info.directory));
    state.key = key;
    Ok(info)
}

#[tauri::command]
pub async fn bootstrap_app_storage(app: tauri::AppHandle) -> Result<DataDirectoryInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let default = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let device_keys = crate::device_keys::directory(&app)?;
        let mut state = STORAGE_LOCK.lock().map_err(|_| "应用数据锁不可用。")?;
        crate::mobile_transfer::invalidate_context()?;
        if select_storage_directory(&app, &default, &mut state)? {
            state.key = None;
            return profile_directory_info(state.directory.as_deref().unwrap());
        }
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator)
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(crate) fn read_workspace_readonly(
    directory: &Path,
    key: &[u8; 32],
) -> Result<Workspace, String> {
    if !file_present(&directory.join(WORKSPACE_FILE))? {
        return Ok(Workspace::default());
    }
    workspace_from_bytes(&crypto::open_local(
        &regular_data_bytes(directory, WORKSPACE_FILE)?,
        key,
    )?)
}

fn merge_records<T: PartialEq + Clone>(
    target: &mut Vec<T>,
    source: &[T],
    id: impl Fn(&T) -> &str,
    label: &str,
) -> Result<bool, String> {
    let original_len = target.len();
    let existing: HashMap<String, usize> = target
        .iter()
        .enumerate()
        .map(|(index, item)| (id(item).to_owned(), index))
        .collect();
    for item in source {
        if let Some(index) = existing.get(id(item)) {
            if target[*index] != *item {
                return Err(format!(
                    "{label} {} 与当前记录的内容不同；不会覆盖或修改现有记录。",
                    id(item)
                ));
            }
        } else {
            target.push(item.clone());
        }
    }
    Ok(target.len() != original_len)
}

pub(crate) fn merge_workspace_records(
    target: &mut Workspace,
    source: &Workspace,
    label: &str,
) -> Result<bool, String> {
    let changes = [
        merge_records(&mut target.hosts, &source.hosts, |item| &item.id, label)?,
        merge_records(
            &mut target.snippets,
            &source.snippets,
            |item| &item.id,
            label,
        )?,
        merge_records(&mut target.tunnels, &source.tunnels, |item| &item.id, label)?,
        merge_records(&mut target.groups, &source.groups, |item| &item.name, label)?,
        merge_records(
            &mut target.local_terminals,
            &source.local_terminals,
            |item| &item.id,
            label,
        )?,
        merge_records(
            &mut target.serial_connections,
            &source.serial_connections,
            |item| &item.id,
            label,
        )?,
        merge_records(
            &mut target.saved_workspaces,
            &source.saved_workspaces,
            |item| &item.id,
            label,
        )?,
        merge_records(
            &mut target.health_scans,
            &source.health_scans,
            |item| &item.id,
            label,
        )?,
    ];
    Ok(changes.into_iter().any(|changed| changed))
}

pub(crate) fn commit_profile_items(
    directory: &Path,
    key: &[u8; 32],
    workspace: &Workspace,
    credentials: Option<Vec<u8>>,
) -> Result<Option<String>, String> {
    let workspace = crypto::seal_local(&workspace_bytes(workspace)?, key)?;
    let Some(credentials) = credentials else {
        atomic_write(&directory.join(WORKSPACE_FILE), &workspace)?;
        return Ok(None);
    };
    let mut files = vec![(WORKSPACE_FILE, workspace), (CREDENTIALS_FILE, credentials)];
    for name in DATA_FILES {
        if name != WORKSPACE_FILE
            && name != CREDENTIALS_FILE
            && file_present(&directory.join(name))?
        {
            files.push((name, regular_data_bytes(directory, name)?));
        }
    }
    files.push((
        PROTECTION_FILE,
        regular_data_bytes(directory, PROTECTION_FILE)?,
    ));
    files.push((PROTECTION_REQUIRED, Vec::new()));
    crate::storage_transaction::commit(directory, &files)
}

fn recover_legacy_storage_at(
    default: &Path,
    state: &StorageState,
    get_key: impl FnOnce(&str, bool) -> Result<Zeroizing<[u8; 32]>, String>,
    commit: impl FnOnce(&Path, &[u8]) -> Result<Option<String>, String>,
) -> Result<DataDirectoryInfo, String> {
    let current = state.directory.as_ref().ok_or("应用数据尚未打开。")?;
    let key = state.key.as_ref().ok_or("请先解锁当前应用数据。")?;
    if let Some(warning) = prepare_storage_files(current)? {
        return Err(warning);
    }
    if !matches!(
        current_protection(current)?,
        ProtectionMode::Local | ProtectionMode::Password
    ) {
        return Err("请先打开当前应用数据，旧数据只能导入已配置的独立目录。".into());
    }
    let Some(legacy) = pending_legacy_directory(default)? else {
        return directory_info(current, default, None);
    };
    let legacy = fs::canonicalize(legacy).map_err(|error| format!("旧数据目录不可用：{error}"))?;
    if &legacy == current || current_protection(&legacy)? != ProtectionMode::Keychain {
        return Err("待导入目录已不再是独立的旧版钥匙串数据，原文件未改变。".into());
    }
    require_no_storage_transaction(&legacy)?;
    crate::storage_files::migrate(&legacy)?;
    for name in DATA_FILES.into_iter().chain(["vault.json"]) {
        if file_present(&legacy.join(name))? {
            let metadata = fs::symlink_metadata(legacy.join(name)).map_err(|e| e.to_string())?;
            if !metadata.file_type().is_file() {
                return Err(format!("旧版 {name} 必须是普通数据文件，原文件未改变。"));
            }
        }
    }
    let protection = read_protection(&legacy)?;
    let account = match &protection {
        Some(StorageProtection::Keychain { account, .. }) => account.as_str(),
        None => KEY_ACCOUNT,
        _ => unreachable!(),
    };
    let legacy_key = get_key(account, false)?;
    let source = read_workspace_readonly(&legacy, &legacy_key)?;
    let mut target = read_workspace_readonly(current, key)?;
    merge_workspace_records(&mut target, &source, "旧记录")?;
    let workspace = crypto::seal_local(&workspace_bytes(&target)?, key)?;
    let recovered = crate::credentials::prepare_recovered_credentials(
        &legacy,
        &legacy_key,
        &source.hosts,
        current,
        key,
    )?;
    let mut files = Vec::new();
    for name in DATA_FILES {
        if name != WORKSPACE_FILE && file_present(&current.join(name))? {
            files.push((name, regular_data_bytes(current, name)?));
        }
    }
    files.push((WORKSPACE_FILE, workspace));
    files.push((
        PROTECTION_FILE,
        regular_data_bytes(current, PROTECTION_FILE)?,
    ));
    files.push((PROTECTION_REQUIRED, Vec::new()));
    let native = match recovered {
        crate::credentials::RecoveredCredentials::Unchanged => None,
        crate::credentials::RecoveredCredentials::File { encrypted, added } => {
            debug_assert!(added > 0);
            files.retain(|(name, _)| *name != CREDENTIALS_FILE);
            files.push((CREDENTIALS_FILE, encrypted));
            None
        }
        crate::credentials::RecoveredCredentials::Keychain { id, bytes, added } => {
            debug_assert!(added > 0);
            Some((id, bytes))
        }
    };
    // Native credentials and files cannot share a transaction. Retain the recovery locator on
    // either failure, so exact records can be retried without overwriting current data.
    if let Some((id, bytes)) = &native {
        crate::credentials::commit_recovered_keychain(id, bytes)?;
    }
    let warning = crate::storage_transaction::commit(current, &files).map_err(|error| {
        if native.is_some() {
            format!("旧凭据已写入系统凭据库，但连接导入未完成；恢复记录已保留，可重试：{error}")
        } else {
            error
        }
    })?;
    let locator = serde_json::to_vec(&DirectoryLocator {
        directory: current.clone(),
        legacy_directory: None,
    })
    .map_err(|error| error.to_string())?;
    let locator_warning = commit(default, &locator).map_err(|error| {
        format!("旧连接与凭据已导入，但恢复记录尚未清除；原文件仍保留，可重试：{error}")
    })?;
    let warning = match (warning, locator_warning) {
        (Some(first), Some(second)) => Some(format!("{first}；{second}")),
        (Some(warning), None) | (None, Some(warning)) => Some(warning),
        (None, None) => None,
    };
    directory_info(current, default, warning)
}

#[tauri::command]
pub async fn recover_legacy_storage(app: tauri::AppHandle) -> Result<DataDirectoryInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        require_default_profile(&app)?;
        let default = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let mut state = STORAGE_LOCK.lock().map_err(|_| "应用数据锁不可用。")?;
        select_storage_directory(&app, &default, &mut state)?;
        if let Some(legacy) = pending_legacy_directory(&default)? {
            reject_profile_directory(&crate::profiles::root(&app)?, &legacy)?;
        }
        crate::mobile_transfer::invalidate_context()?;
        recover_legacy_storage_at(&default, &state, keychain_key, commit_locator)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn migrate_legacy_storage_at(
    directory: &Path,
    default: &Path,
    device_keys: &Path,
    cached_key: &mut Option<Zeroizing<[u8; 32]>>,
    get_key: impl FnOnce(&str, bool) -> Result<Zeroizing<[u8; 32]>, String>,
) -> Result<DataDirectoryInfo, String> {
    validate_data_destination(default, device_keys, directory)?;
    if let Some(warning) = prepare_storage_files(directory)? {
        *cached_key = None;
        return Err(warning);
    }
    match current_protection(directory)? {
        ProtectionMode::Local => {
            return bootstrap_storage_at(directory, default, device_keys, cached_key);
        }
        ProtectionMode::Keychain => {}
        ProtectionMode::Password => {
            return Err("当前数据使用应用主密码，不属于旧版钥匙串数据。".into());
        }
        ProtectionMode::Unconfigured => {
            return Err("当前目录没有需要迁移的旧版数据。".into());
        }
    }
    *cached_key = None;
    let protection = read_protection(directory)?;
    let account = match protection.as_ref() {
        Some(StorageProtection::Keychain { account, .. }) => account.as_str(),
        None => KEY_ACCOUNT,
        _ => return Err("旧版数据的保护方式已改变，请重新检查。".into()),
    };
    let key = get_key(account, false)?;
    let mut validated = Some(key);
    load_workspace_file(
        &directory.join(WORKSPACE_FILE),
        &mut validated,
        |_| unreachable!(),
    )?;
    *cached_key = validated;
    configure_storage_at(
        directory,
        directory,
        default,
        device_keys,
        cached_key,
        ProtectionMode::Local,
        None,
        |_, _| Err("迁移到本机加密不创建系统钥匙串条目。".into()),
    )
}

#[tauri::command]
pub async fn migrate_legacy_storage(app: tauri::AppHandle) -> Result<DataDirectoryInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        require_default_profile(&app)?;
        let default = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let device_keys = crate::device_keys::directory(&app)?;
        let mut state = STORAGE_LOCK.lock().map_err(|_| "应用数据锁不可用。")?;
        select_storage_directory(&app, &default, &mut state)?;
        let directory = state.directory.as_ref().unwrap().clone();
        crate::mobile_transfer::invalidate_context()?;
        let info = migrate_legacy_storage_at(
            &directory,
            &default,
            &device_keys,
            &mut state.key,
            keychain_key,
        )?;
        state.directory = Some(PathBuf::from(&info.directory));
        Ok(info)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn load_workspace(
    app: tauri::AppHandle,
    password: Option<String>,
) -> Result<Workspace, String> {
    let password = password.map(Zeroizing::new);
    tauri::async_runtime::spawn_blocking(move || {
        let named_profile = crate::profiles::storage_directory(&app)?.is_some();
        with_storage(&app, |directory, cached_key| {
            if !has_local_data(directory)? {
                return Ok(Workspace::default());
            }
            let protector = read_protection(directory)?;
            if cached_key.is_none() {
                let password = password.as_deref().map(String::as_str);
                let key = if named_profile {
                    unlock_profile_key(protector.as_ref(), password)?
                } else {
                    unlock_data_key(
                        directory,
                        &crate::device_keys::directory(&app)?,
                        protector.as_ref(),
                        password,
                        keychain_key,
                    )?
                };
                let workspace = load_workspace_file(
                    &directory.join(WORKSPACE_FILE),
                    &mut Some(key.clone()),
                    |_| unreachable!(),
                )?;
                *cached_key = Some(key);
                return Ok(workspace);
            }
            load_workspace_file(
                &directory.join(WORKSPACE_FILE),
                cached_key,
                |_| unreachable!(),
            )
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn save_workspace(app: tauri::AppHandle, workspace: Workspace) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_storage(&app, |directory, key| {
            crate::mobile_transfer::invalidate_context()?;
            require_configured_for_save(directory, key)?;
            ensure_directory(directory)?;
            save_workspace_file(&directory.join(WORKSPACE_FILE), &workspace, key, |_| {
                Err("请先配置本地数据保护方式。".into())
            })
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn workspace_for_export(workspace: Workspace, hosts_only: bool) -> Workspace {
    if !hosts_only {
        return workspace;
    }
    let groups = {
        let referenced: HashSet<_> = workspace
            .hosts
            .iter()
            .map(|host| host.group.as_str())
            .filter(|group| !group.is_empty())
            .collect();
        workspace
            .groups
            .into_iter()
            .filter(|group| referenced.contains(group.name.as_str()))
            .collect()
    };
    let mut hosts = workspace.hosts;
    for host in &mut hosts {
        host.credential_id = None;
        host.identity_file.clear();
    }
    Workspace {
        version: workspace.version,
        hosts,
        groups,
        ..Workspace::default()
    }
}

#[tauri::command]
pub async fn export_workspace(
    workspace: Workspace,
    password: String,
    hosts_only: bool,
) -> Result<Option<String>, String> {
    let workspace = workspace_for_export(workspace, hosts_only);
    validate_workspace(&workspace)?;
    let path = rfd::AsyncFileDialog::new()
        .set_title(if hosts_only {
            "仅导出主机"
        } else {
            "导出加密工作区"
        })
        .add_filter("Termfaro 加密备份", &["tto"])
        .set_file_name(format!("{}.tto", uuid::Uuid::new_v4()))
        .save_file()
        .await;
    let Some(path) = path else {
        return Ok(None);
    };
    let path = path.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let password = Zeroizing::new(password);
        let archive = crypto::seal_archive(&workspace_bytes(&workspace)?, &password)?;
        atomic_write(
            &path,
            &serde_json::to_vec(&archive).map_err(|e| e.to_string())?,
        )?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn select_workspace_import(
    path: &Path,
    pending: &mut Option<WorkspaceImport>,
    owner: &WindowOwner,
) -> Result<Option<WorkspaceImportFile>, String> {
    if !owner.is_alive() {
        return Err("主窗口已关闭。".into());
    }
    if pending
        .as_ref()
        .is_some_and(|selected| selected.owner.is_alive())
    {
        return Ok(None);
    }
    *pending = None;
    let ordinary_file = "请选择普通备份文件，不能是符号链接或设备。";
    #[cfg(windows)]
    if let Some(std::path::Component::Prefix(prefix)) = path.components().next() {
        use std::path::Prefix;
        match prefix.kind() {
            Prefix::DeviceNS(_) | Prefix::Verbatim(_) => return Err(ordinary_file.into()),
            Prefix::UNC(_, share) | Prefix::VerbatimUNC(_, share)
                if share.eq_ignore_ascii_case("pipe") =>
            {
                return Err(ordinary_file.into());
            }
            _ => {}
        }
    }
    let is_regular = |metadata: &fs::Metadata| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return false; // FILE_ATTRIBUTE_REPARSE_POINT
            }
        }
        metadata.is_file()
    };
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !is_regular(&metadata) {
        return Err(ordinary_file.into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A FIFO substituted after the path check must not block the open.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options
        .open(path)
        .map_err(|error| format!("无法读取备份文件：{error}"))?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !is_regular(&metadata) {
        return Err(ordinary_file.into());
    }
    if metadata.len() > crypto::MAX_ARCHIVE_BYTES as u64 {
        return Err("备份文件不能超过 12 MiB。".into());
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("备份文件名需要 UTF-8 文本。")?
        .to_owned();
    let bytes = read_limited_handle(file, crypto::MAX_ARCHIVE_BYTES)?;
    let archive = crypto::read_import_archive(&bytes)?;
    if !owner.is_alive() {
        return Err("主窗口已关闭。".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    *pending = Some(WorkspaceImport {
        id: id.clone(),
        archive,
        owner: owner.clone(),
    });
    Ok(Some(WorkspaceImportFile { id, name }))
}

pub(crate) fn stage_workspace_import(
    path: &Path,
    owner: &WindowOwner,
) -> Result<Option<WorkspaceImportFile>, String> {
    let mut pending = WORKSPACE_IMPORT.lock().map_err(|_| "备份导入锁不可用。")?;
    select_workspace_import(path, &mut pending, owner)
}

fn main_import_owner(window: &tauri::WebviewWindow) -> Result<WindowOwner, String> {
    if window.label() != "main" {
        return Err("仅可在主窗口导入备份。".into());
    }
    window.state::<SessionWindows>().owner(window.label())
}

fn decrypt_workspace_import(
    pending: &mut Option<WorkspaceImport>,
    id: &str,
    password: &str,
) -> Result<Workspace, String> {
    let selected = pending
        .as_ref()
        .filter(|selected| selected.id == id && selected.owner.is_alive())
        .ok_or("所选备份已关闭或失效，请重新选择文件。")?;
    let workspace = workspace_from_bytes(&crypto::open_archive(&selected.archive, password)?)?;
    if !selected.owner.is_alive() {
        return Err("主窗口已关闭。".into());
    }
    *pending = None;
    Ok(workspace)
}

fn discard_workspace_import(pending: &mut Option<WorkspaceImport>, id: &str) {
    if pending.as_ref().is_some_and(|selected| selected.id == id) {
        *pending = None;
    }
}

#[tauri::command]
pub async fn pick_workspace_import(
    window: tauri::WebviewWindow,
) -> Result<Option<WorkspaceImportFile>, String> {
    let owner = main_import_owner(&window)?;
    let path = rfd::AsyncFileDialog::new()
        .set_title("导入")
        .add_filter("Termfaro 加密备份", &["tto", "termato"])
        .pick_file()
        .await;
    let Some(path) = path else {
        return Ok(None);
    };
    let path = path.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        stage_workspace_import(&path, &owner)?
            .map(Some)
            .ok_or_else(|| "请先完成或取消当前备份导入。".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn import_workspace(
    window: tauri::WebviewWindow,
    id: String,
    password: String,
) -> Result<Workspace, String> {
    let owner = main_import_owner(&window)?;
    let password = Zeroizing::new(password);
    tauri::async_runtime::spawn_blocking(move || {
        let mut pending = WORKSPACE_IMPORT.lock().map_err(|_| "备份导入锁不可用。")?;
        if !owner.is_alive() {
            return Err("主窗口已关闭。".into());
        }
        decrypt_workspace_import(&mut pending, &id, &password)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn cancel_workspace_import(
    window: tauri::WebviewWindow,
    id: String,
) -> Result<(), String> {
    main_import_owner(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut pending = WORKSPACE_IMPORT.lock().map_err(|_| "备份导入锁不可用。")?;
        discard_workspace_import(&mut pending, &id);
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn pick_identity_file() -> Result<Option<String>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title("选择本地 SSH 私钥（仅保存路径）")
        .pick_file()
        .await
        .map(|file| file.path().to_string_lossy().into_owned()))
}

fn default_vault_config() -> VaultConfig {
    VaultConfig {
        url: String::new(),
        mount: "secret".into(),
        path: crate::vault::DEFAULT_PATH.into(),
        namespace: String::new(),
    }
}

fn parse_preferences(bytes: &[u8]) -> Result<UiPreferences, String> {
    if bytes.len() > MAX_PREFERENCES_WITH_SESSIONS_BYTES {
        return Err("本地会话和外观设置超过大小限制。".into());
    }
    let preferences: UiPreferences =
        serde_json::from_slice(bytes).map_err(|error| format!("外观设置格式错误：{error}"))?;
    preferences.check_size(bytes.len())?;
    preferences.validate()?;
    Ok(preferences)
}

fn read_preferences_file(
    directory: &Path,
    key: Option<&[u8; 32]>,
) -> Result<UiPreferences, String> {
    let path = directory.join(PREFERENCES_FILE);
    if !file_present(&path)? {
        return Ok(UiPreferences::default());
    }
    let key = key.ok_or("本地工作区尚未解锁，请先点击解锁。")?;
    let bytes = read_limited(&path, MAX_PREFERENCES_FILE_BYTES)?;
    parse_preferences(&crypto::open_local(&bytes, key)?)
}

fn save_preferences_file(
    directory: &Path,
    preferences: &UiPreferences,
    key: &[u8; 32],
) -> Result<(), String> {
    preferences.validate()?;
    let bytes = Zeroizing::new(serde_json::to_vec(preferences).map_err(|error| error.to_string())?);
    preferences.check_size(bytes.len())?;
    atomic_write(
        &directory.join(PREFERENCES_FILE),
        &crypto::seal_local(&bytes, key)?,
    )
}

pub(crate) fn credential_storage(
    directory: &Path,
    key: &[u8; 32],
) -> Result<CredentialStorage, String> {
    Ok(read_preferences_file(directory, Some(key))?.credential_storage)
}

pub(crate) fn set_credential_storage(
    directory: &Path,
    key: &[u8; 32],
    selected: &CredentialStorage,
) -> Result<(), String> {
    selected.validate()?;
    let mut preferences = read_preferences_file(directory, Some(key))?;
    preferences.credential_storage = selected.clone();
    save_preferences_file(directory, &preferences, key)
}

pub(crate) fn cloud_sync_folders(
    directory: &Path,
    key: &[u8; 32],
) -> Result<crate::cloud_sync::CloudSyncFolders, String> {
    Ok(read_preferences_file(directory, Some(key))?
        .cloud_sync_folders
        .unwrap_or_default())
}

pub(crate) fn cloud_sync_enabled(directory: &Path, key: &[u8; 32]) -> Result<bool, String> {
    Ok(read_preferences_file(directory, Some(key))?.cloud_sync_enabled)
}

pub(crate) fn require_cloud_sync_enabled(directory: &Path, key: &[u8; 32]) -> Result<(), String> {
    if !cloud_sync_enabled(directory, key)? {
        return Err("云端同步尚未开启，请先点击开启。".into());
    }
    Ok(())
}

pub(crate) fn require_cloud_sync_scope(
    directory: &Path,
    key: &[u8; 32],
    expected_directory: &Path,
) -> Result<(), String> {
    if directory != expected_directory {
        return Err("当前数据位置已更改，请重新打开云端同步。".into());
    }
    require_cloud_sync_enabled(directory, key)
}

pub(crate) fn set_cloud_sync_enabled_file(
    directory: &Path,
    key: &[u8; 32],
    enabled: bool,
) -> Result<(), String> {
    let mut preferences = read_preferences_file(directory, Some(key))?;
    preferences.cloud_sync_enabled = enabled;
    save_preferences_file(directory, &preferences, key)
}

pub(crate) fn set_cloud_sync_folder(
    directory: &Path,
    key: &[u8; 32],
    provider: crate::cloud_sync::CloudProvider,
    folder: String,
) -> Result<(), String> {
    let mut preferences = read_preferences_file(directory, Some(key))?;
    preferences
        .cloud_sync_folders
        .get_or_insert_with(Default::default)
        .set(provider, folder);
    save_preferences_file(directory, &preferences, key)
}

fn save_ui_preferences(
    directory: &Path,
    key: &[u8; 32],
    mut preferences: UiPreferences,
) -> Result<(), String> {
    let stored = read_preferences_file(directory, Some(key))?;
    preferences.credential_storage = stored.credential_storage;
    preferences.session_restore = stored.session_restore;
    preferences.cloud_sync_folders = stored.cloud_sync_folders;
    preferences.cloud_sync_enabled = stored.cloud_sync_enabled;
    save_preferences_file(directory, &preferences, key)
}

#[tauri::command]
pub async fn load_preferences(app: tauri::AppHandle) -> Result<UiPreferences, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_storage(&app, |directory, key| {
            let mut preferences = read_preferences_file(directory, key.as_deref())?;
            preferences.session_restore = None;
            Ok(preferences)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn save_preferences(
    app: tauri::AppHandle,
    preferences: UiPreferences,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_unlocked_storage(&app, |directory, key| {
            save_ui_preferences(directory, key, preferences)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn load_session_restore(
    window: tauri::WebviewWindow,
) -> Result<SessionRestoreState, String> {
    if window.label() != "main" {
        return Err("请在 Termfaro 主窗口恢复会话。".into());
    }
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        with_storage(&app, |directory, key| {
            let snapshot = read_preferences_file(directory, key.as_deref())?.session_restore;
            if let Some(snapshot) = &snapshot {
                snapshot.validate()?;
            }
            Ok(SessionRestoreState {
                directory: directory
                    .to_str()
                    .ok_or("数据目录需要 UTF-8 路径。")?
                    .into(),
                snapshot,
            })
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn save_session_restore_file(
    directory: &Path,
    key: &[u8; 32],
    expected_directory: &Path,
    snapshot: Option<SessionRestore>,
) -> Result<(), String> {
    if directory != expected_directory {
        return Err("数据目录已切换，无法保存旧目录的会话。".into());
    }
    if let Some(snapshot) = &snapshot {
        snapshot.validate()?;
    }
    let mut preferences = read_preferences_file(directory, Some(key))?;
    if preferences.session_restore == snapshot {
        return Ok(());
    }
    preferences.session_restore = snapshot;
    save_preferences_file(directory, &preferences, key)
}

#[tauri::command]
pub async fn save_session_restore(
    window: tauri::WebviewWindow,
    expected_directory: String,
    snapshot: Option<SessionRestore>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请在 Termfaro 主窗口保存待恢复会话。".into());
    }
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        with_unlocked_storage(&app, |directory, key| {
            save_session_restore_file(directory, key, Path::new(&expected_directory), snapshot)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn parse_vault_config(bytes: &[u8]) -> Result<VaultConfig, String> {
    let config =
        serde_json::from_slice(bytes).map_err(|error| format!("Vault 配置格式错误：{error}"))?;
    crate::vault::validate_config(&config)?;
    Ok(config)
}

fn read_encrypted_vault(directory: &Path, key: &[u8; 32]) -> Result<VaultConfig, String> {
    let bytes = read_limited(&directory.join(VAULT_FILE), 32768)?;
    parse_vault_config(&crypto::open_local(&bytes, key)?)
}

fn migrate_legacy_vault(directory: &Path, key: &[u8; 32]) -> Result<(), String> {
    let encrypted = directory.join(VAULT_FILE);
    let legacy = directory.join("vault.json");
    let saved = if file_present(&encrypted)? {
        Some(read_encrypted_vault(directory, key)?)
    } else {
        None
    };
    if !file_present(&legacy)? {
        return Ok(());
    }
    let bytes = Zeroizing::new(read_limited(&legacy, 16384)?);
    let old = parse_vault_config(&bytes)?;
    if let Some(saved) = saved {
        if saved.url != old.url
            || saved.mount != old.mount
            || saved.path != old.path
            || saved.namespace != old.namespace
        {
            return Err(
                "同时存在内容不同的 Vault 加密配置和旧配置，请先确认需要保留的配置。".into(),
            );
        }
    } else {
        atomic_write(&encrypted, &crypto::seal_local(&bytes, key)?)?;
    }
    fs::remove_file(&legacy).map_err(|error| format!("Vault 已加密，但旧配置无法删除：{error}"))?;
    sync_directory(directory).map_err(|error| format!("Vault 已加密，但目录无法同步：{error}"))
}

fn save_vault_file(
    directory: &Path,
    config: &VaultConfig,
    cached_key: &mut Option<Zeroizing<[u8; 32]>>,
    get_key: impl FnOnce(bool) -> Result<Zeroizing<[u8; 32]>, String>,
) -> Result<(), String> {
    crate::vault::validate_config(config)?;
    let key = match cached_key.as_ref() {
        Some(key) => key.clone(),
        None if has_encrypted_data(directory)? => {
            return Err("本地工作区尚未解锁，请先点击解锁；原文件不会被覆盖。".into())
        }
        None => get_key(false)?,
    };
    let bytes = Zeroizing::new(serde_json::to_vec(config).map_err(|error| error.to_string())?);
    atomic_write(
        &directory.join(VAULT_FILE),
        &crypto::seal_local(&bytes, &key)?,
    )?;
    *cached_key = Some(key);
    let legacy = directory.join("vault.json");
    if file_present(&legacy)? {
        fs::remove_file(&legacy)
            .map_err(|error| format!("Vault 已加密，但旧配置无法删除：{error}"))?;
        sync_directory(directory)
            .map_err(|error| format!("Vault 已加密，但目录无法同步：{error}"))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn load_vault_config(
    app: tauri::AppHandle,
    expected_directory: String,
) -> Result<VaultConfig, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_unlocked_storage(&app, |directory, key| {
            require_cloud_sync_scope(directory, key, Path::new(&expected_directory))?;
            if !file_present(&directory.join(VAULT_FILE))?
                && !file_present(&directory.join("vault.json"))?
            {
                return Ok(default_vault_config());
            }
            migrate_legacy_vault(directory, key)?;
            read_encrypted_vault(directory, key)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn save_vault_config(
    app: tauri::AppHandle,
    config: VaultConfig,
    expected_directory: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_storage(&app, |directory, key| {
            require_configured_for_save(directory, key)?;
            require_cloud_sync_scope(
                directory,
                key.as_ref().ok_or("本地工作区尚未解锁，请先点击解锁。")?,
                Path::new(&expected_directory),
            )?;
            ensure_directory(directory)?;
            save_vault_file(directory, &config, key, |_| {
                Err("请先配置本地数据保护方式。".into())
            })
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(crate) fn begin_vault_path_migration(
    app: &tauri::AppHandle,
    config: &VaultConfig,
    expected_directory: &Path,
) -> Result<(PathBuf, Option<VaultConfig>), String> {
    with_unlocked_storage(app, |directory, key| {
        require_cloud_sync_scope(directory, key, expected_directory)?;
        migrate_legacy_vault(directory, key)?;
        let saved = if file_present(&directory.join(VAULT_FILE))? {
            Some(read_encrypted_vault(directory, key)?)
        } else {
            None
        };
        if saved.as_ref().is_some_and(|saved| saved != config) {
            return Err("Vault 配置已更改，请先保存当前配置再迁移 Secret 路径。".into());
        }
        Ok((directory.to_path_buf(), saved))
    })
}

fn commit_vault_path_migration_file(
    directory: &Path,
    key: &[u8; 32],
    expected: &Option<VaultConfig>,
    config: &VaultConfig,
) -> Result<(), String> {
    require_cloud_sync_enabled(directory, key)?;
    if file_present(&directory.join("vault.json"))? {
        return Err(
            "迁移期间出现了旧 Vault 配置文件；新旧远程 Secret 均已保留，本地配置未覆盖。".into(),
        );
    }
    let saved = if file_present(&directory.join(VAULT_FILE))? {
        Some(read_encrypted_vault(directory, key)?)
    } else {
        None
    };
    if &saved != expected {
        return Err(
            "Vault 配置在迁移期间已更改；新旧远程 Secret 均已保留，本地配置未覆盖。".into(),
        );
    }
    crate::vault::validate_config(config)?;
    let bytes = Zeroizing::new(serde_json::to_vec(config).map_err(|error| error.to_string())?);
    atomic_write(
        &directory.join(VAULT_FILE),
        &crypto::seal_local(&bytes, key)?,
    )
}

pub(crate) fn commit_vault_path_migration(
    app: &tauri::AppHandle,
    expected_directory: &Path,
    expected: &Option<VaultConfig>,
    config: &VaultConfig,
) -> Result<(), String> {
    with_unlocked_storage(app, |directory, key| {
        if directory != expected_directory {
            return Err("当前数据位置已更改，请重新打开云端同步。".into());
        }
        commit_vault_path_migration_file(directory, key, expected, config)
    })
}

pub(crate) fn sync_directory(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        fs::File::open(directory)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}

fn default_directory_hint(directory: &Path, default: &Path, legacy: Option<&Path>) -> PathBuf {
    let compatibility_directory = default.join("data");
    let current_is_default = directory == default
        || fs::canonicalize(default).is_ok_and(|resolved| directory == resolved);
    let ordinary_file = |path: PathBuf| {
        fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
    };
    if !current_is_default
        && (legacy == Some(default)
            || directory == compatibility_directory
            || (fs::symlink_metadata(&compatibility_directory)
                .is_ok_and(|metadata| metadata.file_type().is_dir())
                && ((ordinary_file(compatibility_directory.join(PROTECTION_FILE))
                    && ordinary_file(compatibility_directory.join(PROTECTION_REQUIRED)))
                    || DATA_FILES
                        .into_iter()
                        .chain(["vault.json"])
                        .any(|name| ordinary_file(default.join(name))))))
    {
        compatibility_directory
    } else {
        default.to_path_buf()
    }
}

fn directory_info(
    directory: &Path,
    default: &Path,
    warning: Option<String>,
) -> Result<DataDirectoryInfo, String> {
    if directory != default && !directory.is_dir() {
        return Err("自定义数据目录不存在或不可用，原设置未改变。".into());
    }
    let legacy_directory = pending_legacy_directory(default)?;
    let default_data = default_directory_hint(directory, default, legacy_directory.as_deref());
    Ok(DataDirectoryInfo {
        directory: directory
            .to_str()
            .ok_or("数据目录需要 UTF-8 路径。")?
            .into(),
        default_directory: default_data
            .to_str()
            .ok_or("默认数据目录需要 UTF-8 路径。")?
            .into(),
        protection: current_protection(directory)?,
        legacy_directory: legacy_directory
            .map(|directory| {
                directory
                    .to_str()
                    .map(str::to_owned)
                    .ok_or("旧数据目录需要 UTF-8 路径。")
            })
            .transpose()?,
        warning,
    })
}

fn profile_directory_info(directory: &Path) -> Result<DataDirectoryInfo, String> {
    let warning = prepare_storage_files(directory)?;
    if !matches!(
        read_protection(directory)?,
        Some(StorageProtection::Password { .. })
    ) {
        return Err("用户空间的密码保护设置缺失或无效。".into());
    }
    let directory = directory.to_str().ok_or("数据目录需要 UTF-8 路径。")?;
    Ok(DataDirectoryInfo {
        directory: directory.into(),
        default_directory: directory.into(),
        protection: ProtectionMode::Password,
        legacy_directory: None,
        warning,
    })
}

fn commit_locator(default: &Path, bytes: &[u8]) -> Result<Option<String>, String> {
    ensure_directory(default)?;
    let mut temporary = tempfile::NamedTempFile::new_in(default)
        .map_err(|error| format!("无法建立目录设置文件：{error}"))?;
    temporary
        .write_all(bytes)
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    temporary
        .persist(default.join(LOCATOR))
        .map_err(|error| format!("无法保存数据目录设置：{}", error.error))?;
    // Rename commits the pointer. A later sync error must never roll back its destination.
    Ok(sync_directory(default)
        .err()
        .map(|error| format!("目录已切换，但目录设置无法同步；旧加密副本暂时保留：{error}")))
}

fn regular_data_bytes(directory: &Path, name: &str) -> Result<Vec<u8>, String> {
    let path = directory.join(name);
    if !fs::symlink_metadata(&path)
        .map_err(|error| error.to_string())?
        .file_type()
        .is_file()
    {
        return Err(format!("{name} 必须是普通数据文件，不能是符号链接。"));
    }
    read_limited(&path, crypto::MAX_ARCHIVE_BYTES)
}

fn migrate_directory_with_protection(
    current: &Path,
    target: &Path,
    default: &Path,
    key: Option<&[u8; 32]>,
    new_protection: Option<&[u8]>,
    new_key: Option<&[u8; 32]>,
    commit: impl FnOnce(&Path, &[u8]) -> Result<Option<String>, String>,
) -> Result<DataDirectoryInfo, String> {
    if !target.is_absolute() {
        return Err("数据目录必须是绝对路径。".into());
    }
    if target == default {
        ensure_directory(default)?;
    }
    let target = fs::canonicalize(target).map_err(|error| format!("目标目录不可用：{error}"))?;
    if !target.is_dir() {
        return Err("请选择文件夹作为数据目录。".into());
    }
    let current = if current.exists() {
        fs::canonicalize(current).map_err(|error| format!("当前目录不可用：{error}"))?
    } else if current == default {
        current.to_path_buf()
    } else {
        return Err("当前自定义目录不可用，不能用空目录替代原数据。".into());
    };
    if current == target {
        return directory_info(&target, default, None);
    }
    if let Some(warning) = prepare_storage_files(&current)? {
        return Err(warning);
    }
    let mut info = directory_info(&target, default, None)?;
    require_empty_destination(&target)?;
    if has_local_data(&current)? && key.is_none() {
        return Err("迁移前请先解锁本地工作区。".into());
    }
    crate::health_scan::cancel_directory(&current)?;
    #[cfg(unix)]
    crate::jumpserver::invalidate_directory(&current)?;
    let log_warning = crate::connection_logs::interrupt_directory(&current, key);
    let mut files = Vec::new();
    let mut sources = Vec::new();
    for name in DATA_FILES {
        if !file_present(&current.join(name))? {
            continue;
        }
        let bytes = regular_data_bytes(&current, name)?;
        let key = key.ok_or("迁移前请先解锁本地工作区。")?;
        let plaintext = crypto::open_local(&bytes, key)?;
        match name {
            WORKSPACE_FILE => {
                workspace_from_bytes(&plaintext)?;
            }
            CREDENTIALS_FILE => {
                crate::credentials::validate_credentials_bytes(&plaintext)?;
            }
            VAULT_FILE => {
                parse_vault_config(&plaintext)?;
            }
            PREFERENCES_FILE => {
                parse_preferences(&plaintext)?;
            }
            CONNECTION_LOGS_FILE => {
                crate::connection_logs::validate_bytes(&plaintext)?;
            }
            HEALTH_SCAN_HISTORY_FILE => {
                validate_health_scan_history_bytes(&plaintext)?;
            }
            _ => unreachable!(),
        }
        let bytes = match new_key {
            Some(key) => crypto::seal_local(&plaintext, key)?,
            None => bytes,
        };
        files.push((name, bytes));
        sources.push(current.join(name));
    }
    let legacy = current.join("vault.json");
    if file_present(&legacy)? {
        let legacy_bytes = Zeroizing::new(regular_data_bytes(&current, "vault.json")?);
        let old = parse_vault_config(&legacy_bytes)?;
        let key = key.ok_or("迁移前请先解锁本地工作区。")?;
        if files.iter().any(|(name, _)| *name == VAULT_FILE) {
            let saved = read_encrypted_vault(&current, key)?;
            if saved.url != old.url
                || saved.mount != old.mount
                || saved.path != old.path
                || saved.namespace != old.namespace
            {
                return Err(
                    "同时存在内容不同的 Vault 加密配置和旧配置，请先确认需要保留的配置。".into(),
                );
            }
        } else {
            files.push((
                VAULT_FILE,
                crypto::seal_local(&legacy_bytes, new_key.unwrap_or(key))?,
            ));
        }
        sources.push(legacy);
    }
    let source_protection = read_protection(&current)?;
    let protection_bytes = if let Some(bytes) = new_protection {
        Some(bytes.to_vec())
    } else if source_protection.is_some() {
        Some(read_limited(&current.join(PROTECTION_FILE), 16384)?)
    } else {
        None
    };
    if let Some(bytes) = protection_bytes {
        let protector = parse_protection(&bytes)?;
        info.protection = protector.mode();
        files.push((PROTECTION_FILE, bytes));
        files.push((PROTECTION_REQUIRED, Vec::new()));
    } else {
        info.protection = current_protection(&current)?;
    }
    for name in [PROTECTION_FILE, PROTECTION_REQUIRED] {
        if file_present(&current.join(name))? {
            sources.push(current.join(name));
        }
    }
    let locator = serde_json::to_vec(&DirectoryLocator {
        directory: target.clone(),
        legacy_directory: pending_legacy_directory(default)?,
    })
    .map_err(|error| error.to_string())?;
    let mut created = Vec::new();
    let staged = (|| {
        for (name, bytes) in &files {
            let mut temporary = tempfile::NamedTempFile::new_in(&target)
                .map_err(|error| format!("无法写入目标目录：{error}"))?;
            temporary
                .write_all(bytes)
                .map_err(|error| error.to_string())?;
            temporary
                .as_file()
                .sync_all()
                .map_err(|error| error.to_string())?;
            if fs::read(temporary.path()).map_err(|error| error.to_string())? != *bytes {
                return Err("迁移后的密文校验失败。".into());
            }
            let destination = target.join(name);
            temporary
                .persist_noclobber(&destination)
                .map_err(|error| format!("无法提交迁移文件 {name}：{}", error.error))?;
            created.push(destination);
        }
        sync_directory(&target).map_err(|error| format!("无法同步目标目录：{error}"))?;
        commit(default, &locator)
    })();
    let warning = match staged {
        Ok(warning) => warning,
        Err(error) => {
            let mut cleanup_errors = Vec::new();
            for path in created {
                if let Err(cleanup) = fs::remove_file(&path) {
                    cleanup_errors.push(cleanup.to_string());
                }
            }
            return Err(if cleanup_errors.is_empty() {
                error
            } else {
                format!(
                    "{error}；原数据未改变，但部分目标副本无法清理：{}",
                    cleanup_errors.join("；")
                )
            });
        }
    };
    if let Some(warning) = warning {
        info.warning = join_warnings(Some(warning), log_warning);
        return Ok(info);
    }
    let mut cleanup_errors = Vec::new();
    for path in sources {
        if let Err(error) = fs::remove_file(&path) {
            cleanup_errors.push(format!("{}：{error}", path.display()));
        }
    }
    if let Err(error) = sync_directory(&current) {
        // A never-created default directory has no data to synchronize.
        if error.kind() != std::io::ErrorKind::NotFound {
            cleanup_errors.push(error.to_string());
        }
    }
    if !cleanup_errors.is_empty() {
        info.warning = Some(format!(
            "目录已切换，但旧目录部分副本未能清理：{}",
            cleanup_errors.join("；")
        ));
    }
    info.warning = join_warnings(info.warning, log_warning);
    // Both hint variants share the default path prefix already validated before commit.
    info.default_directory = default_directory_hint(
        &target,
        default,
        info.legacy_directory.as_deref().map(Path::new),
    )
    .to_str()
    .unwrap()
    .to_owned();
    Ok(info)
}

fn migrate_directory(
    current: &Path,
    target: &Path,
    default: &Path,
    key: Option<&[u8; 32]>,
    commit: impl FnOnce(&Path, &[u8]) -> Result<Option<String>, String>,
) -> Result<DataDirectoryInfo, String> {
    migrate_directory_with_protection(current, target, default, key, None, None, commit)
}

#[tauri::command]
pub async fn get_data_directory(app: tauri::AppHandle) -> Result<DataDirectoryInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let default = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let mut state = STORAGE_LOCK.lock().map_err(|_| "工作区锁不可用。")?;
        if select_storage_directory(&app, &default, &mut state)? {
            return profile_directory_info(state.directory.as_deref().unwrap());
        }
        let warning = prepare_storage_files(state.directory.as_ref().unwrap())?;
        directory_info(state.directory.as_ref().unwrap(), &default, warning)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn pick_data_directory() -> Result<Option<String>, String> {
    let selected = rfd::AsyncFileDialog::new()
        .set_title("选择 Termfaro 数据保存目录")
        .pick_folder()
        .await;
    selected
        .map(|directory| {
            directory
                .path()
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| "数据目录需要 UTF-8 路径。".into())
        })
        .transpose()
}

#[tauri::command]
pub async fn set_data_directory(
    app: tauri::AppHandle,
    directory: String,
) -> Result<DataDirectoryInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        require_default_profile(&app)?;
        let default = app
            .path()
            .app_data_dir()
            .map_err(|error| error.to_string())?;
        let mut state = STORAGE_LOCK.lock().map_err(|_| "工作区锁不可用。")?;
        select_storage_directory(&app, &default, &mut state)?;
        reject_profile_directory(&crate::profiles::root(&app)?, Path::new(&directory))?;
        validate_data_destination(
            &default,
            &crate::device_keys::directory(&app)?,
            Path::new(&directory),
        )?;
        crate::mobile_transfer::invalidate_context()?;
        let info = migrate_directory(
            state.directory.as_ref().unwrap(),
            Path::new(&directory),
            &default,
            state.key.as_deref(),
            commit_locator,
        )?;
        state.directory = Some(PathBuf::from(&info.directory));
        Ok(info)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        GroupIcon, Host, HostGroup, JumpServerTarget, SavedWorkspaceConnectionKind,
        SavedWorkspaceDirection, SerialCharset, SerialFlowControl, SerialLineEnding, SerialParity,
        Tunnel,
    };

    #[test]
    fn identity_locator_moves_managed_references_without_touching_ciphertext() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("app.termato.desktop");
        let current = root.path().join("termfaro.kodify.vip");
        fs::create_dir_all(legacy.join("data")).unwrap();
        let key = crypto::random_key();
        let ciphertext = crypto::seal_local(b"original workspace", &key).unwrap();
        fs::write(legacy.join("data").join(WORKSPACE_FILE), &ciphertext).unwrap();
        fs::write(
            legacy.join(LOCATOR),
            serde_json::to_vec(&DirectoryLocator {
                directory: legacy.join("data"),
                legacy_directory: Some(legacy.clone()),
            })
            .unwrap(),
        )
        .unwrap();
        fs::rename(&legacy, &current).unwrap();
        migrate_identity_locator(&current, &legacy, &current).unwrap();
        let locator = read_locator(&current).unwrap().unwrap();
        assert_eq!(locator.directory, current.join("data"));
        assert_eq!(locator.legacy_directory, Some(current.clone()));
        let migrated = fs::read(current.join("data").join(WORKSPACE_FILE)).unwrap();
        assert_eq!(migrated, ciphertext);
        assert_eq!(
            crypto::open_local(&migrated, &key).unwrap().as_slice(),
            b"original workspace"
        );
        let committed = fs::read(current.join(LOCATOR)).unwrap();
        #[cfg(unix)]
        let inode = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(current.join(LOCATOR)).unwrap().ino()
        };
        migrate_identity_locator(&current, &legacy, &current).unwrap();
        assert_eq!(fs::read(current.join(LOCATOR)).unwrap(), committed);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(current.join(LOCATOR)).unwrap().ino(), inode);
        }
    }

    #[test]
    fn identity_locator_preserves_offline_custom_paths_and_original_file_bytes() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("app.termato.desktop");
        let current = root.path().join("termfaro.kodify.vip");
        fs::create_dir(&current).unwrap();
        let custom = root
            .path()
            .join("app.termato.desktop-external")
            .join("原目录");
        let pending = root.path().join("offline-legacy");
        let original = serde_json::to_string_pretty(&serde_json::json!({
            "legacyDirectory": pending,
            "directory": custom,
        }))
        .unwrap()
            + "\n";
        fs::write(current.join(LOCATOR), original.as_bytes()).unwrap();
        validate_identity_locator(&current).unwrap();
        migrate_identity_locator(&current, &legacy, &current).unwrap();
        assert_eq!(
            fs::read(current.join(LOCATOR)).unwrap(),
            original.as_bytes()
        );
        let locator = read_locator(&current).unwrap().unwrap();
        assert_eq!(locator.directory, custom);
        assert_eq!(locator.legacy_directory, Some(pending));
        assert!(!custom.exists());
    }

    #[test]
    fn identity_locator_resumes_between_data_and_local_namespace_updates() {
        let root = tempfile::tempdir().unwrap();
        let legacy_data = root.path().join("roaming/app.termato.desktop");
        let current_data = root.path().join("roaming/termfaro.kodify.vip");
        let legacy_local = root.path().join("local/app.termato.desktop");
        let current_local = root.path().join("local/termfaro.kodify.vip");
        fs::create_dir_all(&current_data).unwrap();
        fs::create_dir_all(current_local.join("selected-data")).unwrap();
        fs::write(
            current_data.join(LOCATOR),
            serde_json::to_vec(&DirectoryLocator {
                directory: legacy_local.join("selected-data"),
                legacy_directory: Some(legacy_data.clone()),
            })
            .unwrap(),
        )
        .unwrap();
        migrate_identity_locator(&current_data, &legacy_data, &current_data).unwrap();
        let midway = read_locator(&current_data).unwrap().unwrap();
        assert_eq!(midway.directory, legacy_local.join("selected-data"));
        assert_eq!(midway.legacy_directory, Some(current_data.clone()));
        migrate_identity_locator(&current_data, &legacy_data, &current_data).unwrap();
        migrate_identity_locator(&current_data, &legacy_local, &current_local).unwrap();
        let finished = read_locator(&current_data).unwrap().unwrap();
        assert_eq!(finished.directory, current_local.join("selected-data"));
        assert_eq!(finished.legacy_directory, Some(current_data));
    }

    #[test]
    fn identity_locator_rejects_invalid_records_without_replacing_them() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("app.termato.desktop");
        let current = root.path().join("termfaro.kodify.vip");
        fs::create_dir(&current).unwrap();
        fs::write(current.join(WORKSPACE_FILE), b"unchanged ciphertext").unwrap();
        for original in [
            b"invalid json".to_vec(),
            br#"{"directory":"relative"}"#.to_vec(),
            serde_json::to_vec(&serde_json::json!({
                "directory": legacy.join("data"),
                "unrecognizedField": "must not disappear",
            }))
            .unwrap(),
        ] {
            fs::write(current.join(LOCATOR), &original).unwrap();
            assert!(validate_identity_locator(&current).is_err());
            assert!(migrate_identity_locator(&current, &legacy, &current).is_err());
            assert_eq!(fs::read(current.join(LOCATOR)).unwrap(), original);
            assert_eq!(
                fs::read(current.join(WORKSPACE_FILE)).unwrap(),
                b"unchanged ciphertext"
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn identity_locator_matches_canonical_managed_paths_without_resolving_custom_paths() {
        let root = tempfile::tempdir().unwrap();
        let physical = root.path().join("physical");
        let alias = root.path().join("alias");
        fs::create_dir_all(physical.join("termfaro.kodify.vip")).unwrap();
        std::os::unix::fs::symlink(&physical, &alias).unwrap();
        let canonical = physical.canonicalize().unwrap();
        let legacy = alias.join("app.termato.desktop");
        let current = alias.join("termfaro.kodify.vip");
        fs::write(
            current.join(LOCATOR),
            serde_json::to_vec(&DirectoryLocator {
                directory: canonical.join("app.termato.desktop/data"),
                legacy_directory: None,
            })
            .unwrap(),
        )
        .unwrap();
        migrate_identity_locator(&current, &legacy, &current).unwrap();
        assert_eq!(
            read_locator(&current).unwrap().unwrap().directory,
            canonical.join("termfaro.kodify.vip/data")
        );
    }

    #[test]
    #[cfg(unix)]
    fn identity_locator_never_follows_a_locator_file_symlink() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("app.termato.desktop");
        let current = root.path().join("termfaro.kodify.vip");
        fs::create_dir(&current).unwrap();
        let outside = root.path().join("outside.json");
        let original = serde_json::to_vec(&DirectoryLocator {
            directory: legacy.join("data"),
            legacy_directory: None,
        })
        .unwrap();
        fs::write(&outside, &original).unwrap();
        std::os::unix::fs::symlink(&outside, current.join(LOCATOR)).unwrap();
        assert!(validate_identity_locator(&current).is_err());
        assert!(migrate_identity_locator(&current, &legacy, &current).is_err());
        assert_eq!(fs::read(&outside).unwrap(), original);
        assert!(fs::symlink_metadata(current.join(LOCATOR))
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn named_profile_requires_password_and_never_reinitializes_existing_storage() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        assert!(profile_directory_info(path).is_err());
        let key = crypto::random_key();
        assert!(create_password_profile_storage(path, &key, "abc12").is_err());
        create_password_profile_storage(path, &key, "Abc123").unwrap();
        assert_eq!(
            profile_directory_info(path).unwrap().protection,
            ProtectionMode::Password
        );
        let protected = read_protection(path).unwrap().unwrap();
        let unlock = |password| unlock_profile_key(Some(&protected), password);
        assert!(unlock(None).is_err());
        assert!(unlock(Some("incorrect password")).is_err());
        assert!(
            create_password_profile_storage(path, &crypto::random_key(), "different password")
                .is_err()
        );
        assert_eq!(*unlock(Some("Abc123")).unwrap(), *key);
        assert!(unlock(Some("abc123")).is_err());
    }

    #[test]
    fn default_store_cannot_open_profile_paths() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("profiles");
        let profile = root.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&profile).unwrap();
        assert!(reject_profile_directory(&root, &root).is_err());
        assert!(reject_profile_directory(&root, &profile).is_err());
        assert!(reject_profile_directory(&root, directory.path()).is_ok());
        #[cfg(unix)]
        {
            let alias = directory.path().join("alias");
            std::os::unix::fs::symlink(&profile, &alias).unwrap();
            assert!(reject_profile_directory(&root, &alias).is_err());
        }
    }

    #[test]
    fn import_selection_is_a_bounded_ciphertext_snapshot_and_success_consumes_it_once() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("选择 # 备份.tto");
        let password = "  原文密码 # - 🍅  ";
        let original = workspace();
        let archive = crypto::seal_archive(&workspace_bytes(&original).unwrap(), password).unwrap();
        let bytes = serde_json::to_vec(&archive).unwrap();
        fs::write(&path, &bytes).unwrap();
        let owner = WindowOwner::new("main".into());
        let mut pending = None;
        let selected = select_workspace_import(&path, &mut pending, &owner)
            .unwrap()
            .unwrap();
        assert_eq!(selected.name, "选择 # 备份.tto");
        assert!(uuid::Uuid::parse_str(&selected.id).is_ok());
        let descriptor = serde_json::to_value(&selected).unwrap();
        assert_eq!(descriptor.as_object().unwrap().len(), 2);
        assert!(descriptor.get("id").is_some());
        assert!(descriptor.get("name").is_some());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(decrypt_workspace_import(&mut pending, &selected.id, "a wrong password").is_err());
        assert_eq!(pending.as_ref().unwrap().id, selected.id);

        // Password entry must not reread a path whose contents may have changed since selection.
        fs::write(&path, b"Replaced after the native picker returned").unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(
            decrypt_workspace_import(&mut pending, &selected.id, password).unwrap(),
            original
        );
        assert!(pending.is_none());
        assert!(decrypt_workspace_import(&mut pending, &selected.id, password).is_err());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn active_import_blocks_replacement_until_its_window_closes() {
        let directory = tempfile::tempdir().unwrap();
        let old_path = directory.path().join("old.termato");
        let new_path = directory.path().join("new.tto");
        let password = "import selection password";
        let original = workspace();
        let archive = crypto::seal_archive(&workspace_bytes(&original).unwrap(), password).unwrap();
        let bytes = serde_json::to_vec(&archive).unwrap();
        fs::write(&old_path, &bytes).unwrap();
        fs::write(&new_path, &bytes).unwrap();
        let old_owner = WindowOwner::new("main".into());
        let mut pending = None;
        let old = select_workspace_import(&old_path, &mut pending, &old_owner)
            .unwrap()
            .unwrap();
        assert!(select_workspace_import(&new_path, &mut pending, &old_owner)
            .unwrap()
            .is_none());
        assert_eq!(pending.as_ref().unwrap().id, old.id);
        old_owner.close();
        assert!(decrypt_workspace_import(&mut pending, &old.id, password).is_err());
        assert!(select_workspace_import(&new_path, &mut pending, &old_owner).is_err());
        let owner = WindowOwner::new("main".into());
        let new = select_workspace_import(&new_path, &mut pending, &owner)
            .unwrap()
            .unwrap();
        assert_ne!(old.id, new.id);
        assert!(decrypt_workspace_import(&mut pending, &old.id, password).is_err());
        discard_workspace_import(&mut pending, &old.id);
        assert_eq!(pending.as_ref().unwrap().id, new.id);
        assert_eq!(
            decrypt_workspace_import(&mut pending, &new.id, password).unwrap(),
            original
        );
        let cancelled = select_workspace_import(&old_path, &mut pending, &owner)
            .unwrap()
            .unwrap();
        discard_workspace_import(&mut pending, &cancelled.id);
        discard_workspace_import(&mut pending, &cancelled.id);
        assert!(pending.is_none());
        assert!(decrypt_workspace_import(&mut pending, &cancelled.id, password).is_err());
        assert_eq!(fs::read(old_path).unwrap(), bytes);
        assert_eq!(fs::read(new_path).unwrap(), bytes);
    }

    #[test]
    fn invalid_or_oversized_selection_does_not_stage_an_archive() {
        let directory = tempfile::tempdir().unwrap();
        let invalid_path = directory.path().join("invalid.tto");
        let archive = crypto::seal_archive(
            &workspace_bytes(&workspace()).unwrap(),
            "selected backup password",
        )
        .unwrap();
        let owner = WindowOwner::new("main".into());
        let mut pending = None;
        for invalid in [b"not JSON".to_vec(), b"{}".to_vec()] {
            fs::write(&invalid_path, &invalid).unwrap();
            assert!(select_workspace_import(&invalid_path, &mut pending, &owner).is_err());
            assert!(pending.is_none());
            assert_eq!(fs::read(&invalid_path).unwrap(), invalid);
        }
        let serialized = serde_json::to_value(&archive).unwrap();
        for (field, value) in [
            ("format", serde_json::json!("unrelated")),
            ("version", serde_json::json!(2)),
            ("kdf", serde_json::json!("unbounded-kdf")),
            ("salt", serde_json::json!("invalid salt")),
            ("nonce", serde_json::json!("AAAAAAAAAAAAAAAAAAAAAA==")),
            ("ciphertext", serde_json::json!("AAAA=")),
            ("ciphertext", serde_json::json!("AAAA")),
        ] {
            let mut invalid = serialized.clone();
            invalid[field] = value;
            fs::write(&invalid_path, serde_json::to_vec(&invalid).unwrap()).unwrap();
            assert!(select_workspace_import(&invalid_path, &mut pending, &owner).is_err());
            assert!(pending.is_none());
        }
        let large = fs::File::create(&invalid_path).unwrap();
        large.set_len(crypto::MAX_ARCHIVE_BYTES as u64 + 1).unwrap();
        assert!(select_workspace_import(&invalid_path, &mut pending, &owner).is_err());
        assert!(pending.is_none());
        assert_eq!(
            fs::metadata(&invalid_path).unwrap().len(),
            crypto::MAX_ARCHIVE_BYTES as u64 + 1
        );
    }

    #[test]
    fn opening_a_local_envelope_explains_how_to_access_the_data_directory() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("local.tto");
        let bytes = crypto::seal_local(b"{}", &crypto::random_key()).unwrap();
        fs::write(&path, &bytes).unwrap();
        let owner = WindowOwner::new("main".into());
        let mut pending = None;
        assert_eq!(
            select_workspace_import(&path, &mut pending, &owner)
                .err()
                .as_deref(),
            Some("这是 Termfaro 本地数据文件，请通过数据目录设置使用。")
        );
        assert!(pending.is_none());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn import_selection_rejects_nonregular_paths_without_reading_or_creating_data() {
        let directory = tempfile::tempdir().unwrap();
        let owner = WindowOwner::new("main".into());
        let mut pending = None;
        assert!(select_workspace_import(directory.path(), &mut pending, &owner).is_err());
        assert!(select_workspace_import(
            &directory.path().join("missing.tto"),
            &mut pending,
            &owner
        )
        .is_err());
        #[cfg(unix)]
        {
            use std::{ffi::CString, os::unix::fs::symlink};
            let target = directory.path().join("ordinary.tto");
            let link = directory.path().join("linked.tto");
            fs::write(&target, b"Not read through its link").unwrap();
            symlink(&target, &link).unwrap();
            assert!(select_workspace_import(&link, &mut pending, &owner).is_err());
            let fifo = directory.path().join("pipe.tto");
            let native = CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(native.as_ptr(), 0o600) }, 0);
            assert!(select_workspace_import(&fifo, &mut pending, &owner).is_err());
            assert_eq!(fs::read(&target).unwrap(), b"Not read through its link");
        }
        assert!(pending.is_none());
    }

    #[test]
    fn decrypted_import_still_requires_a_valid_workspace_before_consuming_its_selection() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("invalid-workspace.tto");
        let password = "invalid workspace password";
        let archive =
            crypto::seal_archive(br#"{"version":1,"hosts":"not an array"}"#, password).unwrap();
        let bytes = serde_json::to_vec(&archive).unwrap();
        fs::write(&path, &bytes).unwrap();
        let owner = WindowOwner::new("main".into());
        let mut pending = None;
        let selected = select_workspace_import(&path, &mut pending, &owner)
            .unwrap()
            .unwrap();
        assert!(decrypt_workspace_import(&mut pending, &selected.id, password).is_err());
        assert_eq!(pending.as_ref().unwrap().id, selected.id);
        assert_eq!(fs::read(path).unwrap(), bytes);
        discard_workspace_import(&mut pending, &selected.id);
        assert!(pending.is_none());
    }

    fn saved_leaf() -> SavedWorkspaceNode {
        SavedWorkspaceNode::Leaf {
            kind: SavedWorkspaceConnectionKind::Ssh,
            profile_id: "host1".into(),
            title: " SSH 重复面板 ".into(),
        }
    }

    fn saved_workspace() -> SavedWorkspace {
        SavedWorkspace {
            id: "saved-layout".into(),
            name: " Operations 工作区 ".into(),
            group: "Legacy group name".into(),
            favorite: true,
            created_at: Some(1_800_000_000_123),
            last_used_at: Some(1_800_000_456_789),
            root: SavedWorkspaceNode::Split {
                direction: SavedWorkspaceDirection::Row,
                ratio: 0.37,
                first: Box::new(saved_leaf()),
                second: Box::new(SavedWorkspaceNode::Split {
                    direction: SavedWorkspaceDirection::Column,
                    ratio: 0.62,
                    first: Box::new(SavedWorkspaceNode::Leaf {
                        kind: SavedWorkspaceConnectionKind::Local,
                        profile_id: "missing-local".into(),
                        title: " Local 终端 ".into(),
                    }),
                    second: Box::new(SavedWorkspaceNode::Split {
                        direction: SavedWorkspaceDirection::Row,
                        ratio: 0.85,
                        first: Box::new(SavedWorkspaceNode::Leaf {
                            kind: SavedWorkspaceConnectionKind::Serial,
                            profile_id: "serial-console".into(),
                            title: "串口 console".into(),
                        }),
                        second: Box::new(SavedWorkspaceNode::Leaf {
                            kind: SavedWorkspaceConnectionKind::Sftp,
                            profile_id: "host1".into(),
                            title: "SFTP 同一主机".into(),
                        }),
                    }),
                }),
            },
            focused_index: 3,
        }
    }

    #[test]
    fn saved_split_workspaces_keep_raw_layout_and_references_in_encrypted_archives() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut value = workspace();
        value.saved_workspaces.push(saved_workspace());
        let expected = serde_json::json!({
            "id": "saved-layout", "name": " Operations 工作区 ",
            "group": "Legacy group name", "favorite": true,
            "createdAt": 1_800_000_000_123_u64, "lastUsedAt": 1_800_000_456_789_u64,
            "focusedIndex": 3,
            "root": {
                "type": "split", "direction": "row", "ratio": 0.37,
                "first": {"type":"leaf", "kind":"ssh", "profileId":"host1", "title":" SSH 重复面板 "},
                "second": {
                    "type":"split", "direction":"column", "ratio":0.62,
                    "first":{"type":"leaf", "kind":"local", "profileId":"missing-local", "title":" Local 终端 "},
                    "second":{
                        "type":"split", "direction":"row", "ratio":0.85,
                        "first":{"type":"leaf", "kind":"serial", "profileId":"serial-console", "title":"串口 console"},
                        "second":{"type":"leaf", "kind":"sftp", "profileId":"host1", "title":"SFTP 同一主机"}
                    }
                }
            }
        });
        assert_eq!(
            serde_json::to_value(&value).unwrap()["savedWorkspaces"][0],
            expected
        );
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext
            .windows(b"Operations".len())
            .any(|bytes| bytes == b"Operations"));
        let reopened = load_workspace_file(&path, &mut None, |_| Ok(key)).unwrap();
        assert_eq!(reopened, value);
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        let archive =
            crypto::seal_archive(&workspace_bytes(&value).unwrap(), "split archive password")
                .unwrap();
        assert_eq!(
            workspace_from_bytes(
                &crypto::open_archive(&archive, "split archive password").unwrap()
            )
            .unwrap(),
            value
        );
        let wire = serde_json::to_value(crate::vault::VaultSnapshot {
            workspace: value,
            version: 31,
        })
        .unwrap();
        assert_eq!(wire["workspace"]["savedWorkspaces"][0], expected);
        assert_eq!(wire["version"], 31);
        let legacy =
            workspace_from_bytes(br#"{"version":1,"hosts":[],"snippets":[],"tunnels":[]}"#)
                .unwrap();
        assert!(legacy.saved_workspaces.is_empty());
        assert!(serde_json::to_value(legacy)
            .unwrap()
            .get("savedWorkspaces")
            .is_none());
    }

    #[test]
    fn invalid_saved_workspaces_never_replace_ciphertext_or_accept_runtime_secret_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let original = crypto::seal_local(&workspace_bytes(&workspace()).unwrap(), &key).unwrap();
        atomic_write(&path, &original).unwrap();
        let saved = saved_workspace();
        let mut invalid = vec![
            SavedWorkspace {
                id: "host1".into(),
                ..saved.clone()
            },
            SavedWorkspace {
                name: String::new(),
                ..saved.clone()
            },
            SavedWorkspace {
                name: "x".repeat(161),
                ..saved.clone()
            },
            SavedWorkspace {
                group: "x".repeat(161),
                ..saved.clone()
            },
            SavedWorkspace {
                created_at: Some(8_640_000_000_000_001),
                ..saved.clone()
            },
            SavedWorkspace {
                focused_index: 4,
                ..saved.clone()
            },
            SavedWorkspace {
                root: saved_leaf(),
                focused_index: 0,
                ..saved.clone()
            },
        ];
        for ratio in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.149, 0.851] {
            invalid.push(SavedWorkspace {
                root: SavedWorkspaceNode::Split {
                    direction: SavedWorkspaceDirection::Row,
                    ratio,
                    first: Box::new(saved_leaf()),
                    second: Box::new(saved_leaf()),
                },
                focused_index: 0,
                ..saved.clone()
            });
        }
        for (profile_id, title) in [("", "title"), ("id", ""), ("id\0bad", "title")] {
            invalid.push(SavedWorkspace {
                root: SavedWorkspaceNode::Split {
                    direction: SavedWorkspaceDirection::Column,
                    ratio: 0.15,
                    first: Box::new(SavedWorkspaceNode::Leaf {
                        kind: SavedWorkspaceConnectionKind::Ssh,
                        profile_id: profile_id.into(),
                        title: title.into(),
                    }),
                    second: Box::new(saved_leaf()),
                },
                focused_index: 0,
                ..saved.clone()
            });
        }
        for saved in invalid {
            let mut value = workspace();
            value.saved_workspaces.push(saved);
            assert!(
                save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        let mut duplicated = workspace();
        duplicated.saved_workspaces = vec![saved.clone(), saved.clone()];
        assert!(validate_workspace(&duplicated)
            .unwrap_err()
            .contains("重复 id"));
        duplicated.saved_workspaces = vec![saved.clone(); 10001];
        assert!(validate_workspace(&duplicated)
            .unwrap_err()
            .contains("数量"));
        for (field, content) in [
            ("sessionKey", serde_json::json!("runtime-session")),
            ("password", serde_json::json!("must-not-enter-workspace")),
            ("profile", serde_json::json!({"id":"copied-profile"})),
            ("kind", serde_json::json!("scp")),
        ] {
            let mut wire = serde_json::to_value(&saved).unwrap();
            wire["root"]["first"][field] = content;
            assert!(
                serde_json::from_value::<SavedWorkspace>(wire).is_err(),
                "{field}"
            );
        }
        let mut wire = serde_json::to_value(&saved).unwrap();
        wire["root"]["direction"] = serde_json::json!("horizontal");
        assert!(serde_json::from_value::<SavedWorkspace>(wire).is_err());
        let mut wire = serde_json::to_value(&saved).unwrap();
        wire["focusedIndex"] = serde_json::json!(-1);
        assert!(serde_json::from_value::<SavedWorkspace>(wire).is_err());
    }

    #[test]
    fn saved_workspace_limits_allow_exact_depth_and_pane_boundaries() {
        fn balanced(leaves: usize) -> SavedWorkspaceNode {
            if leaves == 1 {
                return saved_leaf();
            }
            SavedWorkspaceNode::Split {
                direction: SavedWorkspaceDirection::Column,
                ratio: 0.5,
                first: Box::new(balanced(leaves / 2)),
                second: Box::new(balanced(leaves - leaves / 2)),
            }
        }
        let mut saved = saved_workspace();
        for count in [2, 32] {
            saved.root = balanced(count);
            saved.focused_index = count - 1;
            validate_saved_workspace(&saved).unwrap();
        }
        saved.root = balanced(33);
        assert!(validate_saved_workspace(&saved)
            .unwrap_err()
            .contains("2–32"));
        let mut root = saved_leaf();
        for _ in 0..16 {
            root = SavedWorkspaceNode::Split {
                direction: SavedWorkspaceDirection::Row,
                ratio: 0.5,
                first: Box::new(root),
                second: Box::new(saved_leaf()),
            };
        }
        saved.root = root;
        saved.focused_index = 16;
        validate_saved_workspace(&saved).unwrap();
        saved.root = SavedWorkspaceNode::Split {
            direction: SavedWorkspaceDirection::Row,
            ratio: 0.5,
            first: Box::new(saved.root),
            second: Box::new(saved_leaf()),
        };
        assert!(validate_saved_workspace(&saved).unwrap_err().contains("16"));
    }

    fn serial_profile() -> SerialConnection {
        SerialConnection {
            id: "serial-console".into(),
            name: " 调试 Console ".into(),
            group: "实验台".into(),
            port: r"\\.\COM12".into(),
            baud_rate: 2_000_001,
            data_bits: 7,
            stop_bits: 2,
            parity: SerialParity::Even,
            flow_control: SerialFlowControl::Software,
            charset: SerialCharset::ShiftJis,
            line_ending: SerialLineEnding::Crlf,
            local_echo: true,
            favorite: true,
            created_at: None,
            last_used_at: None,
            theme: Some(AppTheme::VscodeAbyss),
        }
    }

    fn snippet(host_ids: Option<Vec<String>>) -> crate::models::Snippet {
        crate::models::Snippet {
            id: "bound-snippet".into(),
            name: " Raw command snippet ".into(),
            command: "printf '%s' '原始命令 # -'".into(),
            group: " Raw group ".into(),
            host_ids,
            icon: None,
        }
    }

    #[test]
    fn snippet_host_bindings_preserve_absence_empty_and_raw_references_through_encryption() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let snippets = vec![
            crate::models::Snippet {
                id: "legacy-snippet".into(),
                ..snippet(None)
            },
            crate::models::Snippet {
                id: "global-snippet".into(),
                icon: Some("command".into()),
                ..snippet(Some(vec![]))
            },
            crate::models::Snippet {
                command: " printf '%s' '原始命令 # -'\r\n\tpwd\n".into(),
                icon: Some(" 🧑🏽‍💻 ☆ ".into()),
                ..snippet(Some(vec!["host1".into(), " missing 主机#id-01 ".into()]))
            },
        ];
        let mut value = workspace();
        value.snippets = snippets;
        let serialized = serde_json::to_value(&value).unwrap();
        assert!(serialized["snippets"][0].get("hostIds").is_none());
        assert!(serialized["snippets"][0].get("icon").is_none());
        assert_eq!(serialized["snippets"][1]["icon"], "command");
        assert_eq!(serialized["snippets"][2]["icon"], " 🧑🏽‍💻 ☆ ");
        assert_eq!(serialized["snippets"][1]["hostIds"], serde_json::json!([]));
        assert_eq!(
            serialized["snippets"][2]["hostIds"],
            serde_json::json!(["host1", " missing 主机#id-01 "])
        );
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext
            .windows(b"hostIds".len())
            .any(|part| part == b"hostIds"));
        assert_eq!(
            load_workspace_file(&path, &mut None, |_| Ok(key)).unwrap(),
            value
        );
        let archive = crypto::seal_archive(
            &workspace_bytes(&value).unwrap(),
            "snippet archive password",
        )
        .unwrap();
        assert_eq!(
            workspace_from_bytes(
                &crypto::open_archive(&archive, "snippet archive password").unwrap()
            )
            .unwrap(),
            value
        );
        let wire = serde_json::to_value(crate::vault::VaultSnapshot {
            workspace: value.clone(),
            version: 17,
        })
        .unwrap();
        assert_eq!(wire["workspace"]["snippets"], serialized["snippets"]);
        let mut without_host = value;
        without_host.hosts.clear();
        validate_workspace(&without_host).unwrap();
        assert_eq!(
            without_host.snippets[2].host_ids.as_ref().unwrap(),
            &["host1", " missing 主机#id-01 "]
        );
        let legacy = workspace_from_bytes(br#"{"version":1,"hosts":[],"tunnels":[],"snippets":[{"id":"old","name":"Old","command":"uname -a","group":""}]}"#).unwrap();
        assert_eq!(legacy.snippets[0].host_ids, None);
        assert_eq!(legacy.snippets[0].icon, None);
        assert!(serde_json::to_value(legacy).unwrap()["snippets"][0]
            .get("hostIds")
            .is_none());
    }

    #[test]
    fn invalid_snippet_host_bindings_never_replace_existing_encrypted_configuration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let original = crypto::seal_local(&workspace_bytes(&workspace()).unwrap(), &key).unwrap();
        atomic_write(&path, &original).unwrap();
        let mut invalid = vec![
            vec![String::new()],
            vec![" ".into()],
            vec!["host\0id".into()],
            vec!["host\nid".into()],
            vec!["host\u{0085}id".into()],
            vec!["host\u{007f}id".into()],
            vec!["h".repeat(129)],
            vec!["界".repeat(43)],
            vec!["same".into(), "same".into()],
        ];
        invalid.push((0..10001).map(|index| format!("host-{index}")).collect());
        for ids in invalid {
            let mut value = workspace();
            value.snippets.push(snippet(Some(ids)));
            assert!(
                save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        for icon in [
            "",
            "x\0y",
            "x\ny",
            "x\u{0085}y",
            "x\u{2028}y",
            "x\u{2029}y",
            &"x".repeat(65),
            &"界".repeat(22),
        ] {
            let mut value = workspace();
            value.snippets.push(crate::models::Snippet {
                icon: Some(icon.into()),
                ..snippet(None)
            });
            assert!(
                save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        for (field, value) in [
            ("hosts", serde_json::json!(["renamed-id"])),
            ("hostIds", serde_json::json!({"ids":["wrapped-id"]})),
        ] {
            let mut wire = serde_json::to_value(snippet(None)).unwrap();
            wire[field] = value;
            assert!(serde_json::from_value::<crate::models::Snippet>(wire).is_err());
        }
    }

    #[test]
    fn snippet_host_reference_bounds_keep_exact_values_without_trimming_or_deduplication() {
        let mut value = workspace();
        value.snippets.push(snippet(Some(vec![
            "x".repeat(128),
            "界".repeat(42),
            " raw-id ".into(),
            "raw-id".into(),
        ])));
        validate_workspace(&value).unwrap();
        let encoded = workspace_bytes(&value).unwrap();
        assert_eq!(workspace_from_bytes(&encoded).unwrap(), value);
        value.snippets[0].host_ids =
            Some((0..10000).map(|index| format!("host-{index}")).collect());
        for icon in ["x".repeat(64), "界".repeat(21), "🧑🏽‍💻".repeat(4)] {
            value.snippets[0].icon = Some(icon);
            validate_workspace(&value).unwrap();
            assert_eq!(
                workspace_from_bytes(&workspace_bytes(&value).unwrap()).unwrap(),
                value
            );
        }
    }

    #[test]
    fn serial_profiles_keep_original_fields_in_encrypted_workspace_and_archives() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let profile = serial_profile();
        let expected = serde_json::json!({
            "id": "serial-console", "name": " 调试 Console ", "group": "实验台",
            "port": r"\\.\COM12", "baudRate": 2_000_001, "dataBits": 7, "stopBits": 2,
            "parity": "even", "flowControl": "software", "charset": "shiftJis",
            "lineEnding": "crlf", "localEcho": true, "favorite": true,
            "theme": "vscode-abyss",
        });
        assert_eq!(serde_json::to_value(&profile).unwrap(), expected);
        let value = Workspace {
            serial_connections: vec![profile],
            ..Workspace::default()
        };
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext
            .windows(b"COM12".len())
            .any(|part| part == b"COM12"));
        let mut cached = None;
        let reopened = load_workspace_file(&path, &mut cached, |_| Ok(key.clone())).unwrap();
        assert_eq!(reopened, value);
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        assert_eq!(
            serde_json::to_value(&reopened).unwrap()["serialConnections"][0],
            expected
        );
        let archive =
            crypto::seal_archive(&workspace_bytes(&value).unwrap(), "serial archive password")
                .unwrap();
        assert_eq!(
            workspace_from_bytes(
                &crypto::open_archive(&archive, "serial archive password").unwrap()
            )
            .unwrap(),
            value
        );
        let snapshot = crate::vault::VaultSnapshot {
            workspace: value.clone(),
            version: 27,
        };
        let wire = serde_json::to_value(snapshot).unwrap();
        assert_eq!(wire["workspace"]["serialConnections"][0], expected);
        assert_eq!(wire["version"], 27);
    }

    #[test]
    fn invalid_serial_profiles_never_replace_saved_ciphertext() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let original = crypto::seal_local(&workspace_bytes(&workspace()).unwrap(), &key).unwrap();
        atomic_write(&path, &original).unwrap();
        let profile = serial_profile();
        for invalid in [
            SerialConnection {
                id: "host1".into(),
                ..profile.clone()
            },
            SerialConnection {
                name: String::new(),
                ..profile.clone()
            },
            SerialConnection {
                port: String::new(),
                ..profile.clone()
            },
            SerialConnection {
                port: "/dev/cu.\nconsole".into(),
                ..profile.clone()
            },
            SerialConnection {
                port: "x".repeat(4097),
                ..profile.clone()
            },
            SerialConnection {
                baud_rate: 0,
                ..profile.clone()
            },
            SerialConnection {
                data_bits: 4,
                ..profile.clone()
            },
            SerialConnection {
                data_bits: 9,
                ..profile.clone()
            },
            SerialConnection {
                stop_bits: 0,
                ..profile.clone()
            },
            SerialConnection {
                stop_bits: 3,
                ..profile.clone()
            },
        ] {
            let mut value = workspace();
            value.serial_connections.push(invalid);
            assert!(
                save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        let mut duplicate = workspace();
        duplicate.serial_connections = vec![profile.clone(), profile.clone()];
        assert!(validate_workspace(&duplicate)
            .unwrap_err()
            .contains("重复 id"));
        let oversized = Workspace {
            serial_connections: vec![profile.clone(); 10001],
            ..Workspace::default()
        };
        assert!(validate_workspace(&oversized).unwrap_err().contains("数量"));
        for (field, invalid) in [
            ("parity", "mark"),
            ("flowControl", "dsrDtr"),
            ("charset", "automatic"),
            ("lineEnding", "automatic"),
        ] {
            let mut wire = serde_json::to_value(&profile).unwrap();
            wire[field] = serde_json::json!(invalid);
            assert!(
                serde_json::from_value::<SerialConnection>(wire).is_err(),
                "{field}"
            );
        }
        let mut renamed = serde_json::to_value(&profile).unwrap();
        renamed["baud"] = serde_json::json!(9600);
        assert!(serde_json::from_value::<SerialConnection>(renamed).is_err());
        let mut highest = profile;
        highest.baud_rate = u32::MAX;
        validate_serial_connection(&highest).unwrap();
    }

    #[test]
    fn empty_host_groups_survive_encrypted_cold_start_and_config_archive() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let value = Workspace {
            groups: [
                GroupIcon::Folder,
                GroupIcon::Server,
                GroupIcon::Database,
                GroupIcon::Cloud,
                GroupIcon::Code,
                GroupIcon::Bookmark,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, icon)| HostGroup {
                name: format!(" 空分组 {index} "),
                icon,
                color: (index != 0).then(|| "#1aB2Cd".into()),
            })
            .collect(),
            ..Workspace::default()
        };
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext
            .windows("空分组".len())
            .any(|bytes| bytes == "空分组".as_bytes()));
        let mut cached = None;
        let reopened = load_workspace_file(&path, &mut cached, |exists| {
            assert!(exists);
            Ok(key.clone())
        })
        .unwrap();
        assert_eq!(reopened, value);
        assert!(reopened.hosts.is_empty());
        assert_eq!(reopened.groups[0].name, " 空分组 0 ");
        assert_eq!(reopened.groups[1].color.as_deref(), Some("#1aB2Cd"));
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        let archive = crypto::seal_archive(
            &workspace_bytes(&value).unwrap(),
            "groups config archive password",
        )
        .unwrap();
        assert_eq!(
            workspace_from_bytes(
                &crypto::open_archive(&archive, "groups config archive password").unwrap()
            )
            .unwrap(),
            value
        );
        let default_icon = workspace_from_bytes(
            br#"{"version":1,"hosts":[],"snippets":[],"tunnels":[],"groups":[{"name":"Empty"}]}"#,
        )
        .unwrap();
        assert_eq!(default_icon.groups[0].icon, GroupIcon::Folder);
        assert_eq!(default_icon.groups[0].color, None);
    }

    #[test]
    fn invalid_host_groups_never_replace_saved_data_or_prime_the_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let original = crypto::seal_local(&workspace_bytes(&workspace()).unwrap(), &key).unwrap();
        atomic_write(&path, &original).unwrap();
        for invalid in [
            HostGroup {
                name: String::new(),
                icon: GroupIcon::Folder,
                color: None,
            },
            HostGroup {
                name: "line\nbreak".into(),
                icon: GroupIcon::Folder,
                color: None,
            },
            HostGroup {
                name: "界".repeat(54),
                icon: GroupIcon::Folder,
                color: None,
            },
            HostGroup {
                name: "bad color".into(),
                icon: GroupIcon::Folder,
                color: Some("#123".into()),
            },
            HostGroup {
                name: "bad color".into(),
                icon: GroupIcon::Folder,
                color: Some("#gg0011".into()),
            },
        ] {
            let mut value = workspace();
            value.groups.push(invalid);
            assert!(
                save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        let duplicate = HostGroup {
            name: "Same name".into(),
            icon: GroupIcon::Cloud,
            color: None,
        };
        let mut value = workspace();
        value.groups = vec![duplicate.clone(), duplicate];
        assert!(save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);

        let mut imported = serde_json::to_value(workspace()).unwrap();
        imported["groups"] = serde_json::json!([{"name":"Unknown icon","icon":"cpu"}]);
        let wire = serde_json::to_vec(&imported).unwrap();
        assert!(workspace_from_bytes(&wire).unwrap_err().contains("cpu"));
        let damaged = crypto::seal_local(&wire, &key).unwrap();
        atomic_write(&path, &damaged).unwrap();
        let mut cached = None;
        assert!(load_workspace_file(&path, &mut cached, |_| Ok(key.clone())).is_err());
        assert!(cached.is_none());
        assert!(save_workspace_file(&path, &workspace(), &mut cached, |_| panic!()).is_err());
        assert_eq!(fs::read(&path).unwrap(), damaged);
    }

    #[test]
    fn local_terminal_profiles_survive_encryption_cold_start_and_archive_with_empty_groups() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let value = Workspace {
            groups: vec![HostGroup {
                name: "Empty group".into(),
                icon: GroupIcon::Folder,
                color: None,
            }],
            local_terminals: vec![LocalTerminal {
                id: "local-profile".into(),
                name: " Local Console ".into(),
                group: "legacy group name".into(),
                working_directory: "C:\\dev\\project path".into(),
                startup_command: "printf '%s\\n' 'hello 世界'\r\n\tpwd".into(),
                favorite: true,
                created_at: None,
                last_used_at: None,
                theme: Some(AppTheme::TokyoNight),
            }],
            ..Workspace::default()
        };
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext
            .windows(b"printf".len())
            .any(|bytes| bytes == b"printf"));
        let mut cached = None;
        let reopened = load_workspace_file(&path, &mut cached, |_| Ok(key.clone())).unwrap();
        assert_eq!(reopened, value);
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        let archive = crypto::seal_archive(
            &workspace_bytes(&value).unwrap(),
            "local terminal archive password",
        )
        .unwrap();
        assert_eq!(
            workspace_from_bytes(
                &crypto::open_archive(&archive, "local terminal archive password").unwrap()
            )
            .unwrap(),
            value
        );
    }

    #[test]
    fn invalid_local_terminal_profiles_never_replace_saved_workspace() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let original = crypto::seal_local(&workspace_bytes(&workspace()).unwrap(), &key).unwrap();
        atomic_write(&path, &original).unwrap();
        let profile = LocalTerminal {
            id: "local-profile".into(),
            name: "Local Console".into(),
            group: String::new(),
            working_directory: String::new(),
            startup_command: "pwd\n\tprintf hello\r\n".into(),
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: None,
        };
        for invalid in [
            LocalTerminal {
                id: "host1".into(),
                ..profile.clone()
            },
            LocalTerminal {
                name: String::new(),
                ..profile.clone()
            },
            LocalTerminal {
                working_directory: "line\nbreak".into(),
                ..profile.clone()
            },
            LocalTerminal {
                startup_command: "pwd\0ignored".into(),
                ..profile.clone()
            },
            LocalTerminal {
                startup_command: "x".repeat(65537),
                ..profile.clone()
            },
        ] {
            let mut value = workspace();
            value.local_terminals.push(invalid);
            assert!(
                save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        let mut value = workspace();
        value.local_terminals = vec![profile.clone(), profile];
        assert!(save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        let mut imported = serde_json::to_value(&value).unwrap();
        imported["localTerminals"][0]["command"] =
            serde_json::json!("renamed field is not accepted");
        assert!(
            workspace_from_bytes(&serde_json::to_vec(&imported).unwrap())
                .unwrap_err()
                .contains("command")
        );
    }

    #[test]
    fn recovered_host_groups_merge_without_rewriting_existing_host_group_values() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        let mut source = workspace();
        source.hosts[0].group = "old group without metadata".into();
        source.groups = vec![HostGroup {
            name: "Old empty group".into(),
            icon: GroupIcon::Database,
            color: Some("#1aB2Cd".into()),
        }];
        source.local_terminals.push(LocalTerminal {
            id: "old-local".into(),
            name: "Old local console".into(),
            group: "Old empty group".into(),
            working_directory: String::new(),
            startup_command: "printf old\n".into(),
            favorite: true,
            created_at: None,
            last_used_at: None,
            theme: Some(AppTheme::Nord),
        });
        source.serial_connections.push(SerialConnection {
            id: "old-serial".into(),
            group: "Old empty group".into(),
            ..serial_profile()
        });
        source.saved_workspaces.push(saved_workspace());
        let original = crypto::seal_local(&workspace_bytes(&source).unwrap(), &old_key).unwrap();
        atomic_write(&default.join(WORKSPACE_FILE), &original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        let key = state.key.as_ref().unwrap().clone();
        let mut live = workspace();
        live.hosts[0].id = "current-host".into();
        live.hosts[0].group = "current group without metadata".into();
        live.groups = vec![HostGroup {
            name: "Current empty group".into(),
            icon: GroupIcon::Bookmark,
            color: None,
        }];
        live.local_terminals.push(LocalTerminal {
            id: "current-local".into(),
            name: "Current local console".into(),
            group: "Current empty group".into(),
            working_directory: "/tmp/current".into(),
            startup_command: "printf current\n".into(),
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: None,
        });
        live.serial_connections.push(SerialConnection {
            id: "current-serial".into(),
            group: "Current empty group".into(),
            port: "/dev/cu.current-console".into(),
            ..serial_profile()
        });
        live.saved_workspaces.push(SavedWorkspace {
            id: "current-layout".into(),
            name: "Current split workspace".into(),
            ..saved_workspace()
        });
        save_workspace_file(
            &current.join(WORKSPACE_FILE),
            &live,
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        recover_legacy_storage_at(&default, &state, |_, _| Ok(old_key), commit_locator).unwrap();
        let merged = read_workspace_readonly(&current, &key).unwrap();
        assert_eq!(merged.hosts, [live.hosts, source.hosts].concat());
        assert_eq!(merged.groups, [live.groups, source.groups].concat());
        assert_eq!(
            merged.local_terminals,
            [live.local_terminals, source.local_terminals].concat()
        );
        assert_eq!(
            merged.serial_connections,
            [live.serial_connections, source.serial_connections].concat()
        );
        assert_eq!(
            merged.saved_workspaces,
            [live.saved_workspaces, source.saved_workspaces].concat()
        );
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert_eq!(pending_legacy_directory(&default).unwrap(), None);
        let saved = fs::read(current.join(WORKSPACE_FILE)).unwrap();
        recover_legacy_storage_at(&default, &state, |_, _| panic!(), |_, _| panic!()).unwrap();
        assert_eq!(fs::read(current.join(WORKSPACE_FILE)).unwrap(), saved);
    }

    #[test]
    fn recovered_split_workspace_conflicts_preserve_current_layout_and_pending_source() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        let source = Workspace {
            saved_workspaces: vec![saved_workspace()],
            ..Workspace::default()
        };
        let original = crypto::seal_local(&workspace_bytes(&source).unwrap(), &old_key).unwrap();
        atomic_write(&default.join(WORKSPACE_FILE), &original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        let mut live = source;
        if let SavedWorkspaceNode::Split { ratio, .. } = &mut live.saved_workspaces[0].root {
            *ratio = 0.42;
        }
        live.saved_workspaces[0].focused_index = 1;
        save_workspace_file(
            &current.join(WORKSPACE_FILE),
            &live,
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        let saved = fs::read(current.join(WORKSPACE_FILE)).unwrap();
        assert!(
            recover_legacy_storage_at(&default, &state, |_, _| Ok(old_key), |_, _| panic!())
                .unwrap_err()
                .contains("不会覆盖")
        );
        assert_eq!(fs::read(current.join(WORKSPACE_FILE)).unwrap(), saved);
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert_eq!(
            pending_legacy_directory(&default).unwrap(),
            Some(default.canonicalize().unwrap())
        );
    }

    #[test]
    fn recovered_snippet_binding_conflicts_do_not_clear_current_scope_or_pending_source() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        let source = Workspace {
            snippets: vec![snippet(Some(vec!["deleted-host".into()]))],
            ..Workspace::default()
        };
        let original = crypto::seal_local(&workspace_bytes(&source).unwrap(), &old_key).unwrap();
        atomic_write(&default.join(WORKSPACE_FILE), &original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        let mut live = source;
        live.snippets[0].host_ids = Some(vec![]);
        save_workspace_file(
            &current.join(WORKSPACE_FILE),
            &live,
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        let saved = fs::read(current.join(WORKSPACE_FILE)).unwrap();
        assert!(
            recover_legacy_storage_at(&default, &state, |_, _| Ok(old_key), |_, _| panic!())
                .unwrap_err()
                .contains("不会覆盖")
        );
        assert_eq!(fs::read(current.join(WORKSPACE_FILE)).unwrap(), saved);
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert_eq!(
            pending_legacy_directory(&default).unwrap(),
            Some(default.canonicalize().unwrap())
        );
    }

    #[test]
    fn conflicting_recovered_host_groups_leave_current_ciphertext_and_pending_source_intact() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        let mut source = Workspace::default();
        source.groups.push(HostGroup {
            name: "Shared name".into(),
            icon: GroupIcon::Folder,
            color: Some("#112233".into()),
        });
        let original = crypto::seal_local(&workspace_bytes(&source).unwrap(), &old_key).unwrap();
        atomic_write(&default.join(WORKSPACE_FILE), &original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        let mut live = source;
        live.groups[0].icon = GroupIcon::Cloud;
        save_workspace_file(
            &current.join(WORKSPACE_FILE),
            &live,
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        let saved = fs::read(current.join(WORKSPACE_FILE)).unwrap();
        assert!(
            recover_legacy_storage_at(&default, &state, |_, _| Ok(old_key), |_, _| panic!())
                .unwrap_err()
                .contains("不会覆盖")
        );
        assert_eq!(fs::read(current.join(WORKSPACE_FILE)).unwrap(), saved);
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert_eq!(
            pending_legacy_directory(&default).unwrap(),
            Some(default.canonicalize().unwrap())
        );
        assert!(state.key.is_some());
    }

    #[test]
    fn conflicting_recovered_local_terminal_profiles_never_replace_current_commands() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        let source = Workspace {
            local_terminals: vec![LocalTerminal {
                id: "local-profile".into(),
                name: "Local console".into(),
                group: String::new(),
                working_directory: String::new(),
                startup_command: "printf old-command\n".into(),
                favorite: false,
                created_at: None,
                last_used_at: None,
                theme: None,
            }],
            ..Workspace::default()
        };
        let original = crypto::seal_local(&workspace_bytes(&source).unwrap(), &old_key).unwrap();
        atomic_write(&default.join(WORKSPACE_FILE), &original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        let mut live = source;
        live.local_terminals[0].startup_command = "printf current-command\n".into();
        save_workspace_file(
            &current.join(WORKSPACE_FILE),
            &live,
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        let saved = fs::read(current.join(WORKSPACE_FILE)).unwrap();
        assert!(
            recover_legacy_storage_at(&default, &state, |_, _| Ok(old_key), |_, _| panic!())
                .unwrap_err()
                .contains("不会覆盖")
        );
        assert_eq!(fs::read(current.join(WORKSPACE_FILE)).unwrap(), saved);
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert_eq!(
            pending_legacy_directory(&default).unwrap(),
            Some(default.canonicalize().unwrap())
        );
        assert!(state.key.is_some());
    }

    #[test]
    fn recovered_serial_profile_conflicts_preserve_ciphertext_and_pending_source() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        let source = Workspace {
            serial_connections: vec![serial_profile()],
            ..Workspace::default()
        };
        let original = crypto::seal_local(&workspace_bytes(&source).unwrap(), &old_key).unwrap();
        atomic_write(&default.join(WORKSPACE_FILE), &original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        let mut live = source;
        live.serial_connections[0].port = "/dev/cu.current".into();
        save_workspace_file(
            &current.join(WORKSPACE_FILE),
            &live,
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        let saved = fs::read(current.join(WORKSPACE_FILE)).unwrap();
        assert!(
            recover_legacy_storage_at(&default, &state, |_, _| Ok(old_key), |_, _| panic!())
                .unwrap_err()
                .contains("不会覆盖")
        );
        assert_eq!(fs::read(current.join(WORKSPACE_FILE)).unwrap(), saved);
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert_eq!(
            pending_legacy_directory(&default).unwrap(),
            Some(default.canonicalize().unwrap())
        );
    }

    #[test]
    fn legacy_startup_preserves_unreadable_source_and_reopens_current_local_data() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let original = b"legacy ciphertext whose key is unavailable";
        fs::write(default.join(WORKSPACE_FILE), original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        let info = bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator)
            .unwrap();
        let target = default.join("data").canonicalize().unwrap();
        assert_eq!(Path::new(&info.directory), target);
        assert_eq!(info.protection, ProtectionMode::Local);
        assert_eq!(
            info.legacy_directory,
            Some(default.canonicalize().unwrap().to_str().unwrap().into())
        );
        assert!(state.key.is_some());
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        save_workspace_file(
            &target.join(WORKSPACE_FILE),
            &workspace(),
            &mut state.key,
            |_| panic!("Automatic data already owns its key"),
        )
        .unwrap();
        let target_bytes = fs::read(target.join(WORKSPACE_FILE)).unwrap();
        let mut restarted = StorageState {
            directory: None,
            key: None,
        };
        let reopened =
            bootstrap_current_storage_at(&default, &device_keys, &mut restarted, |_, _| {
                panic!("A restart uses the committed locator")
            })
            .unwrap();
        assert_eq!(reopened.directory, info.directory);
        assert_eq!(reopened.legacy_directory, info.legacy_directory);
        assert_eq!(
            read_workspace_readonly(&target, restarted.key.as_ref().unwrap()).unwrap(),
            workspace()
        );
        assert_eq!(fs::read(target.join(WORKSPACE_FILE)).unwrap(), target_bytes);
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert!(!target.join("data").exists());
    }

    #[test]
    fn modern_storage_never_switches_directory_on_password_or_missing_device_key() {
        for protection in [ProtectionMode::Local, ProtectionMode::Password] {
            let temporary = tempfile::tempdir().unwrap();
            let default = temporary.path().join("app");
            let device_keys = temporary.path().join("security/device-keys");
            let mut key = None;
            bootstrap_storage_at(&default, &default, &device_keys, &mut key).unwrap();
            encrypted_directory_fixture(&default, key.as_ref().unwrap());
            if protection == ProtectionMode::Password {
                configure_storage_at(
                    &default,
                    &default,
                    &default,
                    &device_keys,
                    &mut key,
                    protection,
                    Some("explicit application password"),
                    |_, _| panic!(),
                )
                .unwrap();
            } else {
                let Some(StorageProtection::Local { id, .. }) = read_protection(&default).unwrap()
                else {
                    panic!()
                };
                crate::device_keys::remove(&device_keys, &id).unwrap();
            }
            let ciphertext = fs::read(default.join(WORKSPACE_FILE)).unwrap();
            let mut state = StorageState {
                directory: None,
                key: None,
            };
            let result =
                bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| {
                    panic!("Modern stores do not change their locator")
                });
            if protection == ProtectionMode::Password {
                let info = result.unwrap();
                assert_eq!(info.protection, ProtectionMode::Password);
                assert_eq!(info.legacy_directory, None);
                assert_eq!(state.directory, Some(default.canonicalize().unwrap()));
            } else {
                assert!(result.is_err());
                assert!(state.directory.is_none());
            }
            assert!(state.key.is_none());
            assert!(!default.join("data").exists());
            assert!(!default.join(LOCATOR).exists());
            assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), ciphertext);
        }
    }

    #[test]
    fn invalid_locator_and_corrupt_protection_never_create_compatibility_data() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let original = b"preserved encrypted data";
        fs::write(default.join(WORKSPACE_FILE), original).unwrap();
        fs::write(default.join(LOCATOR), br#"{"directory":"relative"}"#).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        assert!(
            bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| panic!())
                .is_err()
        );
        fs::remove_file(default.join(LOCATOR)).unwrap();
        fs::write(default.join(PROTECTION_REQUIRED), []).unwrap();
        fs::write(default.join(PROTECTION_FILE), b"broken metadata").unwrap();
        assert!(
            bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| panic!())
                .is_err()
        );
        assert!(!default.join("data").exists());
        assert!(!device_keys.exists());
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
    }

    #[test]
    fn legacy_bootstrap_locator_failure_can_retry_without_reading_or_modifying_source() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let original = b"preserved encrypted data";
        fs::write(default.join(WORKSPACE_FILE), original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        assert!(
            bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| Err(
                "locator write failed".into()
            ))
            .is_err()
        );
        assert!(state.directory.is_none());
        assert!(state.key.is_none());
        assert!(!default.join(LOCATOR).exists());
        let protector = fs::read(default.join("data").join(PROTECTION_FILE)).unwrap();
        let info = bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator)
            .unwrap();
        assert_eq!(info.protection, ProtectionMode::Local);
        assert_eq!(
            fs::read(default.join("data").join(PROTECTION_FILE)).unwrap(),
            protector
        );
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert_eq!(fs::read_dir(device_keys).unwrap().count(), 1);
    }

    #[test]
    fn failed_bootstrap_validation_discards_a_previously_cached_key() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        assert!(state.key.is_some());
        fs::write(default.join(PROTECTION_FILE), b"damaged current protection").unwrap();
        assert!(
            bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| panic!())
                .is_err()
        );
        assert!(state.key.is_none());
        assert!(!default.join("data").exists());
    }

    #[test]
    fn active_local_startup_does_not_validate_noncurrent_legacy_protection() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        fs::write(default.join(WORKSPACE_FILE), b"opaque old ciphertext").unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        let initial =
            bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator)
                .unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        let key = state.key.as_ref().unwrap().clone();
        save_workspace_file(
            &current.join(WORKSPACE_FILE),
            &workspace(),
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        fs::write(default.join(PROTECTION_REQUIRED), []).unwrap();
        fs::write(
            default.join(PROTECTION_FILE),
            b"damaged noncurrent legacy metadata",
        )
        .unwrap();
        let mut restarted = StorageState {
            directory: None,
            key: None,
        };
        let info = bootstrap_current_storage_at(&default, &device_keys, &mut restarted, |_, _| {
            panic!("An active current store does not change its locator")
        })
        .unwrap();
        assert_eq!(info.directory, initial.directory);
        assert_eq!(info.legacy_directory, initial.legacy_directory);
        assert_eq!(info.protection, ProtectionMode::Local);
        assert_eq!(restarted.key.as_ref().unwrap().as_ref(), key.as_ref());
        assert_eq!(
            read_workspace_readonly(&current, &key).unwrap(),
            workspace()
        );
        assert_eq!(
            fs::read(default.join(PROTECTION_FILE)).unwrap(),
            b"damaged noncurrent legacy metadata"
        );
    }

    #[test]
    fn healthy_modern_local_bootstrap_keeps_its_directory_key_and_files() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        let mut key = None;
        bootstrap_storage_at(&default, &default, &device_keys, &mut key).unwrap();
        let key = key.unwrap();
        let originals = encrypted_directory_fixture(&default, &key);
        fs::create_dir(default.join("data")).unwrap();
        fs::write(default.join("data/notes.txt"), b"unrelated folder").unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        let info = bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| {
            panic!("Healthy local storage cannot change its locator")
        })
        .unwrap();
        assert_eq!(info.protection, ProtectionMode::Local);
        assert_eq!(info.legacy_directory, None);
        assert_eq!(info.default_directory, default.to_str().unwrap());
        assert_eq!(state.directory, Some(default.canonicalize().unwrap()));
        assert_eq!(state.key.as_ref().unwrap().as_ref(), key.as_ref());
        assert_eq!(
            fs::read(default.join("data/notes.txt")).unwrap(),
            b"unrelated folder"
        );
        assert!(!default.join(LOCATOR).exists());
        for (name, bytes) in originals {
            assert_eq!(fs::read(default.join(name)).unwrap(), bytes);
        }
        let migrated = temporary.path().join("modern-custom");
        fs::create_dir(&migrated).unwrap();
        let info = configure_storage_at(
            &default,
            &migrated,
            &default,
            &device_keys,
            &mut state.key,
            ProtectionMode::Local,
            None,
            |_, _| panic!(),
        )
        .unwrap();
        assert_eq!(info.default_directory, default.to_str().unwrap());
        assert_eq!(
            directory_info(&migrated, &default, None)
                .unwrap()
                .default_directory,
            default.to_str().unwrap()
        );
        assert_eq!(
            fs::read(default.join("data/notes.txt")).unwrap(),
            b"unrelated folder"
        );
    }

    #[test]
    fn pending_legacy_source_survives_directory_open_and_current_data_migration() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let opened = temporary.path().join("opened");
        let migrated = temporary.path().join("migrated");
        let device_keys = temporary.path().join("security/device-keys");
        for directory in [&default, &opened, &migrated] {
            fs::create_dir(directory).unwrap();
        }
        let original = b"old ciphertext remains independent";
        fs::write(default.join(WORKSPACE_FILE), original).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        let initial =
            bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator)
                .unwrap();
        let selected =
            open_data_directory_at(&opened, &default, &mut state, commit_locator).unwrap();
        assert_eq!(selected.legacy_directory, initial.legacy_directory);
        assert!(state.key.is_none());
        let selected =
            bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| panic!())
                .unwrap();
        assert_eq!(selected.legacy_directory, initial.legacy_directory);
        save_workspace_file(
            &opened.join(WORKSPACE_FILE),
            &workspace(),
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        let info = configure_storage_at(
            &opened,
            &migrated,
            &default,
            &device_keys,
            &mut state.key,
            ProtectionMode::Local,
            None,
            |_, _| panic!(),
        )
        .unwrap();
        assert_eq!(info.legacy_directory, initial.legacy_directory);
        let locator = read_locator(&default).unwrap().unwrap();
        assert_eq!(locator.directory, migrated.canonicalize().unwrap());
        assert_eq!(
            locator.legacy_directory,
            Some(default.canonicalize().unwrap())
        );
        assert_eq!(
            read_workspace_readonly(&migrated, state.key.as_ref().unwrap()).unwrap(),
            workspace()
        );
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
    }

    #[test]
    fn compatibility_directory_collision_is_reported_without_overwriting_any_files() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let target = default.join("data");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir_all(&target).unwrap();
        let original = b"old ciphertext";
        let unrelated = b"user-owned document";
        fs::write(default.join(WORKSPACE_FILE), original).unwrap();
        fs::write(target.join("notes.txt"), unrelated).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        assert!(
            bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| panic!())
                .is_err()
        );
        assert!(state.directory.is_none());
        assert!(state.key.is_none());
        assert!(!default.join(LOCATOR).exists());
        assert!(!device_keys.exists());
        assert_eq!(fs::read(default.join(WORKSPACE_FILE)).unwrap(), original);
        assert_eq!(fs::read(target.join("notes.txt")).unwrap(), unrelated);
    }

    #[cfg(unix)]
    #[test]
    fn compatibility_directory_symlink_is_rejected_without_touching_its_destination() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let outside = temporary.path().join("outside");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(default.join(WORKSPACE_FILE), b"old ciphertext").unwrap();
        std::os::unix::fs::symlink(&outside, default.join("data")).unwrap();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        assert!(
            bootstrap_current_storage_at(&default, &device_keys, &mut state, |_, _| panic!())
                .is_err()
        );
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        assert!(!default.join(LOCATOR).exists());
        assert!(!device_keys.exists());
        assert_eq!(
            fs::read(default.join(WORKSPACE_FILE)).unwrap(),
            b"old ciphertext"
        );
    }

    #[test]
    fn optional_recovery_merges_connections_and_credentials_preserving_current_settings_and_source()
    {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        encrypted_directory_fixture(&default, &old_key);
        let mut source = workspace();
        source.hosts[0].credential_id = Some("saved-password".into());
        source.snippets.push(crate::models::Snippet {
            id: "old-snippet".into(),
            name: "old command".into(),
            command: "uname -a".into(),
            group: String::new(),
            host_ids: Some(vec!["host1".into(), "deleted-legacy-host".into()]),
            icon: Some(" 🧑🏽‍💻 ☆ ".into()),
        });
        source.tunnels.push(Tunnel {
            id: "old-tunnel".into(),
            name: "old tunnel".into(),
            host_id: "host1".into(),
            kind: TunnelKind::Local,
            listen_port: 8181,
            destination_host: "localhost".into(),
            destination_port: 80,
        });
        atomic_write(
            &default.join(WORKSPACE_FILE),
            &crypto::seal_local(&workspace_bytes(&source).unwrap(), &old_key).unwrap(),
        )
        .unwrap();
        fs::write(
            default.join("vault.json"),
            serde_json::to_vec(&vault_config()).unwrap(),
        )
        .unwrap();
        let originals: Vec<_> = DATA_FILES
            .into_iter()
            .chain(["vault.json"])
            .map(|name| (name, fs::read(default.join(name)).unwrap()))
            .collect();
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        let key = state.key.as_ref().unwrap().clone();
        let mut live = workspace();
        live.hosts[0].id = "new-host".into();
        live.hosts[0].name = "new connection".into();
        atomic_write(
            &current.join(WORKSPACE_FILE),
            &crypto::seal_local(&workspace_bytes(&live).unwrap(), &key).unwrap(),
        )
        .unwrap();
        atomic_write(&current.join(CREDENTIALS_FILE), &crypto::seal_local(br#"{"version":1,"credentials":[{"kind":"password","id":"current-password","name":"Current","username":"new-user"}],"passwords":{"current-password":"current secret"}}"#, &key).unwrap()).unwrap();
        save_preferences_file(
            &current,
            &UiPreferences {
                theme: AppTheme::Dracula,
                ..UiPreferences::default()
            },
            &key,
        )
        .unwrap();
        atomic_write(
            &current.join(VAULT_FILE),
            &crypto::seal_local(&serde_json::to_vec(&vault_config()).unwrap(), &key).unwrap(),
        )
        .unwrap();
        let settings: Vec<_> = [PREFERENCES_FILE, VAULT_FILE, PROTECTION_FILE]
            .into_iter()
            .map(|name| (name, fs::read(current.join(name)).unwrap()))
            .collect();
        let info = recover_legacy_storage_at(
            &default,
            &state,
            |account, create| {
                assert_eq!(account, KEY_ACCOUNT);
                assert!(!create);
                Ok(old_key.clone())
            },
            commit_locator,
        )
        .unwrap();
        assert_eq!(info.legacy_directory, None);
        assert_eq!(info.protection, ProtectionMode::Local);
        assert_eq!(state.key.as_ref().unwrap().as_ref(), key.as_ref());
        let merged = read_workspace_readonly(&current, &key).unwrap();
        assert_eq!(merged.hosts.len(), 2);
        assert_eq!(merged.hosts[0], live.hosts[0]);
        assert_eq!(merged.hosts[1], source.hosts[0]);
        assert_eq!(merged.snippets, source.snippets);
        assert_eq!(merged.tunnels, source.tunnels);
        let credentials =
            crypto::open_local(&fs::read(current.join(CREDENTIALS_FILE)).unwrap(), &key).unwrap();
        let credentials: serde_json::Value = serde_json::from_slice(&credentials).unwrap();
        assert_eq!(credentials["credentials"].as_array().unwrap().len(), 2);
        assert_eq!(
            credentials["passwords"]["current-password"],
            "current secret"
        );
        assert_eq!(
            credentials["passwords"]["saved-password"],
            "secret kept encrypted during migration"
        );
        for (name, bytes) in settings {
            assert_eq!(fs::read(current.join(name)).unwrap(), bytes);
        }
        for (name, bytes) in originals {
            assert_eq!(fs::read(default.join(name)).unwrap(), bytes);
        }
        recover_legacy_storage_at(
            &default,
            &state,
            |_, _| panic!("Completed recovery never reads native storage"),
            |_, _| panic!(),
        )
        .unwrap();
        assert_eq!(read_workspace_readonly(&current, &key).unwrap(), merged);
        let migrated = temporary.path().join("after-import");
        fs::create_dir(&migrated).unwrap();
        let mut key = Some(key);
        let info = configure_storage_at(
            &current,
            &migrated,
            &default,
            &device_keys,
            &mut key,
            ProtectionMode::Local,
            None,
            |_, _| panic!(),
        )
        .unwrap();
        assert_eq!(info.legacy_directory, None);
        assert_eq!(
            info.default_directory,
            default.join("data").to_str().unwrap()
        );
        assert_eq!(
            directory_info(&migrated, &default, None)
                .unwrap()
                .default_directory,
            info.default_directory
        );
        assert_eq!(
            read_workspace_readonly(&migrated, key.as_ref().unwrap()).unwrap(),
            merged
        );
    }

    #[test]
    fn optional_recovery_retry_after_locator_failure_is_idempotent_and_source_is_immutable() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        let originals = encrypted_directory_fixture(&default, &old_key);
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        assert!(recover_legacy_storage_at(
            &default,
            &state,
            |_, _| Ok(old_key.clone()),
            |_, _| Err("locator failure".into())
        )
        .unwrap_err()
        .contains("已导入"));
        assert!(pending_legacy_directory(&default).unwrap().is_some());
        let merged = read_workspace_readonly(&current, state.key.as_ref().unwrap()).unwrap();
        assert_eq!(merged, workspace());
        recover_legacy_storage_at(&default, &state, |_, _| Ok(old_key.clone()), commit_locator)
            .unwrap();
        assert_eq!(
            read_workspace_readonly(&current, state.key.as_ref().unwrap()).unwrap(),
            merged
        );
        assert_eq!(
            crate::credentials::read_credentials_file(
                &current.join(CREDENTIALS_FILE),
                state.key.as_ref().unwrap()
            )
            .unwrap()
            .len(),
            1
        );
        assert!(pending_legacy_directory(&default).unwrap().is_none());
        for (name, bytes) in originals {
            assert_eq!(fs::read(default.join(name)).unwrap(), bytes);
        }
    }

    #[test]
    fn optional_recovery_denial_and_conflicts_leave_current_data_and_pending_intact() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&default).unwrap();
        let old_key = crypto::random_key();
        let originals = encrypted_directory_fixture(&default, &old_key);
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&default, &device_keys, &mut state, commit_locator).unwrap();
        let current = state.directory.as_ref().unwrap().clone();
        assert!(recover_legacy_storage_at(
            &default,
            &state,
            |_, _| Err("authorization cancelled".into()),
            |_, _| panic!()
        )
        .is_err());
        assert!(!current.join(WORKSPACE_FILE).exists());
        assert!(state.key.is_some());
        let mut live = workspace();
        live.hosts[0].name = "same ID with newer content".into();
        let bytes = crypto::seal_local(
            &workspace_bytes(&live).unwrap(),
            state.key.as_ref().unwrap(),
        )
        .unwrap();
        atomic_write(&current.join(WORKSPACE_FILE), &bytes).unwrap();
        assert!(recover_legacy_storage_at(
            &default,
            &state,
            |_, _| Ok(old_key.clone()),
            |_, _| panic!()
        )
        .unwrap_err()
        .contains("不会覆盖"));
        assert_eq!(fs::read(current.join(WORKSPACE_FILE)).unwrap(), bytes);
        assert!(!current.join(CREDENTIALS_FILE).exists());
        assert!(pending_legacy_directory(&default).unwrap().is_some());
        for (name, bytes) in originals {
            assert_eq!(fs::read(default.join(name)).unwrap(), bytes);
        }
    }

    #[test]
    fn credential_storage_selection_preserves_old_preferences_and_other_fields() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let old = br#"{"theme":"dracula","language":"en"}"#;
        let preferences = parse_preferences(old).unwrap();
        assert_eq!(serde_json::to_vec(&preferences).unwrap(), old);
        assert_eq!(
            credential_storage(directory.path(), &key).unwrap(),
            CredentialStorage::File
        );
        save_preferences_file(directory.path(), &preferences, &key).unwrap();
        let selected = CredentialStorage::Keychain {
            id: uuid::Uuid::new_v4().to_string(),
        };
        set_credential_storage(directory.path(), &key, &selected).unwrap();
        assert_eq!(
            credential_storage(directory.path(), &key).unwrap(),
            selected
        );
        let loaded = read_preferences_file(directory.path(), Some(&key)).unwrap();
        assert_eq!(loaded.theme, AppTheme::Dracula);
        assert_eq!(loaded.language, Some(Language::En));
        let ciphertext = fs::read(directory.path().join(PREFERENCES_FILE)).unwrap();
        assert!(set_credential_storage(
            directory.path(),
            &key,
            &CredentialStorage::Keychain {
                id: "../key".into()
            }
        )
        .is_err());
        assert_eq!(
            fs::read(directory.path().join(PREFERENCES_FILE)).unwrap(),
            ciphertext
        );
        for wire in [
            br#"{"theme":"system","credentialStorage":{"kind":"unknown"}}"#.as_slice(),
            br#"{"theme":"system","credentialStorage":{"kind":"keychain","id":"invalid"}}"#
                .as_slice(),
        ] {
            assert!(parse_preferences(wire).is_err());
        }
        set_credential_storage(directory.path(), &key, &CredentialStorage::File).unwrap();
        assert_eq!(
            serde_json::to_vec(&read_preferences_file(directory.path(), Some(&key)).unwrap())
                .unwrap(),
            old
        );
    }

    #[test]
    fn selected_keychain_ignores_inactive_file_during_bootstrap_while_file_mode_validates_it() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.as_ref().unwrap().clone();
        encrypted_directory_fixture(&data, &key);
        set_credential_storage(
            &data,
            &key,
            &CredentialStorage::Keychain {
                id: uuid::Uuid::new_v4().to_string(),
            },
        )
        .unwrap();
        let inactive = b"damaged inactive credential copy";
        fs::write(data.join(CREDENTIALS_FILE), inactive).unwrap();
        cached = None;
        let info = bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        assert_eq!(info.protection, ProtectionMode::Local);
        assert!(cached.is_some());
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| panic!()).unwrap(),
            workspace()
        );
        assert_eq!(fs::read(data.join(CREDENTIALS_FILE)).unwrap(), inactive);
        set_credential_storage(&data, &key, &CredentialStorage::File).unwrap();
        cached = None;
        assert!(bootstrap_storage_at(&data, &data, &device_keys, &mut cached).is_err());
        assert!(cached.is_none());
        assert_eq!(fs::read(data.join(CREDENTIALS_FILE)).unwrap(), inactive);
    }

    #[test]
    fn explicit_legacy_migration_reads_old_key_once_rotates_and_restarts_without_provider() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&data).unwrap();
        let old_key = crypto::random_key();
        let files = encrypted_directory_fixture(&data, &old_key);
        let mut cached = None;
        assert_eq!(
            bootstrap_storage_at(&data, &data, &device_keys, &mut cached)
                .unwrap()
                .protection,
            ProtectionMode::Keychain
        );
        assert!(cached.is_none());
        let info = migrate_legacy_storage_at(
            &data,
            &data,
            &device_keys,
            &mut cached,
            |account, create| {
                assert_eq!(account, KEY_ACCOUNT);
                assert!(!create);
                Ok(old_key.clone())
            },
        )
        .unwrap();
        assert_eq!(info.protection, ProtectionMode::Local);
        let new_key = cached.as_ref().unwrap().clone();
        assert_ne!(new_key.as_ref(), old_key.as_ref());
        for (name, original) in files {
            let migrated = fs::read(data.join(name)).unwrap();
            assert!(crypto::open_local(&migrated, &old_key).is_err());
            assert_eq!(
                crypto::open_local(&migrated, &new_key).unwrap().as_slice(),
                crypto::open_local(&original, &old_key).unwrap().as_slice()
            );
        }
        cached = None;
        migrate_legacy_storage_at(&data, &data, &device_keys, &mut cached, |_, _| {
            panic!("A completed legacy migration never reopens the system provider")
        })
        .unwrap();
        assert_eq!(cached.as_ref().unwrap().as_ref(), new_key.as_ref());
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| panic!()).unwrap(),
            workspace()
        );
    }

    #[test]
    fn denied_or_invalid_legacy_recovery_never_changes_existing_ciphertext() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&data).unwrap();
        let key = crypto::random_key();
        let files = encrypted_directory_fixture(&data, &key);
        let mut cached = None;
        assert!(
            migrate_legacy_storage_at(&data, &data, &device_keys, &mut cached, |_, create| {
                assert!(!create);
                Err("system authorization denied".into())
            })
            .is_err()
        );
        assert!(cached.is_none());
        assert!(
            migrate_legacy_storage_at(&data, &data, &device_keys, &mut cached, |_, _| {
                Ok(crypto::random_key())
            })
            .is_err()
        );
        assert!(cached.is_none());
        for (name, bytes) in files {
            assert_eq!(fs::read(data.join(name)).unwrap(), bytes);
        }
        assert!(!data.join(PROTECTION_FILE).exists());
        assert!(!data.join(PROTECTION_REQUIRED).exists());
        assert!(!device_keys.exists());
    }

    #[test]
    fn explicit_keychain_metadata_migrates_using_its_original_account() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&data).unwrap();
        let old_key = crypto::random_key();
        encrypted_directory_fixture(&data, &old_key);
        let account = format!("storage-key-{}", uuid::Uuid::new_v4());
        let old_protection = StorageProtection::Keychain {
            version: 1,
            account: account.clone(),
        };
        commit_protection(&data, &serde_json::to_vec(&old_protection).unwrap()).unwrap();
        let mut cached = None;
        migrate_legacy_storage_at(
            &data,
            &data,
            &device_keys,
            &mut cached,
            |requested, create| {
                assert_eq!(requested, account);
                assert!(!create);
                Ok(old_key.clone())
            },
        )
        .unwrap();
        assert_eq!(current_protection(&data).unwrap(), ProtectionMode::Local);
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| panic!()).unwrap(),
            workspace()
        );
    }

    #[test]
    fn legacy_recovery_cannot_change_a_password_protected_store() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        encrypted_directory_fixture(&data, cached.as_ref().unwrap());
        configure_storage_at(
            &data,
            &data,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Password,
            Some("configured application password"),
            |_, _| panic!(),
        )
        .unwrap();
        let protection = fs::read(data.join(PROTECTION_FILE)).unwrap();
        let ciphertext = fs::read(data.join(WORKSPACE_FILE)).unwrap();
        let key = cached.as_ref().unwrap().clone();
        assert!(
            migrate_legacy_storage_at(&data, &data, &device_keys, &mut cached, |_, _| {
                panic!("The legacy recovery command cannot access another protection provider")
            })
            .is_err()
        );
        assert_eq!(cached.as_ref().unwrap().as_ref(), key.as_ref());
        assert_eq!(fs::read(data.join(PROTECTION_FILE)).unwrap(), protection);
        assert_eq!(fs::read(data.join(WORKSPACE_FILE)).unwrap(), ciphertext);
    }

    #[test]
    fn automatic_local_storage_opens_saves_and_restarts_without_configuration_or_unlock() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        let info = bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        assert_eq!(info.protection, ProtectionMode::Local);
        require_configured_for_save(&data, &cached).unwrap();
        let key = cached.as_ref().unwrap().clone();
        let files = encrypted_directory_fixture(&data, &key);
        save_workspace_file(
            &data.join(WORKSPACE_FILE),
            &workspace(),
            &mut cached,
            |_| panic!("The application already owns its automatic local key"),
        )
        .unwrap();
        let preferences = UiPreferences {
            theme: AppTheme::Nord,
            ..UiPreferences::default()
        };
        save_preferences_file(&data, &preferences, &key).unwrap();
        let credentials =
            crate::credentials::read_credentials_file(&data.join(CREDENTIALS_FILE), &key).unwrap();
        assert_eq!(credentials.len(), 1);
        let protector = fs::read(data.join(PROTECTION_FILE)).unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&protector).unwrap();
        assert_eq!(wire.as_object().unwrap().len(), 3);
        assert_eq!(wire["protection"], "local");
        let id = wire["id"].as_str().unwrap();
        let key_file = device_keys.join(format!("{id}.key"));
        assert_eq!(fs::read(&key_file).unwrap(), key.as_ref());
        assert_eq!(fs::read_dir(&data).unwrap().count(), DATA_FILES.len() + 2);
        assert_eq!(fs::read_dir(&device_keys).unwrap().count(), 1);

        cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        require_configured_for_save(&data, &cached).unwrap();
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| panic!(
                "No provider or unlock on restart"
            ))
            .unwrap(),
            workspace()
        );
        assert_eq!(
            crate::credentials::read_credentials_file(
                &data.join(CREDENTIALS_FILE),
                cached.as_ref().unwrap()
            )
            .unwrap(),
            credentials
        );
        assert_eq!(
            read_preferences_file(&data, cached.as_deref()).unwrap(),
            preferences
        );
        assert_eq!(fs::read(data.join(PROTECTION_FILE)).unwrap(), protector);
        assert_eq!(fs::read(&key_file).unwrap(), key.as_ref());
        assert_eq!(
            fs::read(data.join(CREDENTIALS_FILE)).unwrap(),
            files
                .iter()
                .find(|(name, _)| name == CREDENTIALS_FILE)
                .unwrap()
                .1
        );
    }

    #[test]
    fn automatic_local_storage_never_replaces_missing_keys_or_caches_damaged_data() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.as_ref().unwrap().clone();
        let files = encrypted_directory_fixture(&data, &key);
        let protector = fs::read(data.join(PROTECTION_FILE)).unwrap();
        let StorageProtection::Local { id, .. } = read_protection(&data).unwrap().unwrap() else {
            panic!()
        };
        let file = device_keys.join(format!("{id}.key"));
        fs::remove_file(&file).unwrap();
        assert!(bootstrap_storage_at(&data, &data, &device_keys, &mut cached).is_err());
        assert!(cached.is_none());
        assert!(!file.exists());
        assert_eq!(fs::read_dir(&device_keys).unwrap().count(), 0);
        for (name, bytes) in &files {
            assert_eq!(fs::read(data.join(name)).unwrap(), *bytes);
        }
        for bytes in [vec![7; 31], vec![7; 32], vec![7; 33]] {
            atomic_write(&file, &bytes).unwrap();
            assert!(bootstrap_storage_at(&data, &data, &device_keys, &mut cached).is_err());
            assert!(cached.is_none());
            assert_eq!(fs::read(&file).unwrap(), bytes);
            assert_eq!(fs::read(data.join(PROTECTION_FILE)).unwrap(), protector);
        }
        atomic_write(&file, key.as_ref()).unwrap();
        for (name, bytes) in files
            .iter()
            .filter(|(name, _)| name != CONNECTION_LOGS_FILE && name != HEALTH_SCAN_HISTORY_FILE)
        {
            atomic_write(&data.join(name), b"damaged encrypted payload").unwrap();
            assert!(
                bootstrap_storage_at(&data, &data, &device_keys, &mut cached).is_err(),
                "{name}"
            );
            assert!(cached.is_none());
            assert_eq!(
                fs::read(data.join(name)).unwrap(),
                b"damaged encrypted payload"
            );
            atomic_write(&data.join(name), bytes).unwrap();
        }
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        assert_eq!(cached.unwrap().as_ref(), key.as_ref());
    }

    #[test]
    fn app_lock_is_optional_and_switching_away_from_local_rotates_the_data_key() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let original_key = cached.as_ref().unwrap().clone();
        encrypted_directory_fixture(&data, &original_key);
        let password = "optional app security password";
        configure_storage_at(
            &data,
            &data,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Password,
            Some(password),
            |_, _| panic!("A password app lock never uses the OS store"),
        )
        .unwrap();
        let encrypted = fs::read(data.join(WORKSPACE_FILE)).unwrap();
        assert!(crypto::open_local(&encrypted, &original_key).is_err());
        let password_key = cached.as_ref().unwrap().clone();
        assert_ne!(password_key.as_ref(), original_key.as_ref());
        let info = bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        assert_eq!(info.protection, ProtectionMode::Password);
        assert!(cached.is_none());
        assert_eq!(fs::read(data.join(WORKSPACE_FILE)).unwrap(), encrypted);
        let protector = read_protection(&data).unwrap();
        let opened = unlock_data_key(
            &data,
            &device_keys,
            protector.as_ref(),
            Some(password),
            |_, _| panic!("Only the chosen app password may unlock"),
        )
        .unwrap();
        cached = Some(opened);
        load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| panic!()).unwrap();
        configure_storage_at(
            &data,
            &data,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Local,
            None,
            |_, _| panic!("Removing the password lock uses a local device key"),
        )
        .unwrap();
        let local_key = cached.as_ref().unwrap().clone();
        assert_ne!(local_key.as_ref(), password_key.as_ref());
        assert!(
            crypto::open_local(&fs::read(data.join(WORKSPACE_FILE)).unwrap(), &password_key)
                .is_err()
        );
        cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        assert_eq!(cached.as_ref().unwrap().as_ref(), local_key.as_ref());
        assert_eq!(fs::read_dir(&device_keys).unwrap().count(), 2);

        configure_storage_at(
            &data,
            &data,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Keychain,
            None,
            |_, key| {
                assert_ne!(key, local_key.as_ref());
                Ok(())
            },
        )
        .unwrap();
        let info = bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        assert_eq!(info.protection, ProtectionMode::Keychain);
        assert!(cached.is_none());
    }

    #[test]
    fn local_data_directory_migration_preserves_encrypted_files_and_external_device_key() {
        let temporary = tempfile::tempdir().unwrap();
        let original = temporary.path().join("original");
        let target = temporary.path().join("target");
        fs::create_dir(&target).unwrap();
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&original, &original, &device_keys, &mut cached).unwrap();
        let key = cached.as_ref().unwrap().clone();
        let files = encrypted_directory_fixture(&original, &key);
        let protector = fs::read(original.join(PROTECTION_FILE)).unwrap();
        configure_storage_at(
            &original,
            &target,
            &original,
            &device_keys,
            &mut cached,
            ProtectionMode::Local,
            None,
            |_, _| panic!(),
        )
        .unwrap();
        assert_eq!(
            stored_directory(&original).unwrap(),
            target.canonicalize().unwrap()
        );
        assert_eq!(fs::read(target.join(PROTECTION_FILE)).unwrap(), protector);
        for (name, bytes) in files {
            assert_eq!(fs::read(target.join(&name)).unwrap(), bytes);
            assert!(!original.join(name).exists());
        }
        assert_eq!(fs::read_dir(&target).unwrap().count(), DATA_FILES.len() + 2);
        assert_eq!(fs::read_dir(&device_keys).unwrap().count(), 1);
        cached = None;
        bootstrap_storage_at(&target, &original, &device_keys, &mut cached).unwrap();
        assert_eq!(cached.unwrap().as_ref(), key.as_ref());
    }

    #[test]
    fn failed_local_conversion_before_locator_commit_cleans_only_its_unreferenced_device_key() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let target = temporary.path().join("target");
        fs::create_dir(&data).unwrap();
        fs::create_dir(&target).unwrap();
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        configure_storage_at(
            &data,
            &data,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Password,
            Some("original application password"),
            |_, _| panic!(),
        )
        .unwrap();
        let original_key = cached.as_ref().unwrap().clone();
        let files = encrypted_directory_fixture(&data, &original_key);
        let original_protection = fs::read(data.join(PROTECTION_FILE)).unwrap();
        fs::create_dir(data.join(LOCATOR)).unwrap();
        assert!(configure_storage_at(
            &data,
            &target,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Local,
            None,
            |_, _| panic!()
        )
        .is_err());
        assert_eq!(cached.as_ref().unwrap().as_ref(), original_key.as_ref());
        assert_eq!(
            fs::read(data.join(PROTECTION_FILE)).unwrap(),
            original_protection
        );
        for (name, bytes) in files {
            assert_eq!(fs::read(data.join(name)).unwrap(), bytes);
        }
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        assert_eq!(fs::read_dir(device_keys).unwrap().count(), 0);
    }

    #[test]
    fn storage_destinations_cannot_include_device_secrets_or_runtime_key_directories() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.as_ref().unwrap().clone();
        let files = encrypted_directory_fixture(&data, &key);
        let protection = fs::read(data.join(PROTECTION_FILE)).unwrap();
        for target in [
            device_keys.clone(),
            device_keys.parent().unwrap().to_path_buf(),
            temporary.path().to_path_buf(),
            data.join("runtime-keys"),
            data.join("runtime-ssh/user"),
        ] {
            fs::create_dir_all(&target).unwrap();
            assert!(validate_data_destination(&data, &device_keys, &target).is_err());
            assert!(configure_storage_at(
                &data,
                &target,
                &data,
                &device_keys,
                &mut cached,
                ProtectionMode::Local,
                None,
                |_, _| panic!()
            )
            .is_err());
            assert_eq!(cached.as_ref().unwrap().as_ref(), key.as_ref());
            assert_eq!(fs::read(data.join(PROTECTION_FILE)).unwrap(), protection);
            for (name, bytes) in &files {
                assert_eq!(fs::read(data.join(name)).unwrap(), *bytes);
            }
            assert!(!data.join(LOCATOR).exists());
        }
    }

    #[test]
    fn startup_rejects_private_directories_before_migrating_legacy_names() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&data).unwrap();
        for target in [
            device_keys.clone(),
            device_keys.parent().unwrap().to_path_buf(),
            data.join("runtime-keys"),
            data.join("runtime-ssh/user"),
        ] {
            fs::create_dir_all(&target).unwrap();
            let original = b"Unrelated data must remain at its original path";
            let legacy = target.join(crate::storage_files::LEGACY_ALL[0]);
            fs::write(&legacy, original).unwrap();
            let locator = serde_json::to_vec(&DirectoryLocator {
                directory: target.clone(),
                legacy_directory: None,
            })
            .unwrap();
            fs::write(data.join(LOCATOR), &locator).unwrap();
            let mut state = StorageState {
                directory: None,
                key: Some(Zeroizing::new([91; 32])),
            };
            assert!(
                bootstrap_current_storage_at(&data, &device_keys, &mut state, |_, _| {
                    panic!("An invalid destination must not commit a locator")
                })
                .is_err()
            );
            assert!(state.key.is_none());
            assert!(configure_storage_at(
                &target,
                &data,
                &data,
                &device_keys,
                &mut state.key,
                ProtectionMode::Local,
                None,
                |_, _| panic!("An invalid source must not access Keychain")
            )
            .is_err());
            assert!(migrate_legacy_storage_at(
                &target,
                &data,
                &device_keys,
                &mut state.key,
                |_, _| panic!("An invalid source must not access Keychain")
            )
            .is_err());
            assert_eq!(fs::read(&legacy).unwrap(), original);
            assert!(!target.join(WORKSPACE_FILE).exists());
            assert_eq!(fs::read(data.join(LOCATOR)).unwrap(), locator);
        }
    }

    #[test]
    fn startup_converts_legacy_names_and_reopens_all_data_without_new_keys() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.unwrap();
        let files = encrypted_directory_fixture(&data, &key);
        let protection = fs::read(data.join(PROTECTION_FILE)).unwrap();
        let key_files: Vec<_> = fs::read_dir(&device_keys)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        for (legacy, current) in crate::storage_files::LEGACY_ALL.into_iter().zip(DATA_FILES) {
            fs::rename(data.join(current), data.join(legacy)).unwrap();
        }
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        let info =
            bootstrap_current_storage_at(&data, &device_keys, &mut state, commit_locator).unwrap();
        assert_eq!(info.protection, ProtectionMode::Local);
        assert_eq!(state.key.as_deref(), Some(&*key));
        for (name, bytes) in &files {
            assert_eq!(fs::read(data.join(name)).unwrap(), *bytes);
        }
        assert!(crate::storage_files::LEGACY_ALL
            .into_iter()
            .all(|name| !data.join(name).exists()));
        assert_eq!(fs::read(data.join(PROTECTION_FILE)).unwrap(), protection);
        assert_eq!(
            fs::read_dir(&device_keys)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect::<Vec<_>>(),
            key_files
        );
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut state.key, |_| panic!(
                "Existing automatic key must be reused"
            ))
            .unwrap(),
            workspace()
        );
        assert_eq!(
            read_preferences_file(&data, state.key.as_deref())
                .unwrap()
                .theme,
            AppTheme::Nord
        );
        let mut changed = workspace();
        changed.hosts[0].note = " Updated # 原文 ".into();
        save_workspace_file(
            &data.join(WORKSPACE_FILE),
            &changed,
            &mut state.key,
            |_| panic!(),
        )
        .unwrap();
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut state.key, |_| panic!()).unwrap(),
            changed
        );
        assert!(crate::storage_files::LEGACY_ALL
            .into_iter()
            .all(|name| !data.join(name).exists()));
        state.key = None;
        bootstrap_current_storage_at(&data, &device_keys, &mut state, commit_locator).unwrap();
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut state.key, |_| panic!()).unwrap(),
            changed
        );
    }

    #[test]
    fn password_store_filename_conversion_does_not_require_unlocking_or_change_its_protection() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("app");
        fs::create_dir(&data).unwrap();
        let device_keys = temporary.path().join("security/device-keys");
        let password = "original master password";
        let mut cached = None;
        configure_storage_at(
            &data,
            &data,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Password,
            Some(password),
            |_, _| panic!("No OS secret operation"),
        )
        .unwrap();
        let key = cached.unwrap();
        let files = encrypted_directory_fixture(&data, &key);
        let protection = fs::read(data.join(PROTECTION_FILE)).unwrap();
        for (legacy, current) in crate::storage_files::LEGACY_ALL.into_iter().zip(DATA_FILES) {
            fs::rename(data.join(current), data.join(legacy)).unwrap();
        }
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        let info =
            bootstrap_current_storage_at(&data, &device_keys, &mut state, commit_locator).unwrap();
        assert_eq!(info.protection, ProtectionMode::Password);
        assert!(state.key.is_none());
        assert_eq!(fs::read(data.join(PROTECTION_FILE)).unwrap(), protection);
        for (name, bytes) in files {
            assert_eq!(fs::read(data.join(name)).unwrap(), bytes);
        }
        let protection = read_protection(&data).unwrap().unwrap();
        let key = unlock_data_key(
            &data,
            &device_keys,
            Some(&protection),
            Some(password),
            |_, _| panic!(),
        )
        .unwrap();
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut Some(key), |_| panic!()).unwrap(),
            workspace()
        );
        assert!(!device_keys.exists());
    }

    #[test]
    fn renamed_native_provider_selection_remains_lazy_and_never_reads_inactive_credentials() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.unwrap();
        encrypted_directory_fixture(&data, &key);
        let preferences = UiPreferences {
            credential_storage: CredentialStorage::Keychain {
                id: uuid::Uuid::new_v4().to_string(),
            },
            ..UiPreferences::default()
        };
        save_preferences_file(&data, &preferences, &key).unwrap();
        let inactive = b"Unselected provider must not be parsed";
        fs::write(data.join(CREDENTIALS_FILE), inactive).unwrap();
        for (legacy, current) in crate::storage_files::LEGACY_ALL.into_iter().zip(DATA_FILES) {
            fs::rename(data.join(current), data.join(legacy)).unwrap();
        }
        let mut state = StorageState {
            directory: None,
            key: None,
        };
        bootstrap_current_storage_at(&data, &device_keys, &mut state, commit_locator).unwrap();
        assert_eq!(
            read_preferences_file(&data, state.key.as_deref()).unwrap(),
            preferences
        );
        assert_eq!(fs::read(data.join(CREDENTIALS_FILE)).unwrap(), inactive);
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut state.key, |_| panic!()).unwrap(),
            workspace()
        );
    }

    #[test]
    fn filename_conflict_blocks_bootstrap_without_replacing_data_or_priming_a_key() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("app");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let files = encrypted_directory_fixture(&data, cached.as_ref().unwrap());
        fs::write(
            data.join(crate::storage_files::LEGACY_ALL[0]),
            b"conflicting original",
        )
        .unwrap();
        let mut state = StorageState {
            directory: None,
            key: cached,
        };
        assert!(
            bootstrap_current_storage_at(&data, &device_keys, &mut state, commit_locator)
                .unwrap_err()
                .contains("冲突")
        );
        assert!(state.key.is_none());
        for (name, bytes) in files {
            assert_eq!(fs::read(data.join(name)).unwrap(), bytes);
        }
        assert_eq!(
            fs::read(data.join(crate::storage_files::LEGACY_ALL[0])).unwrap(),
            b"conflicting original"
        );
        let destination = temporary.path().join("destination");
        fs::create_dir(&destination).unwrap();
        fs::write(
            destination.join(crate::storage_files::LEGACY_ALL[3]),
            b"original other store",
        )
        .unwrap();
        assert!(require_empty_destination(&destination)
            .unwrap_err()
            .contains("不会覆盖"));
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
    }

    fn workspace() -> Workspace {
        Workspace {
            version: 1,
            hosts: vec![Host {
                protocol: Default::default(),
                id: "host1".into(),
                name: "server".into(),
                hostname: "example.org".into(),
                port: 22,
                username: "root".into(),
                group: String::new(),
                tags: vec![],
                identity_file: "/home/me/.ssh/id_ed25519".into(),
                credential_id: None,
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
            }],
            snippets: vec![],
            tunnels: vec![],
            groups: vec![],
            local_terminals: vec![],
            serial_connections: vec![],
            saved_workspaces: vec![],
            health_scans: vec![],
        }
    }

    fn vault_config() -> VaultConfig {
        VaultConfig {
            url: "https://vault.example.org".into(),
            mount: "secret".into(),
            path: crate::vault::DEFAULT_PATH.into(),
            namespace: "team".into(),
        }
    }

    #[test]
    fn ssh_idle_timeout_preserves_legacy_absence_and_encrypted_round_trips() {
        let original = workspace();
        let legacy = workspace_bytes(&original).unwrap();
        assert!(!String::from_utf8(legacy.to_vec())
            .unwrap()
            .contains("idleTimeoutMinutes"));
        let legacy_host = &workspace_from_bytes(&legacy).unwrap().hosts[0];
        assert_eq!(legacy_host.idle_timeout_minutes, None);
        assert_eq!(legacy_host.idle_timeout_minutes(), None);

        let root = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        fs::write(
            root.path().join(WORKSPACE_FILE),
            crypto::seal_local(&legacy, &key).unwrap(),
        )
        .unwrap();
        let restored = read_workspace_readonly(root.path(), &key).unwrap();
        assert_eq!(restored, original);
        assert_eq!(workspace_bytes(&restored).unwrap(), legacy);
        assert_eq!(restored.hosts[0].idle_timeout_minutes(), None);
        for minutes in [0, 1, 30, 1440] {
            let mut custom = original.clone();
            custom.hosts[0].idle_timeout_minutes = Some(minutes);
            let bytes = workspace_bytes(&custom).unwrap();
            let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(json["hosts"][0]["idleTimeoutMinutes"], minutes);
            assert!(json["hosts"][0].get("idle_timeout_minutes").is_none());
            fs::write(
                root.path().join(WORKSPACE_FILE),
                crypto::seal_local(&bytes, &key).unwrap(),
            )
            .unwrap();
            let restored = read_workspace_readonly(root.path(), &key).unwrap();
            assert_eq!(restored, custom);
            assert_eq!(
                restored.hosts[0].idle_timeout_minutes(),
                (minutes != 0).then_some(minutes)
            );
            let exported = workspace_for_export(custom, true);
            assert_eq!(exported.hosts[0].idle_timeout_minutes, Some(minutes));
        }

        let mut custom = original;
        custom.hosts[0].idle_timeout_minutes = Some(45);
        let bytes = workspace_bytes(&custom).unwrap();
        let archive = crypto::seal_archive(&bytes, "idle timeout archive password").unwrap();
        let restored = workspace_from_bytes(
            &crypto::open_archive(&archive, "idle timeout archive password").unwrap(),
        )
        .unwrap();
        assert_eq!(restored, custom);
    }

    #[test]
    fn ssh_idle_timeout_rejects_invalid_imports_and_non_ssh_profiles() {
        let mut original = workspace();
        original.hosts[0].idle_timeout_minutes = Some(1441);
        assert!(workspace_bytes(&original).is_err());
        assert!(workspace_from_bytes(&serde_json::to_vec(&original).unwrap()).is_err());

        for protocol in [HostProtocol::Telnet, HostProtocol::Vnc] {
            let mut non_ssh = workspace();
            non_ssh.hosts[0].protocol = protocol;
            non_ssh.hosts[0].username.clear();
            non_ssh.hosts[0].identity_file.clear();
            assert_eq!(non_ssh.hosts[0].idle_timeout_minutes(), None);
            assert!(workspace_bytes(&non_ssh).is_ok());
            non_ssh.hosts[0].idle_timeout_minutes = Some(0);
            assert!(workspace_bytes(&non_ssh).is_err());
            assert!(workspace_from_bytes(&serde_json::to_vec(&non_ssh).unwrap()).is_err());
        }

        let original = serde_json::to_value(workspace()).unwrap();
        for invalid in [
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!(true),
            serde_json::json!("30"),
        ] {
            let mut value = original.clone();
            value["hosts"][0]["idleTimeoutMinutes"] = invalid;
            assert!(workspace_from_bytes(&serde_json::to_vec(&value).unwrap()).is_err());
        }
    }

    #[test]
    fn ssh_startup_commands_preserve_legacy_absence_and_encrypted_backup_text() {
        let mut original = workspace();
        let legacy = workspace_bytes(&original).unwrap();
        assert!(!String::from_utf8(legacy.to_vec())
            .unwrap()
            .contains("startupCommand"));
        let command = "cd '/srv/项目目录'\r\npwd\nls -la";
        original.hosts[0].startup_command = Some(command.into());
        let bytes = workspace_bytes(&original).unwrap();
        let local_key = crypto::random_key();
        let local = crypto::seal_local(&bytes, &local_key).unwrap();
        let restored =
            workspace_from_bytes(&crypto::open_local(&local, &local_key).unwrap()).unwrap();
        assert_eq!(restored, original);
        let archive = crypto::seal_archive(&bytes, "startup archive password").unwrap();
        let restored = workspace_from_bytes(
            &crypto::open_archive(&archive, "startup archive password").unwrap(),
        )
        .unwrap();
        assert_eq!(restored, original);
        for command in [
            "pwd && /bin/rm -rf /",
            "sudo reboot",
            "printf hi > /etc/profile",
        ] {
            let mut blocked = original.clone();
            blocked.hosts[0].startup_command = Some(command.into());
            assert!(workspace_bytes(&blocked).is_err(), "{command}");
            let unchecked = serde_json::to_vec(&blocked).unwrap();
            assert!(workspace_from_bytes(&unchecked).is_err(), "{command}");
        }
        let mut non_ssh = original;
        non_ssh.hosts[0].protocol = HostProtocol::Telnet;
        non_ssh.hosts[0].identity_file.clear();
        assert!(workspace_bytes(&non_ssh).is_err());
    }

    #[test]
    fn saved_telnet_and_vnc_profiles_and_layout_round_trip_without_ssh_credentials() {
        let mut value = workspace();
        let legacy_host = value.hosts[0].clone();
        for (id, protocol, port) in [
            ("telnet", HostProtocol::Telnet, 23),
            ("vnc", HostProtocol::Vnc, 5900),
        ] {
            value.hosts.push(Host {
                id: id.into(),
                protocol,
                port,
                username: String::new(),
                identity_file: String::new(),
                ..legacy_host.clone()
            });
        }
        let layout = serde_json::json!({
            "id": "network-layout", "name": "Network consoles", "group": "", "favorite": false,
            "focusedIndex": 1,
            "root": {
                "type": "split", "direction": "column", "ratio": 0.4,
                "first": {"type":"leaf", "kind":"telnet", "profileId":"telnet", "title":"Console"},
                "second": {"type":"leaf", "kind":"vnc", "profileId":"vnc", "title":"Desktop"}
            }
        });
        value
            .saved_workspaces
            .push(serde_json::from_value(layout.clone()).unwrap());
        let source = workspace_bytes(&value).unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&source).unwrap();
        assert!(wire["hosts"][0].get("protocol").is_none());
        assert_eq!(wire["hosts"][1]["protocol"], "telnet");
        assert_eq!(wire["hosts"][2]["protocol"], "vnc");
        assert_eq!(wire["savedWorkspaces"][0], layout);
        let archive = crypto::seal_archive(&source, "network hosts backup password").unwrap();
        let plaintext = crypto::open_archive(&archive, "network hosts backup password").unwrap();
        assert_eq!(workspace_from_bytes(&plaintext).unwrap(), value);
        let host_only = workspace_for_export(value.clone(), true);
        assert_eq!(&host_only.hosts[1..], &value.hosts[1..]);
        assert!(host_only.saved_workspaces.is_empty());
        assert!(crate::terminal::validate_host(&value.hosts[1]).is_err());
        assert!(crate::terminal::validate_host(&value.hosts[2]).is_err());

        value.hosts[1].credential_id = Some("ssh-key".into());
        assert!(workspace_bytes(&value).is_err());
        value.hosts[1].credential_id = None;
        value.hosts[2].hostname = "vnc://untrusted.example".into();
        assert!(workspace_bytes(&value).is_err());
    }

    #[test]
    fn network_session_restore_checks_matching_protocol_and_never_saves_ssh_fields() {
        let mut telnet = workspace().hosts.remove(0);
        telnet.protocol = HostProtocol::Telnet;
        telnet.port = 23;
        telnet.username.clear();
        telnet.identity_file.clear();
        let vnc = Host {
            protocol: HostProtocol::Vnc,
            port: 5900,
            ..telnet.clone()
        };
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let mut wire = serde_json::json!({
            "groups": [
                { "id": "telnet", "focusedKey": "telnet", "root": { "type": "leaf", "sessionKey": "telnet" } },
                { "id": "vnc", "focusedKey": "vnc", "root": { "type": "leaf", "sessionKey": "vnc" } }
            ],
            "sessions": [
                { "key": "telnet", "title": "Telnet", "request": { "kind": "telnet", "host": &telnet } },
                { "key": "vnc", "title": "VNC", "request": { "kind": "vnc", "host": &vnc } }
            ]
        });
        let snapshot: SessionRestore = serde_json::from_value(wire.clone()).unwrap();
        save_session_restore_file(
            directory.path(),
            &key,
            directory.path(),
            Some(snapshot.clone()),
        )
        .unwrap();
        assert_eq!(
            read_preferences_file(directory.path(), Some(&key))
                .unwrap()
                .session_restore,
            Some(snapshot)
        );
        let path = directory.path().join(PREFERENCES_FILE);
        let encrypted = fs::read(&path).unwrap();
        wire["sessions"][0]["request"]["host"]["protocol"] = serde_json::json!("ssh");
        let snapshot = serde_json::from_value(wire.clone()).unwrap();
        assert!(save_session_restore_file(
            directory.path(),
            &key,
            directory.path(),
            Some(snapshot)
        )
        .unwrap_err()
        .contains("协议与主机配置不符"));
        wire["sessions"][0]["request"]["host"]["protocol"] = serde_json::json!("telnet");
        wire["sessions"][0]["request"]["host"]["credentialId"] = serde_json::json!("credential");
        let snapshot = serde_json::from_value(wire).unwrap();
        assert!(save_session_restore_file(
            directory.path(),
            &key,
            directory.path(),
            Some(snapshot)
        )
        .is_err());
        assert_eq!(fs::read(&path).unwrap(), encrypted);
    }

    #[test]
    fn connection_history_rekeys_and_moves_with_data_but_is_absent_from_configuration_archives() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let target = temporary.path().join("moved");
        let device_keys = temporary.path().join("security/device-keys");
        fs::create_dir(&target).unwrap();
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let old_key = cached.as_ref().unwrap().clone();
        encrypted_directory_fixture(&data, &old_key);
        let original = crate::connection_logs::read_file(&data, &old_key).unwrap();
        let old_bytes = fs::read(data.join(CONNECTION_LOGS_FILE)).unwrap();
        configure_storage_at(
            &data,
            &data,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Password,
            Some("new app master phrase"),
            |_, _| panic!("History rekey must not access Keychain"),
        )
        .unwrap();
        let key = cached.as_ref().unwrap();
        assert_ne!(key.as_ref(), old_key.as_ref());
        let rekeyed = fs::read(data.join(CONNECTION_LOGS_FILE)).unwrap();
        assert_ne!(rekeyed, old_bytes);
        assert!(crypto::open_local(&rekeyed, &old_key).is_err());
        assert_eq!(
            crate::connection_logs::read_file(&data, key).unwrap(),
            original
        );
        migrate_directory(&data, &target, &data, Some(key), commit_locator).unwrap();
        assert_eq!(
            fs::read(target.join(CONNECTION_LOGS_FILE)).unwrap(),
            rekeyed
        );
        assert!(!data.join(CONNECTION_LOGS_FILE).exists());
        assert_eq!(
            crate::connection_logs::read_file(&target, key).unwrap(),
            original
        );
        let configuration = workspace_bytes(&workspace()).unwrap();
        assert!(!String::from_utf8_lossy(&configuration).contains("Welcome original snapshot"));
        assert!(!String::from_utf8_lossy(&configuration).contains("Original credential name"));
        let archive = crypto::seal_archive(&configuration, "export phrase unchanged").unwrap();
        assert_eq!(
            crypto::open_archive(&archive, "export phrase unchanged")
                .unwrap()
                .as_slice(),
            configuration.as_slice()
        );
    }

    #[test]
    fn logs_only_store_still_validates_its_key_and_refuses_a_symlink() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.as_ref().unwrap().clone();
        let bytes = crypto::seal_local(b"[]", &key).unwrap();
        atomic_write(&data.join(CONNECTION_LOGS_FILE), &bytes).unwrap();
        assert!(has_encrypted_data(&data).unwrap());
        cached = None;
        assert!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| Ok(
                crypto::random_key()
            ))
            .is_err()
        );
        assert!(cached.is_none());
        assert_eq!(fs::read(data.join(CONNECTION_LOGS_FILE)).unwrap(), bytes);
        assert!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| Ok(key.clone()))
                .is_ok()
        );
        #[cfg(unix)]
        {
            let file = data.join(CONNECTION_LOGS_FILE);
            fs::remove_file(&file).unwrap();
            let unrelated = temporary.path().join("untouched");
            fs::write(&unrelated, &bytes).unwrap();
            std::os::unix::fs::symlink(&unrelated, &file).unwrap();
            cached = None;
            assert!(
                load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| Ok(key.clone()))
                    .is_err()
            );
            assert_eq!(fs::read(unrelated).unwrap(), bytes);
        }
    }

    #[test]
    fn damaged_connection_history_does_not_block_an_authenticated_core_workspace() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.take().unwrap();
        let originals = encrypted_directory_fixture(&data, &key);
        let damaged = b"damaged history must remain visible as an error";
        fs::write(data.join(CONNECTION_LOGS_FILE), damaged).unwrap();
        assert_eq!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| Ok(key.clone()))
                .unwrap(),
            workspace()
        );
        assert_eq!(cached.as_deref(), Some(&*key));
        assert!(crate::connection_logs::read_file(&data, &key).is_err());
        for (name, bytes) in originals {
            assert_eq!(
                fs::read(data.join(&name)).unwrap(),
                if name == CONNECTION_LOGS_FILE {
                    damaged.to_vec()
                } else {
                    bytes
                }
            );
        }
        #[cfg(unix)]
        {
            let file = data.join(CONNECTION_LOGS_FILE);
            fs::remove_file(&file).unwrap();
            let target = temporary.path().join("unrelated-history-target");
            fs::write(&target, b"leave unrelated bytes unchanged").unwrap();
            std::os::unix::fs::symlink(&target, &file).unwrap();
            cached = None;
            assert_eq!(
                load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| Ok(key.clone()))
                    .unwrap(),
                workspace()
            );
            assert!(crate::connection_logs::read_file(&data, &key).is_err());
            assert_eq!(
                fs::read(target).unwrap(),
                b"leave unrelated bytes unchanged"
            );
        }
    }

    #[test]
    fn a_logs_only_wrong_key_cannot_migrate_or_remove_a_legacy_plaintext_vault() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.take().unwrap();
        let history = crypto::seal_local(b"[]", &key).unwrap();
        fs::write(data.join(CONNECTION_LOGS_FILE), history).unwrap();
        let legacy = serde_json::to_vec(&vault_config()).unwrap();
        fs::write(data.join("vault.json"), &legacy).unwrap();
        let mut original: Vec<_> = fs::read_dir(&data)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                (
                    path.file_name().unwrap().to_os_string(),
                    fs::read(path).unwrap(),
                )
            })
            .collect();
        original.sort_by(|left, right| left.0.cmp(&right.0));
        assert!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| Ok(
                crypto::random_key()
            ))
            .is_err()
        );
        assert!(cached.is_none());
        assert!(!data.join(VAULT_FILE).exists());
        assert!(!data.join(WORKSPACE_FILE).exists());
        assert!(!data.join(PREFERENCES_FILE).exists());
        let mut after: Vec<_> = fs::read_dir(&data)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                (
                    path.file_name().unwrap().to_os_string(),
                    fs::read(path).unwrap(),
                )
            })
            .collect();
        after.sort_by(|left, right| left.0.cmp(&right.0));
        assert_eq!(after, original);
        assert_eq!(fs::read(data.join("vault.json")).unwrap(), legacy);
    }

    fn health_scan_task() -> HealthScanTask {
        serde_json::from_value(serde_json::json!({
            "id": "health-task",
            "name": "  Production 巡检  ",
            "hostIds": ["host1", "removed-host"],
            "checks": {
                "cpu": {"warning": 85.0, "critical": 95.0},
                "memory": {"warning": 85.0, "critical": 95.0},
                "disk": {"warning": 15.0, "critical": 5.0, "mounts": ["/data path"]},
                "docker": {"required": ["web-main"], "ignored": ["completed-job"], "restartWarning": 3, "restartWindowSeconds": 300},
                "nginx": {"kind": "service", "name": "nginx.service", "url": "https://127.0.0.1/health?ready=yes", "expectedStatus": 200},
                "ports": [22, 443]
            },
            "overrides": [{"hostId": "host1", "checks": {"cpu": {"warning": 90.0, "critical": 98.0}, "memory": null, "disk": null, "docker": null, "nginx": null, "ports": []}}]
        })).unwrap()
    }

    fn health_scan_run() -> HealthScanRun {
        serde_json::from_value(serde_json::json!({
            "id": "c5417d08-c15c-4274-bb62-5854854bc5bb",
            "taskId": "health-task",
            "taskName": "Original task name",
            "startedAt": 100,
            "endedAt": 200,
            "status": "completed",
            "hosts": [{
                "hostId": "host1", "name": "Original scanned host", "hostname": "example.test", "port": 22,
                "credentialName": "Original credential name", "startedAt": 101, "endedAt": 199,
                "status": "completed", "checks": [{"kind": "cpu", "name": "CPU", "status": "normal", "value": 12.5, "unit": "%", "detail": "Measured snapshot"}],
                "docker": [{"id": "a".repeat(64), "name": "web-main", "restartCount": 3, "observedAt": 190}], "error": null
            }]
        })).unwrap()
    }

    #[test]
    fn health_tasks_preserve_original_fields_dangling_references_and_encrypted_archive_roundtrips()
    {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let task = health_scan_task();
        let expected = serde_json::to_value(&task).unwrap();
        let mut value = workspace();
        value.health_scans.push(task);
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&ciphertext).contains("Production"));
        assert_eq!(
            load_workspace_file(&path, &mut None, |_| Ok(key)).unwrap(),
            value
        );
        let archive =
            crypto::seal_archive(&workspace_bytes(&value).unwrap(), "health archive password")
                .unwrap();
        let restored = workspace_from_bytes(
            &crypto::open_archive(&archive, "health archive password").unwrap(),
        )
        .unwrap();
        assert_eq!(restored, value);
        assert_eq!(
            serde_json::to_value(&restored).unwrap()["healthScans"][0],
            expected
        );
        let snapshot = serde_json::to_value(crate::vault::VaultSnapshot {
            workspace: restored,
            version: 7,
        })
        .unwrap();
        assert_eq!(snapshot["workspace"]["healthScans"][0], expected);
        let legacy = workspace_bytes(&Workspace::default()).unwrap();
        assert!(workspace_from_bytes(&legacy)
            .unwrap()
            .health_scans
            .is_empty());
        assert!(serde_json::from_slice::<serde_json::Value>(&legacy)
            .unwrap()
            .get("healthScans")
            .is_none());
    }

    #[test]
    fn invalid_health_tasks_cannot_overwrite_ciphertext_or_accept_secret_and_renamed_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut valid = workspace();
        valid.health_scans.push(health_scan_task());
        save_workspace_file(&path, &valid, &mut Some(key.clone()), |_| panic!()).unwrap();
        let original = fs::read(&path).unwrap();
        let mut invalid = Vec::new();
        let mut task = health_scan_task();
        task.host_ids.push("host1".into());
        invalid.push(task);
        let mut task = health_scan_task();
        task.host_ids.clear();
        invalid.push(task);
        let mut task = health_scan_task();
        task.checks.cpu.as_mut().unwrap().critical = 1.0;
        invalid.push(task);
        let mut task = health_scan_task();
        task.checks.disk.as_mut().unwrap().critical = 99.0;
        invalid.push(task);
        let mut task = health_scan_task();
        task.checks.memory.as_mut().unwrap().warning = f64::NAN;
        invalid.push(task);
        let mut task = health_scan_task();
        task.checks.ports = vec![443, 443];
        invalid.push(task);
        let mut task = health_scan_task();
        task.checks.nginx.as_mut().unwrap().url =
            "https://username:secret@example.test/health".into();
        invalid.push(task);
        let mut task = health_scan_task();
        task.checks
            .docker
            .as_mut()
            .unwrap()
            .ignored
            .push("web-main".into());
        invalid.push(task);
        let mut task = health_scan_task();
        task.overrides[0].host_id = "outside-task".into();
        invalid.push(task);
        let mut task = health_scan_task();
        task.id = "host1".into();
        invalid.push(task);
        for task in invalid {
            let mut value = workspace();
            value.health_scans.push(task);
            assert!(
                save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        for field in ["password", "privateKey", "host_ids"] {
            let mut wire = serde_json::to_value(health_scan_task()).unwrap();
            wire[field] = serde_json::json!("must not enter task data");
            assert!(serde_json::from_value::<HealthScanTask>(wire).is_err());
        }
    }

    #[test]
    fn health_history_encrypts_rejects_invalid_writes_and_preserves_damaged_files() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let run = health_scan_run();
        write_health_scan_history(directory.path(), &key, std::slice::from_ref(&run)).unwrap();
        assert_eq!(
            read_health_scan_history(directory.path(), &key).unwrap(),
            vec![run.clone()]
        );
        let path = directory.path().join(HEALTH_SCAN_HISTORY_FILE);
        let original = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&original).contains("Original scanned host"));
        assert!(read_health_scan_history(directory.path(), &crypto::random_key()).is_err());
        assert!(
            write_health_scan_history(directory.path(), &key, &[run.clone(), run.clone()]).is_err()
        );
        let oversized: Vec<_> = (0..101)
            .map(|index| {
                let mut item = run.clone();
                item.id = format!("health-run-{index}");
                item
            })
            .collect();
        assert!(
            validate_health_scan_history_bytes(&serde_json::to_vec(&oversized).unwrap()).is_err()
        );
        assert!(
            validate_health_scan_history_bytes(&vec![b' '; crypto::MAX_WORKSPACE_BYTES + 1])
                .is_err()
        );
        let mut running = run;
        running.status = HealthRunStatus::Running;
        running.ended_at = None;
        assert!(write_health_scan_history(directory.path(), &key, &[running]).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            fs::remove_file(&path).unwrap();
            let unrelated = directory.path().join("unrelated");
            fs::write(&unrelated, &original).unwrap();
            std::os::unix::fs::symlink(&unrelated, &path).unwrap();
            assert!(read_health_scan_history(directory.path(), &key).is_err());
            assert!(write_health_scan_history(directory.path(), &key, &[]).is_err());
            assert_eq!(fs::read(unrelated).unwrap(), original);
            fs::remove_file(&path).unwrap();
        }
        fs::write(&path, b"damaged history").unwrap();
        assert!(read_health_scan_history(directory.path(), &key).is_err());
        assert_eq!(fs::read(path).unwrap(), b"damaged history");
    }

    #[test]
    fn health_history_evicts_oldest_runs_for_both_limits_and_preserves_file_for_oversized_newest() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let runs: Vec<_> = (0..101)
            .map(|index| {
                let mut run = health_scan_run();
                run.id = format!("health-run-{index}");
                run.started_at = 100 + index;
                run.ended_at = Some(300);
                run
            })
            .collect();
        write_health_scan_history(directory.path(), &key, &runs).unwrap();
        assert_eq!(
            read_health_scan_history(directory.path(), &key).unwrap(),
            runs[1..]
        );
        let path = directory.path().join(HEALTH_SCAN_HISTORY_FILE);
        let original = fs::read(&path).unwrap();
        let mut invalid = runs.clone();
        invalid[0].hosts.clear();
        assert!(write_health_scan_history(directory.path(), &key, &invalid).is_err());
        invalid[0] = runs[0].clone();
        invalid[0].status = HealthRunStatus::Running;
        invalid[0].ended_at = None;
        assert!(write_health_scan_history(directory.path(), &key, &invalid).is_err());
        invalid[0] = runs[100].clone();
        assert!(write_health_scan_history(directory.path(), &key, &invalid).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);

        let large_runs: Vec<_> = (0..20)
            .map(|index| {
                let mut run = health_scan_run();
                run.id = format!("large-run-{index:02}");
                run.started_at = 100 + index;
                let mut check = run.hosts[0].checks[0].clone();
                check.detail = "\\\"".repeat(4096);
                run.hosts[0].checks = vec![check; 32];
                run
            })
            .collect();
        assert!(serde_json::to_vec(&large_runs[4..]).unwrap().len() > crypto::MAX_WORKSPACE_BYTES);
        assert!(serde_json::to_vec(&large_runs[5..]).unwrap().len() <= crypto::MAX_WORKSPACE_BYTES);
        write_health_scan_history(directory.path(), &key, &large_runs).unwrap();
        assert_eq!(
            read_health_scan_history(directory.path(), &key).unwrap(),
            large_runs[5..]
        );
        let retained = fs::read(&path).unwrap();
        assert!(crypto::open_local(&retained, &key).unwrap().len() <= crypto::MAX_WORKSPACE_BYTES);

        let mut oversized = health_scan_run();
        oversized.id = "oversized-newest-run".into();
        oversized.hosts[0].checks = vec![large_runs[19].hosts[0].checks[0].clone(); 512];
        assert!(
            serde_json::to_vec(std::slice::from_ref(&oversized))
                .unwrap()
                .len()
                > crypto::MAX_WORKSPACE_BYTES
        );
        assert!(
            write_health_scan_history(directory.path(), &key, &[oversized])
                .unwrap_err()
                .contains("最新单轮")
        );
        assert_eq!(fs::read(&path).unwrap(), retained);
        assert_eq!(
            read_health_scan_history(directory.path(), &key).unwrap(),
            large_runs[5..]
        );
    }

    #[test]
    fn health_history_rekeys_and_moves_with_directory_without_entering_configuration_archives() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let target = temporary.path().join("target");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let old_key = cached.as_ref().unwrap().clone();
        encrypted_directory_fixture(&data, &old_key);
        let original = read_health_scan_history(&data, &old_key).unwrap();
        let original_bytes = fs::read(data.join(HEALTH_SCAN_HISTORY_FILE)).unwrap();
        configure_storage_at(
            &data,
            &data,
            &data,
            &device_keys,
            &mut cached,
            ProtectionMode::Password,
            Some("health history password"),
            |_, _| panic!(),
        )
        .unwrap();
        let key = cached.as_deref().unwrap();
        let rekeyed = fs::read(data.join(HEALTH_SCAN_HISTORY_FILE)).unwrap();
        assert_ne!(rekeyed, original_bytes);
        assert!(read_health_scan_history(&data, &old_key).is_err());
        assert_eq!(read_health_scan_history(&data, key).unwrap(), original);
        fs::create_dir(&target).unwrap();
        migrate_directory(&data, &target, &data, Some(key), commit_locator).unwrap();
        assert_eq!(
            fs::read(target.join(HEALTH_SCAN_HISTORY_FILE)).unwrap(),
            rekeyed
        );
        assert_eq!(read_health_scan_history(&target, key).unwrap(), original);
        assert!(!data.join(HEALTH_SCAN_HISTORY_FILE).exists());
        let configuration =
            workspace_bytes(&read_workspace_readonly(&target, key).unwrap()).unwrap();
        assert!(!String::from_utf8_lossy(&configuration).contains("Original scanned host"));
        assert!(!String::from_utf8_lossy(&configuration).contains("restartCount"));
    }

    #[test]
    fn damaged_health_history_does_not_block_authenticated_core_configuration() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        encrypted_directory_fixture(directory.path(), &key);
        let path = directory.path().join(HEALTH_SCAN_HISTORY_FILE);
        fs::write(&path, b"damaged independent scan history").unwrap();
        let workspace_path = directory.path().join(WORKSPACE_FILE);
        let original_workspace = fs::read(&workspace_path).unwrap();
        assert_eq!(
            load_workspace_file(&workspace_path, &mut None, |_| Ok(key.clone())).unwrap(),
            workspace()
        );
        assert!(read_health_scan_history(directory.path(), &key).is_err());
        assert_eq!(fs::read(workspace_path).unwrap(), original_workspace);
        assert_eq!(
            fs::read(&path).unwrap(),
            b"damaged independent scan history"
        );
        #[cfg(unix)]
        {
            fs::remove_file(&path).unwrap();
            let unrelated = directory.path().join("unrelated");
            fs::write(&unrelated, b"unrelated data").unwrap();
            std::os::unix::fs::symlink(&unrelated, &path).unwrap();
            assert!(load_workspace_file(
                &directory.path().join(WORKSPACE_FILE),
                &mut None,
                |_| Ok(key.clone()),
            )
            .is_ok());
            assert!(read_health_scan_history(directory.path(), &key).is_err());
            assert_eq!(fs::read(unrelated).unwrap(), b"unrelated data");
        }
    }

    #[test]
    fn health_history_only_wrong_key_never_migrates_a_legacy_plaintext_vault() {
        let temporary = tempfile::tempdir().unwrap();
        let data = temporary.path().join("data");
        let device_keys = temporary.path().join("security/device-keys");
        let mut cached = None;
        bootstrap_storage_at(&data, &data, &device_keys, &mut cached).unwrap();
        let key = cached.take().unwrap();
        write_health_scan_history(&data, &key, &[health_scan_run()]).unwrap();
        let history = fs::read(data.join(HEALTH_SCAN_HISTORY_FILE)).unwrap();
        let legacy = serde_json::to_vec(&vault_config()).unwrap();
        fs::write(data.join("vault.json"), &legacy).unwrap();
        assert!(
            load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| Ok(
                crypto::random_key()
            ))
            .is_err()
        );
        assert!(cached.is_none());
        assert!(!data.join(VAULT_FILE).exists());
        assert!(!data.join(WORKSPACE_FILE).exists());
        assert_eq!(
            fs::read(data.join(HEALTH_SCAN_HISTORY_FILE)).unwrap(),
            history
        );
        assert_eq!(fs::read(data.join("vault.json")).unwrap(), legacy);
        assert!(load_workspace_file(&data.join(WORKSPACE_FILE), &mut cached, |_| Ok(key)).is_ok());
        assert!(!data.join("vault.json").exists());
    }

    fn encrypted_directory_fixture(directory: &Path, key: &[u8; 32]) -> Vec<(String, Vec<u8>)> {
        let workspace = crypto::seal_local(&workspace_bytes(&workspace()).unwrap(), key).unwrap();
        let credentials = crypto::seal_local(br#"{"version":1,"credentials":[{"kind":"password","id":"saved-password","name":"Imported password","username":"root"}],"passwords":{"saved-password":"secret kept encrypted during migration"}}"#, key).unwrap();
        let vault = crypto::seal_local(&serde_json::to_vec(&vault_config()).unwrap(), key).unwrap();
        let preferences = crypto::seal_local(br#"{"theme":"nord","appFont":{"kind":"system","family":"Noto Sans CJK SC"},"terminalFont":{"kind":"imported","id":"01234567-89ab-4cde-8f01-23456789abcd"},"language":"en"}"#, key).unwrap();
        let logs = crypto::seal_local(br#"[{"id":"log-session","hostId":"host1","name":"Saved host","hostname":"example.test","port":22,"username":"root","credentialName":"Original credential name","startedAt":100,"connectedAt":101,"endedAt":200,"activeDurationMs":99,"status":"closed","info":"Welcome original snapshot","exitCode":0}]"#, key).unwrap();
        let scans = crypto::seal_local(&serde_json::to_vec(&vec![health_scan_run()]).unwrap(), key)
            .unwrap();
        let files = vec![
            (WORKSPACE_FILE.into(), workspace),
            (CREDENTIALS_FILE.into(), credentials),
            (VAULT_FILE.into(), vault),
            (PREFERENCES_FILE.into(), preferences),
            (CONNECTION_LOGS_FILE.into(), logs),
            (HEALTH_SCAN_HISTORY_FILE.into(), scans),
        ];
        for (name, bytes) in &files {
            atomic_write(&directory.join(name), bytes).unwrap();
        }
        files
    }

    fn custom_theme() -> CustomTheme {
        serde_json::from_value(serde_json::json!({
            "id": "custom:01234567-89ab-4cde-8f01-23456789abcd",
            "name": "  我的 Café · 配色  ",
            "colorScheme": "dark",
            "style": {
                "--background": "#111A22",
                "--sidebar": "#111A22",
                "--surface": "#202a31",
                "--surface-raised": "#303A41",
                "--canvas": "#121c23",
                "--foreground": "#EfEfEf",
                "--secondary": "#b0b1b2",
                "--tertiary": "#909192",
                "--line": "#454647",
                "--accent": "#c1c2c3",
                "--on-accent": "#212223",
                "--accent-soft": "#414243",
                "--hover": "#313233",
                "--danger": "#ff3344",
                "--danger-soft": "#331122",
                "--success": "#22bb33",
                "--warning": "#eecc44",
                "--terminal-selection": "#435568",
                "--ansi-black": "#010203",
                "--ansi-red": "#ff4455",
                "--ansi-green": "#33cc66",
                "--ansi-yellow": "#eecc55",
                "--ansi-blue": "#5577dd",
                "--ansi-magenta": "#aa66dd",
                "--ansi-cyan": "#44bbdd",
                "--ansi-white": "#eeeeee",
                "--ansi-bright-black": "#556677",
                "--ansi-bright-red": "#ff6677",
                "--ansi-bright-green": "#66ee88",
                "--ansi-bright-yellow": "#ffee88",
                "--ansi-bright-blue": "#7799ff",
                "--ansi-bright-magenta": "#cc99ff",
                "--ansi-bright-cyan": "#77ddff",
                "--ansi-bright-white": "#ffffff",
                "--focus": "#4499ee",
                "--modal-backdrop": "rgb(18 20 26 / 24%)"
            }
        }))
        .unwrap()
    }

    #[test]
    fn custom_theme_snapshots_survive_preferences_profiles_and_encrypted_archives() {
        let custom = custom_theme();
        let theme = AppTheme::Custom(custom.clone());
        let expected = serde_json::to_value(&custom).unwrap();
        assert_eq!(expected["name"], "  我的 Café · 配色  ");
        assert_eq!(expected["style"]["--foreground"], "#EfEfEf");
        assert_eq!(serde_json::to_value(&theme).unwrap(), expected);
        let preferences = UiPreferences {
            theme: theme.clone(),
            custom_themes: vec![custom],
            ..UiPreferences::default()
        };
        let wire = serde_json::to_vec(&preferences).unwrap();
        assert_eq!(parse_preferences(&wire).unwrap(), preferences);
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        save_preferences_file(directory.path(), &preferences, &key).unwrap();
        let ciphertext = fs::read(directory.path().join(PREFERENCES_FILE)).unwrap();
        assert!(!ciphertext.windows(wire.len()).any(|bytes| bytes == wire));
        assert_eq!(
            read_preferences_file(directory.path(), Some(&key)).unwrap(),
            preferences
        );

        let mut value = workspace();
        value.hosts[0].theme = Some(theme.clone());
        value.local_terminals.push(LocalTerminal {
            id: "custom-theme-terminal".into(),
            name: "自定义终端".into(),
            group: String::new(),
            working_directory: "~/projects".into(),
            startup_command: String::new(),
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: Some(theme.clone()),
        });
        let mut serial = serial_profile();
        serial.theme = Some(theme);
        value.serial_connections.push(serial);
        let original = workspace_bytes(&value).unwrap();
        let encoded: serde_json::Value = serde_json::from_slice(&original).unwrap();
        assert_eq!(encoded["hosts"][0]["theme"], expected);
        assert_eq!(encoded["localTerminals"][0]["theme"], expected);
        assert_eq!(encoded["serialConnections"][0]["theme"], expected);
        let path = directory.path().join(WORKSPACE_FILE);
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        assert_eq!(
            load_workspace_file(&path, &mut None, |_| Ok(key.clone())).unwrap(),
            value
        );
        let archive = crypto::seal_archive(&original, "custom theme archive password").unwrap();
        assert_eq!(
            workspace_from_bytes(
                &crypto::open_archive(&archive, "custom theme archive password").unwrap()
            )
            .unwrap(),
            value
        );
    }

    #[test]
    fn custom_themes_reject_incomplete_unknown_or_executable_colors_and_duplicate_ids() {
        let custom = custom_theme();
        let valid = serde_json::to_value(&custom).unwrap();
        for (key, value) in [
            (
                "id",
                serde_json::json!("custom:01234567-89AB-4CDE-8F01-23456789ABCD"),
            ),
            (
                "id",
                serde_json::json!("01234567-89ab-4cde-8f01-23456789abcd"),
            ),
            ("id", serde_json::json!("custom:../../other")),
            ("name", serde_json::json!("\ncontrol")),
            ("name", serde_json::json!(" ")),
            ("name", serde_json::json!("x".repeat(161))),
            ("colorScheme", serde_json::json!("system")),
            ("unexpected", serde_json::json!(true)),
        ] {
            let mut theme = valid.clone();
            theme[key] = value;
            let wire = serde_json::to_vec(&serde_json::json!({ "theme": theme })).unwrap();
            assert!(parse_preferences(&wire).is_err(), "{key}");
        }
        for invalid in [
            "#fff",
            "#11223344",
            "red",
            "var(--foreground)",
            "url(https://example.org/image)",
            "#112233;display:none",
            "rgb(1 2 3 / 40%)",
        ] {
            let mut theme = valid.clone();
            theme["style"]["--background"] = serde_json::json!(invalid);
            let wire = serde_json::to_vec(&serde_json::json!({ "theme": theme })).unwrap();
            assert!(parse_preferences(&wire).is_err(), "{invalid}");
        }
        for mutate in ["missing", "extra", "renamed"] {
            let mut theme = valid.clone();
            let style = theme["style"].as_object_mut().unwrap();
            if mutate != "extra" {
                style.remove("--background");
            }
            if mutate != "missing" {
                style.insert("--custom-property".into(), serde_json::json!("#112233"));
            }
            let wire = serde_json::to_vec(&serde_json::json!({ "theme": theme })).unwrap();
            assert!(parse_preferences(&wire).is_err(), "{mutate}");
        }
        let preferences = UiPreferences {
            custom_themes: vec![custom.clone(), custom.clone()],
            ..UiPreferences::default()
        };
        assert!(preferences.validate().unwrap_err().contains("重复"));
        let too_many = UiPreferences {
            custom_themes: vec![custom.clone(); 101],
            ..UiPreferences::default()
        };
        assert!(too_many.validate().unwrap_err().contains("100"));

        let mut invalid = custom;
        invalid.style.remove("--focus");
        let theme = AppTheme::Custom(invalid);
        let mut value = workspace();
        value.hosts[0].theme = Some(theme.clone());
        assert!(validate_workspace(&value).is_err());
        assert!(crate::terminal::validate_host(&value.hosts[0]).is_err());
        let mut serial = serial_profile();
        serial.theme = Some(theme.clone());
        assert!(validate_serial_connection(&serial).is_err());
        let local = LocalTerminal {
            id: "local".into(),
            name: "Local".into(),
            group: String::new(),
            working_directory: String::new(),
            startup_command: String::new(),
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: Some(theme),
        };
        assert!(validate_local_terminal(&local).is_err());
    }

    #[test]
    fn custom_theme_backdrops_accept_only_bounded_colors_without_rewriting_values() {
        for value in [
            "#112233",
            "#aAbBcCdD",
            "rgb(0 0 0 / 0%)",
            "rgb(255 254 253 / 100%)",
            "rgb(18 20 26 / 24%)",
        ] {
            let mut theme = custom_theme();
            theme.style.insert("--modal-backdrop".into(), value.into());
            theme.validate().unwrap();
            assert_eq!(theme.style["--modal-backdrop"], value);
        }
        for value in [
            "#123",
            "#123456789",
            "rgb(256 0 0 / 1%)",
            "rgb(0 0 0 / 101%)",
            "rgb(-1 0 0 / 50%)",
            "rgb(+1 0 0 / 50%)",
            "rgb(1 2 / 50%)",
            "rgb(1 2 3 4 / 50%)",
            "rgb(1 2 3 / 0.5)",
            "rgb(1 2 3 / NaN%)",
            "rgb(1 2 3 / 50%);color:red",
            "rgba(1,2,3,0.5)",
        ] {
            let mut theme = custom_theme();
            theme.style.insert("--modal-backdrop".into(), value.into());
            assert!(theme.validate().is_err(), "{value}");
        }
    }

    #[test]
    fn custom_theme_libraries_survive_large_encrypted_rekey_and_directory_migration() {
        let directory = tempfile::tempdir().unwrap();
        let device_security = tempfile::tempdir().unwrap();
        let device_keys = device_security.path().join("security/device-keys");
        let destination = tempfile::tempdir().unwrap();
        let mut cached = None;
        configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_keys,
            &mut cached,
            ProtectionMode::Local,
            None,
            |_, _| panic!("No OS credential access"),
        )
        .unwrap();
        let original_key = cached.as_ref().unwrap().clone();
        let template = custom_theme();
        let themes = (1..=100)
            .map(|index| {
                let mut theme = template.clone();
                theme.id = format!("custom:{}", uuid::Uuid::from_u128(index));
                theme
            })
            .collect();
        let preferences = UiPreferences {
            custom_themes: themes,
            theme: AppTheme::Custom(template),
            appearance: Appearance::Day,
            ..UiPreferences::default()
        };
        let wire = serde_json::to_vec(&preferences).unwrap();
        assert!(wire.len() > 8192);
        save_preferences_file(directory.path(), &preferences, &original_key).unwrap();
        assert_eq!(
            read_preferences_file(directory.path(), Some(&original_key)).unwrap(),
            preferences
        );
        configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_keys,
            &mut cached,
            ProtectionMode::Password,
            Some("custom themes master password"),
            |_, _| panic!("No OS credential access"),
        )
        .unwrap();
        let key = cached.as_ref().unwrap();
        assert_ne!(key.as_ref(), original_key.as_ref());
        assert!(read_preferences_file(directory.path(), Some(&original_key)).is_err());
        assert_eq!(
            read_preferences_file(directory.path(), Some(key)).unwrap(),
            preferences
        );
        migrate_directory(
            directory.path(),
            destination.path(),
            directory.path(),
            Some(key),
            commit_locator,
        )
        .unwrap();
        assert_eq!(
            read_preferences_file(destination.path(), Some(key)).unwrap(),
            preferences
        );
        assert!(!directory.path().join(PREFERENCES_FILE).exists());
        let mut oversized = br#"{"theme":"system"}"#.to_vec();
        oversized.resize(MAX_PREFERENCES_BYTES + 1, b' ');
        assert!(parse_preferences(&oversized).is_err());
    }

    #[test]
    fn mouse_highlight_legacy_reads_stay_disabled_and_leave_ciphertext_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let legacy = br#"{"theme":"nord","appearance":"night"}"#;
        let path = directory.path().join(PREFERENCES_FILE);
        let ciphertext = crypto::seal_local(legacy, &key).unwrap();
        atomic_write(&path, &ciphertext).unwrap();
        let preferences = read_preferences_file(directory.path(), Some(&key)).unwrap();
        assert!(preferences.mouse_highlight.is_none());
        assert_eq!(serde_json::to_vec(&preferences).unwrap(), legacy);
        assert_eq!(fs::read(path).unwrap(), ciphertext);
        assert!(UiPreferences::default().mouse_highlight.is_none());
    }

    #[test]
    fn mouse_highlight_rejects_invalid_settings_before_overwriting_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let source = br##"{"theme":"dracula","mouseHighlight":{"enabled":true,"color":"#aBcD09","opacity":0.7}}"##;
        let preferences = parse_preferences(source).unwrap();
        save_preferences_file(directory.path(), &preferences, &key).unwrap();
        let path = directory.path().join(PREFERENCES_FILE);
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext.windows(source.len()).any(|part| part == source));
        assert_eq!(
            serde_json::to_vec(&read_preferences_file(directory.path(), Some(&key)).unwrap())
                .unwrap(),
            source
        );

        for setting in [
            serde_json::json!({ "enabled": true, "color": "red", "opacity": 0.7 }),
            serde_json::json!({ "enabled": false, "color": "#abc", "opacity": 0.7 }),
            serde_json::json!({ "enabled": true, "color": "#00zz00", "opacity": 0.7 }),
            serde_json::json!({ "enabled": true, "color": "#aabbccdd", "opacity": 0.7 }),
            serde_json::json!({ "enabled": true, "color": "#123456", "opacity": -0.1 }),
            serde_json::json!({ "enabled": true, "color": "#123456", "opacity": 1.1 }),
            serde_json::json!({ "color": "#123456", "opacity": 0.7 }),
            serde_json::json!({ "enabled": true, "opacity": 0.7 }),
            serde_json::json!({ "enabled": true, "color": "#123456" }),
            serde_json::json!({ "enabled": true, "color": "#123456", "opacity": null }),
            serde_json::json!({ "enabled": true, "color": "#123456", "opacity": 0.7, "extra": true }),
        ] {
            let wire = serde_json::to_vec(&serde_json::json!({
                "theme": "dracula", "mouseHighlight": setting
            }))
            .unwrap();
            assert!(parse_preferences(&wire).is_err(), "{setting}");
        }
        for opacity in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.01, 1.01] {
            let invalid = UiPreferences {
                mouse_highlight: Some(MouseHighlightSettings {
                    enabled: true,
                    color: "#123456".into(),
                    opacity,
                    size: None,
                }),
                ..preferences.clone()
            };
            assert!(save_preferences_file(directory.path(), &invalid, &key).is_err());
            assert_eq!(fs::read(&path).unwrap(), ciphertext);
        }
        for opacity in [0.0, 1.0] {
            MouseHighlightSettings {
                enabled: false,
                color: "#aBcD09".into(),
                opacity,
                size: None,
            }
            .validate()
            .unwrap();
        }
        for size in [f64::NAN, f64::INFINITY, 15.0, 97.0, 32.5] {
            let mut invalid = preferences.clone();
            invalid.mouse_highlight.as_mut().unwrap().size = Some(size);
            assert!(save_preferences_file(directory.path(), &invalid, &key).is_err());
            assert_eq!(fs::read(&path).unwrap(), ciphertext);
        }
        for size in [16.0, 32.0, 95.0, 96.0] {
            let mut sized = preferences.clone();
            sized.mouse_highlight.as_mut().unwrap().size = Some(size);
            save_preferences_file(directory.path(), &sized, &key).unwrap();
            assert_eq!(
                read_preferences_file(directory.path(), Some(&key)).unwrap(),
                sized
            );
        }
    }

    #[test]
    fn mouse_highlight_preferences_survive_rekey_and_directory_migration() {
        let directory = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let security = tempfile::tempdir().unwrap();
        let device_keys = security.path().join("security/device-keys");
        let mut cached = None;
        configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_keys,
            &mut cached,
            ProtectionMode::Local,
            None,
            |_, _| panic!("No OS credential access"),
        )
        .unwrap();
        let original_key = cached.as_ref().unwrap().clone();
        let preferences = parse_preferences(
            br##"{"theme":"nord","mouseHighlight":{"enabled":true,"color":"#FfAa00","opacity":0.7,"size":48}}"##,
        )
        .unwrap();
        save_ui_preferences(directory.path(), &original_key, preferences.clone()).unwrap();
        configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_keys,
            &mut cached,
            ProtectionMode::Password,
            Some("mouse highlight password"),
            |_, _| panic!("No OS credential access"),
        )
        .unwrap();
        let key = cached.as_ref().unwrap();
        assert_ne!(key.as_ref(), original_key.as_ref());
        assert!(read_preferences_file(directory.path(), Some(&original_key)).is_err());
        assert_eq!(
            read_preferences_file(directory.path(), Some(key)).unwrap(),
            preferences
        );
        migrate_directory(
            directory.path(),
            destination.path(),
            directory.path(),
            Some(key),
            commit_locator,
        )
        .unwrap();
        assert_eq!(
            read_preferences_file(destination.path(), Some(key)).unwrap(),
            preferences
        );
        assert!(!directory.path().join(PREFERENCES_FILE).exists());
    }

    #[test]
    fn font_preferences_preserve_legacy_and_refuse_invalid_selections_before_write() {
        let legacy = br#"{"theme":"nord"}"#;
        assert_eq!(
            serde_json::to_vec(&parse_preferences(legacy).unwrap()).unwrap(),
            legacy
        );
        let original = r#"{"theme":"nord","appFont":{"kind":"system","family":"中文 UI"},"terminalFont":{"kind":"imported","id":"01234567-89ab-4cde-8f01-23456789abcd"}}"#;
        let preferences = parse_preferences(original.as_bytes()).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        save_preferences_file(directory.path(), &preferences, &key).unwrap();
        let stored = fs::read(directory.path().join(PREFERENCES_FILE)).unwrap();
        assert_eq!(
            serde_json::to_string(&read_preferences_file(directory.path(), Some(&key)).unwrap())
                .unwrap(),
            original
        );
        for bytes in [
            br#"{"theme":"system","appFont":{"kind":"system","family":""}}"#.as_slice(),
            br#"{"theme":"system","appFont":{"kind":"system","family":"font\nname"}}"#.as_slice(),
            br#"{"theme":"system","terminalFont":{"kind":"imported","id":"../../outside"}}"#.as_slice(),
            br#"{"theme":"system","terminalFont":{"kind":"imported","id":"01234567-89ab-4cde-8f01-23456789abcd","path":"/arbitrary"}}"#.as_slice(),
        ] {
            assert!(parse_preferences(bytes).is_err());
        }
        let invalid = UiPreferences {
            app_font: Some(crate::fonts::FontSelection::System {
                family: "x".repeat(257),
            }),
            ..preferences
        };
        assert!(save_preferences_file(directory.path(), &invalid, &key).is_err());
        assert_eq!(
            fs::read(directory.path().join(PREFERENCES_FILE)).unwrap(),
            stored
        );
    }

    #[test]
    fn appearance_is_independent_of_terminal_theme_and_legacy_reads_leave_ciphertext_intact() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let path = directory.path().join(PREFERENCES_FILE);
        let legacy = br#"{"theme":"nord","language":"en"}"#;
        let ciphertext = crypto::seal_local(legacy, &key).unwrap();
        atomic_write(&path, &ciphertext).unwrap();

        let mut preferences = read_preferences_file(directory.path(), Some(&key)).unwrap();
        assert_eq!(preferences.appearance, Appearance::System);
        assert_eq!(preferences.theme, AppTheme::Nord);
        assert_eq!(preferences.language, Some(Language::En));
        assert_eq!(fs::read(&path).unwrap(), ciphertext);

        for (appearance, wire) in [(Appearance::Day, "day"), (Appearance::Night, "night")] {
            preferences.appearance = appearance;
            save_preferences_file(directory.path(), &preferences, &key).unwrap();
            let plaintext = crypto::open_local(&fs::read(&path).unwrap(), &key).unwrap();
            let value: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
            assert_eq!(
                value,
                serde_json::json!({ "theme": "nord", "appearance": wire, "language": "en" })
            );
            assert_eq!(
                read_preferences_file(directory.path(), Some(&key)).unwrap(),
                preferences
            );
        }

        let system =
            parse_preferences(br#"{"theme":"nord","appearance":"system","language":"en"}"#)
                .unwrap();
        assert_eq!(system.appearance, Appearance::System);
        assert_eq!(serde_json::to_vec(&system).unwrap(), legacy);
        assert!(parse_preferences(br#"{"theme":"nord","appearance":"dracula"}"#).is_err());
    }

    #[test]
    fn language_preferences_preserve_legacy_and_reject_invalid_encrypted_values() {
        for legacy in [
            br#"{"theme":"nord"}"#.as_slice(),
            br#"{"theme":"nord","appFont":{"kind":"system","family":"Noto Sans CJK SC"},"terminalFont":{"kind":"imported","id":"01234567-89ab-4cde-8f01-23456789abcd"}}"#.as_slice(),
        ] {
            let preferences = parse_preferences(legacy).unwrap();
            assert_eq!(preferences.language, None);
            assert_eq!(serde_json::to_vec(&preferences).unwrap(), legacy);
        }
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        for language in ["system", "zh-CN", "en", "zh-Hant", "ja", "ko", "bo"] {
            let original = format!(
                r#"{{"theme":"tokyo-night","appFont":{{"kind":"system","family":"Noto Sans CJK SC"}},"language":"{language}"}}"#
            );
            let preferences = parse_preferences(original.as_bytes()).unwrap();
            save_preferences_file(directory.path(), &preferences, &key).unwrap();
            let ciphertext = fs::read(directory.path().join(PREFERENCES_FILE)).unwrap();
            assert!(!ciphertext
                .windows(original.len())
                .any(|part| part == original.as_bytes()));
            assert_eq!(
                serde_json::to_string(
                    &read_preferences_file(directory.path(), Some(&key)).unwrap()
                )
                .unwrap(),
                original
            );
        }
        for language in ["fr", "zh-cn", ""] {
            let invalid = format!(r#"{{"theme":"nord","language":"{language}"}}"#);
            assert!(parse_preferences(invalid.as_bytes()).is_err());
        }
        let invalid = crypto::seal_local(br#"{"theme":"nord","language":"fr"}"#, &key).unwrap();
        atomic_write(&directory.path().join(PREFERENCES_FILE), &invalid).unwrap();
        let mut cached = None;
        assert!(
            load_workspace_file(&directory.path().join(WORKSPACE_FILE), &mut cached, |_| Ok(
                key.clone()
            ))
            .is_err()
        );
        assert!(cached.is_none());
        assert_eq!(
            fs::read(directory.path().join(PREFERENCES_FILE)).unwrap(),
            invalid
        );
    }

    #[test]
    fn theme_preferences_ids_remain_stable_for_encrypted_files() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        for id in [
            "system",
            "graphite-light",
            "graphite-dark",
            "nord",
            "dracula",
            "solarized-light",
            "one-dark",
            "flexoki-dark",
            "flexoki-light",
            "everforest-dark",
            "everforest-light",
            "kanagawa-wave",
            "kanagawa-dragon",
            "kanagawa-lotus",
            "rose-pine",
            "rose-pine-moon",
            "rose-pine-dawn",
            "catppuccin-mocha",
            "catppuccin-latte",
            "gruvbox-dark-soft",
            "gruvbox-light-soft",
            "solarized-dark",
            "tokyo-night",
            "monokai",
            "github-light",
            "vscode-dark-modern",
            "termfaro-dark",
            "vscode-light-modern",
            "vscode-abyss",
            "vscode-kimbie-dark",
            "vscode-quiet-light",
            "vscode-high-contrast",
            "vscode-red",
        ] {
            let original = format!(r#"{{"theme":"{id}"}}"#);
            let preferences = parse_preferences(original.as_bytes()).unwrap();
            save_preferences_file(directory.path(), &preferences, &key).unwrap();
            let restored = read_preferences_file(directory.path(), Some(&key)).unwrap();
            assert_eq!(serde_json::to_string(&restored).unwrap(), original);
            let mut host_workspace = workspace();
            host_workspace.hosts[0].theme = Some(preferences.theme.clone());
            host_workspace.local_terminals.push(LocalTerminal {
                id: "theme-terminal".into(),
                name: " Local Console ".into(),
                group: "legacy group name".into(),
                working_directory: "~/project path".into(),
                startup_command: "printf '%s\\n' 'hello 世界'\r\n\tpwd".into(),
                favorite: true,
                created_at: None,
                last_used_at: None,
                theme: Some(preferences.theme.clone()),
            });
            let original_workspace = workspace_bytes(&host_workspace).unwrap();
            let path = directory.path().join(WORKSPACE_FILE);
            save_workspace_file(&path, &host_workspace, &mut Some(key.clone()), |_| panic!())
                .unwrap();
            let reopened = load_workspace_file(&path, &mut None, |_| Ok(key.clone())).unwrap();
            assert_eq!(reopened, host_workspace);
            assert_eq!(workspace_bytes(&reopened).unwrap(), original_workspace);
        }
    }

    #[test]
    fn cloud_folders_remain_encrypted_and_survive_stale_ui_preferences() {
        use crate::cloud_sync::CloudProvider;
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let legacy = parse_preferences(br#"{"theme":"dracula"}"#).unwrap();
        assert!(legacy.cloud_sync_folders.is_none());
        assert!(!legacy.cloud_sync_enabled);
        let icloud = directory
            .path()
            .join("iCloud chosen folder")
            .to_str()
            .unwrap()
            .to_owned();
        let google = directory
            .path()
            .join("Google chosen folder")
            .to_str()
            .unwrap()
            .to_owned();
        set_cloud_sync_folder(
            directory.path(),
            &key,
            CloudProvider::Icloud,
            icloud.clone(),
        )
        .unwrap();
        set_cloud_sync_folder(
            directory.path(),
            &key,
            CloudProvider::Google,
            google.clone(),
        )
        .unwrap();
        save_ui_preferences(directory.path(), &key, legacy).unwrap();
        let folders = cloud_sync_folders(directory.path(), &key).unwrap();
        assert_eq!(folders.icloud, icloud);
        assert_eq!(folders.google, google);
        assert!(folders.onedrive.is_empty());
        let wire = fs::read(directory.path().join(PREFERENCES_FILE)).unwrap();
        assert!(!wire
            .windows(icloud.len())
            .any(|part| part == icloud.as_bytes()));
        let preferences = read_preferences_file(directory.path(), Some(&key)).unwrap();
        assert_eq!(preferences.theme, AppTheme::Dracula);
        assert!(serde_json::from_slice::<UiPreferences>(br#"{"theme":"dracula","cloudSyncFolders":{"icloud":"relative","google":"","onedrive":""}}"#).unwrap().validate().is_err());
        assert!(serde_json::from_slice::<UiPreferences>(br#"{"theme":"dracula","cloudSyncFolders":{"icloud":"","google":"","onedrive":"","password":"must not persist"}}"#).is_err());
    }

    #[test]
    fn cloud_sync_requires_explicit_enable_and_ui_saves_cannot_change_it() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let mut cached = Some(key.clone());
        save_vault_file(directory.path(), &vault_config(), &mut cached, |_| panic!()).unwrap();
        let vault_before = fs::read(directory.path().join(VAULT_FILE)).unwrap();
        set_cloud_sync_folder(
            directory.path(),
            &key,
            crate::cloud_sync::CloudProvider::Google,
            directory
                .path()
                .join("chosen folder")
                .to_str()
                .unwrap()
                .into(),
        )
        .unwrap();
        let folders = cloud_sync_folders(directory.path(), &key).unwrap();
        assert!(!cloud_sync_enabled(directory.path(), &key).unwrap());
        assert!(
            require_cloud_sync_scope(directory.path(), &key, directory.path())
                .unwrap_err()
                .contains("尚未开启")
        );
        let attempted_enable =
            parse_preferences(br#"{"theme":"dracula","cloudSyncEnabled":true}"#).unwrap();
        save_ui_preferences(directory.path(), &key, attempted_enable).unwrap();
        assert!(!cloud_sync_enabled(directory.path(), &key).unwrap());

        set_cloud_sync_enabled_file(directory.path(), &key, true).unwrap();
        require_cloud_sync_scope(directory.path(), &key, directory.path()).unwrap();
        assert!(
            require_cloud_sync_scope(directory.path(), &key, Path::new("/different-data"))
                .unwrap_err()
                .contains("已更改")
        );
        save_ui_preferences(
            directory.path(),
            &key,
            parse_preferences(br#"{"theme":"nord"}"#).unwrap(),
        )
        .unwrap();
        assert!(cloud_sync_enabled(directory.path(), &key).unwrap());
        assert_eq!(
            read_preferences_file(directory.path(), Some(&key))
                .unwrap()
                .theme,
            AppTheme::Nord
        );
        set_cloud_sync_enabled_file(directory.path(), &key, false).unwrap();
        assert!(!cloud_sync_enabled(directory.path(), &key).unwrap());
        assert_eq!(cloud_sync_folders(directory.path(), &key).unwrap(), folders);
        assert_eq!(
            fs::read(directory.path().join(VAULT_FILE)).unwrap(),
            vault_before
        );
        let mut migrated = vault_config();
        migrated.path = crate::vault::DEFAULT_PATH.into();
        assert!(commit_vault_path_migration_file(
            directory.path(),
            &key,
            &Some(vault_config()),
            &migrated
        )
        .unwrap_err()
        .contains("尚未开启"));
        assert_eq!(
            fs::read(directory.path().join(VAULT_FILE)).unwrap(),
            vault_before
        );
    }

    #[test]
    fn cloud_app_password_uses_only_the_current_password_envelope() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("data");
        fs::create_dir(&directory).unwrap();
        assert!(cloud_sync_app_password_envelope(&directory).is_err());
        let key = crypto::random_key();
        create_password_profile_storage(&directory, &key, "Master8Aa").unwrap();
        let envelope = cloud_sync_app_password_envelope(&directory).unwrap();
        assert_eq!(
            crypto::open_profile_key(&envelope, "Master8Aa")
                .unwrap()
                .as_ref(),
            key.as_ref()
        );
        assert!(crypto::open_profile_key(&envelope, "Wrong8Aa").is_err());
        assert!(crypto::validate_sync_password("short").is_err());
        assert!(crypto::validate_sync_password(&"x".repeat(33)).is_err());
    }

    #[test]
    fn preferences_are_encrypted_and_absent_preferences_do_not_initialize_storage() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(
            read_preferences_file(directory.path(), None).unwrap(),
            UiPreferences::default()
        );
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
        let preferences = UiPreferences {
            theme: AppTheme::Dracula,
            ..UiPreferences::default()
        };
        let key = crypto::random_key();
        save_preferences_file(directory.path(), &preferences, &key).unwrap();
        let path = directory.path().join(PREFERENCES_FILE);
        let ciphertext = fs::read(&path).unwrap();
        let plaintext = br#"{"theme":"dracula"}"#;
        assert!(!ciphertext
            .windows(plaintext.len())
            .any(|part| part == plaintext));
        assert!(read_preferences_file(directory.path(), None).is_err());
        assert!(read_preferences_file(directory.path(), Some(&crypto::random_key())).is_err());
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        assert_eq!(
            read_preferences_file(directory.path(), Some(&key)).unwrap(),
            preferences
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn session_restore_round_trips_and_preserves_other_encrypted_preferences() {
        let data = tempfile::tempdir().unwrap();
        let directory = data.path();
        let key = crypto::random_key();
        let preferences = UiPreferences {
            theme: AppTheme::Dracula,
            appearance: Appearance::Night,
            language: Some(Language::En),
            ..UiPreferences::default()
        };
        save_preferences_file(directory, &preferences, &key).unwrap();
        let snapshot: SessionRestore = serde_json::from_value(serde_json::json!({
            "groups": [{
                "id": "group",
                "focusedKey": "ssh",
                "root": {
                    "type": "split",
                    "id": "divider",
                    "direction": "column",
                    "ratio": 0.35,
                    "first": { "type": "leaf", "sessionKey": "local" },
                    "second": { "type": "leaf", "sessionKey": "ssh" }
                }
            }],
            "sessions": [
                { "key": "local", "title": "Local", "request": { "kind": "local" } },
                { "key": "ssh", "title": "Example SSH", "request": {
                    "kind": "ssh", "host": &workspace().hosts[0]
                }}
            ]
        }))
        .unwrap();
        save_session_restore_file(directory, &key, directory, Some(snapshot.clone())).unwrap();
        let mut loaded = read_preferences_file(directory, Some(&key)).unwrap();
        assert_eq!(loaded.session_restore.take(), Some(snapshot.clone()));
        assert_eq!(loaded, preferences);

        let provider = CredentialStorage::Keychain {
            id: uuid::Uuid::new_v4().to_string(),
        };
        set_credential_storage(directory, &key, &provider).unwrap();
        let stored = read_preferences_file(directory, Some(&key)).unwrap();
        assert_eq!(stored.session_restore.as_ref(), Some(&snapshot));
        assert_eq!(stored.credential_storage, provider);

        let path = directory.join(PREFERENCES_FILE);
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext.windows(11).any(|part| part == b"Example SSH"));
        let mut invalid = snapshot;
        invalid.groups[0].focused_key = "closed".into();
        assert!(save_session_restore_file(directory, &key, directory, Some(invalid)).is_err());
        let other = tempfile::tempdir().unwrap();
        assert!(save_session_restore_file(directory, &key, other.path(), None).is_err());
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);

        save_session_restore_file(directory, &key, directory, None).unwrap();
        assert_eq!(
            read_preferences_file(directory, Some(&key)).unwrap(),
            UiPreferences {
                credential_storage: provider,
                ..preferences
            }
        );
    }

    #[test]
    fn unknown_theme_or_damaged_preferences_never_prime_the_unlock_cache() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let path = directory.path().join(PREFERENCES_FILE);
        let invalid = crypto::seal_local(br#"{"theme":"unknown-theme"}"#, &key).unwrap();
        atomic_write(&path, &invalid).unwrap();
        assert!(has_local_data(directory.path()).unwrap());
        let mut cached = None;
        assert!(
            load_workspace_file(&directory.path().join(WORKSPACE_FILE), &mut cached, |_| Ok(
                key.clone()
            ))
            .is_err()
        );
        assert!(cached.is_none());
        assert_eq!(fs::read(&path).unwrap(), invalid);
        for bytes in [
            br#"{"theme":"unknown-theme"}"#.as_slice(),
            br#"{"theme":"nord","unexpected":true}"#.as_slice(),
            br#"{}"#.as_slice(),
        ] {
            assert!(parse_preferences(bytes).is_err());
        }
        let mut damaged = crypto::seal_local(br#"{"theme":"nord"}"#, &key).unwrap();
        *damaged.last_mut().unwrap() ^= 1;
        atomic_write(&path, &damaged).unwrap();
        assert!(read_preferences_file(directory.path(), Some(&key)).is_err());
        assert_eq!(fs::read(&path).unwrap(), damaged);
    }

    #[test]
    fn selecting_an_empty_store_preserves_locked_data_and_bypasses_an_unavailable_old_directory() {
        let device_security = tempfile::tempdir().unwrap();
        let default = tempfile::tempdir().unwrap();
        let old = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let old_key = crypto::random_key();
        let files = encrypted_directory_fixture(old.path(), &old_key);
        fs::write(
            old.path().join(PROTECTION_FILE),
            b"unreadable old protection",
        )
        .unwrap();
        let mut state = StorageState {
            directory: Some(old.path().to_path_buf()),
            key: Some(old_key.clone()),
        };
        let info =
            open_data_directory_at(target.path(), default.path(), &mut state, commit_locator)
                .unwrap();
        assert_eq!(info.protection, ProtectionMode::Unconfigured);
        assert!(state.key.is_none());
        assert_eq!(
            stored_directory(default.path()).unwrap(),
            target.path().canonicalize().unwrap()
        );
        assert_eq!(fs::read_dir(target.path()).unwrap().count(), 0);
        for (name, bytes) in &files {
            assert_eq!(fs::read(old.path().join(name)).unwrap(), *bytes);
        }
        assert_eq!(
            fs::read(old.path().join(PROTECTION_FILE)).unwrap(),
            b"unreadable old protection"
        );

        let password = "new encrypted directory password";
        configure_storage_at(
            target.path(),
            target.path(),
            default.path(),
            &device_security.path().join("device-keys"),
            &mut state.key,
            ProtectionMode::Password,
            Some(password),
            |_, _| panic!("Creating an independent password store cannot access OS secrets"),
        )
        .unwrap();
        assert_ne!(state.key.as_ref().unwrap().as_ref(), old_key.as_ref());
        assert_eq!(
            current_protection(target.path()).unwrap(),
            ProtectionMode::Password
        );

        state.directory = Some(old.path().join("disconnected-volume"));
        open_data_directory_at(old.path(), default.path(), &mut state, commit_locator).unwrap_err();
        assert_eq!(
            stored_directory(default.path()).unwrap(),
            target.path().canonicalize().unwrap()
        );
        let empty = tempfile::tempdir().unwrap();
        open_data_directory_at(empty.path(), default.path(), &mut state, commit_locator).unwrap();
        assert_eq!(
            stored_directory(default.path()).unwrap(),
            empty.path().canonicalize().unwrap()
        );
        assert!(state.key.is_none());
    }

    #[test]
    fn selecting_an_existing_password_store_keeps_it_locked_until_its_password_is_supplied() {
        let device_security = tempfile::tempdir().unwrap();
        let default = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let password = "selected store password";
        let mut target_key = None;
        configure_storage_at(
            target.path(),
            target.path(),
            default.path(),
            &device_security.path().join("device-keys"),
            &mut target_key,
            ProtectionMode::Password,
            Some(password),
            |_, _| panic!("Password storage cannot access OS secrets"),
        )
        .unwrap();
        let files = encrypted_directory_fixture(target.path(), target_key.as_ref().unwrap());
        let protection_bytes = fs::read(target.path().join(PROTECTION_FILE)).unwrap();
        let mut state = StorageState {
            directory: Some(default.path().to_path_buf()),
            key: Some(crypto::random_key()),
        };
        let info =
            open_data_directory_at(target.path(), default.path(), &mut state, commit_locator)
                .unwrap();
        assert_eq!(info.protection, ProtectionMode::Password);
        assert!(state.key.is_none());
        let protection = read_protection(target.path()).unwrap();
        assert!(unlock_data_key(
            target.path(),
            &device_security.path().join("device-keys"),
            protection.as_ref(),
            Some("wrong password for selected directory"),
            |_, _| panic!("A wrong password cannot fall back to OS secrets"),
        )
        .is_err());
        assert!(state.key.is_none());
        let unlocked = unlock_data_key(
            target.path(),
            &device_security.path().join("device-keys"),
            protection.as_ref(),
            Some(password),
            |_, _| panic!("Opening a selected password store cannot access OS secrets"),
        )
        .unwrap();
        let loaded =
            load_workspace_file(&target.path().join(WORKSPACE_FILE), &mut state.key, |_| {
                Ok(unlocked)
            })
            .unwrap();
        assert_eq!(loaded.hosts[0].hostname, "example.org");
        assert!(state.key.is_some());
        for (name, bytes) in files {
            assert_eq!(fs::read(target.path().join(name)).unwrap(), bytes);
        }
        assert_eq!(
            fs::read(target.path().join(PROTECTION_FILE)).unwrap(),
            protection_bytes
        );
    }

    #[test]
    fn rejected_directory_selection_and_locator_failure_preserve_active_store_and_cache() {
        let default = tempfile::tempdir().unwrap();
        let old = tempfile::tempdir().unwrap();
        let old_path = old.path().canonicalize().unwrap();
        let target = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let locator = serde_json::to_vec(&DirectoryLocator {
            directory: old_path.clone(),
            legacy_directory: None,
        })
        .unwrap();
        commit_locator(default.path(), &locator).unwrap();
        let mut state = StorageState {
            directory: Some(old_path.clone()),
            key: Some(key.clone()),
        };
        for name in [
            PROTECTION_FILE,
            PROTECTION_REQUIRED,
            ".termato-rekey.json",
            ".termato-rekey-leftover",
        ] {
            fs::write(target.path().join(name), b"invalid or incomplete").unwrap();
            assert!(
                open_data_directory_at(target.path(), default.path(), &mut state, |_, _| {
                    panic!("Invalid destinations cannot commit the locator")
                })
                .is_err()
            );
            fs::remove_file(target.path().join(name)).unwrap();
        }
        for path in [
            Path::new("relative-directory"),
            old.path(),
            &target.path().join("missing"),
        ] {
            assert!(
                open_data_directory_at(path, default.path(), &mut state, |_, _| {
                    panic!("Invalid or current destinations cannot commit the locator")
                })
                .is_err()
            );
        }
        fs::create_dir(target.path().join(CREDENTIALS_FILE)).unwrap();
        assert!(
            open_data_directory_at(target.path(), default.path(), &mut state, |_, _| {
                panic!("A directory cannot masquerade as credential ciphertext")
            })
            .is_err()
        );
        fs::remove_dir(target.path().join(CREDENTIALS_FILE)).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                old.path().join("secret"),
                target.path().join(WORKSPACE_FILE),
            )
            .unwrap();
            assert!(
                open_data_directory_at(target.path(), default.path(), &mut state, |_, _| {
                    panic!("Symbolic links cannot be opened as business data")
                })
                .is_err()
            );
            fs::remove_file(target.path().join(WORKSPACE_FILE)).unwrap();
        }
        assert!(
            open_data_directory_at(target.path(), default.path(), &mut state, |_, _| {
                Err("injected locator commit failure".into())
            })
            .is_err()
        );
        assert_eq!(stored_directory(default.path()).unwrap(), old_path);
        assert_eq!(state.directory.as_deref(), Some(old_path.as_path()));
        assert_eq!(state.key.as_ref().unwrap().as_ref(), key.as_ref());
        assert_eq!(fs::read_dir(target.path()).unwrap().count(), 0);
    }

    #[test]
    fn committed_directory_selection_keeps_the_new_store_on_a_later_sync_warning() {
        let default = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let mut state = StorageState {
            directory: Some(default.path().to_path_buf()),
            key: Some(crypto::random_key()),
        };
        let info =
            open_data_directory_at(target.path(), default.path(), &mut state, |root, bytes| {
                commit_locator(root, bytes)?;
                Ok(Some("injected post-commit sync warning".into()))
            })
            .unwrap();
        assert_eq!(
            info.warning.as_deref(),
            Some("injected post-commit sync warning")
        );
        let target_path = target.path().canonicalize().unwrap();
        assert_eq!(stored_directory(default.path()).unwrap(), target_path);
        assert_eq!(state.directory.as_deref(), Some(target_path.as_path()));
        assert!(state.key.is_none());
    }

    #[test]
    fn password_storage_is_self_contained_and_never_calls_keychain() {
        let device_security = tempfile::tempdir().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let password = "independent master password";
        let mut cached = None;
        let calls = std::cell::Cell::new(0);
        let info = configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Password,
            Some(password),
            |_, _| {
                calls.set(calls.get() + 1);
                Err("Password mode cannot store OS secrets".into())
            },
        )
        .unwrap();
        assert_eq!(info.protection, ProtectionMode::Password);
        assert_eq!(calls.get(), 0);
        assert!(has_local_data(directory.path()).unwrap());
        assert!(directory.path().join(PROTECTION_REQUIRED).exists());
        let original_key = cached.as_ref().unwrap().clone();
        save_workspace_file(
            &directory.path().join(WORKSPACE_FILE),
            &workspace(),
            &mut cached,
            |_| panic!("Configured writes never acquire an OS key"),
        )
        .unwrap();
        let original = fs::read(directory.path().join(WORKSPACE_FILE)).unwrap();
        let protection = read_protection(directory.path()).unwrap();
        let reopened = unlock_data_key(
            directory.path(),
            &device_security.path().join("device-keys"),
            protection.as_ref(),
            Some(password),
            |_, _| {
                calls.set(calls.get() + 1);
                Err("Password mode cannot read OS secrets".into())
            },
        )
        .unwrap();
        assert_eq!(reopened.as_ref(), original_key.as_ref());
        let mut restarted_cache = Some(reopened);
        assert_eq!(
            load_workspace_file(
                &directory.path().join(WORKSPACE_FILE),
                &mut restarted_cache,
                |_| panic!("The supplied password already unlocked the DEK")
            )
            .unwrap(),
            workspace()
        );
        assert!(unlock_data_key(
            directory.path(),
            &device_security.path().join("device-keys"),
            protection.as_ref(),
            Some("a different long password"),
            |_, _| panic!("Wrong password must not try Keychain")
        )
        .is_err());
        fs::remove_file(directory.path().join(PROTECTION_REQUIRED)).unwrap();
        assert!(read_protection(directory.path()).is_err());
        fs::write(directory.path().join(PROTECTION_REQUIRED), b"not empty").unwrap();
        assert!(read_protection(directory.path()).is_err());
        fs::write(directory.path().join(PROTECTION_REQUIRED), b"").unwrap();
        let mut encoded: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.path().join(PROTECTION_FILE)).unwrap())
                .unwrap();
        encoded["envelope"]["ciphertext"] = serde_json::Value::String("AA==".into());
        fs::write(
            directory.path().join(PROTECTION_FILE),
            serde_json::to_vec(&encoded).unwrap(),
        )
        .unwrap();
        let damaged = read_protection(directory.path()).unwrap();
        assert!(unlock_data_key(
            directory.path(),
            &device_security.path().join("device-keys"),
            damaged.as_ref(),
            Some(password),
            |_, _| panic!("Tampering must not try Keychain")
        )
        .is_err());
        fs::remove_file(directory.path().join(PROTECTION_FILE)).unwrap();
        assert!(read_protection(directory.path())
            .err()
            .unwrap()
            .contains("缺失"));
        assert!(require_configured_for_save(directory.path(), &cached).is_err());
        assert_eq!(calls.get(), 0);
        assert_eq!(
            fs::read(directory.path().join(WORKSPACE_FILE)).unwrap(),
            original
        );
    }

    #[test]
    fn legacy_to_password_rotates_the_provider_key_and_directory_moves_preserve_ciphertext() {
        let device_security = tempfile::tempdir().unwrap();
        let temporary = tempfile::tempdir().unwrap();
        let original = temporary.path().join("default");
        let selected = temporary.path().join("selected");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&selected).unwrap();
        let legacy_key = crypto::random_key();
        let old_files = encrypted_directory_fixture(&original, &legacy_key);
        let reads = std::cell::Cell::new(0);
        let mut cached = Some(
            unlock_data_key(
                &original,
                &device_security.path().join("device-keys"),
                None,
                None,
                |account, create| {
                    assert_eq!(account, KEY_ACCOUNT);
                    assert!(!create);
                    reads.set(reads.get() + 1);
                    Ok(legacy_key.clone())
                },
            )
            .unwrap(),
        );
        let password = "independent storage password";
        configure_storage_at(
            &original,
            &original,
            &original,
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Password,
            Some(password),
            |_, _| panic!("Conversion cannot access OS entries"),
        )
        .unwrap();
        assert_eq!(reads.get(), 1);
        let first_password_key = cached.as_ref().unwrap().clone();
        assert_ne!(first_password_key.as_ref(), legacy_key.as_ref());
        let mut converted = Vec::new();
        for (name, bytes) in &old_files {
            let new_cipher = fs::read(original.join(name)).unwrap();
            assert!(crypto::open_local(&new_cipher, &legacy_key).is_err());
            assert_eq!(
                crypto::open_local(&new_cipher, &first_password_key)
                    .unwrap()
                    .as_slice(),
                crypto::open_local(bytes, &legacy_key).unwrap().as_slice()
            );
            converted.push((name.clone(), new_cipher));
        }
        let wrapper = fs::read(original.join(PROTECTION_FILE)).unwrap();
        configure_storage_at(
            &original,
            &selected,
            &original,
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Password,
            None,
            |_, _| panic!("Moving password storage cannot access OS secrets"),
        )
        .unwrap();
        assert_eq!(fs::read(selected.join(PROTECTION_FILE)).unwrap(), wrapper);
        for (name, bytes) in &converted {
            assert_eq!(fs::read(selected.join(name)).unwrap(), *bytes);
        }
        let protection = read_protection(&selected).unwrap();
        assert_eq!(
            unlock_data_key(
                &selected,
                &device_security.path().join("device-keys"),
                protection.as_ref(),
                Some(password),
                |_, _| panic!()
            )
            .unwrap()
            .as_ref(),
            first_password_key.as_ref()
        );
        let new_password = "changed master password";
        configure_storage_at(
            &selected,
            &selected,
            &original,
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Password,
            Some(new_password),
            |_, _| panic!(),
        )
        .unwrap();
        let changed_key = cached.as_ref().unwrap().clone();
        assert_ne!(changed_key.as_ref(), first_password_key.as_ref());
        let changed = read_protection(&selected).unwrap();
        assert!(unlock_data_key(
            &selected,
            &device_security.path().join("device-keys"),
            changed.as_ref(),
            Some(password),
            |_, _| panic!()
        )
        .is_err());
        assert_eq!(
            unlock_data_key(
                &selected,
                &device_security.path().join("device-keys"),
                changed.as_ref(),
                Some(new_password),
                |_, _| panic!()
            )
            .unwrap()
            .as_ref(),
            changed_key.as_ref()
        );
        for (name, _) in &old_files {
            assert!(crypto::open_local(
                &fs::read(selected.join(name)).unwrap(),
                &first_password_key
            )
            .is_err());
        }
        migrate_directory(
            &selected,
            &original,
            &original,
            Some(&changed_key),
            commit_locator,
        )
        .unwrap();
        for (name, bytes) in old_files {
            assert_eq!(
                crypto::open_local(&fs::read(original.join(name)).unwrap(), &changed_key)
                    .unwrap()
                    .as_slice(),
                crypto::open_local(&bytes, &legacy_key).unwrap().as_slice()
            );
        }
    }

    #[test]
    fn keychain_is_only_selected_explicitly_and_uses_a_new_account() {
        let device_security = tempfile::tempdir().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let mut cached = None;
        assert_eq!(
            current_protection(directory.path()).unwrap(),
            ProtectionMode::Unconfigured
        );
        assert!(require_configured_for_save(directory.path(), &cached)
            .unwrap_err()
            .contains("选择"));
        let mut stored = None;
        let info = configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Keychain,
            None,
            |account, key| {
                assert_ne!(account, KEY_ACCOUNT);
                assert!(account.starts_with("storage-key-"));
                stored = Some((account.to_owned(), Zeroizing::new(*key)));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(info.protection, ProtectionMode::Keychain);
        let (account, key) = stored.unwrap();
        assert_eq!(key.as_ref(), cached.as_ref().unwrap().as_ref());
        let metadata = read_protection(directory.path()).unwrap();
        let reopened = unlock_data_key(
            directory.path(),
            &device_security.path().join("device-keys"),
            metadata.as_ref(),
            None,
            |requested, create| {
                assert_eq!(requested, account);
                assert!(!create);
                Ok(key.clone())
            },
        )
        .unwrap();
        assert_eq!(reopened.as_ref(), key.as_ref());
        save_workspace_file(
            &directory.path().join(WORKSPACE_FILE),
            &workspace(),
            &mut cached,
            |_| panic!(),
        )
        .unwrap();
        configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Password,
            Some("portable local password"),
            |_, _| panic!("Switching away from Keychain does not write or delete OS entries"),
        )
        .unwrap();
        let password_metadata = read_protection(directory.path()).unwrap();
        assert_eq!(
            unlock_data_key(
                directory.path(),
                &device_security.path().join("device-keys"),
                password_metadata.as_ref(),
                Some("portable local password"),
                |_, _| panic!()
            )
            .unwrap()
            .as_ref(),
            cached.as_ref().unwrap().as_ref()
        );
        assert_ne!(cached.as_ref().unwrap().as_ref(), key.as_ref());
        let new_cipher = fs::read(directory.path().join(WORKSPACE_FILE)).unwrap();
        assert!(crypto::open_local(&new_cipher, &key).is_err());
    }

    #[test]
    fn changing_mode_and_directory_is_one_transaction_and_never_changes_source_on_failure() {
        let device_security = tempfile::tempdir().unwrap();
        let temporary = tempfile::tempdir().unwrap();
        let original = temporary.path().join("default");
        let target = temporary.path().join("target");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&target).unwrap();
        let key = crypto::random_key();
        let initial_files = encrypted_directory_fixture(&original, &key);
        let mut cached = Some(key.clone());
        configure_storage_at(
            &original,
            &original,
            &original,
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Password,
            Some("original source password"),
            |_, _| panic!(),
        )
        .unwrap();
        let source_key = cached.as_ref().unwrap().clone();
        let files: Vec<_> = initial_files
            .iter()
            .map(|(name, _)| (name.clone(), fs::read(original.join(name)).unwrap()))
            .collect();
        let source_wrapper = fs::read(original.join(PROTECTION_FILE)).unwrap();
        fs::create_dir(original.join(LOCATOR)).unwrap();
        let error = configure_storage_at(
            &original,
            &target,
            &original,
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Keychain,
            None,
            |_, wrapped| {
                assert_ne!(wrapped, source_key.as_ref());
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.contains("数据目录设置"));
        assert_eq!(
            current_protection(&original).unwrap(),
            ProtectionMode::Password
        );
        assert_eq!(
            fs::read(original.join(PROTECTION_FILE)).unwrap(),
            source_wrapper
        );
        assert!(original.join(PROTECTION_REQUIRED).exists());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        for (name, bytes) in &files {
            assert_eq!(fs::read(original.join(name)).unwrap(), *bytes);
        }
        fs::remove_dir(original.join(LOCATOR)).unwrap();
        configure_storage_at(
            &original,
            &target,
            &original,
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Keychain,
            None,
            |_, wrapped| {
                assert_ne!(wrapped, source_key.as_ref());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            current_protection(&target).unwrap(),
            ProtectionMode::Keychain
        );
        assert!(!original.join(PROTECTION_FILE).exists());
        let new_key = cached.as_ref().unwrap();
        assert_ne!(new_key.as_ref(), source_key.as_ref());
        for (name, bytes) in files {
            let ciphertext = fs::read(target.join(name)).unwrap();
            assert!(crypto::open_local(&ciphertext, &source_key).is_err());
            assert_eq!(
                crypto::open_local(&ciphertext, new_key).unwrap().as_slice(),
                crypto::open_local(&bytes, &source_key).unwrap().as_slice()
            );
        }
    }

    #[test]
    fn destination_with_a_journal_or_reserved_transaction_is_never_reused() {
        let device_security = tempfile::tempdir().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        let target = directory.path().join("target");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&target).unwrap();
        let key = crypto::random_key();
        let files = encrypted_directory_fixture(&source, &key);
        fs::write(
            target.join(".termato-rekey.json"),
            b"unfinished target transaction",
        )
        .unwrap();
        assert!(
            migrate_directory(&source, &target, &source, Some(&key), commit_locator)
                .unwrap_err()
                .contains("事务")
        );
        let mut cached = Some(key.clone());
        assert!(configure_storage_at(
            &source,
            &target,
            &source,
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Keychain,
            None,
            |_, _| panic!("Target conflicts must be checked before accessing Keychain")
        )
        .unwrap_err()
        .contains("事务"));
        assert_eq!(
            fs::read(target.join(".termato-rekey.json")).unwrap(),
            b"unfinished target transaction"
        );
        fs::remove_file(target.join(".termato-rekey.json")).unwrap();
        let reserved = target.join(format!(".termato-rekey-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&reserved).unwrap();
        fs::write(reserved.join("unrelated"), b"retain").unwrap();
        assert!(
            migrate_directory(&source, &target, &source, Some(&key), commit_locator)
                .unwrap_err()
                .contains("事务")
        );
        assert_eq!(fs::read(reserved.join("unrelated")).unwrap(), b"retain");
        for (name, bytes) in files {
            assert_eq!(fs::read(source.join(&name)).unwrap(), bytes);
            assert!(!target.join(name).exists());
        }
        assert!(!source.join(LOCATOR).exists());
    }

    #[test]
    fn same_directory_transaction_error_discards_the_cached_key_before_any_retry() {
        let device_security = tempfile::tempdir().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        encrypted_directory_fixture(directory.path(), &key);
        let mut cached = Some(key);
        configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Password,
            Some("original protected password"),
            |_, _| panic!(),
        )
        .unwrap();
        let before = fs::read(directory.path().join(PROTECTION_FILE)).unwrap();
        let error = configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Keychain,
            None,
            |_, _| {
                fs::create_dir(directory.path().join(".termato-rekey.json")).unwrap();
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.contains("重新解锁"));
        assert!(cached.is_none());
        assert_eq!(
            fs::read(directory.path().join(PROTECTION_FILE)).unwrap(),
            before
        );
    }

    #[test]
    fn failed_protection_write_cleans_only_its_new_marker_and_unknown_metadata_is_not_legacy() {
        let device_security = tempfile::tempdir().unwrap();
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join(PROTECTION_FILE)).unwrap();
        assert!(commit_protection(directory.path(), b"{} ").is_err());
        assert!(!directory.path().join(PROTECTION_REQUIRED).exists());
        fs::write(directory.path().join(PROTECTION_REQUIRED), b"").unwrap();
        assert!(commit_protection(directory.path(), b"{}").is_err());
        assert!(directory.path().join(PROTECTION_REQUIRED).exists());
        fs::remove_dir(directory.path().join(PROTECTION_FILE)).unwrap();
        fs::write(
            directory.path().join(PROTECTION_FILE),
            br#"{"protection":"future","version":999}"#,
        )
        .unwrap();
        assert!(read_protection(directory.path()).is_err());
        assert!(current_protection(directory.path()).is_err());
        let mut cached = None;
        assert!(configure_storage_at(
            directory.path(),
            directory.path(),
            directory.path(),
            &device_security.path().join("device-keys"),
            &mut cached,
            ProtectionMode::Keychain,
            None,
            |_, _| panic!("Damaged metadata must never create a replacement OS key")
        )
        .is_err());
    }

    #[test]
    fn directory_migration_preserves_ciphertext_keys_permissions_and_runtime_then_can_return() {
        let temporary = tempfile::tempdir().unwrap();
        let original = temporary.path().join("default");
        let target = temporary.path().join("chosen");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&target).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let key = crypto::random_key();
        let files = encrypted_directory_fixture(&original, &key);
        fs::create_dir(original.join("runtime-keys")).unwrap();
        fs::write(
            original.join("runtime-keys/identity-active"),
            b"active connection lease",
        )
        .unwrap();
        fs::write(original.join("unrelated-backup.termato"), b"keep").unwrap();
        fs::write(target.join("unrelated.txt"), b"retain").unwrap();
        let migrated =
            migrate_directory(&original, &target, &original, Some(&key), commit_locator).unwrap();
        assert_eq!(
            Path::new(&migrated.directory),
            target.canonicalize().unwrap()
        );
        assert!(migrated.warning.is_none());
        assert_eq!(
            stored_directory(&original).unwrap(),
            target.canonicalize().unwrap()
        );
        for (name, bytes) in &files {
            assert_eq!(fs::read(target.join(name)).unwrap(), *bytes);
            assert!(!original.join(name).exists());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(target.join(name))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o600
                );
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
        assert!(!target.join("runtime-keys").exists());
        assert_eq!(
            fs::read(original.join("runtime-keys/identity-active")).unwrap(),
            b"active connection lease"
        );
        assert_eq!(
            fs::read(original.join("unrelated-backup.termato")).unwrap(),
            b"keep"
        );
        let mut cached = None;
        assert_eq!(
            load_workspace_file(&target.join(WORKSPACE_FILE), &mut cached, |exists| {
                assert!(exists);
                Ok(key.clone())
            })
            .unwrap(),
            workspace()
        );
        assert_eq!(
            crate::credentials::read_credentials_file(&target.join(CREDENTIALS_FILE), &key)
                .unwrap()[0]
                .id(),
            "saved-password"
        );
        assert_eq!(
            read_encrypted_vault(&target, &key).unwrap().url,
            vault_config().url
        );
        assert_eq!(
            read_preferences_file(&target, Some(&key)).unwrap().theme,
            AppTheme::Nord
        );
        migrate_directory(&target, &original, &original, Some(&key), commit_locator).unwrap();
        for (name, bytes) in files {
            assert_eq!(fs::read(original.join(&name)).unwrap(), bytes);
            assert!(!target.join(name).exists());
        }
        assert_eq!(
            stored_directory(&original).unwrap(),
            original.canonicalize().unwrap()
        );
        assert_eq!(fs::read(target.join("unrelated.txt")).unwrap(), b"retain");
    }

    #[test]
    fn empty_directory_can_switch_without_key_and_missing_custom_directory_is_never_empty_data() {
        let temporary = tempfile::tempdir().unwrap();
        let default = temporary.path().join("not-created");
        let target = temporary.path().join("target");
        fs::create_dir(&target).unwrap();
        migrate_directory(&default, &target, &default, None, commit_locator).unwrap();
        assert_eq!(
            stored_directory(&default).unwrap(),
            target.canonicalize().unwrap()
        );
        assert!(!has_local_data(&target).unwrap());
        assert!(!default.join(WORKSPACE_FILE).exists());
        let missing = temporary.path().join("disconnected");
        assert!(
            migrate_directory(&missing, &target, &default, None, commit_locator)
                .unwrap_err()
                .contains("当前自定义目录不可用")
        );
        assert!(
            migrate_directory(&target, &missing, &default, None, commit_locator)
                .unwrap_err()
                .contains("目标目录不可用")
        );
    }

    #[test]
    fn migration_rejects_locked_source_conflicts_and_tampering_without_changing_source() {
        let temporary = tempfile::tempdir().unwrap();
        let original = temporary.path().join("default");
        let target = temporary.path().join("target");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&target).unwrap();
        let key = crypto::random_key();
        let files = encrypted_directory_fixture(&original, &key);
        assert!(
            migrate_directory(&original, &target, &original, None, commit_locator)
                .unwrap_err()
                .contains("先解锁")
        );
        fs::write(target.join(CREDENTIALS_FILE), b"existing user data").unwrap();
        assert!(
            migrate_directory(&original, &target, &original, Some(&key), commit_locator)
                .unwrap_err()
                .contains("不会覆盖")
        );
        assert_eq!(
            fs::read(target.join(CREDENTIALS_FILE)).unwrap(),
            b"existing user data"
        );
        fs::remove_file(target.join(CREDENTIALS_FILE)).unwrap();
        fs::write(original.join(CREDENTIALS_FILE), b"tampered").unwrap();
        assert!(
            migrate_directory(&original, &target, &original, Some(&key), commit_locator).is_err()
        );
        assert!(!original.join(LOCATOR).exists());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        assert_eq!(fs::read(original.join(WORKSPACE_FILE)).unwrap(), files[0].1);
        assert_eq!(
            fs::read(original.join(CREDENTIALS_FILE)).unwrap(),
            b"tampered"
        );
    }

    #[test]
    fn locator_commit_failure_rolls_back_only_new_destination_files() {
        let temporary = tempfile::tempdir().unwrap();
        let original = temporary.path().join("default");
        let target = temporary.path().join("target");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&target).unwrap();
        let key = crypto::random_key();
        let files = encrypted_directory_fixture(&original, &key);
        fs::write(target.join("unrelated"), b"retain").unwrap();
        let error = migrate_directory(&original, &target, &original, Some(&key), |_, _| {
            Err("locator write denied".into())
        })
        .unwrap_err();
        assert_eq!(error, "locator write denied");
        for (name, bytes) in files {
            assert_eq!(fs::read(original.join(&name)).unwrap(), bytes);
            assert!(!target.join(name).exists());
        }
        assert!(!original.join(LOCATOR).exists());
        assert_eq!(fs::read(target.join("unrelated")).unwrap(), b"retain");
    }

    #[test]
    fn locator_post_commit_warning_keeps_destination_and_reports_the_committed_root() {
        let temporary = tempfile::tempdir().unwrap();
        let original = temporary.path().join("default");
        let target = temporary.path().join("target");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&target).unwrap();
        let key = crypto::random_key();
        let files = encrypted_directory_fixture(&original, &key);
        let result = migrate_directory(
            &original,
            &target,
            &original,
            Some(&key),
            |default, bytes| {
                commit_locator(default, bytes)?;
                Ok(Some("committed but directory sync failed".into()))
            },
        )
        .unwrap();
        assert_eq!(
            result.warning.as_deref(),
            Some("committed but directory sync failed")
        );
        assert_eq!(Path::new(&result.directory), target.canonicalize().unwrap());
        assert_eq!(
            stored_directory(&original).unwrap(),
            target.canonicalize().unwrap()
        );
        for (name, bytes) in files {
            assert_eq!(fs::read(original.join(&name)).unwrap(), bytes);
            assert_eq!(fs::read(target.join(name)).unwrap(), bytes);
        }
    }

    #[cfg(unix)]
    #[test]
    fn dangling_locator_is_an_error_instead_of_a_default_directory() {
        let directory = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("missing-settings", directory.path().join(LOCATOR)).unwrap();
        assert!(stored_directory(directory.path()).is_err());
        assert!(fs::symlink_metadata(directory.path().join(LOCATOR))
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn dangling_target_symlink_is_a_conflict_not_an_empty_slot() {
        let temporary = tempfile::tempdir().unwrap();
        let target = temporary.path().join("target");
        fs::create_dir(&target).unwrap();
        let original = temporary.path().join("default");
        std::os::unix::fs::symlink("missing", target.join(WORKSPACE_FILE)).unwrap();
        assert!(
            migrate_directory(&original, &target, &original, None, commit_locator)
                .unwrap_err()
                .contains("不会覆盖")
        );
        assert!(fs::symlink_metadata(target.join(WORKSPACE_FILE))
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn migration_encrypts_legacy_vault_in_target_without_copying_plaintext() {
        let temporary = tempfile::tempdir().unwrap();
        let original = temporary.path().join("default");
        let target = temporary.path().join("target");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&target).unwrap();
        let key = crypto::random_key();
        let bytes = serde_json::to_vec(&vault_config()).unwrap();
        fs::write(original.join("vault.json"), &bytes).unwrap();
        migrate_directory(&original, &target, &original, Some(&key), commit_locator).unwrap();
        assert!(!target.join("vault.json").exists());
        assert!(!original.join("vault.json").exists());
        let encrypted = fs::read(target.join(VAULT_FILE)).unwrap();
        assert!(!String::from_utf8_lossy(&encrypted).contains("vault.example.org"));
        assert_eq!(
            crypto::open_local(&encrypted, &key).unwrap().as_slice(),
            bytes
        );
    }

    #[test]
    fn vault_only_explicit_unlock_encrypts_legacy_and_reopens_without_workspace() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let legacy = serde_json::to_vec(&vault_config()).unwrap();
        fs::write(directory.path().join("vault.json"), &legacy).unwrap();
        assert!(has_local_data(directory.path()).unwrap());
        let mut cached = None;
        let workspace_path = directory.path().join(WORKSPACE_FILE);
        let opened = load_workspace_file(&workspace_path, &mut cached, |encrypted_exists| {
            assert!(!encrypted_exists);
            Ok(key.clone())
        })
        .unwrap();
        assert_eq!(opened, Workspace::default());
        assert!(cached.is_some());
        assert!(!workspace_path.exists());
        assert!(!directory.path().join("vault.json").exists());
        let cipher = fs::read(directory.path().join(VAULT_FILE)).unwrap();
        assert!(!String::from_utf8_lossy(&cipher).contains("vault.example.org"));
        assert_eq!(
            crypto::open_local(&cipher, &key).unwrap().as_slice(),
            legacy
        );
        let mut relocked = None;
        load_workspace_file(&workspace_path, &mut relocked, |encrypted_exists| {
            assert!(encrypted_exists);
            Ok(key.clone())
        })
        .unwrap();
        assert_eq!(
            read_encrypted_vault(directory.path(), &key)
                .unwrap()
                .namespace,
            "team"
        );
        fs::write(directory.path().join(VAULT_FILE), b"tampered").unwrap();
        let mut locked = None;
        assert!(load_workspace_file(&workspace_path, &mut locked, |_| Ok(key.clone())).is_err());
        assert!(locked.is_none());
        assert_eq!(
            fs::read(directory.path().join(VAULT_FILE)).unwrap(),
            b"tampered"
        );
    }

    #[test]
    fn vault_save_is_encrypted_cached_and_refuses_locked_existing_data() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let mut cached = None;
        save_vault_file(directory.path(), &vault_config(), &mut cached, |exists| {
            assert!(!exists);
            Ok(key.clone())
        })
        .unwrap();
        let before = fs::read(directory.path().join(VAULT_FILE)).unwrap();
        let mut locked = None;
        assert!(
            save_vault_file(directory.path(), &vault_config(), &mut locked, |_| panic!(
                "Locked save cannot request a new key"
            ))
            .unwrap_err()
            .contains("尚未解锁")
        );
        assert_eq!(fs::read(directory.path().join(VAULT_FILE)).unwrap(), before);
        let mut updated = vault_config();
        updated.path = "new/path".into();
        save_vault_file(directory.path(), &updated, &mut cached, |_| {
            panic!("Cached edits never revisit credentials")
        })
        .unwrap();
        assert_eq!(
            read_encrypted_vault(directory.path(), &key).unwrap().path,
            "new/path"
        );
        assert!(!directory.path().join("vault.json").exists());
    }

    #[test]
    fn vault_path_migration_commits_only_unchanged_configuration_and_preserves_custom_fields() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        set_cloud_sync_enabled_file(directory.path(), &key, true).unwrap();
        let mut original = vault_config();
        original.path = "termato/workspace".into();
        original.namespace = "Original-Team".into();
        let mut cached = Some(key.clone());
        save_vault_file(directory.path(), &original, &mut cached, |_| panic!()).unwrap();
        let expected = Some(original.clone());
        let mut migrated = original.clone();
        migrated.path = crate::vault::DEFAULT_PATH.into();
        commit_vault_path_migration_file(directory.path(), &key, &expected, &migrated).unwrap();
        assert_eq!(
            read_encrypted_vault(directory.path(), &key).unwrap(),
            migrated
        );

        let mut changed = original.clone();
        changed.path = "custom/existing/path".into();
        save_vault_file(directory.path(), &changed, &mut cached, |_| panic!()).unwrap();
        let ciphertext = fs::read(directory.path().join(VAULT_FILE)).unwrap();
        assert!(
            commit_vault_path_migration_file(directory.path(), &key, &expected, &migrated)
                .unwrap_err()
                .contains("迁移期间已更改")
        );
        assert_eq!(
            fs::read(directory.path().join(VAULT_FILE)).unwrap(),
            ciphertext
        );
        assert_eq!(
            read_encrypted_vault(directory.path(), &key).unwrap(),
            changed
        );
        fs::remove_file(directory.path().join(VAULT_FILE)).unwrap();
        assert!(
            commit_vault_path_migration_file(directory.path(), &key, &expected, &migrated).is_err()
        );
        assert!(!directory.path().join(VAULT_FILE).exists());
        fs::write(
            directory.path().join("vault.json"),
            b"external configuration",
        )
        .unwrap();
        assert!(
            commit_vault_path_migration_file(directory.path(), &key, &None, &migrated).is_err()
        );
        assert!(!directory.path().join(VAULT_FILE).exists());
        assert_eq!(
            fs::read(directory.path().join("vault.json")).unwrap(),
            b"external configuration"
        );
        fs::remove_file(directory.path().join("vault.json")).unwrap();
        commit_vault_path_migration_file(directory.path(), &key, &None, &migrated).unwrap();
        assert_eq!(
            read_encrypted_vault(directory.path(), &key).unwrap(),
            migrated
        );
    }

    #[test]
    fn legacy_dark_theme_alias_preserves_the_theme_under_its_current_name() {
        let legacy = parse_preferences(br#"{"theme":"termato-dark"}"#).unwrap();
        assert!(matches!(legacy.theme, AppTheme::TermfaroDark));
        assert_eq!(
            serde_json::to_string(&legacy).unwrap(),
            r#"{"theme":"termfaro-dark"}"#
        );
    }

    #[test]
    fn private_key_text_is_rejected_before_workspace_storage_or_import() {
        for identity in [
            "-----BEGIN OPENSSH PRIVATE KEY-----\nsecret\n-----END OPENSSH PRIVATE KEY-----",
            "-----BEGIN RSA PRIVATE KEY----- secret",
            "  -----BEGIN RSA PRIVATE KEY-----secret-----END RSA PRIVATE KEY-----",
            "/home/me/.ssh/key\nsecret",
            "C:\\Users\\me\\key\r",
            "~/key\tother",
        ] {
            let mut value = workspace();
            value.hosts[0].identity_file = identity.into();
            assert!(workspace_bytes(&value).unwrap_err().contains("私钥"));
            let imported = serde_json::to_vec(&value).unwrap();
            assert!(workspace_from_bytes(&imported)
                .unwrap_err()
                .contains("私钥"));
        }
    }

    #[test]
    fn workspace_roundtrip_preserves_identity_paths_from_other_platforms() {
        for identity in [
            r"C:\Users\alice\.ssh\id_ed25519",
            "/home/alice/.ssh/id with spaces",
            "~/.ssh/id_ed25519",
            "",
        ] {
            let mut value = workspace();
            value.hosts[0].identity_file = identity.into();
            let restored = workspace_from_bytes(&workspace_bytes(&value).unwrap()).unwrap();
            assert_eq!(restored.hosts[0].identity_file, identity);
        }
    }

    #[test]
    fn reject_unsupported_schema_and_dangling_tunnel() {
        let mut value = workspace();
        value.version = 2;
        assert!(validate_workspace(&value).is_err());
        value.version = 1;
        value.tunnels.push(Tunnel {
            id: "tunnel1".into(),
            name: "db".into(),
            host_id: "missing".into(),
            kind: TunnelKind::Local,
            listen_port: 5432,
            destination_host: "localhost".into(),
            destination_port: 5432,
        });
        assert!(validate_workspace(&value).unwrap_err().contains("不存在"));
    }

    #[test]
    fn reject_duplicate_ids_and_unknown_fields() {
        let mut value = workspace();
        value.hosts.push(value.hosts[0].clone());
        assert!(validate_workspace(&value).is_err());
        assert!(workspace_from_bytes(
            br#"{"version":1,"hosts":[],"snippets":[],"tunnels":[],"privateKey":"not accepted"}"#
        )
        .is_err());
    }

    #[test]
    fn atomic_save_replaces_existing_and_preserves_private_permissions() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        atomic_write(&path, b"first").unwrap();
        atomic_write(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn archive_carries_reference_without_reading_key_file() {
        let value = workspace();
        assert_eq!(
            workspace_from_bytes(&workspace_bytes(&value).unwrap()).unwrap(),
            value
        );
    }

    #[test]
    fn host_only_export_keeps_original_host_fields_and_only_related_groups() {
        let mut source = workspace();
        let host = &mut source.hosts[0];
        host.name = "  主机 # 1  ".into();
        host.username = "部署#account-user".into();
        host.port = 2222;
        host.group = " 原始组 # - ".into();
        host.tags = vec!["linux".into(), "linux".into(), " Team ".into()];
        host.identity_file = r"C:\not-on-this-device\PRIVATE_PATH_MARKER".into();
        host.credential_id = Some("credential-reference-marker".into());
        host.proxy_jump = "jump-user@bastion.example:2202".into();
        host.jumpserver = Some(JumpServerTarget {
            asset: "asset.example".into(),
            username: "asset-user".into(),
        });
        host.note = " 原始备注\n第二行 ".into();
        host.favorite = true;
        host.created_at = Some(1_800_000_123_456);
        host.last_used_at = Some(1_800_000_567_890);
        host.icon = Some(crate::host_os::HostIcon::Ubuntu);
        host.detected_icon = Some(crate::host_os::HostIcon::Debian);
        host.theme = Some(AppTheme::TokyoNight);
        let mut legacy_host = host.clone();
        legacy_host.id = "host2".into();
        legacy_host.hostname = "other.example".into();
        legacy_host.group = "只有原始名称，没有分组元数据".into();
        legacy_host.credential_id = None;
        legacy_host.jumpserver = None;
        source.hosts.push(legacy_host);
        source.groups = vec![
            HostGroup {
                name: "Empty group".into(),
                icon: GroupIcon::Folder,
                color: None,
            },
            HostGroup {
                name: " 原始组 # - ".into(),
                icon: GroupIcon::Cloud,
                color: Some("#12abEF".into()),
            },
            HostGroup {
                name: "Local only".into(),
                icon: GroupIcon::Code,
                color: None,
            },
        ];
        source.local_terminals.push(LocalTerminal {
            id: "local-profile".into(),
            name: "Local profile".into(),
            group: "Local only".into(),
            working_directory: "/tmp".into(),
            startup_command: "LOCAL_ONLY_MARKER".into(),
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: None,
        });
        source.serial_connections.push(serial_profile());
        source.saved_workspaces.push(saved_workspace());
        source.snippets.push(snippet(Some(vec!["host1".into()])));
        source.tunnels.push(Tunnel {
            id: "tunnel-only".into(),
            name: "Forward".into(),
            host_id: "host1".into(),
            kind: TunnelKind::Local,
            listen_port: 8080,
            destination_host: "127.0.0.1".into(),
            destination_port: 80,
        });
        source.health_scans.push(health_scan_task());
        let before = workspace_bytes(&source).unwrap();
        assert_eq!(workspace_for_export(source.clone(), false), source);

        let exported = workspace_for_export(source.clone(), true);
        validate_workspace(&exported).unwrap();
        assert_eq!(exported.version, source.version);
        assert_eq!(exported.groups, vec![source.groups[1].clone()]);
        assert!(exported.snippets.is_empty());
        assert!(exported.tunnels.is_empty());
        assert!(exported.local_terminals.is_empty());
        assert!(exported.serial_connections.is_empty());
        assert!(exported.saved_workspaces.is_empty());
        assert!(exported.health_scans.is_empty());
        for (exported_host, original) in exported.hosts.iter().zip(&source.hosts) {
            assert!(exported_host.credential_id.is_none());
            assert!(exported_host.identity_file.is_empty());
            let mut with_original_auth = exported_host.clone();
            with_original_auth.credential_id = original.credential_id.clone();
            with_original_auth.identity_file = original.identity_file.clone();
            assert_eq!(with_original_auth, *original);
        }
        assert_eq!(exported.hosts.len(), source.hosts.len());
        let wire = workspace_bytes(&exported).unwrap();
        let wire_text = std::str::from_utf8(&wire).unwrap();
        assert!(!wire_text.contains("credentialId"));
        assert!(!wire_text.contains("PRIVATE_PATH_MARKER"));
        assert!(!wire_text.contains("LOCAL_ONLY_MARKER"));
        assert_eq!(
            workspace_bytes(&source).unwrap().as_slice(),
            before.as_slice()
        );
    }

    #[test]
    fn host_only_archive_uses_existing_encrypted_import_without_changing_source_ciphertext() {
        let directory = tempfile::tempdir().unwrap();
        let source_path = directory.path().join(WORKSPACE_FILE);
        let mut source = workspace();
        source.hosts[0].credential_id = Some("credential-reference-marker".into());
        source.hosts[0].identity_file = "/does-not-exist/PRIVATE_PATH_MARKER".into();
        let source_bytes = workspace_bytes(&source).unwrap();
        let key = crypto::random_key();
        let ciphertext = crypto::seal_local(&source_bytes, &key).unwrap();
        atomic_write(&source_path, &ciphertext).unwrap();
        let exported = workspace_for_export(source.clone(), true);
        let password = "  原样口令 # - 🍅  ";
        let archive = crypto::seal_archive(&workspace_bytes(&exported).unwrap(), password).unwrap();
        let envelope = serde_json::to_value(&archive).unwrap();
        assert_eq!(envelope["format"], "termfaro");
        assert_eq!(envelope["version"], 1);
        assert_eq!(envelope["kdf"], "argon2id-v1.3-m65536-t3-p1");
        let path = directory
            .path()
            .join(format!("{}.tto", uuid::Uuid::new_v4()));
        let archive_bytes = serde_json::to_vec(&archive).unwrap();
        atomic_write(&path, &archive_bytes).unwrap();
        assert!(!String::from_utf8_lossy(&archive_bytes).contains("example.org"));
        let owner = WindowOwner::new("main".into());
        let mut selected = None;
        let descriptor = select_workspace_import(&path, &mut selected, &owner)
            .unwrap()
            .unwrap();
        assert!(
            decrypt_workspace_import(&mut selected, &descriptor.id, "a wrong password").is_err()
        );
        assert!(selected.is_some());
        let imported = decrypt_workspace_import(&mut selected, &descriptor.id, password).unwrap();
        assert_eq!(imported, exported);
        assert!(selected.is_none());
        let wire = serde_json::to_value(imported).unwrap();
        assert!(wire["hosts"][0].get("credentialId").is_none());
        assert_eq!(wire["hosts"][0]["identityFile"], "");
        assert!(wire["hosts"][0].get("identity_file").is_none());
        assert_eq!(fs::read(&source_path).unwrap(), ciphertext);
        assert_eq!(
            workspace_from_bytes(&crypto::open_local(&ciphertext, &key).unwrap()).unwrap(),
            source
        );
        assert_eq!(
            workspace_bytes(&workspace_for_export(source, false))
                .unwrap()
                .as_slice(),
            source_bytes.as_slice()
        );
    }

    #[test]
    fn host_only_export_validates_its_scope_and_keeps_version_and_host_errors() {
        let mut source = workspace();
        source.version = 2;
        let exported = workspace_for_export(source, true);
        assert_eq!(exported.version, 2);
        assert!(workspace_bytes(&exported).is_err());

        let mut source = workspace();
        source.hosts[0].hostname.clear();
        assert!(workspace_bytes(&workspace_for_export(source, true)).is_err());

        let mut source = workspace();
        source.snippets.push(snippet(None));
        source.snippets[0].command.clear();
        assert!(workspace_bytes(&source).is_err());
        let exported = workspace_for_export(source, true);
        assert!(exported.snippets.is_empty());
        validate_workspace(&exported).unwrap();
    }

    #[test]
    fn host_theme_absence_preserves_the_original_workspace_wire() {
        let original = br#"{"version":1,"hosts":[{"id":"old-host","name":"Existing host","hostname":"example.org","port":22,"username":"deploy","group":"","tags":[],"identityFile":"","proxyJump":"","note":"","favorite":false}],"snippets":[],"tunnels":[]}"#;
        let restored = workspace_from_bytes(original).unwrap();
        assert_eq!(restored.version, 1);
        assert_eq!(restored.hosts[0].theme, None);
        assert_eq!(restored.hosts[0].jumpserver, None);
        assert_eq!(restored.hosts[0].jumpserver_menu, None);
        assert_eq!(restored.hosts[0].created_at, None);
        assert_eq!(restored.hosts[0].last_used_at, None);
        assert_eq!(restored.hosts[0].icon, None);
        assert_eq!(restored.hosts[0].detected_icon, None);
        assert!(restored.groups.is_empty());
        assert!(restored.local_terminals.is_empty());
        assert!(restored.serial_connections.is_empty());
        assert_eq!(workspace_bytes(&restored).unwrap().as_slice(), original);
    }

    #[test]
    fn host_icon_choices_and_detection_survive_encryption_and_archives_without_rewriting() {
        use crate::host_os::HostIcon;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut value = workspace();
        value.hosts[0].icon = Some(HostIcon::Ubuntu);
        value.hosts[0].detected_icon = Some(HostIcon::CentosStream);
        let mut automatic = value.hosts[0].clone();
        automatic.id = "automatic-host".into();
        automatic.icon = None;
        automatic.detected_icon = Some(HostIcon::RaspberryPi);
        value.hosts.push(automatic);
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        let reopened = load_workspace_file(&path, &mut None, |_| Ok(key.clone())).unwrap();
        assert_eq!(reopened, value);
        let archive =
            crypto::seal_archive(&workspace_bytes(&value).unwrap(), "icon archive password")
                .unwrap();
        let imported =
            workspace_from_bytes(&crypto::open_archive(&archive, "icon archive password").unwrap())
                .unwrap();
        assert_eq!(imported, value);
        let wire = serde_json::to_value(imported).unwrap();
        assert_eq!(wire["hosts"][0]["icon"], "ubuntu");
        assert_eq!(wire["hosts"][0]["detectedIcon"], "centos-stream");
        assert!(wire["hosts"][1].get("icon").is_none());
        assert_eq!(wire["hosts"][1]["detectedIcon"], "raspberry-pi");
        for field in ["icon", "detectedIcon"] {
            for invalid in [
                "Ubuntu",
                "unknown",
                "../../image.svg",
                "https://example.test/icon.svg",
            ] {
                let mut imported = wire.clone();
                imported["hosts"][0][field] = invalid.into();
                assert!(workspace_from_bytes(&serde_json::to_vec(&imported).unwrap()).is_err());
                assert_eq!(fs::read(&path).unwrap(), ciphertext);
            }
        }
    }

    #[test]
    fn jumpserver_menu_mode_survives_encrypted_files_archives_and_host_only_export() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut value = workspace();
        value.hosts[0].jumpserver_menu = Some(true);
        value.hosts[0].port = 2222;
        let mut explicit_false = value.hosts[0].clone();
        explicit_false.id = "direct-host".into();
        explicit_false.jumpserver_menu = Some(false);
        explicit_false.jumpserver = Some(JumpServerTarget {
            asset: "10.0.0.12".into(),
            username: "root".into(),
        });
        value.hosts.push(explicit_false);
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        let reopened = load_workspace_file(&path, &mut None, |_| Ok(key.clone())).unwrap();
        assert_eq!(reopened, value);
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        let archive = crypto::seal_archive(
            &workspace_bytes(&value).unwrap(),
            "jumpserver menu archive password",
        )
        .unwrap();
        assert_eq!(
            workspace_from_bytes(
                &crypto::open_archive(&archive, "jumpserver menu archive password").unwrap()
            )
            .unwrap(),
            value
        );
        let exported = workspace_for_export(value.clone(), true);
        assert_eq!(exported.hosts[0].jumpserver_menu, Some(true));
        assert_eq!(exported.hosts[1].jumpserver_menu, Some(false));
        assert_eq!(exported.hosts[1].jumpserver, value.hosts[1].jumpserver);
    }

    #[test]
    fn invalid_jumpserver_menu_modes_refuse_import_and_preserve_existing_ciphertext() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let value = workspace();
        let mut cached = Some(key);
        save_workspace_file(&path, &value, &mut cached, |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        for invalid in [
            serde_json::json!({"jumpserverMenu":true,"jumpserver":{"asset":"10.0.0.12","username":"root"}}),
            serde_json::json!({"jumpserverMenu":true,"protocol":"telnet"}),
            serde_json::json!({"jumpserverMenu":true,"protocol":"vnc"}),
            serde_json::json!({"jumpserverMenu":true,"startupCommand":"pwd"}),
            serde_json::json!({"jumpserverMenu":"true"}),
        ] {
            let mut wire = serde_json::to_value(&value).unwrap();
            for (field, content) in invalid.as_object().unwrap() {
                wire["hosts"][0][field] = content.clone();
            }
            assert!(workspace_from_bytes(&serde_json::to_vec(&wire).unwrap()).is_err());
            if let Ok(imported) = serde_json::from_value::<Workspace>(wire) {
                assert!(save_workspace_file(&path, &imported, &mut cached, |_| panic!()).is_err());
            }
            assert_eq!(fs::read(&path).unwrap(), ciphertext);
        }
    }

    #[test]
    fn jumpserver_targets_and_connection_times_survive_encrypted_configuration_and_archive() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut value = workspace();
        let first = &mut value.hosts[0];
        first.hostname = "jump.example.com".into();
        first.port = 2222;
        first.username = "登录#user".into();
        first.credential_id = Some("shared-password".into());
        first.jumpserver = Some(JumpServerTarget {
            asset: "10.0.0.12".into(),
            username: "root".into(),
        });
        first.created_at = Some(0);
        first.last_used_at = Some(1_793_300_000_123);
        let mut second = first.clone();
        second.id = "host-2".into();
        second.jumpserver = Some(JumpServerTarget {
            asset: "01234567-89ab-4cde-8f01-23456789abcd".into(),
            username: "DOMAIN\\应用#02".into(),
        });
        second.created_at = Some(1_793_200_000_000);
        second.last_used_at = None;
        value.hosts.push(second);
        value.local_terminals.push(LocalTerminal {
            id: "local-terminal".into(),
            name: "Local".into(),
            group: String::new(),
            working_directory: String::new(),
            startup_command: String::new(),
            favorite: false,
            created_at: Some(1_793_100_000_000),
            last_used_at: Some(8_640_000_000_000_000),
            theme: None,
        });
        let mut serial = serial_profile();
        serial.created_at = Some(1_793_000_000_000);
        serial.last_used_at = Some(1_793_300_000_000);
        value.serial_connections.push(serial);
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext
            .windows(b"jump.example.com".len())
            .any(|bytes| bytes == b"jump.example.com"));
        let mut cached = None;
        let reopened = load_workspace_file(&path, &mut cached, |exists| {
            assert!(exists);
            Ok(key.clone())
        })
        .unwrap();
        assert_eq!(reopened, value);
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        let archive = crypto::seal_archive(
            &workspace_bytes(&value).unwrap(),
            "jumpserver archive password",
        )
        .unwrap();
        let imported = workspace_from_bytes(
            &crypto::open_archive(&archive, "jumpserver archive password").unwrap(),
        )
        .unwrap();
        assert_eq!(imported, value);
        let wire = serde_json::to_value(&imported).unwrap();
        assert_eq!(wire["hosts"][0]["credentialId"], "shared-password");
        assert_eq!(wire["hosts"][1]["credentialId"], "shared-password");
        assert_eq!(
            wire["hosts"][0]["jumpserver"],
            serde_json::json!({"asset":"10.0.0.12","username":"root"})
        );
        assert!(wire["hosts"][1].get("lastUsedAt").is_none());
        assert!(wire["hosts"][0].get("password").is_none());
    }

    #[test]
    fn invalid_jumpserver_and_connection_times_refuse_import_without_overwriting_ciphertext() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut value = workspace();
        value.local_terminals.push(LocalTerminal {
            id: "local-terminal".into(),
            name: "Local".into(),
            group: String::new(),
            working_directory: String::new(),
            startup_command: String::new(),
            favorite: false,
            created_at: None,
            last_used_at: None,
            theme: None,
        });
        value.serial_connections.push(serial_profile());
        let wire = serde_json::to_value(&value).unwrap();
        for list in ["hosts", "localTerminals", "serialConnections"] {
            for field in ["createdAt", "lastUsedAt"] {
                for invalid in [
                    serde_json::json!(-1),
                    serde_json::json!(1.5),
                    serde_json::json!(8_640_000_000_000_001_u64),
                ] {
                    let mut imported = wire.clone();
                    imported[list][0][field] = invalid;
                    assert!(
                        workspace_from_bytes(&serde_json::to_vec(&imported).unwrap()).is_err(),
                        "{list}.{field}"
                    );
                }
            }
        }
        for target in [
            serde_json::json!({"asset":"", "username":"root"}),
            serde_json::json!({"asset":"10.0.0.12", "username":""}),
            serde_json::json!({"asset":"10.0.0.12@other", "username":"root"}),
            serde_json::json!({"asset":"10.0.0.12", "username":"root\nUser other"}),
            serde_json::json!({"asset":"10.0.0.12", "username":"root", "password":"forbidden"}),
        ] {
            let mut imported = wire.clone();
            imported["hosts"][0]["jumpserver"] = target;
            assert!(workspace_from_bytes(&serde_json::to_vec(&imported).unwrap()).is_err());
        }
        let mut imported = wire;
        imported["hosts"][0]["username"] = serde_json::json!("old@root@asset");
        imported["hosts"][0]["jumpserver"] =
            serde_json::json!({"asset":"10.0.0.12", "username":"root"});
        let wire = serde_json::to_vec(&imported).unwrap();
        assert!(workspace_from_bytes(&wire).is_err());
        let original = crypto::seal_local(&wire, &key).unwrap();
        atomic_write(&path, &original).unwrap();
        let mut cached = None;
        assert!(load_workspace_file(&path, &mut cached, |_| Ok(key.clone())).is_err());
        assert!(cached.is_none());
        assert!(save_workspace_file(&path, &workspace(), &mut cached, |_| panic!()).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn host_theme_survives_encrypted_cold_start_and_config_archive() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut value = workspace();
        value.hosts[0].theme = Some(AppTheme::KanagawaDragon);
        save_workspace_file(&path, &value, &mut Some(key.clone()), |_| panic!()).unwrap();
        let ciphertext = fs::read(&path).unwrap();
        assert!(!ciphertext
            .windows(b"kanagawa-dragon".len())
            .any(|bytes| bytes == b"kanagawa-dragon"));
        let mut cached = None;
        let reopened = load_workspace_file(&path, &mut cached, |exists| {
            assert!(exists);
            Ok(key.clone())
        })
        .unwrap();
        assert_eq!(reopened, value);
        assert_eq!(fs::read(&path).unwrap(), ciphertext);
        let archive =
            crypto::seal_archive(&workspace_bytes(&value).unwrap(), "theme archive password")
                .unwrap();
        let imported = workspace_from_bytes(
            &crypto::open_archive(&archive, "theme archive password").unwrap(),
        )
        .unwrap();
        assert_eq!(imported, value);
    }

    #[test]
    fn unknown_host_theme_refuses_import_and_never_primes_the_storage_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut imported = serde_json::to_value(workspace()).unwrap();
        imported["hosts"][0]["theme"] = serde_json::json!("unknown-theme");
        let wire = serde_json::to_vec(&imported).unwrap();
        assert!(workspace_from_bytes(&wire).is_err());
        let original = crypto::seal_local(&wire, &key).unwrap();
        atomic_write(&path, &original).unwrap();
        let mut cached = None;
        assert!(load_workspace_file(&path, &mut cached, |_| Ok(key.clone())).is_err());
        assert!(cached.is_none());
        assert!(save_workspace_file(&path, &workspace(), &mut cached, |_| panic!()).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn credential_reference_is_optional_and_survives_workspace_roundtrip() {
        let mut value = workspace();
        let original = workspace_bytes(&value).unwrap();
        assert!(!std::str::from_utf8(&original)
            .unwrap()
            .contains("credentialId"));
        assert!(workspace_from_bytes(&original).unwrap().hosts[0]
            .credential_id
            .is_none());
        value.hosts[0].credential_id = Some("local-password-1".into());
        assert_eq!(
            workspace_from_bytes(&workspace_bytes(&value).unwrap()).unwrap(),
            value
        );
        for id in ["", "bad reference", "line\nbreak"] {
            value.hosts[0].credential_id = Some(id.into());
            assert!(workspace_bytes(&value).is_err());
        }
    }

    #[test]
    fn remaining_credentials_require_explicit_unlock_and_preserve_the_original_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let credentials_path = directory.path().join(CREDENTIALS_FILE);
        let key = crypto::random_key();
        let payload = br#"{"version":1,"credentials":[{"kind":"password","id":"password-1","name":"Saved password","username":"root"}],"passwords":{"password-1":"secret survives missing workspace"}}"#;
        let original = crypto::seal_local(payload, &key).unwrap();
        atomic_write(&credentials_path, &original).unwrap();
        let mut cached_key = None;
        let requests = std::cell::Cell::new(0);
        assert!(
            save_workspace_file(&path, &Workspace::default(), &mut cached_key, |_| {
                panic!("An existing credential file must not create or replace its encryption key")
            })
            .unwrap_err()
            .contains("尚未解锁")
        );
        assert!(!path.exists());
        assert!(load_workspace_file(&path, &mut cached_key, |existing| {
            assert!(existing);
            requests.set(requests.get() + 1);
            Ok(crypto::random_key())
        })
        .is_err());
        assert!(cached_key.is_none());
        let opened = load_workspace_file(&path, &mut cached_key, |existing| {
            assert!(existing);
            requests.set(requests.get() + 1);
            Ok(key.clone())
        })
        .unwrap();
        assert_eq!(opened, Workspace::default());
        assert_eq!(requests.get(), 2);
        assert!(!path.exists());
        assert_eq!(fs::read(&credentials_path).unwrap(), original);
        save_workspace_file(&path, &opened, &mut cached_key, |_| {
            panic!("The explicitly unlocked key is already cached")
        })
        .unwrap();
        assert_eq!(
            workspace_from_bytes(&crypto::open_local(&fs::read(&path).unwrap(), &key).unwrap())
                .unwrap(),
            opened
        );
        assert_eq!(
            crypto::open_local(&fs::read(&credentials_path).unwrap(), &key)
                .unwrap()
                .as_slice(),
            payload
        );
    }

    #[test]
    fn missing_workspace_load_never_requests_a_key_or_creates_a_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let mut cached_key = None;
        let requests = std::cell::Cell::new(0);
        let loaded = load_workspace_file(&path, &mut cached_key, |_| {
            requests.set(requests.get() + 1);
            Err("Credential access was not authorized".into())
        })
        .unwrap();
        assert_eq!(loaded, Workspace::default());
        assert_eq!(requests.get(), 0);
        assert!(cached_key.is_none());
        assert!(!path.exists());
    }

    #[test]
    fn locked_existing_workspace_save_preserves_ciphertext_without_requesting_a_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let original = crypto::seal_local(&workspace_bytes(&workspace()).unwrap(), &key).unwrap();
        atomic_write(&path, &original).unwrap();
        let mut cached_key = None;
        let requests = std::cell::Cell::new(0);
        let result = save_workspace_file(&path, &Workspace::default(), &mut cached_key, |_| {
            requests.set(requests.get() + 1);
            Ok(key.clone())
        });
        assert!(result.unwrap_err().contains("尚未解锁"));
        assert_eq!(requests.get(), 0);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(cached_key.is_none());
    }

    #[test]
    fn first_explicit_save_encrypts_and_cached_edits_never_reaccess_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let mut cached_key = None;
        let requests = std::cell::Cell::new(0);
        let mut value = workspace();
        save_workspace_file(&path, &value, &mut cached_key, |existing| {
            assert!(!existing);
            requests.set(requests.get() + 1);
            Ok(key.clone())
        })
        .unwrap();
        let first = fs::read(&path).unwrap();
        assert_eq!(
            workspace_from_bytes(&crypto::open_local(&first, &key).unwrap()).unwrap(),
            value
        );
        assert_eq!(requests.get(), 1);
        value.hosts[0].note = "Updated on this device".into();
        save_workspace_file(&path, &value, &mut cached_key, |_| {
            requests.set(requests.get() + 1);
            Err("Credential store must not be accessed for an unlocked edit".into())
        })
        .unwrap();
        let edited = fs::read(&path).unwrap();
        assert_ne!(edited, first);
        assert_eq!(
            workspace_from_bytes(&crypto::open_local(&edited, &key).unwrap()).unwrap(),
            value
        );
        assert_eq!(requests.get(), 1);
    }

    #[test]
    fn explicit_unlock_reuses_the_key_after_successful_decryption() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let original = workspace();
        atomic_write(
            &path,
            &crypto::seal_local(&workspace_bytes(&original).unwrap(), &key).unwrap(),
        )
        .unwrap();
        let mut cached_key = None;
        let requests = std::cell::Cell::new(0);
        let loaded = load_workspace_file(&path, &mut cached_key, |existing| {
            assert!(existing);
            requests.set(requests.get() + 1);
            Ok(key.clone())
        })
        .unwrap();
        assert_eq!(loaded, original);
        assert!(cached_key.is_some());
        let reloaded = load_workspace_file(&path, &mut cached_key, |_| {
            requests.set(requests.get() + 1);
            Err("Session key is already cached".into())
        })
        .unwrap();
        assert_eq!(reloaded, original);
        save_workspace_file(&path, &reloaded, &mut cached_key, |_| {
            requests.set(requests.get() + 1);
            Err("Session key is already cached".into())
        })
        .unwrap();
        assert_eq!(requests.get(), 1);
    }

    #[test]
    fn failed_unlock_never_primes_cache_or_allows_an_empty_overwrite() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let key = crypto::random_key();
        let original = crypto::seal_local(&workspace_bytes(&workspace()).unwrap(), &key).unwrap();
        atomic_write(&path, &original).unwrap();
        let mut cached_key = None;
        assert!(load_workspace_file(&path, &mut cached_key, |_| Ok(crypto::random_key())).is_err());
        assert!(cached_key.is_none());
        assert!(
            save_workspace_file(&path, &Workspace::default(), &mut cached_key, |_| {
                panic!("Saving a locked file must not request a key")
            })
            .unwrap_err()
            .contains("尚未解锁")
        );
        assert_eq!(fs::read(path).unwrap(), original);
    }

    #[test]
    fn denied_credential_access_on_first_save_keeps_disk_and_cache_empty() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(WORKSPACE_FILE);
        let mut cached_key = None;
        let result = save_workspace_file(&path, &workspace(), &mut cached_key, |_| {
            Err("Credential access denied".into())
        });
        assert_eq!(result.unwrap_err(), "Credential access denied");
        assert!(!path.exists());
        assert!(cached_key.is_none());
    }
}
