use serde::{Deserialize, Serialize};

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HostProtocol {
    #[default]
    Ssh,
    Telnet,
    Vnc,
}

impl HostProtocol {
    pub(crate) fn is_ssh(&self) -> bool {
        *self == Self::Ssh
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Host {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "HostProtocol::is_ssh")]
    pub protocol: HostProtocol,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub group: String,
    pub tags: Vec<String>,
    pub identity_file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jumpserver: Option<JumpServerTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jumpserver_menu: Option<bool>,
    pub proxy_jump: String,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_timeout_minutes: Option<u32>,
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<crate::host_os::HostIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_icon: Option<crate::host_os::HostIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<crate::storage::AppTheme>,
}

impl Host {
    pub(crate) fn can_detect_system(&self) -> bool {
        self.protocol.is_ssh()
            && self.jumpserver.is_none()
            && self.jumpserver_menu != Some(true)
            && self.proxy_jump.is_empty()
            && self.icon.is_none()
            && self.detected_icon.is_none()
    }

    pub(crate) fn validate_idle_timeout(&self) -> Result<(), String> {
        if let Some(minutes) = self.idle_timeout_minutes {
            if !self.protocol.is_ssh() {
                return Err("空闲自动断开仅适用于 SSH 主机。".into());
            }
            if minutes > 1440 {
                return Err("空闲自动断开时间需要为 0–1440 分钟，0 表示关闭。".into());
            }
        }
        Ok(())
    }

    pub(crate) fn idle_timeout_minutes(&self) -> Option<u32> {
        if !self.protocol.is_ssh() {
            return None;
        }
        self.idle_timeout_minutes.filter(|minutes| *minutes != 0)
    }

    pub(crate) fn validate_jumpserver_mode(&self) -> Result<(), String> {
        if self.jumpserver_menu == Some(true) {
            if !self.protocol.is_ssh() || self.jumpserver.is_some() {
                return Err("JumpServer 交互菜单只能用于 SSH，不能同时指定直连资产。".into());
            }
            if self
                .startup_command
                .as_ref()
                .is_some_and(|command| !command.is_empty())
            {
                return Err(
                    "JumpServer 交互菜单不支持自动执行启动命令，请连接资产后手动输入。".into(),
                );
            }
        }
        Ok(())
    }

    pub(crate) fn validate_startup_command(&self) -> Result<(), String> {
        if let Some(command) = &self.startup_command {
            if !self.protocol.is_ssh() && !command.is_empty() {
                return Err("启动命令仅适用于 SSH 主机。".into());
            }
            crate::startup_command::validate(command)?;
        }
        Ok(())
    }

    pub(crate) fn require_ssh(&self) -> Result<(), String> {
        if !self.protocol.is_ssh() {
            return Err("此操作仅支持 SSH 主机。".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JumpServerTarget {
    pub asset: String,
    pub username: String,
}

impl JumpServerTarget {
    pub fn validate(&self) -> Result<(), String> {
        for (value, limit, name) in [
            (&self.asset, 253, "JumpServer 资产地址或 ID"),
            (&self.username, 256, "JumpServer 资产账号"),
        ] {
            if value.is_empty()
                || value.len() > limit
                || value.chars().any(char::is_control)
                || value.contains('@')
            {
                return Err(format!(
                    "{name}不能为空、超过 {limit} 字节或包含控制字符、@。"
                ));
            }
        }
        Ok(())
    }

    pub fn connection_username(&self, login: &str) -> Result<String, String> {
        self.validate()?;
        if login.is_empty()
            || login.len() > 256
            || login.chars().any(char::is_control)
            || login.contains('@')
        {
            return Err("JumpServer 登录账号不能为空、超过 256 字节或包含控制字符、@。".into());
        }
        let username = format!("{login}@{}@{}", self.username, self.asset);
        if username.len() > 256 {
            return Err("JumpServer 组合连接用户名不能超过 256 字节。".into());
        }
        Ok(username)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Credential {
    SshKey {
        id: String,
        name: String,
        username: String,
        identity_file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        public_key: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        stored_private_key: bool,
    },
    Password {
        id: String,
        name: String,
        username: String,
    },
}

impl Credential {
    pub fn id(&self) -> &str {
        match self {
            Self::SshKey { id, .. } | Self::Password { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snippet {
    pub id: String,
    pub name: String,
    pub command: String,
    pub group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TunnelKind {
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tunnel {
    pub id: String,
    pub name: String,
    pub host_id: String,
    pub kind: TunnelKind,
    pub listen_port: u16,
    pub destination_host: String,
    pub destination_port: u16,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum GroupIcon {
    #[default]
    Folder,
    Server,
    Database,
    Cloud,
    Code,
    Bookmark,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostGroup {
    pub name: String,
    #[serde(default)]
    pub icon: GroupIcon,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalTerminal {
    pub id: String,
    pub name: String,
    pub group: String,
    pub working_directory: String,
    pub startup_command: String,
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<crate::storage::AppTheme>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SerialParity {
    None,
    Odd,
    Even,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SerialFlowControl {
    None,
    Hardware,
    Software,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SerialCharset {
    Utf8,
    Gb18030,
    ShiftJis,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SerialLineEnding {
    Cr,
    Lf,
    Crlf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SerialConnection {
    pub id: String,
    pub name: String,
    pub group: String,
    pub port: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: SerialParity,
    pub flow_control: SerialFlowControl,
    pub charset: SerialCharset,
    pub line_ending: SerialLineEnding,
    pub local_echo: bool,
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<crate::storage::AppTheme>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SavedWorkspaceConnectionKind {
    Ssh,
    Telnet,
    Vnc,
    Sftp,
    Local,
    Serial,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SavedWorkspaceDirection {
    Row,
    Column,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SavedWorkspaceNode {
    Leaf {
        kind: SavedWorkspaceConnectionKind,
        profile_id: String,
        title: String,
    },
    Split {
        direction: SavedWorkspaceDirection,
        ratio: f64,
        first: Box<SavedWorkspaceNode>,
        second: Box<SavedWorkspaceNode>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedWorkspace {
    pub id: String,
    pub name: String,
    pub group: String,
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<u64>,
    pub root: SavedWorkspaceNode,
    pub focused_index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthThreshold {
    pub warning: f64,
    pub critical: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthDiskCheck {
    pub warning: f64,
    pub critical: f64,
    pub mounts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthDockerCheck {
    pub required: Vec<String>,
    pub ignored: Vec<String>,
    pub restart_warning: u32,
    pub restart_window_seconds: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum HealthNginxKind {
    Service,
    Container,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthNginxCheck {
    pub kind: HealthNginxKind,
    pub name: String,
    pub url: String,
    pub expected_status: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthScanChecks {
    pub cpu: Option<HealthThreshold>,
    pub memory: Option<HealthThreshold>,
    pub disk: Option<HealthDiskCheck>,
    pub docker: Option<HealthDockerCheck>,
    pub nginx: Option<HealthNginxCheck>,
    pub ports: Vec<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthScanOverride {
    pub host_id: String,
    pub checks: HealthScanChecks,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthScanTask {
    pub id: String,
    pub name: String,
    pub host_ids: Vec<String>,
    pub checks: HealthScanChecks,
    pub overrides: Vec<HealthScanOverride>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Workspace {
    pub version: u32,
    pub hosts: Vec<Host>,
    pub snippets: Vec<Snippet>,
    pub tunnels: Vec<Tunnel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<HostGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_terminals: Vec<LocalTerminal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub serial_connections: Vec<SerialConnection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_workspaces: Vec<SavedWorkspace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub health_scans: Vec<HealthScanTask>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            version: 1,
            hosts: vec![],
            snippets: vec![],
            tunnels: vec![],
            groups: vec![],
            local_terminals: vec![],
            serial_connections: vec![],
            saved_workspaces: vec![],
            health_scans: vec![],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VaultConfig {
    pub url: String,
    pub mount: String,
    pub path: String,
    pub namespace: String,
}

#[cfg(test)]
mod tests {
    use super::JumpServerTarget;

    #[test]
    fn jumpserver_route_keeps_raw_login_account_and_asset_separate() {
        let target = JumpServerTarget {
            asset: "01234567-89ab-4cde-8f01-23456789abcd".into(),
            username: "DOMAIN\\用户#service-01".into(),
        };
        assert_eq!(
            target.connection_username(" local#登录-01 ").unwrap(),
            " local#登录-01 @DOMAIN\\用户#service-01@01234567-89ab-4cde-8f01-23456789abcd"
        );
        assert_eq!(
            serde_json::to_value(&target).unwrap(),
            serde_json::json!({
                "asset": "01234567-89ab-4cde-8f01-23456789abcd",
                "username": "DOMAIN\\用户#service-01"
            })
        );
    }

    #[test]
    fn jumpserver_route_rejects_ambiguous_delimiters_controls_and_oversized_usernames() {
        let target = JumpServerTarget {
            asset: "10.0.0.12".into(),
            username: "root".into(),
        };
        for invalid in ["", "a@b", "a\nb", "a\0b", "a\u{0085}b"] {
            assert!(target.connection_username(invalid).is_err(), "{invalid:?}");
            assert!(JumpServerTarget {
                username: invalid.into(),
                ..target.clone()
            }
            .connection_username("login")
            .is_err());
            assert!(JumpServerTarget {
                asset: invalid.into(),
                ..target.clone()
            }
            .connection_username("login")
            .is_err());
        }
        assert!(JumpServerTarget {
            asset: "a".repeat(254),
            ..target.clone()
        }
        .validate()
        .is_err());
        assert!(JumpServerTarget {
            username: "a".repeat(257),
            ..target.clone()
        }
        .validate()
        .is_err());
        let fixed_bytes = "@root@10.0.0.12".len();
        assert_eq!(
            target
                .connection_username(&"a".repeat(256 - fixed_bytes))
                .unwrap()
                .len(),
            256
        );
        assert!(target
            .connection_username(&"a".repeat(257 - fixed_bytes))
            .is_err());
        assert!(target.connection_username(&"界".repeat(86)).is_err());
        assert!(
            serde_json::from_value::<JumpServerTarget>(serde_json::json!({
                "asset": "10.0.0.12", "username": "root", "password": "forbidden"
            }))
            .is_err()
        );
    }
}
