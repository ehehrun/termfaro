use crate::{
    crypto::{self, Archive},
    models::{VaultConfig, Workspace},
    storage,
};
use reqwest::{
    header::{HeaderMap, HeaderValue},
    Client, Response, Url,
};
use serde::{Deserialize, Serialize};
use std::{future::Future, path::Path, time::Duration};
use zeroize::Zeroizing;

pub(crate) const DEFAULT_PATH: &str = "termfaro/workspace";
const LEGACY_DEFAULT_PATH: &str = "termato/workspace";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSnapshot {
    pub workspace: Workspace,
    pub version: u64,
}

#[derive(Serialize)]
struct WriteRequest<'a> {
    options: CasOptions,
    data: &'a EncryptedData,
}
#[derive(Serialize)]
struct CasOptions {
    cas: u64,
}
#[derive(Serialize, Deserialize)]
struct EncryptedData {
    archive: Archive,
}
#[derive(Deserialize)]
struct ReadResponse {
    data: ReadData,
}
#[derive(Deserialize)]
struct ReadData {
    data: EncryptedData,
    metadata: VersionMetadata,
}
#[derive(Deserialize)]
struct WriteResponse {
    data: VersionMetadata,
}
#[derive(Deserialize)]
struct VersionMetadata {
    version: u64,
}

fn path_segments<'a>(value: &'a str, name: &str, limit: usize) -> Result<Vec<&'a str>, String> {
    if value.len() > limit || value.is_empty() {
        return Err(format!("{name} 不能为空或超过 {limit} 字节。"));
    }
    let segments: Vec<_> = value.split('/').collect();
    if segments.iter().any(|part| {
        part.is_empty()
            || *part == "."
            || *part == ".."
            || !part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
    }) {
        return Err(format!(
            "{name} 只接受字母、数字、-、_、. 和 / 分隔的非空路径段。"
        ));
    }
    Ok(segments)
}

pub fn validate_config(config: &VaultConfig) -> Result<(), String> {
    endpoint(config).map(|_| ())
}

fn endpoint(config: &VaultConfig) -> Result<Url, String> {
    if config.url.len() > 4096 {
        return Err("Vault URL 过长。".into());
    }
    let mut url = Url::parse(&config.url).map_err(|e| format!("Vault URL 无效：{e}"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host().is_none()
    {
        return Err("Vault URL 必须是包含主机名的基地址，不能携带凭据、查询参数或片段。".into());
    }
    let loopback = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err("Vault 必须使用 HTTPS；只有本机回环 IP 可使用 HTTP 开发服务。".into());
    }
    if config.namespace.len() > 1024 || HeaderValue::from_str(&config.namespace).is_err() {
        return Err("Vault namespace 不是有效的 HTTP 标头。".into());
    }
    let mount = path_segments(&config.mount, "KV mount", 256)?;
    let path = path_segments(&config.path, "密文路径", 1024)?;
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| "Vault URL 不能作为基地址。".to_string())?;
        segments.pop_if_empty().push("v1");
        for segment in mount {
            segments.push(segment);
        }
        segments.push("data");
        for segment in path {
            segments.push(segment);
        }
    }
    Ok(url)
}

fn client(config: &VaultConfig, token: &str) -> Result<Client, String> {
    if token.is_empty() || token.len() > 8192 {
        return Err("请输入有效的 Vault token。".into());
    }
    let mut headers = HeaderMap::new();
    let mut token_header =
        HeaderValue::from_str(token).map_err(|_| "Vault token 包含非法字符。".to_string())?;
    token_header.set_sensitive(true);
    headers.insert("X-Vault-Token", token_header);
    if !config.namespace.is_empty() {
        headers.insert(
            "X-Vault-Namespace",
            HeaderValue::from_str(&config.namespace).map_err(|e| e.to_string())?,
        );
    }
    Client::builder()
        .default_headers(headers)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("无法初始化 Vault HTTPS 客户端：{e}"))
}

async fn response_bytes(mut response: Response) -> Result<Vec<u8>, String> {
    let status = response.status();
    if status.is_redirection() {
        return Err(
            "Vault 返回重定向；为保护 token，Termfaro 不会跟随。请配置最终服务地址。".into(),
        );
    }
    if !status.is_success() {
        return Err(match status.as_u16() {
            400 => {
                "Vault 拒绝请求（HTTP 400）。上传时请检查 CAS 版本；发生冲突时先下载远程工作区。"
                    .into()
            }
            401 | 403 => "Vault 拒绝访问。请检查 token、namespace 和路径权限。".into(),
            404 => "Vault 路径不存在。请检查 KV v2 mount 和密文路径；首次上传会使用 CAS 0 创建。"
                .into(),
            _ => format!("Vault 请求失败（HTTP {}）。", status.as_u16()),
        });
    }
    const RESPONSE_LIMIT: usize = crypto::MAX_ARCHIVE_BYTES + 64 * 1024;
    if response
        .content_length()
        .is_some_and(|size| size > RESPONSE_LIMIT as u64)
    {
        return Err("Vault 响应超过大小限制。".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("无法读取 Vault 响应：{e}"))?
    {
        if bytes.len() + chunk.len() > RESPONSE_LIMIT {
            return Err("Vault 响应超过大小限制。".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn authorize_sync(app: &tauri::AppHandle, expected_directory: &str) -> Result<(), String> {
    let app = app.clone();
    let expected_directory = expected_directory.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            storage::require_cloud_sync_scope(directory, key, Path::new(&expected_directory))
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn read_secret<F, Fut>(
    client: &Client,
    config: &VaultConfig,
    authorize: &F,
) -> Result<Option<ReadData>, String>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    authorize().await?;
    let response = client
        .get(endpoint(config)?)
        .send()
        .await
        .map_err(|error| format!("无法连接 Vault：{error}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        authorize().await?;
        return Ok(None);
    }
    let bytes = response_bytes(response).await?;
    authorize().await?;
    let response: ReadResponse =
        serde_json::from_slice(&bytes).map_err(|error| format!("Vault 读取响应无效：{error}"))?;
    if response.data.metadata.version == 0 {
        return Err("Vault 返回了无效的版本号。".into());
    }
    Ok(Some(response.data))
}

async fn write_secret<F, Fut>(
    client: &Client,
    config: &VaultConfig,
    data: &EncryptedData,
    expected_version: u64,
    authorize: &F,
) -> Result<u64, String>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let request = WriteRequest {
        options: CasOptions {
            cas: expected_version,
        },
        data,
    };
    authorize().await?;
    let response = client
        .post(endpoint(config)?)
        .json(&request)
        .send()
        .await
        .map_err(|error| format!("无法连接 Vault：{error}"))?;
    let bytes = response_bytes(response).await?;
    authorize().await?;
    let response: WriteResponse =
        serde_json::from_slice(&bytes).map_err(|error| format!("Vault 写入响应无效：{error}"))?;
    if response.data.version == 0 {
        return Err("Vault 返回了无效的版本号。".into());
    }
    Ok(response.data.version)
}

async fn migrate_default_secret<F, Fut>(
    config: &VaultConfig,
    token: &str,
    password: Zeroizing<String>,
    authorize: &F,
) -> Result<(VaultConfig, Option<VaultSnapshot>), String>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let client = client(config, token)?;
    let mut destination = config.clone();
    destination.path = DEFAULT_PATH.into();
    let Some(source) = read_secret(&client, config, authorize).await? else {
        if read_secret(&client, &destination, authorize)
            .await?
            .is_some()
        {
            return Err(
                "旧 Vault Secret 不存在，但新路径已有数据；未自动采用新数据，也未修改本地配置。"
                    .into(),
            );
        }
        if read_secret(&client, config, authorize).await?.is_some() {
            return Err("旧 Vault Secret 在迁移期间已创建，请重试；本地配置未修改。".into());
        }
        return Ok((destination, None));
    };
    let (source, workspace) = tauri::async_runtime::spawn_blocking(move || {
        let workspace =
            storage::workspace_from_bytes(&crypto::open_archive(&source.data.archive, &password)?)?;
        Ok::<_, String>((source, workspace))
    })
    .await
    .map_err(|error| error.to_string())??;
    if let Some(existing) = read_secret(&client, &destination, authorize).await? {
        if existing.data.archive != source.data.archive {
            return Err(
                "新的 Vault Secret 路径已有不同数据，未覆盖任一 Secret，也未修改本地配置。".into(),
            );
        }
    } else {
        // CAS 0 permits only a new secret. Keep the original ciphertext and old history intact.
        write_secret(&client, &destination, &source.data, 0, authorize).await?;
    }
    let verified = read_secret(&client, &destination, authorize)
        .await?
        .ok_or("新 Vault Secret 无法读回验证；旧 Secret 和本地配置均已保留。")?;
    if verified.data.archive != source.data.archive {
        return Err("新 Vault Secret 校验不一致；旧 Secret 和本地配置均已保留。".into());
    }
    let current_source = read_secret(&client, config, authorize)
        .await?
        .ok_or("旧 Vault Secret 在迁移期间已移除，本地配置未修改。")?;
    if current_source.metadata.version != source.metadata.version
        || current_source.data.archive != source.data.archive
    {
        return Err(
            "旧 Vault Secret 在迁移期间已更改；新旧 Secret 均已保留，本地配置未修改。".into(),
        );
    }
    Ok((
        destination,
        Some(VaultSnapshot {
            workspace,
            version: verified.metadata.version,
        }),
    ))
}

#[tauri::command]
pub async fn vault_migrate_path(
    app: tauri::AppHandle,
    config: VaultConfig,
    token: String,
    password: String,
    expected_directory: String,
) -> Result<Option<VaultSnapshot>, String> {
    let token = Zeroizing::new(token);
    let password = Zeroizing::new(password);
    authorize_sync(&app, &expected_directory).await?;
    if config.path != LEGACY_DEFAULT_PATH {
        return Ok(None);
    }
    validate_config(&config)?;
    let storage_app = app.clone();
    let original = config.clone();
    let expected = expected_directory.clone();
    let (directory, saved) = tauri::async_runtime::spawn_blocking(move || {
        storage::begin_vault_path_migration(&storage_app, &original, Path::new(&expected))
    })
    .await
    .map_err(|error| error.to_string())??;
    let (updated, snapshot) = migrate_default_secret(&config, &token, password, &|| {
        authorize_sync(&app, &expected_directory)
    })
    .await?;
    tauri::async_runtime::spawn_blocking(move || {
        storage::commit_vault_path_migration(&app, &directory, &saved, &updated)
    })
    .await
    .map_err(|error| error.to_string())??;
    Ok(snapshot)
}

#[tauri::command]
pub async fn vault_push(
    app: tauri::AppHandle,
    config: VaultConfig,
    token: String,
    password: String,
    workspace: Workspace,
    expected_version: Option<u64>,
    expected_directory: String,
) -> Result<u64, String> {
    push_snapshot(
        config,
        token,
        password,
        workspace,
        expected_version,
        &|| authorize_sync(&app, &expected_directory),
    )
    .await
}

async fn push_snapshot<F, Fut>(
    config: VaultConfig,
    token: String,
    password: String,
    workspace: Workspace,
    expected_version: Option<u64>,
    authorize: &F,
) -> Result<u64, String>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let token = Zeroizing::new(token);
    let password = Zeroizing::new(password);
    authorize().await?;
    validate_config(&config)?;
    let client = client(&config, &token)?;
    let archive = tauri::async_runtime::spawn_blocking(move || {
        crypto::seal_archive(&storage::workspace_bytes(&workspace)?, &password)
    })
    .await
    .map_err(|e| e.to_string())??;
    // CAS 0 creates a new secret only; an unknown remote version never authorizes overwriting it.
    write_secret(
        &client,
        &config,
        &EncryptedData { archive },
        expected_version.unwrap_or(0),
        authorize,
    )
    .await
}

#[tauri::command]
pub async fn vault_pull(
    app: tauri::AppHandle,
    config: VaultConfig,
    token: String,
    password: String,
    expected_directory: String,
) -> Result<VaultSnapshot, String> {
    pull_snapshot(config, token, password, &|| {
        authorize_sync(&app, &expected_directory)
    })
    .await
}

async fn pull_snapshot<F, Fut>(
    config: VaultConfig,
    token: String,
    password: String,
    authorize: &F,
) -> Result<VaultSnapshot, String>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let token = Zeroizing::new(token);
    let password = Zeroizing::new(password);
    validate_config(&config)?;
    authorize().await?;
    let response = read_secret(&client(&config, &token)?, &config, authorize)
        .await?
        .ok_or("Vault 路径不存在。请检查 KV v2 mount 和密文路径；首次上传会使用 CAS 0 创建。")?;
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        let plaintext = crypto::open_archive(&response.data.archive, &password)?;
        Ok::<_, String>(VaultSnapshot {
            workspace: storage::workspace_from_bytes(&plaintext)?,
            version: response.metadata.version,
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    authorize().await?;
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
    };

    async fn allow_sync() -> Result<(), String> {
        Ok(())
    }

    #[test]
    fn disabled_sync_blocks_requests_and_rechecks_before_upload_after_encryption() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let key = crypto::random_key();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let config = config(&format!("http://{}", listener.local_addr().unwrap()));
            let authorize = || {
                std::future::ready(storage::require_cloud_sync_scope(
                    directory.path(),
                    &key,
                    directory.path(),
                ))
            };
            assert!(
                pull_snapshot(config.clone(), "token".into(), "unused".into(), &authorize)
                    .await
                    .err()
                    .unwrap()
                    .contains("尚未开启")
            );
            assert!(push_snapshot(
                config.clone(),
                "token".into(),
                "unused".into(),
                Workspace::default(),
                None,
                &authorize
            )
            .await
            .unwrap_err()
            .contains("尚未开启"));
            let mut legacy = config.clone();
            legacy.path = LEGACY_DEFAULT_PATH.into();
            assert!(migrate_default_secret(
                &legacy,
                "token",
                Zeroizing::new("unused".into()),
                &authorize
            )
            .await
            .err()
            .unwrap()
            .contains("尚未开启"));
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );

            storage::set_cloud_sync_enabled_file(directory.path(), &key, true).unwrap();
            let calls = std::cell::Cell::new(0);
            let disable_after_encryption = || {
                let call = calls.get() + 1;
                calls.set(call);
                if call == 2 {
                    storage::set_cloud_sync_enabled_file(directory.path(), &key, false).unwrap();
                }
                std::future::ready(storage::require_cloud_sync_scope(
                    directory.path(),
                    &key,
                    directory.path(),
                ))
            };
            assert!(push_snapshot(
                config,
                "token".into(),
                "test archive password".into(),
                Workspace::default(),
                None,
                &disable_after_encryption
            )
            .await
            .unwrap_err()
            .contains("尚未开启"));
            assert_eq!(calls.get(), 2);
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        });
    }

    #[test]
    fn disabling_sync_discards_downloads_and_stops_migration_before_creating_a_secret() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let key = crypto::random_key();
            let password = "test archive password";
            let archive = crypto::seal_archive(
                &storage::workspace_bytes(&Workspace::default()).unwrap(),
                password,
            )
            .unwrap();
            storage::set_cloud_sync_enabled_file(directory.path(), &key, true).unwrap();
            let calls = std::cell::Cell::new(0);
            let close_after_response = || {
                let call = calls.get() + 1;
                calls.set(call);
                if call == 3 {
                    storage::set_cloud_sync_enabled_file(directory.path(), &key, false).unwrap();
                }
                std::future::ready(storage::require_cloud_sync_scope(
                    directory.path(),
                    &key,
                    directory.path(),
                ))
            };
            let (url, received, handle) = server("200 OK", read_body(&archive, 1), "");
            assert!(pull_snapshot(
                config(&url),
                "token".into(),
                password.into(),
                &close_after_response
            )
            .await
            .err()
            .unwrap()
            .contains("尚未开启"));
            handle.join().unwrap();
            assert_eq!(received.try_iter().count(), 1);

            storage::set_cloud_sync_enabled_file(directory.path(), &key, true).unwrap();
            calls.set(0);
            let close_before_creation = || {
                let call = calls.get() + 1;
                calls.set(call);
                if call == 4 {
                    storage::set_cloud_sync_enabled_file(directory.path(), &key, false).unwrap();
                }
                std::future::ready(storage::require_cloud_sync_scope(
                    directory.path(),
                    &key,
                    directory.path(),
                ))
            };
            let (url, received, handle) = server_many(vec![
                reply("200 OK", read_body(&archive, 1)),
                reply("404 Not Found", "{}".into()),
            ]);
            let mut legacy = config(&url);
            legacy.path = LEGACY_DEFAULT_PATH.into();
            assert!(migrate_default_secret(
                &legacy,
                "token",
                Zeroizing::new(password.into()),
                &close_before_creation
            )
            .await
            .err()
            .unwrap()
            .contains("尚未开启"));
            handle.join().unwrap();
            let requests: Vec<_> = received.try_iter().collect();
            assert_eq!(requests.len(), 2);
            assert!(requests.iter().all(|request| request.starts_with("GET ")));
        });
    }

    fn config(url: &str) -> VaultConfig {
        VaultConfig {
            url: url.into(),
            mount: "secret".into(),
            path: DEFAULT_PATH.into(),
            namespace: String::new(),
        }
    }

    #[test]
    fn endpoint_enforces_tls_and_no_url_credentials() {
        for address in [
            "http://vault.example.org",
            "http://localhost:8200",
            "https://user:pass@vault.example.org",
            "https://vault.example.org?token=x",
            "ftp://127.0.0.1",
        ] {
            assert!(endpoint(&config(address)).is_err(), "{address}");
        }
        assert_eq!(
            endpoint(&config("https://vault.example.org/bao/"))
                .unwrap()
                .as_str(),
            "https://vault.example.org/bao/v1/secret/data/termfaro/workspace"
        );
        assert!(endpoint(&config("http://[::1]:8200")).is_ok());
        assert!(endpoint(&config("http://127.0.0.1:8200")).is_ok());
        let mut value = config("https://vault.example.org");
        value.path = "../other".into();
        assert!(endpoint(&value).is_err());
    }

    fn server(
        status: &str,
        body: String,
        extra_headers: &str,
    ) -> (String, mpsc::Receiver<String>, thread::JoinHandle<()>) {
        server_many(vec![(status.into(), body, extra_headers.into())])
    }

    fn server_many(
        responses: Vec<(String, String, String)>,
    ) -> (String, mpsc::Receiver<String>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let (sender, receiver) = mpsc::channel();
        let handle = thread::spawn(move || {
            for (status, body, extra_headers) in responses {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "Vault fixture request timeout"
                            );
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("Vault fixture accept failed: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut bytes = Vec::new();
                let mut buffer = [0_u8; 4096];
                loop {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buffer[..read]);
                    if let Some(header_end) = bytes.windows(4).position(|part| part == b"\r\n\r\n")
                    {
                        let headers = String::from_utf8_lossy(&bytes[..header_end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= header_end + 4 + length {
                            break;
                        }
                    }
                }
                sender.send(String::from_utf8(bytes).unwrap()).unwrap();
                let response = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra_headers}\r\n{body}", body.len());
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        (address, receiver, handle)
    }

    fn read_body(archive: &Archive, version: u64) -> String {
        serde_json::json!({"data":{"data":{"archive":archive},"metadata":{"version":version}}})
            .to_string()
    }

    fn reply(status: &str, body: String) -> (String, String, String) {
        (status.into(), body, String::new())
    }

    fn saved_workspace() -> crate::models::SavedWorkspace {
        serde_json::from_value(serde_json::json!({
            "id":"vault-split", "name":"Private split workspace", "group":"Legacy group",
            "favorite":true, "createdAt":1_800_000_000_123_u64, "focusedIndex":1,
            "root":{
                "type":"split", "direction":"column", "ratio":0.37,
                "first":{"type":"leaf", "kind":"local", "profileId":"vault-local", "title":"Local panel"},
                "second":{
                    "type":"split", "direction":"row", "ratio":0.62,
                    "first":{"type":"leaf", "kind":"ssh", "profileId":"deleted-host", "title":"SSH missing reference"},
                    "second":{"type":"leaf", "kind":"sftp", "profileId":"deleted-host", "title":"SFTP same reference"}
                }
            }
        })).unwrap()
    }

    fn snippets() -> Vec<crate::models::Snippet> {
        serde_json::from_value(serde_json::json!([
            {"id":"legacy-vault-snippet", "name":"Legacy", "command":"uname -a", "group":""},
            {"id":"global-vault-snippet", "name":"Global", "command":"pwd", "group":"", "hostIds":[], "icon":"command"},
            {"id":"bound-vault-snippet", "name":"Bound", "command":"uptime", "group":"", "hostIds":[" private-host-ref ","missing-host-ref"], "icon":" 🧑🏽‍💻 ☆ "}
        ])).unwrap()
    }

    #[test]
    fn vault_upload_uses_cas_zero_and_only_ciphertext() {
        tauri::async_runtime::block_on(async {
            let workspace = Workspace {
                groups: vec![crate::models::HostGroup {
                    name: "Empty Vault Group".into(),
                    icon: crate::models::GroupIcon::Bookmark,
                    color: Some("#7B8FaC".into()),
                }],
                local_terminals: vec![crate::models::LocalTerminal {
                    id: "vault-local".into(),
                    name: "Vault local console".into(),
                    group: "Legacy local group".into(),
                    working_directory: "C:\\work".into(),
                    startup_command: "printf vault-console\n".into(),
                    favorite: true,
                    created_at: None,
                    last_used_at: None,
                    theme: Some(storage::AppTheme::Nord),
                }],
                saved_workspaces: vec![saved_workspace()],
                snippets: snippets(),
                ..Workspace::default()
            };
            let (url, received, handle) = server("200 OK", r#"{"data":{"version":1}}"#.into(), "");
            assert_eq!(
                push_snapshot(
                    config(&url),
                    "test-session-token".into(),
                    "test archive password".into(),
                    workspace.clone(),
                    None,
                    &allow_sync,
                )
                .await
                .unwrap(),
                1
            );
            let request = received.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(request.starts_with("POST /v1/secret/data/termfaro/workspace HTTP/1.1"));
            assert!(request
                .to_ascii_lowercase()
                .contains("x-vault-token: test-session-token"));
            let body: serde_json::Value =
                serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(body["options"]["cas"], 0);
            assert_eq!(body["data"]["archive"]["format"], "termfaro");
            assert!(body["data"]["hosts"].is_null());
            assert!(!request.contains("test archive password"));
            assert!(!request.contains("Empty Vault Group"));
            assert!(!request.contains("#7B8FaC"));
            assert!(!request.contains("vault-console"));
            assert!(!request.contains("Private split workspace"));
            assert!(!request.contains("deleted-host"));
            assert!(body["data"]["savedWorkspaces"].is_null());
            assert!(!request.contains("private-host-ref"));
            assert!(!request.contains("missing-host-ref"));
            assert!(body["data"]["snippets"].is_null());
            assert!(!request.contains("🧑🏽‍💻"));
            let archive: crypto::Archive =
                serde_json::from_value(body["data"]["archive"].clone()).unwrap();
            assert_eq!(
                storage::workspace_from_bytes(
                    &crypto::open_archive(&archive, "test archive password").unwrap()
                )
                .unwrap(),
                workspace
            );
            handle.join().unwrap();
        });
    }

    #[test]
    fn vault_download_decrypts_and_preserves_version() {
        tauri::async_runtime::block_on(async {
            let workspace = Workspace {
                groups: vec![crate::models::HostGroup {
                    name: "Empty Vault Group".into(),
                    icon: crate::models::GroupIcon::Database,
                    color: Some("#7B8FaC".into()),
                }],
                local_terminals: vec![crate::models::LocalTerminal {
                    id: "vault-local".into(),
                    name: "Vault local console".into(),
                    group: "Legacy local group".into(),
                    working_directory: "C:\\work".into(),
                    startup_command: "printf vault-console\n".into(),
                    favorite: true,
                    created_at: None,
                    last_used_at: None,
                    theme: Some(storage::AppTheme::Nord),
                }],
                saved_workspaces: vec![saved_workspace()],
                snippets: snippets(),
                ..Workspace::default()
            };
            let archive = crypto::seal_archive(
                &storage::workspace_bytes(&workspace).unwrap(),
                "test archive password",
            )
            .unwrap();
            let body =
                serde_json::json!({"data":{"data":{"archive":archive},"metadata":{"version":7}}})
                    .to_string();
            let (url, received, handle) = server("200 OK", body, "");
            let snapshot = pull_snapshot(
                config(&url),
                "test-token".into(),
                "test archive password".into(),
                &allow_sync,
            )
            .await
            .unwrap();
            assert_eq!(snapshot.version, 7);
            assert_eq!(snapshot.workspace, workspace);
            assert!(received
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .starts_with("GET /v1/secret/data/termfaro/workspace"));
            handle.join().unwrap();
        });
    }

    #[test]
    fn redirects_are_not_followed_and_conflicts_are_errors() {
        tauri::async_runtime::block_on(async {
            let (url, _received, handle) = server(
                "307 Temporary Redirect",
                "{}".into(),
                "Location: http://127.0.0.1:1/leak\r\n",
            );
            let error = pull_snapshot(
                config(&url),
                "test-token".into(),
                "test archive password".into(),
                &allow_sync,
            )
            .await
            .err()
            .unwrap();
            assert!(error.contains("重定向"));
            handle.join().unwrap();
            let (url, received, handle) = server(
                "400 Bad Request",
                r#"{"errors":["check-and-set parameter did not match"]}"#.into(),
                "",
            );
            let error = push_snapshot(
                config(&url),
                "test-token".into(),
                "test archive password".into(),
                Workspace::default(),
                Some(3),
                &allow_sync,
            )
            .await
            .unwrap_err();
            assert!(error.contains("CAS"));
            let request = received.recv_timeout(Duration::from_secs(10)).unwrap();
            let body: serde_json::Value =
                serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(body["options"]["cas"], 3);
            handle.join().unwrap();
        });
    }

    #[test]
    fn default_path_migration_copies_verified_ciphertext_and_recovers_an_interrupted_copy() {
        tauri::async_runtime::block_on(async {
            let password = "vault path migration password";
            let workspace = Workspace {
                snippets: snippets(),
                ..Workspace::default()
            };
            let archive =
                crypto::seal_archive(&storage::workspace_bytes(&workspace).unwrap(), password)
                    .unwrap();
            for retry in [false, true] {
                let destination_version = if retry { 3 } else { 1 };
                let mut responses = vec![reply("200 OK", read_body(&archive, 7))];
                if retry {
                    responses.push(reply("200 OK", read_body(&archive, destination_version)));
                } else {
                    responses.push(reply("404 Not Found", "{}".into()));
                    responses.push(reply("200 OK", r#"{"data":{"version":1}}"#.into()));
                }
                responses.push(reply("200 OK", read_body(&archive, destination_version)));
                responses.push(reply("200 OK", read_body(&archive, 7)));
                let (url, received, handle) = server_many(responses);
                let mut original = config(&url);
                original.path = LEGACY_DEFAULT_PATH.into();
                let (updated, snapshot) = migrate_default_secret(
                    &original,
                    "migration-token",
                    Zeroizing::new(password.into()),
                    &allow_sync,
                )
                .await
                .unwrap();
                let snapshot = snapshot.unwrap();
                assert_eq!(updated.path, DEFAULT_PATH);
                assert_eq!(original.path, LEGACY_DEFAULT_PATH);
                assert_eq!(snapshot.workspace, workspace);
                assert_eq!(snapshot.version, destination_version);
                handle.join().unwrap();
                let requests: Vec<_> = received.try_iter().collect();
                assert_eq!(requests.len(), if retry { 4 } else { 5 });
                assert!(requests
                    .first()
                    .unwrap()
                    .starts_with("GET /v1/secret/data/termato/workspace "));
                assert!(requests
                    .last()
                    .unwrap()
                    .starts_with("GET /v1/secret/data/termato/workspace "));
                assert!(requests
                    .iter()
                    .all(|request| !request.starts_with("DELETE ") && !request.contains(password)));
                let writes: Vec<_> = requests
                    .iter()
                    .filter(|request| request.starts_with("POST "))
                    .collect();
                if retry {
                    assert!(writes.is_empty());
                } else {
                    assert_eq!(writes.len(), 1);
                    assert!(writes[0].starts_with("POST /v1/secret/data/termfaro/workspace "));
                    let body: serde_json::Value =
                        serde_json::from_str(writes[0].split_once("\r\n\r\n").unwrap().1).unwrap();
                    assert_eq!(body["options"]["cas"], 0);
                    assert_eq!(
                        body["data"]["archive"],
                        serde_json::to_value(&archive).unwrap()
                    );
                }
            }
        });
    }

    #[test]
    fn default_path_migration_refuses_conflicts_failed_verification_and_source_changes() {
        tauri::async_runtime::block_on(async {
            let password = "vault path migration password";
            let bytes = storage::workspace_bytes(&Workspace::default()).unwrap();
            let archive = crypto::seal_archive(&bytes, password).unwrap();
            let different = crypto::seal_archive(&bytes, password).unwrap();
            let source = read_body(&archive, 7);
            let cases = [
                (
                    vec![
                        reply("200 OK", source.clone()),
                        reply("200 OK", read_body(&different, 1)),
                    ],
                    "不同数据",
                ),
                (
                    vec![
                        reply("200 OK", source.clone()),
                        reply("404 Not Found", "{}".into()),
                        reply("400 Bad Request", "{}".into()),
                    ],
                    "CAS",
                ),
                (
                    vec![
                        reply("200 OK", source.clone()),
                        reply("404 Not Found", "{}".into()),
                        reply("200 OK", r#"{"data":{"version":1}}"#.into()),
                        reply("200 OK", read_body(&different, 1)),
                    ],
                    "校验不一致",
                ),
                (
                    vec![
                        reply("200 OK", source.clone()),
                        reply("404 Not Found", "{}".into()),
                        reply("200 OK", r#"{"data":{"version":1}}"#.into()),
                        reply("200 OK", read_body(&archive, 1)),
                        reply("200 OK", read_body(&archive, 8)),
                    ],
                    "迁移期间已更改",
                ),
            ];
            for (responses, expected_error) in cases {
                let count = responses.len();
                let (url, received, handle) = server_many(responses);
                let mut original = config(&url);
                original.path = LEGACY_DEFAULT_PATH.into();
                let error = migrate_default_secret(
                    &original,
                    "migration-token",
                    Zeroizing::new(password.into()),
                    &allow_sync,
                )
                .await
                .err()
                .unwrap();
                assert!(error.contains(expected_error), "{error}");
                handle.join().unwrap();
                let requests: Vec<_> = received.try_iter().collect();
                assert_eq!(requests.len(), count);
                assert!(requests
                    .iter()
                    .all(|request| !request.starts_with("DELETE ")));
            }
            let (url, received, handle) = server_many(vec![reply("200 OK", source)]);
            let mut original = config(&url);
            original.path = LEGACY_DEFAULT_PATH.into();
            assert!(migrate_default_secret(
                &original,
                "migration-token",
                Zeroizing::new("a wrong migration password".into()),
                &allow_sync,
            )
            .await
            .is_err());
            handle.join().unwrap();
            assert_eq!(received.try_iter().count(), 1);
        });
    }

    #[test]
    fn empty_default_secret_migrates_only_after_both_paths_and_source_absence_are_verified() {
        tauri::async_runtime::block_on(async {
            let missing = || reply("404 Not Found", "{}".into());
            let (url, received, handle) = server_many(vec![missing(), missing(), missing()]);
            let mut original = config(&url);
            original.path = LEGACY_DEFAULT_PATH.into();
            let (updated, snapshot) = migrate_default_secret(
                &original,
                "migration-token",
                Zeroizing::new("not used without an archive".into()),
                &allow_sync,
            )
            .await
            .unwrap();
            assert_eq!(updated.path, DEFAULT_PATH);
            assert!(snapshot.is_none());
            handle.join().unwrap();
            let requests: Vec<_> = received.try_iter().collect();
            assert_eq!(requests.len(), 3);
            assert!(requests[0].starts_with("GET /v1/secret/data/termato/workspace "));
            assert!(requests[1].starts_with("GET /v1/secret/data/termfaro/workspace "));
            assert!(requests[2].starts_with("GET /v1/secret/data/termato/workspace "));
            assert!(requests.iter().all(|request| request.starts_with("GET ")));

            let archive = crypto::seal_archive(
                &storage::workspace_bytes(&Workspace::default()).unwrap(),
                "vault migration password",
            )
            .unwrap();
            for (responses, expected_error) in [
                (
                    vec![missing(), reply("200 OK", read_body(&archive, 1))],
                    "新路径已有数据",
                ),
                (
                    vec![
                        missing(),
                        missing(),
                        reply("200 OK", read_body(&archive, 1)),
                    ],
                    "迁移期间已创建",
                ),
            ] {
                let count = responses.len();
                let (url, received, handle) = server_many(responses);
                original.url = url;
                let error = migrate_default_secret(
                    &original,
                    "migration-token",
                    Zeroizing::new("vault migration password".into()),
                    &allow_sync,
                )
                .await
                .err()
                .unwrap();
                assert!(error.contains(expected_error), "{error}");
                handle.join().unwrap();
                let requests: Vec<_> = received.try_iter().collect();
                assert_eq!(requests.len(), count);
                assert!(requests.iter().all(|request| request.starts_with("GET ")));
            }
        });
    }
}
