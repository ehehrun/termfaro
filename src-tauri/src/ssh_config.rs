use crate::{models::Host, terminal::validate_host};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Serialize)]
pub struct ImportResult {
    pub hosts: Vec<Host>,
    pub warnings: Vec<String>,
}

struct Block {
    patterns: Vec<String>,
    values: HashMap<String, String>,
}

fn tokens(line: &str) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    let mut value = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && chars.peek().is_some_and(|next| *next == q || *next == '\\')
                {
                    value.push(chars.next().unwrap());
                } else {
                    value.push(c);
                }
            }
            None => {
                if c == '#' {
                    break;
                }
                if c == '\'' || c == '"' {
                    quote = Some(c);
                    started = true;
                } else if c.is_whitespace() || (c == '=' && result.is_empty()) {
                    if started {
                        result.push(std::mem::take(&mut value));
                        started = false;
                    }
                } else {
                    value.push(c);
                    started = true;
                }
            }
        }
    }
    if quote.is_some() {
        return Err("Unclosed quote".into());
    }
    if started {
        result.push(value);
    }
    Ok(result)
}

fn pattern_matches(pattern: &str, value: &str) -> bool {
    let pattern = pattern.as_bytes();
    let value = value.as_bytes();
    let (mut p, mut v, mut star, mut retry) = (0, 0, None, 0);
    while v < value.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p].eq_ignore_ascii_case(&value[v])) {
            p += 1;
            v += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            retry = v;
        } else if let Some(s) = star {
            retry += 1;
            v = retry;
            p = s + 1;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

fn applies(block: &Block, alias: &str) -> bool {
    let mut positive = false;
    for pattern in &block.patterns {
        if let Some(negative) = pattern.strip_prefix('!') {
            if pattern_matches(negative, alias) {
                return false;
            }
        } else if pattern_matches(pattern, alias) {
            positive = true;
        }
    }
    positive
}

#[tauri::command]
pub fn import_ssh_config(content: String) -> Result<ImportResult, String> {
    parse_config(&content)
}

fn parse_config(content: &str) -> Result<ImportResult, String> {
    if content.len() > 1024 * 1024 {
        return Err("SSH config exceeds 1 MiB".into());
    }
    let mut blocks = vec![Block {
        patterns: vec!["*".into()],
        values: HashMap::new(),
    }];
    let mut current = Some(0usize);
    let mut aliases = Vec::new();
    let mut seen = HashSet::new();
    let mut warnings = Vec::new();
    let supported = ["hostname", "user", "port", "identityfile", "proxyjump"];
    for (index, line) in content.lines().enumerate() {
        let line_number = index + 1;
        let values = tokens(line).map_err(|error| format!("Line {line_number}: {error}"))?;
        if values.is_empty() {
            continue;
        }
        if values.len() < 2 {
            return Err(format!("Line {line_number}: directive needs a value"));
        }
        let keyword = values[0].to_ascii_lowercase();
        if keyword == "host" {
            for alias in &values[1..] {
                if !alias.contains(['*', '?', '!']) && seen.insert(alias.to_ascii_lowercase()) {
                    aliases.push(alias.clone());
                }
            }
            blocks.push(Block {
                patterns: values[1..].to_vec(),
                values: HashMap::new(),
            });
            current = Some(blocks.len() - 1);
        } else if keyword == "match" {
            current = None;
            warnings.push(format!("Line {line_number}: Match block was not imported; conditional commands are never executed."));
        } else if keyword == "include" {
            warnings.push(format!("Line {line_number}: Include was not followed. Import the included file separately."));
        } else if supported.contains(&keyword.as_str()) {
            if let Some(current) = current {
                if values.len() != 2 {
                    return Err(format!(
                        "Line {line_number}: quote values containing spaces"
                    ));
                }
                let previous = blocks[current].values.entry(keyword.clone());
                match previous {
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert(values[1].clone());
                    }
                    std::collections::hash_map::Entry::Occupied(_) if keyword == "identityfile" => {
                        warnings.push(format!("Line {line_number}: only the first IdentityFile is imported for this block."));
                    }
                    _ => {}
                }
            }
        } else {
            warnings.push(format!("Line {line_number}: {} is not imported. Termfaro imports HostName, User, Port, IdentityFile and ProxyJump.", values[0]));
        }
    }
    if aliases.len() > 2000 {
        return Err("SSH config contains more than 2000 literal host aliases".into());
    }
    let mut hosts = Vec::new();
    for alias in aliases {
        let mut effective = HashMap::new();
        for block in &blocks {
            if applies(block, &alias) {
                for (key, value) in &block.values {
                    effective.entry(key.as_str()).or_insert(value.as_str());
                }
            }
        }
        let username = match effective.get("user") {
            Some(user) => user.to_string(),
            None => {
                #[cfg(windows)]
                let local_user = std::env::var("USERNAME");
                #[cfg(not(windows))]
                let local_user = std::env::var("USER");
                let local_user = local_user.map_err(|_| {
                    format!("Host {alias} has no User; set it explicitly before import")
                })?;
                warnings.push(format!("Host {alias} has no User; imported current local user {local_user}. Review it before connecting."));
                local_user
            }
        };
        let port = match effective.get("port") {
            Some(port) => port
                .parse::<u16>()
                .map_err(|_| format!("Host {alias}: invalid Port"))?,
            None => 22,
        };
        let identity_file = effective
            .get("identityfile")
            .map(|value| value.to_string())
            .unwrap_or_default();
        let proxy_jump = match effective.get("proxyjump") {
            Some(&"none") | None => String::new(),
            Some(value) => value.to_string(),
        };
        if !proxy_jump.is_empty() {
            warnings.push(format!("Host {alias}: ProxyJump uses literal user@hostname:port values. ~/.ssh/config aliases and jump-specific IdentityFile settings are not resolved; use a real DNS/IP address and the SSH Agent for jump authentication."));
        }
        let host = Host {
            protocol: Default::default(),
            id: uuid::Uuid::new_v4().to_string(),
            name: alias.clone(),
            hostname: effective
                .get("hostname")
                .map(|value| value.to_string())
                .unwrap_or(alias),
            port,
            username,
            group: "SSH config".into(),
            tags: vec![],
            identity_file,
            credential_id: None,
            jumpserver: None,
            jumpserver_menu: None,
            proxy_jump,
            note: String::new(),
            startup_command: None,
            idle_timeout_minutes: None,
            favorite: false,
            created_at: None,
            last_used_at: None,
            icon: None,
            detected_icon: None,
            theme: None,
        };
        validate_host(&host).map_err(|error| format!("Host {}: {error}", host.name))?;
        hosts.push(host);
    }
    if hosts.is_empty() {
        return Err("No literal Host aliases found. Wildcard rules are applied to named aliases but do not create connections.".into());
    }
    Ok(ImportResult { hosts, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_aliases_quotes_and_first_value_wins() {
        let result = parse_config("Host work dev\n  HostName=example.com\n  User deploy\n  User ignored\n  IdentityFile \"~/.ssh/work key\"\nHost *\n  User default\n  Port 2222\n").unwrap();
        assert_eq!(result.hosts.len(), 2);
        assert_eq!(result.hosts[0].name, "work");
        assert_eq!(result.hosts[0].hostname, "example.com");
        assert_eq!(result.hosts[0].username, "deploy");
        assert_eq!(result.hosts[0].port, 2222);
        assert_eq!(result.hosts[0].identity_file, "~/.ssh/work key");
    }

    #[test]
    fn preserves_order_and_negated_wildcard_rules() {
        let result = parse_config("User global\nHost prod-* !prod-local\n Port 2200\nHost prod-a prod-local\n HostName 127.0.0.1\nHost *\n Port 22\n").unwrap();
        assert_eq!(result.hosts[0].username, "global");
        assert_eq!(result.hosts[0].port, 2200);
        assert_eq!(result.hosts[1].port, 22);
    }

    #[test]
    fn never_executes_or_follows_config_directives() {
        let result = parse_config("Include ~/.ssh/other\nHost server\n User deploy\n ProxyCommand touch /tmp/unsafe\nMatch exec \"touch /tmp/unsafe\"\n User danger\nHost next\n User admin\n").unwrap();
        assert_eq!(result.hosts[0].username, "deploy");
        assert_eq!(result.hosts[1].username, "admin");
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("Include")));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("Match")));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("ProxyCommand")));
    }

    #[test]
    fn refuses_invalid_or_ambiguous_imports() {
        assert!(parse_config("Host a\n User x\n Port 70000").is_err());
        assert!(parse_config("Host a\n User x\n IdentityFile \"unclosed").is_err());
        assert!(parse_config("Host *\n User x").is_err());
        assert!(parse_config("Host a\n User x\n HostName $(touch /tmp/x)").is_err());
    }
}
