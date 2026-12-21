use crate::{
    credentials::{self, CredentialStore},
    models::{HostProtocol, SavedWorkspaceConnectionKind, SavedWorkspaceNode, Workspace},
    storage,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfileItems {
    workspace: Workspace,
    credentials: CredentialStore,
}

impl ProfileItems {
    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        (
            self.workspace.hosts.len(),
            self.workspace.snippets.len(),
            self.credentials.credentials.len(),
        )
    }
}

fn includes_saved_workspace(
    node: &SavedWorkspaceNode,
    hosts: &HashMap<&str, HostProtocol>,
) -> bool {
    match node {
        SavedWorkspaceNode::Leaf {
            kind, profile_id, ..
        } => {
            let protocol = match kind {
                SavedWorkspaceConnectionKind::Ssh | SavedWorkspaceConnectionKind::Sftp => {
                    HostProtocol::Ssh
                }
                SavedWorkspaceConnectionKind::Telnet => HostProtocol::Telnet,
                SavedWorkspaceConnectionKind::Vnc => HostProtocol::Vnc,
                SavedWorkspaceConnectionKind::Local | SavedWorkspaceConnectionKind::Serial => {
                    return false
                }
            };
            hosts.get(profile_id.as_str()) == Some(&protocol)
        }
        SavedWorkspaceNode::Split { first, second, .. } => {
            includes_saved_workspace(first, hosts) && includes_saved_workspace(second, hosts)
        }
    }
}

fn project(
    mut workspace: Workspace,
    host_ids: &[String],
    snippet_ids: &[String],
    include_credentials: bool,
) -> Result<Workspace, String> {
    if host_ids.is_empty() && snippet_ids.is_empty() {
        return Err("请选择要发送的主机或命令片段。".into());
    }
    let hosts: HashSet<_> = host_ids.iter().map(String::as_str).collect();
    let snippets: HashSet<_> = snippet_ids.iter().map(String::as_str).collect();
    if hosts.len() != host_ids.len() || snippets.len() != snippet_ids.len() {
        return Err("发送选择包含重复标识。".into());
    }
    workspace
        .hosts
        .retain(|host| hosts.contains(host.id.as_str()));
    if workspace.hosts.len() != hosts.len()
        || workspace
            .snippets
            .iter()
            .filter(|snippet| snippets.contains(snippet.id.as_str()))
            .count()
            != snippets.len()
    {
        return Err("选中的主机或命令片段已删除，请重新选择。".into());
    }
    for host in &mut workspace.hosts {
        host.identity_file.clear();
        if !include_credentials {
            host.credential_id = None;
        }
    }
    workspace.snippets.retain_mut(|snippet| {
        let selected = snippets.contains(snippet.id.as_str());
        if let Some(ids) = &mut snippet.host_ids {
            if ids.iter().any(|id| hosts.contains(id.as_str())) {
                ids.retain(|id| hosts.contains(id.as_str()));
                return true;
            }
        }
        selected
    });
    workspace
        .tunnels
        .retain(|tunnel| hosts.contains(tunnel.host_id.as_str()));
    workspace
        .health_scans
        .retain(|task| task.host_ids.iter().all(|id| hosts.contains(id.as_str())));
    let host_protocols = workspace
        .hosts
        .iter()
        .map(|host| (host.id.as_str(), host.protocol))
        .collect();
    workspace
        .saved_workspaces
        .retain(|item| includes_saved_workspace(&item.root, &host_protocols));
    let groups: HashSet<_> = workspace
        .hosts
        .iter()
        .map(|host| host.group.as_str())
        .chain(
            workspace
                .saved_workspaces
                .iter()
                .map(|item| item.group.as_str()),
        )
        .collect();
    workspace
        .groups
        .retain(|group| groups.contains(group.name.as_str()));
    workspace.local_terminals.clear();
    workspace.serial_connections.clear();
    Ok(workspace)
}

// Called under the storage lock with the current sender's verified key.
pub(crate) fn collect(
    directory: &Path,
    key: &[u8; 32],
    host_ids: &[String],
    snippet_ids: &[String],
    include_credentials: bool,
) -> Result<ProfileItems, String> {
    let workspace = project(
        storage::read_workspace_readonly(directory, key)?,
        host_ids,
        snippet_ids,
        include_credentials,
    )?;
    let mut seen = HashSet::new();
    let credential_ids: Vec<_> = workspace
        .hosts
        .iter()
        .filter_map(|host| host.credential_id.as_ref())
        .filter(|id| seen.insert(id.as_str()))
        .cloned()
        .collect();
    let credentials = credentials::profile_transfer_credentials(directory, key, &credential_ids)?;
    Ok(ProfileItems {
        workspace,
        credentials,
    })
}

// Called under the storage lock with the current recipient's verified key.
pub(crate) fn accept(
    directory: &Path,
    key: &[u8; 32],
    items: ProfileItems,
) -> Result<(Workspace, Option<String>), String> {
    let ProfileItems {
        workspace,
        credentials,
    } = items;
    storage::validate_workspace(&workspace)?;
    if (workspace.hosts.is_empty() && workspace.snippets.is_empty())
        || !workspace.local_terminals.is_empty()
        || !workspace.serial_connections.is_empty()
        || workspace
            .hosts
            .iter()
            .any(|host| !host.identity_file.is_empty())
    {
        return Err("接收的内容包含无效的空间资源。".into());
    }
    let referenced: HashSet<_> = workspace
        .hosts
        .iter()
        .filter_map(|host| host.credential_id.as_deref())
        .collect();
    let included: HashSet<_> = credentials
        .credentials
        .iter()
        .map(|item| item.id())
        .collect();
    if referenced != included {
        return Err("接收的主机和凭据引用不一致。".into());
    }
    let mut target = storage::read_workspace_readonly(directory, key)?;
    let changed = storage::merge_workspace_records(&mut target, &workspace, "接收的记录")?;
    let credentials = credentials::merge_profile_credentials(directory, key, credentials)?;
    let warning = if changed || credentials.is_some() {
        storage::commit_profile_items(directory, key, &target, credentials)?
    } else {
        None
    };
    Ok((target, warning))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        crypto,
        models::{
            Credential, GroupIcon, Host, HostGroup, SavedWorkspace, Snippet, Tunnel, TunnelKind,
        },
        storage_files,
    };
    use std::fs;
    use zeroize::Zeroizing;

    fn host(id: &str, group: &str) -> Host {
        Host {
            protocol: Default::default(),
            id: id.into(),
            name: id.into(),
            hostname: format!("{id}.example.test"),
            port: 22,
            username: "user".into(),
            group: group.into(),
            tags: vec![],
            identity_file: "/no-such-private-key".into(),
            credential_id: Some("login".into()),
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

    fn snippet(id: &str, host_ids: Option<Vec<String>>) -> Snippet {
        Snippet {
            id: id.into(),
            name: id.into(),
            command: "uptime".into(),
            group: String::new(),
            host_ids,
            icon: None,
        }
    }

    #[test]
    fn projects_only_selected_resources_and_never_broadens_snippet_scope() {
        let source = Workspace {
            hosts: vec![host("first", "Included"), host("second", "Excluded")],
            snippets: vec![
                snippet("linked", Some(vec!["first".into(), "second".into()])),
                snippet("only-second", Some(vec!["second".into()])),
                snippet("global", None),
            ],
            groups: ["Included", "Excluded"]
                .map(|name| HostGroup {
                    name: name.into(),
                    icon: GroupIcon::Server,
                    color: None,
                })
                .into(),
            tunnels: vec![Tunnel {
                id: "forward".into(),
                name: "forward".into(),
                host_id: "first".into(),
                kind: TunnelKind::Local,
                listen_port: 5432,
                destination_host: "localhost".into(),
                destination_port: 5432,
            }],
            ..Workspace::default()
        };
        let selected = project(source.clone(), &["first".into()], &[], false).unwrap();
        assert_eq!(selected.hosts.len(), 1);
        assert!(selected.hosts[0].identity_file.is_empty());
        assert_eq!(selected.hosts[0].credential_id, None);
        assert_eq!(selected.groups, source.groups[..1]);
        assert_eq!(selected.tunnels, source.tunnels);
        assert_eq!(
            selected.snippets,
            [snippet("linked", Some(vec!["first".into()]))]
        );
        let standalone =
            project(source, &[], &["only-second".into(), "global".into()], false).unwrap();
        assert!(standalone.hosts.is_empty());
        assert_eq!(standalone.snippets[0].host_ids, Some(vec!["second".into()]));
        assert_eq!(standalone.snippets[1].host_ids, None);
    }

    #[test]
    fn projects_network_splits_only_when_all_matching_hosts_are_selected() {
        let saved: SavedWorkspace = serde_json::from_value(serde_json::json!({
            "id": "network-layout", "name": "Network layout", "group": "Layouts", "favorite": false,
            "focusedIndex": 0,
            "root": {
                "type": "split", "direction": "row", "ratio": 0.5,
                "first": {"type":"leaf", "kind":"telnet", "profileId":"console", "title":"Console"},
                "second": {"type":"leaf", "kind":"vnc", "profileId":"desktop", "title":"Desktop"}
            }
        }))
        .unwrap();
        let mut source = Workspace {
            hosts: vec![host("console", ""), host("desktop", "")],
            saved_workspaces: vec![saved.clone()],
            ..Workspace::default()
        };
        for (host, protocol) in source
            .hosts
            .iter_mut()
            .zip([HostProtocol::Telnet, HostProtocol::Vnc])
        {
            host.protocol = protocol;
            host.username.clear();
            host.identity_file.clear();
            host.credential_id = None;
        }
        let ids = ["console".into(), "desktop".into()];
        let complete = project(source.clone(), &ids, &[], true).unwrap();
        storage::validate_workspace(&complete).unwrap();
        assert_eq!(complete.saved_workspaces, [saved]);
        let partial = project(source.clone(), &ids[..1], &[], true).unwrap();
        assert!(partial.saved_workspaces.is_empty());
        source.hosts[1].protocol = HostProtocol::Telnet;
        let mismatched = project(source, &ids, &[], true).unwrap();
        assert!(mismatched.saved_workspaces.is_empty());
    }

    #[test]
    fn acceptance_encrypts_both_files_with_recipient_key_and_preserves_conflicts() {
        let source = tempfile::tempdir().unwrap();
        let recipient = tempfile::tempdir().unwrap();
        let source_key = crypto::random_key();
        let recipient_key = crypto::random_key();
        storage::create_password_profile_storage(
            recipient.path(),
            &recipient_key,
            "recipient profile password",
        )
        .unwrap();
        let mut workspace = Workspace {
            hosts: vec![host("first", "")],
            ..Workspace::default()
        };
        let source_file = source.path().join(storage_files::WORKSPACE);
        let source_credentials = source.path().join(storage_files::CREDENTIALS);
        let store = CredentialStore {
            credentials: vec![Credential::Password {
                id: "login".into(),
                name: "server account".into(),
                username: "user".into(),
            }],
            passwords: [("login".into(), Zeroizing::new("example-password".into()))].into(),
            ..CredentialStore::default()
        };
        let sealed = crypto::seal_local(&serde_json::to_vec(&store).unwrap(), &source_key).unwrap();
        fs::write(&source_credentials, sealed).unwrap();
        let save_source = |workspace: &Workspace| {
            let sealed =
                crypto::seal_local(&storage::workspace_bytes(workspace).unwrap(), &source_key)
                    .unwrap();
            fs::write(&source_file, sealed).unwrap();
        };
        save_source(&workspace);
        let make_transfer = || collect(source.path(), &source_key, &["first".into()], &[], true);
        let (target, warning) =
            accept(recipient.path(), &recipient_key, make_transfer().unwrap()).unwrap();
        assert!(warning.is_none());
        assert_eq!(target.hosts[0].credential_id.as_deref(), Some("login"));
        let target_file = recipient.path().join(storage_files::WORKSPACE);
        let target_credentials = recipient.path().join(storage_files::CREDENTIALS);
        let saved_workspace = fs::read(target_file).unwrap();
        let saved_credentials = fs::read(target_credentials).unwrap();
        assert!(crypto::open_local(&saved_credentials, &source_key).is_err());
        let recovered: CredentialStore = serde_json::from_slice(
            &crypto::open_local(&saved_credentials, &recipient_key).unwrap(),
        )
        .unwrap();
        assert!(recovered == store);

        let (retry, _) =
            accept(recipient.path(), &recipient_key, make_transfer().unwrap()).unwrap();
        assert_eq!(retry, target);
        workspace.hosts[0].note = "different incoming note".into();
        save_source(&workspace);
        assert!(accept(recipient.path(), &recipient_key, make_transfer().unwrap()).is_err());
        assert_eq!(
            fs::read(recipient.path().join(storage_files::WORKSPACE)).unwrap(),
            saved_workspace
        );
        assert_eq!(
            fs::read(recipient.path().join(storage_files::CREDENTIALS)).unwrap(),
            saved_credentials
        );
    }
}
