use crate::ssh_runtime;
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Mutex,
};

const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 64 * 1024;
static KNOWN_HOSTS_LOCK: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KnownHost {
    line: usize,
    hosts: String,
    key_type: String,
    fingerprint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    marker: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct KnownHostsFile {
    path: String,
    revision: String,
    entries: Vec<KnownHost>,
}

async fn read_client_output(
    reader: impl AsyncRead + Unpin,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err("内置 SSH 工具输出超过限制。".into());
    }
    Ok(bytes)
}

async fn client_output(
    program: &str,
    args: &[&str],
    input: Option<Vec<u8>>,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut command = Command::new(ssh_runtime::program(program)?);
    command
        .args(args)
        .env("PATH", ssh_runtime::directory()?)
        .env("LC_ALL", "C")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("SSH_ASKPASS")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.as_std_mut().creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("无法运行内置 {program}：{error}"))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or("内置 SSH 工具缺少输出通道。")?;
    let stderr = child.stderr.take().ok_or("内置 SSH 工具缺少诊断通道。")?;
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::try_join!(
            async move {
                if let Some(input) = input {
                    let mut stdin = stdin.ok_or("内置 SSH 工具缺少输入通道。")?;
                    stdin
                        .write_all(&input)
                        .await
                        .map_err(|error| error.to_string())?;
                    stdin.shutdown().await.map_err(|error| error.to_string())?;
                }
                Ok::<_, String>(())
            },
            read_client_output(stdout, limit),
            read_client_output(stderr, 8 * 1024),
            async { child.wait().await.map_err(|error| error.to_string()) },
        )
    })
    .await;
    let (_, stdout, stderr, status) = match result {
        Ok(Ok(output)) => output,
        result => {
            if child
                .try_wait()
                .map_err(|error| error.to_string())?
                .is_none()
            {
                child
                    .kill()
                    .await
                    .map_err(|error| format!("无法回收内置 {program}：{error}"))?;
            }
            return Err(match result {
                Err(_) => format!("内置 {program} 处理超时。"),
                Ok(Err(error)) => error,
                Ok(Ok(_)) => unreachable!(),
            });
        }
    };
    if !status.success() {
        return Err(format!(
            "内置 {program} 校验失败：{}",
            String::from_utf8_lossy(&stderr).trim_end()
        ));
    }
    Ok(stdout)
}

async fn known_hosts_paths() -> Result<[PathBuf; 2], String> {
    // OpenSSH expands %d from its account record, which need not match $HOME.
    let stdout = client_output(
        "ssh",
        &[
            "-F",
            "none",
            "-G",
            "-T",
            "-o",
            "UserKnownHostsFile=%d",
            "--",
            "termfaro-known-hosts.invalid",
        ],
        None,
        128 * 1024,
    )
    .await?;
    let output = std::str::from_utf8(&stdout).map_err(|_| "SSH 配置查询不是 UTF-8 文本。")?;
    let home = output
        .lines()
        .find_map(|line| line.strip_prefix("userknownhostsfile "))
        .ok_or("SSH 配置查询没有返回用户目录。")?;
    let home = Path::new(home);
    if !home.is_absolute()
        || home
            .as_os_str()
            .to_string_lossy()
            .chars()
            .any(char::is_control)
    {
        return Err("内置 SSH 返回了无效用户目录。".into());
    }
    Ok(paths_at(home))
}

fn paths_at(home: &Path) -> [PathBuf; 2] {
    [
        home.join(".ssh/known_hosts"),
        home.join(".ssh/known_hosts2"),
    ]
}

fn revision(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn parse_entry(bytes: &[u8], line: usize) -> Result<Option<(KnownHost, &[u8])>, String> {
    if bytes.len() > MAX_LINE_BYTES {
        return Err(format!("第 {line} 行超过 64 KiB 限制。"));
    }
    let mut fields = bytes
        .split(|byte| byte.is_ascii_whitespace())
        .filter(|field| !field.is_empty());
    let Some(first) = fields.next() else {
        return Ok(None);
    };
    if first.starts_with(b"#") {
        return Ok(None);
    }
    let text_field = |field: &[u8]| {
        std::str::from_utf8(field)
            .map(str::to_owned)
            .map_err(|_| format!("第 {line} 行的主机或公钥字段不是 UTF-8 文本。"))
    };
    let first = text_field(first)?;
    let (marker, hosts) = if first.starts_with('@') {
        if first != "@cert-authority" && first != "@revoked" {
            return Err(format!("第 {line} 行包含未知主机标记。"));
        }
        (
            Some(first),
            text_field(
                fields
                    .next()
                    .ok_or_else(|| format!("第 {line} 行缺少主机。"))?,
            )?,
        )
    } else {
        (None, first)
    };
    let key_type = text_field(
        fields
            .next()
            .ok_or_else(|| format!("第 {line} 行缺少公钥类型。"))?,
    )?;
    let encoded = fields
        .next()
        .ok_or_else(|| format!("第 {line} 行缺少公钥。"))?;
    Ok(Some((
        KnownHost {
            line,
            hosts,
            key_type,
            fingerprint: String::new(),
            marker,
        },
        encoded,
    )))
}

fn parse_file(
    path: &Path,
    bytes: &[u8],
    file_index: usize,
) -> Result<(KnownHostsFile, Vec<u8>), String> {
    let path = path.to_str().ok_or("已知主机文件路径需要 UTF-8 编码。")?;
    let mut entries = Vec::new();
    let mut input = Vec::new();
    for (index, line) in bytes.split_inclusive(|byte| *byte == b'\n').enumerate() {
        if let Some((entry, encoded)) =
            parse_entry(line, index + 1).map_err(|error| format!("{path}：{error}"))?
        {
            input.extend_from_slice(entry.key_type.as_bytes());
            input.push(b' ');
            input.extend_from_slice(encoded);
            writeln!(input, " termfaro-{file_index}-{}", entry.line)
                .map_err(|error| error.to_string())?;
            entries.push(entry);
        }
    }
    Ok((
        KnownHostsFile {
            path: path.to_owned(),
            revision: revision(bytes),
            entries,
        },
        input,
    ))
}

fn read_file(path: &Path) -> Result<Option<(Vec<u8>, fs::Metadata)>, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("无法读取 {}：{error}", path.display())),
    }
    if !fs::metadata(path)
        .map_err(|error| format!("无法读取 {}：{error}", path.display()))?
        .is_file()
    {
        return Err(format!("{} 必须是普通文件。", path.display()));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|error| format!("无法读取 {}：{error}", path.display()))?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err(format!("{} 必须是普通文件。", path.display()));
    }
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("无法读取 {}：{error}", path.display()))?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(format!("{} 超过 8 MiB 限制。", path.display()));
    }
    Ok(Some((bytes, metadata)))
}

fn read_files(paths: &[PathBuf; 2]) -> Result<(Vec<KnownHostsFile>, Vec<u8>), String> {
    let mut files = Vec::new();
    let mut input = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        let bytes = match read_file(path)? {
            Some((bytes, _)) => bytes,
            None => Vec::new(),
        };
        let (file, keys) = parse_file(path, &bytes, index)?;
        files.push(file);
        input.extend_from_slice(&keys);
    }
    Ok((files, input))
}

async fn load_files(paths: [PathBuf; 2]) -> Result<Vec<KnownHostsFile>, String> {
    let (mut files, input) = tauri::async_runtime::spawn_blocking(move || read_files(&paths))
        .await
        .map_err(|error| error.to_string())??;
    if input.is_empty() {
        return Ok(files);
    }
    let output = client_output(
        "ssh-keygen",
        &["-l", "-E", "sha256", "-f", "-"],
        Some(input),
        16 * 1024 * 1024,
    )
    .await
    .map_err(|error| {
        let file = files.iter().find(|file| !file.entries.is_empty()).unwrap();
        format!(
            "已知主机校验失败（{} 第 {} 行起）：{error}",
            file.path, file.entries[0].line
        )
    })?;
    let output =
        std::str::from_utf8(&output).map_err(|_| "内置 ssh-keygen 返回了无效指纹文本。")?;
    let mut lines = output.lines();
    for (index, file) in files.iter_mut().enumerate() {
        for entry in &mut file.entries {
            let error = || {
                format!(
                    "{} 第 {} 行的公钥无效或不受内置 SSH 支持；原文件未修改。",
                    file.path, entry.line
                )
            };
            let mut fields = lines.next().ok_or_else(error)?.split_ascii_whitespace();
            let bits = fields.next().ok_or_else(error)?;
            let fingerprint = fields.next().ok_or_else(error)?;
            let label = fields.next().ok_or_else(error)?;
            if bits.parse::<u32>().is_err()
                || label != format!("termfaro-{index}-{}", entry.line)
                || fingerprint
                    .strip_prefix("SHA256:")
                    .and_then(|hash| STANDARD_NO_PAD.decode(hash).ok())
                    .is_none_or(|hash| hash.len() != 32)
            {
                return Err(error());
            }
            entry.fingerprint = fingerprint.to_owned();
        }
    }
    if lines.next().is_some() {
        return Err("内置 ssh-keygen 返回了多余的主机指纹，原文件未修改。".into());
    }
    Ok(files)
}

fn checked_original(path: &Path, expected: &str) -> Result<(Vec<u8>, fs::Metadata), String> {
    if !fs::symlink_metadata(path)
        .map_err(|error| format!("已知主机文件已不可用：{error}"))?
        .file_type()
        .is_file()
        || !fs::symlink_metadata(path.parent().unwrap())
            .map_err(|error| error.to_string())?
            .file_type()
            .is_dir()
    {
        return Err("不能修改符号链接或非普通的已知主机文件／目录。".into());
    }
    let (bytes, metadata) = read_file(path)?.ok_or("已知主机文件已被移除，请刷新后重试。")?;
    if revision(&bytes) != expected {
        return Err("已知主机文件已更改，请刷新后重试；没有删除任何记录。".into());
    }
    Ok((bytes, metadata))
}

fn delete_entry(
    paths: &[PathBuf; 2],
    mut files: Vec<KnownHostsFile>,
    path: &str,
    expected: &str,
    line: usize,
) -> Result<Vec<KnownHostsFile>, String> {
    let index = paths
        .iter()
        .position(|allowed| allowed.as_os_str() == Path::new(path).as_os_str())
        .ok_or("只能修改当前用户的已知主机文件。")?;
    if files[index].revision != expected {
        return Err("已知主机文件已更改，请刷新后重试；没有删除任何记录。".into());
    }
    if !files[index].entries.iter().any(|entry| entry.line == line) {
        return Err("所选行不是已知主机记录，请刷新后重试。".into());
    }
    let path = &paths[index];
    let (original, _) = checked_original(path, expected)?;
    let mut updated = Vec::with_capacity(original.len());
    for (index, bytes) in original.split_inclusive(|byte| *byte == b'\n').enumerate() {
        if index + 1 != line {
            updated.extend_from_slice(bytes);
        }
    }
    let parent = path.parent().unwrap();
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("无法创建已知主机临时文件：{error}"))?;
    temporary
        .write_all(&updated)
        .map_err(|error| format!("无法写入已知主机记录：{error}"))?;
    let (_, metadata) = checked_original(path, expected)?;
    temporary
        .as_file()
        .set_permissions(metadata.permissions())
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    // OpenSSH does not participate in this mutex. Reject observed external edits
    // before replacement without claiming an atomic compare-and-swap with it.
    checked_original(path, expected)?;
    temporary
        .persist(path)
        .map_err(|error| format!("无法移除已知主机记录：{}", error.error))?;
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("记录已移除，但无法同步已知主机目录：{error}"))?;
    files[index].revision = revision(&updated);
    files[index].entries.retain(|entry| entry.line != line);
    for entry in &mut files[index].entries {
        if entry.line > line {
            entry.line -= 1;
        }
    }
    Ok(files)
}

async fn active_known_hosts_paths(app: tauri::AppHandle) -> Result<[PathBuf; 2], String> {
    if let Some(paths) = crate::profiles::trust_paths()? {
        tauri::async_runtime::spawn_blocking(move || {
            crate::storage::with_unlocked_storage(&app, |_, _| Ok(paths))
        })
        .await
        .map_err(|error| error.to_string())?
    } else {
        known_hosts_paths().await
    }
}

#[tauri::command]
pub async fn list_known_hosts(app: tauri::AppHandle) -> Result<Vec<KnownHostsFile>, String> {
    let paths = active_known_hosts_paths(app).await?;
    let _guard = KNOWN_HOSTS_LOCK.lock().await;
    load_files(paths).await
}

#[tauri::command]
pub async fn delete_known_host(
    app: tauri::AppHandle,
    path: String,
    revision: String,
    line: usize,
) -> Result<Vec<KnownHostsFile>, String> {
    let paths = active_known_hosts_paths(app).await?;
    let _guard = KNOWN_HOSTS_LOCK.lock().await;
    let files = load_files(paths.clone()).await?;
    tauri::async_runtime::spawn_blocking(move || {
        delete_entry(&paths, files, &path, &revision, line)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use std::sync::OnceLock;

    fn list_fixture_files(paths: &[PathBuf; 2]) -> Result<Vec<KnownHostsFile>, String> {
        tauri::async_runtime::block_on(load_files(paths.clone()))
    }
    fn delete_fixture_entry(
        paths: &[PathBuf; 2],
        path: &str,
        revision: &str,
        line: usize,
    ) -> Result<Vec<KnownHostsFile>, String> {
        delete_entry(paths, list_fixture_files(paths)?, path, revision, line)
    }

    fn generate_key(path: &Path, kind: &str) -> String {
        let result = std::process::Command::new(ssh_runtime::program("ssh-keygen").unwrap())
            .args([
                "-q",
                "-t",
                kind,
                "-N",
                "",
                "-C",
                "known-hosts-fixture",
                "-f",
            ])
            .arg(path)
            .env("PATH", ssh_runtime::directory().unwrap())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        fs::read_to_string(path.with_extension("pub")).unwrap()
    }

    fn public_key() -> &'static str {
        static KEY: OnceLock<String> = OnceLock::new();
        KEY.get_or_init(|| {
            let directory = tempfile::tempdir().unwrap();
            generate_key(&directory.path().join("host key"), "ed25519")
                .split_ascii_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        })
    }

    fn fixture() -> (tempfile::TempDir, [PathBuf; 2]) {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("account with spaces");
        fs::create_dir_all(home.join(".ssh")).unwrap();
        let paths = paths_at(&home);
        (directory, paths)
    }

    #[test]
    fn fingerprints_match_real_bundled_keygen_for_generated_keys() {
        let directory = tempfile::tempdir().unwrap();
        for kind in ["ed25519", "rsa", "ecdsa"] {
            let path = directory.path().join(kind);
            let public = generate_key(&path, kind);
            let (_home, paths) = fixture();
            fs::write(
                &paths[0],
                format!("{}example.test {public}", "# fixture\n".repeat(6)),
            )
            .unwrap();
            let files = list_fixture_files(&paths).unwrap();
            let entry = &files[0].entries[0];
            let result = std::process::Command::new(ssh_runtime::program("ssh-keygen").unwrap())
                .args(["-l", "-E", "sha256", "-f"])
                .arg(path.with_extension("pub"))
                .env("PATH", ssh_runtime::directory().unwrap())
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(result.status.success());
            assert_eq!(
                entry.fingerprint,
                String::from_utf8(result.stdout)
                    .unwrap()
                    .split_ascii_whitespace()
                    .nth(1)
                    .unwrap()
            );
            assert_eq!(entry.line, 7);
        }
    }

    #[test]
    fn raw_hashes_patterns_markers_and_non_utf8_comments_are_preserved() {
        let hashed = format!(
            "|1|{}|{}",
            STANDARD.encode([1; 20]),
            STANDARD.encode([2; 20])
        );
        let mut bytes = b"# untouched comment \xff\r\n\t\r\n".to_vec();
        bytes.extend_from_slice(format!("{hashed} {} comment ", public_key()).as_bytes());
        bytes.extend_from_slice(b"\xfe\r\n");
        bytes.extend_from_slice(format!("@cert-authority *.example.test,!excluded.example.test {}\r\n@revoked [2001:db8::1]:2222,example.test {}", public_key(), public_key()).as_bytes());
        let file = parse_file(Path::new("known_hosts"), &bytes, 0).unwrap().0;
        assert_eq!(file.entries.len(), 3);
        assert_eq!(file.entries[0].hosts, hashed);
        assert_eq!(file.entries[0].line, 3);
        assert_eq!(
            file.entries[1].hosts,
            "*.example.test,!excluded.example.test"
        );
        assert_eq!(file.entries[1].marker.as_deref(), Some("@cert-authority"));
        assert_eq!(file.entries[2].marker.as_deref(), Some("@revoked"));
        let value = serde_json::to_value(&file.entries[0]).unwrap();
        assert_eq!(value["keyType"], "ssh-ed25519");
        assert!(value.get("key_type").is_none());
        assert!(value.get("marker").is_none());
    }

    #[test]
    fn batch_keygen_handles_ca_revocation_certificates_and_duplicate_keys_in_order() {
        let (directory, paths) = fixture();
        let ca = directory.path().join("ca");
        let host = directory.path().join("host");
        let ca_public = generate_key(&ca, "ed25519");
        let host_public = generate_key(&host, "ed25519");
        let result = std::process::Command::new(ssh_runtime::program("ssh-keygen").unwrap())
            .args(["-s"])
            .arg(&ca)
            .args(["-I", "known-hosts-fixture", "-h", "-n", "example.test"])
            .arg(host.with_extension("pub"))
            .env("PATH", ssh_runtime::directory().unwrap())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let cert = fs::read_to_string(directory.path().join("host-cert.pub")).unwrap();
        let mut contents = format!("example.test {host_public}@cert-authority *.example.test {ca_public}@revoked example.test {host_public}example.test {cert}example.test {host_public}").into_bytes();
        contents.extend_from_slice(b"# non-UTF8 comment \xff\n");
        fs::write(&paths[0], &contents).unwrap();
        fs::write(&paths[1], format!("example.test {cert}")).unwrap();
        let files = list_fixture_files(&paths).unwrap();
        assert_eq!(files[0].entries.len(), 5);
        assert_eq!(
            files[0].entries[1].marker.as_deref(),
            Some("@cert-authority")
        );
        assert_eq!(files[0].entries[2].marker.as_deref(), Some("@revoked"));
        let plain = &files[0].entries[0].fingerprint;
        assert_eq!(&files[0].entries[2].fingerprint, plain);
        assert_eq!(&files[0].entries[3].fingerprint, plain);
        assert_eq!(&files[0].entries[4].fingerprint, plain);
        assert_eq!(&files[1].entries[0].fingerprint, plain);
        assert_eq!(fs::read(&paths[0]).unwrap(), contents);
    }

    #[test]
    fn silently_skipped_invalid_keygen_records_are_reported_with_the_original_line() {
        let (_directory, paths) = fixture();
        let contents = format!(
            "valid.test {}\ninvalid.test ssh-ed25519 !!!\nvalid-again.test {}\n",
            public_key(),
            public_key()
        );
        fs::write(&paths[0], &contents).unwrap();
        let error = list_fixture_files(&paths).unwrap_err();
        assert!(error.contains("第 2 行"), "{error}");
        assert!(delete_fixture_entry(
            &paths,
            paths[0].to_str().unwrap(),
            &revision(contents.as_bytes()),
            1
        )
        .is_err());
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), contents);
    }

    #[test]
    fn deleting_only_the_selected_line_preserves_bytes_modes_and_other_files() {
        let (_directory, paths) = fixture();
        let entry = format!("example.test {}", public_key());
        let comment = b"# original \xff\r\n";
        let mut bytes = comment.to_vec();
        bytes.extend_from_slice(format!("{entry}\r\n\r\n@revoked {entry}\r\n{entry}").as_bytes());
        fs::write(&paths[0], &bytes).unwrap();
        fs::write(&paths[1], format!("other.test {}\n", public_key())).unwrap();
        let old = paths[0].with_extension("old");
        fs::write(&old, b"untouched backup").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&paths[0], fs::Permissions::from_mode(0o640)).unwrap();
        }
        let original = list_fixture_files(&paths).unwrap();
        let updated =
            delete_fixture_entry(&paths, paths[0].to_str().unwrap(), &original[0].revision, 2)
                .unwrap();
        let mut expected = comment.to_vec();
        expected.extend_from_slice(format!("\r\n@revoked {entry}\r\n{entry}").as_bytes());
        assert_eq!(fs::read(&paths[0]).unwrap(), expected);
        assert_eq!(
            updated[0]
                .entries
                .iter()
                .map(|entry| entry.line)
                .collect::<Vec<_>>(),
            vec![3, 4]
        );
        assert_eq!(updated[1], original[1]);
        assert_eq!(fs::read(&old).unwrap(), b"untouched backup");
        assert_ne!(updated[0].revision, original[0].revision);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&paths[0]).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
        let updated =
            delete_fixture_entry(&paths, paths[0].to_str().unwrap(), &updated[0].revision, 4)
                .unwrap();
        assert_eq!(updated[0].entries.len(), 1);
        assert!(fs::read(&paths[0]).unwrap().ends_with(b"\r\n"));
    }

    #[test]
    fn stale_revisions_invalid_paths_and_comments_cannot_delete_records() {
        let (_directory, paths) = fixture();
        let mut bytes = format!("# keep\nexample.test {}\n", public_key()).into_bytes();
        fs::write(&paths[0], &bytes).unwrap();
        let original = list_fixture_files(&paths).unwrap();
        for line in [0, 1, 3, usize::MAX] {
            assert!(delete_fixture_entry(
                &paths,
                paths[0].to_str().unwrap(),
                &original[0].revision,
                line
            )
            .is_err());
        }
        assert!(delete_fixture_entry(
            &paths,
            &format!(
                "{}/../.ssh/known_hosts",
                paths[0].parent().unwrap().display()
            ),
            &original[0].revision,
            2
        )
        .is_err());
        bytes.extend_from_slice(b"# concurrent SSH append\n");
        fs::write(&paths[0], &bytes).unwrap();
        assert!(
            delete_fixture_entry(&paths, paths[0].to_str().unwrap(), &original[0].revision, 2)
                .unwrap_err()
                .contains("已更改")
        );
        assert_eq!(fs::read(&paths[0]).unwrap(), bytes);
    }

    #[test]
    fn malformed_and_unsupported_records_fail_without_modifying_the_file() {
        let (_directory, paths) = fixture();
        for broken in [
            "example.test ssh-ed25519 !!!".to_owned(),
            "example.test ssh-ed25519 AAAAC3NzaC1lZDI1NTE5".to_owned(),
            format!("@unknown example.test {}", public_key()),
            format!(
                "example.test {}",
                public_key().replacen("ssh-ed25519", "ssh-rsa", 1)
            ),
            format!(
                "example.test {}",
                public_key().replacen("ssh-ed25519", "ssh-ed25519-cert-v01@openssh.com", 1)
            ),
        ] {
            let bytes = format!("# keep original\n{broken}");
            fs::write(&paths[0], &bytes).unwrap();
            let error = list_fixture_files(&paths).unwrap_err();
            assert!(error.contains("第 2 行"), "{error}");
            assert!(delete_fixture_entry(
                &paths,
                paths[0].to_str().unwrap(),
                &revision(bytes.as_bytes()),
                2
            )
            .is_err());
            assert_eq!(fs::read_to_string(&paths[0]).unwrap(), bytes);
        }
    }

    #[test]
    fn missing_files_stay_missing_and_directory_or_oversized_files_are_errors() {
        let (_directory, paths) = fixture();
        let files = list_fixture_files(&paths).unwrap();
        assert!(files.iter().all(|file| file.entries.is_empty()));
        assert!(!paths[0].exists() && !paths[1].exists());
        fs::create_dir(&paths[0]).unwrap();
        assert!(list_fixture_files(&paths).is_err());
        fs::remove_dir(&paths[0]).unwrap();
        fs::write(&paths[0], vec![b'#'; MAX_LINE_BYTES + 1]).unwrap();
        assert!(list_fixture_files(&paths).unwrap_err().contains("64 KiB"));
        fs::write(&paths[0], vec![b'\n'; MAX_FILE_BYTES + 1]).unwrap();
        assert!(list_fixture_files(&paths).unwrap_err().contains("8 MiB"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_read_only_dangling_links_and_fifos_are_not_empty_lists() {
        use std::{
            ffi::CString,
            os::unix::{ffi::OsStrExt, fs::symlink},
        };
        let (directory, paths) = fixture();
        let target = directory.path().join("original");
        let original = format!("example.test {}\n", public_key());
        fs::write(&target, &original).unwrap();
        symlink(&target, &paths[0]).unwrap();
        let files = list_fixture_files(&paths).unwrap();
        assert!(
            delete_fixture_entry(&paths, paths[0].to_str().unwrap(), &files[0].revision, 1)
                .unwrap_err()
                .contains("符号链接")
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), original);
        fs::remove_file(&target).unwrap();
        assert!(list_fixture_files(&paths).is_err());
        fs::remove_file(&paths[0]).unwrap();
        let path = CString::new(paths[0].as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        assert!(list_fixture_files(&paths).unwrap_err().contains("普通文件"));
    }

    #[tokio::test]
    async fn bundled_config_query_resolves_only_two_account_paths_without_reading_them() {
        let paths = known_hosts_paths().await.unwrap();
        assert!(paths[0].is_absolute());
        assert_eq!(paths[0].file_name().unwrap(), "known_hosts");
        assert_eq!(paths[1].file_name().unwrap(), "known_hosts2");
        assert_eq!(paths[0].parent(), paths[1].parent());
    }
}
