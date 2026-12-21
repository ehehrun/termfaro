use crate::{crypto, login_banner::LoginBanner, models::Host, storage, storage_files};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tauri::Emitter;

pub(crate) const MAX_RECORDS: usize = 1000;
const MAX_INFO_BYTES: usize = 4096;
// Quick-connect preserves up to 2048 UTF-16 code units; one unit may occupy three UTF-8 bytes.
const MAX_NAME_BYTES: usize = 2048 * 3;
const MAX_LOG_BYTES: usize = 8 * 1024 * 1024;
const MAX_TIMESTAMP: u64 = 8_640_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionLogStatus {
    Connecting,
    Connected,
    Closed,
    Failed,
    Interrupted,
}

impl ConnectionLogStatus {
    fn active(self) -> bool {
        matches!(self, Self::Connecting | Self::Connected)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionLog {
    pub id: String,
    pub host_id: String,
    pub name: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub credential_name: Option<String>,
    pub started_at: u64,
    pub connected_at: Option<u64>,
    pub ended_at: Option<u64>,
    pub active_duration_ms: u64,
    pub status: ConnectionLogStatus,
    pub info: String,
    pub exit_code: Option<u32>,
}

fn now_ms() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("无法读取连接记录时间：{error}"))?
        .as_millis()
        .try_into()
        .map_err(|_| "连接记录时间超过限制。".into())
}

pub(crate) fn validate_bytes(bytes: &[u8]) -> Result<Vec<ConnectionLog>, String> {
    if bytes.len() > MAX_LOG_BYTES {
        return Err("连接日志超过 8 MiB 限制。".into());
    }
    let records: Vec<ConnectionLog> =
        serde_json::from_slice(bytes).map_err(|error| format!("连接日志格式错误：{error}"))?;
    if records.len() > MAX_RECORDS {
        return Err("连接日志超过 1000 条限制。".into());
    }
    let mut ids = HashSet::new();
    for record in &records {
        if record.id.is_empty() || record.id.len() > 128 || !ids.insert(&record.id) {
            return Err("连接日志包含空、过长或重复的 id。".into());
        }
        for (value, limit) in [
            (&record.host_id, 128),
            (&record.name, MAX_NAME_BYTES),
            (&record.hostname, 253),
            (&record.username, 256),
        ] {
            if value.is_empty() || value.len() > limit {
                return Err("连接日志的主机信息为空或超过限制。".into());
            }
        }
        if record.port == 0
            || record
                .credential_name
                .as_ref()
                .is_some_and(|name| name.is_empty() || name.len() > 160)
            || record.info.len() > MAX_INFO_BYTES
            || record.started_at > MAX_TIMESTAMP
            || record.connected_at.is_some_and(|time| time > MAX_TIMESTAMP)
            || record.ended_at.is_some_and(|time| time > MAX_TIMESTAMP)
            || record.active_duration_ms > MAX_TIMESTAMP
        {
            return Err("连接日志的凭据名称、时间或欢迎信息无效。".into());
        }
        if (record.connected_at.is_none() && record.active_duration_ms != 0)
            || (record.status.active() && (record.ended_at.is_some() || record.exit_code.is_some()))
            || (record.status == ConnectionLogStatus::Connecting && record.connected_at.is_some())
            || (record.status == ConnectionLogStatus::Connected && record.connected_at.is_none())
            || (record.status == ConnectionLogStatus::Closed
                && (record.connected_at.is_none() || record.ended_at.is_none()))
            || (record.status == ConnectionLogStatus::Failed
                && (record.connected_at.is_some() || record.ended_at.is_none()))
            || (record.status == ConnectionLogStatus::Interrupted
                && (record.ended_at.is_some() || record.exit_code.is_some()))
        {
            return Err("连接日志状态与认证／结束时间不一致。".into());
        }
    }
    Ok(records)
}

pub(crate) fn read_file(directory: &Path, key: &[u8; 32]) -> Result<Vec<ConnectionLog>, String> {
    let path = directory.join(storage_files::CONNECTION_LOGS);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Err("连接日志必须是普通数据文件，不能是符号链接。".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    }
    let encrypted = storage::read_limited(&path, crypto::MAX_ARCHIVE_BYTES)?;
    validate_bytes(&crypto::open_local(&encrypted, key)?)
}

fn write_file(directory: &Path, key: &[u8; 32], records: &[ConnectionLog]) -> Result<(), String> {
    let bytes =
        zeroize::Zeroizing::new(serde_json::to_vec(records).map_err(|error| error.to_string())?);
    validate_bytes(&bytes)?;
    storage::atomic_write(
        &directory.join(storage_files::CONNECTION_LOGS),
        &crypto::seal_local(&bytes, key)?,
    )
}

fn upsert(records: &mut Vec<ConnectionLog>, record: ConnectionLog) -> Result<(), String> {
    if let Some(existing) = records.iter_mut().find(|existing| existing.id == record.id) {
        *existing = record;
        return Ok(());
    }
    if records.len() == MAX_RECORDS {
        let oldest = records
            .iter()
            .enumerate()
            .filter(|(_, record)| !record.status.active())
            .min_by_key(|(_, record)| record.started_at)
            .map(|(index, _)| index);
        let Some(oldest) = oldest else {
            if record.status.active() {
                return Err("已有 1000 条活动连接记录，无法保存新日志。".into());
            }
            return Ok(());
        };
        if !record.status.active() && record.started_at < records[oldest].started_at {
            return Ok(());
        }
        records.remove(oldest);
    }
    records.push(record);
    Ok(())
}

struct RecordState {
    record: ConnectionLog,
    connected_since: Option<Instant>,
    banner: LoginBanner,
    capture_stopped: bool,
    revision: u64,
    persisted_revision: u64,
    scope_stopped: bool,
}

impl RecordState {
    fn authenticate(&mut self, time: u64, since: Instant) -> bool {
        if self.record.status != ConnectionLogStatus::Connecting {
            return false;
        }
        self.record.connected_at = Some(time);
        self.record.status = ConnectionLogStatus::Connected;
        self.connected_since = Some(since);
        self.revision += 1;
        true
    }

    fn capture(&mut self, bytes: &[u8]) -> bool {
        let before = self.banner.text().len();
        if !self.scope_stopped
            && self.record.status == ConnectionLogStatus::Connected
            && !self.capture_stopped
        {
            self.banner.push(bytes);
        }
        let changed = before != self.banner.text().len();
        if changed {
            self.revision += 1;
        }
        changed
    }

    fn stop_capture(&mut self) -> bool {
        if self.scope_stopped || !self.record.status.active() || self.capture_stopped {
            return false;
        }
        self.capture_stopped = true;
        self.revision += 1;
        self.record.status == ConnectionLogStatus::Connected
    }

    fn finish(&mut self, code: Option<u32>, time: u64) -> bool {
        if self.scope_stopped || self.record.status == ConnectionLogStatus::Interrupted {
            return false;
        }
        if !self.record.status.active() {
            if self.record.exit_code.is_some() || code.is_none() {
                return false;
            }
            self.record.exit_code = code;
        } else {
            self.record = self.snapshot();
            self.record.status = if self.record.connected_at.is_some() {
                ConnectionLogStatus::Closed
            } else {
                ConnectionLogStatus::Failed
            };
            self.record.ended_at = Some(time);
            self.record.exit_code = code;
            self.connected_since = None;
            self.capture_stopped = true;
        }
        self.revision += 1;
        true
    }

    fn snapshot(&self) -> ConnectionLog {
        let mut record = self.record.clone();
        record.info = self.banner.text().to_owned();
        if let Some(since) = self.connected_since {
            record.active_duration_ms = since.elapsed().as_millis() as u64;
        }
        record
    }

    fn persisted(&mut self, revision: u64) -> bool {
        if self.revision == revision {
            self.persisted_revision = revision;
        }
        !self.record.status.active() && self.revision == self.persisted_revision
    }

    fn stop_scope(&mut self) -> ConnectionLog {
        let record = if self.record.status.active() {
            self.interrupt()
        } else {
            self.snapshot()
        };
        self.scope_stopped = true;
        record
    }

    fn interrupt(&mut self) -> ConnectionLog {
        let mut record = self.snapshot();
        record.status = ConnectionLogStatus::Interrupted;
        record.ended_at = None;
        record.exit_code = None;
        self.record = record.clone();
        self.connected_since = None;
        self.capture_stopped = true;
        self.revision += 1;
        record
    }
}

pub(crate) struct Recorder {
    app: tauri::AppHandle,
    directory: PathBuf,
    state: Mutex<RecordState>,
}

static RECORDERS: LazyLock<Mutex<HashMap<String, Weak<Recorder>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn recorders(directory: &Path) -> Result<Vec<Arc<Recorder>>, String> {
    let mut registry = RECORDERS.lock().map_err(|_| "连接日志注册表不可用。")?;
    let mut records = Vec::new();
    registry.retain(|_, weak| {
        if let Some(recorder) = weak.upgrade() {
            if recorder.directory == directory {
                records.push(recorder);
            }
            true
        } else {
            false
        }
    });
    Ok(records)
}

fn current_records(directory: &Path) -> Result<Vec<ConnectionLog>, String> {
    let mut records = Vec::new();
    for recorder in recorders(directory)? {
        let state = recorder.state.lock().map_err(|_| "连接日志状态不可用。")?;
        if !state.scope_stopped
            && (state.record.status.active() || state.revision != state.persisted_revision)
        {
            records.push(state.snapshot());
        }
    }
    Ok(records)
}

fn merge_current(
    records: &mut Vec<ConnectionLog>,
    current: Vec<ConnectionLog>,
) -> Result<(), String> {
    let ids: HashSet<_> = current.iter().map(|record| record.id.clone()).collect();
    for record in records.iter_mut() {
        if record.status.active() && !ids.contains(&record.id) {
            record.status = ConnectionLogStatus::Interrupted;
            record.ended_at = None;
            record.exit_code = None;
        }
    }
    for record in current {
        upsert(records, record)?;
    }
    Ok(())
}

fn write_record(
    directory: &Path,
    expected_directory: &Path,
    key: &[u8; 32],
    record: ConnectionLog,
) -> Result<(), String> {
    if directory != expected_directory {
        return Err("数据目录已切换，原会话不会写入其他目录的连接日志。".into());
    }
    let mut records = read_file(directory, key)?;
    let live_ids: HashSet<_> = current_records(directory)?
        .into_iter()
        .map(|record| record.id)
        .collect();
    for existing in &mut records {
        if existing.status.active() && !live_ids.contains(&existing.id) {
            existing.status = ConnectionLogStatus::Interrupted;
            existing.ended_at = None;
            existing.exit_code = None;
        }
    }
    upsert(&mut records, record)?;
    write_file(directory, key, &records)
}

pub(crate) fn begin(
    app: &tauri::AppHandle,
    directory: &Path,
    original: &Host,
    effective: &Host,
    credential_name: Option<String>,
    session_id: &str,
) -> Result<Arc<Recorder>, String> {
    let record = ConnectionLog {
        id: session_id.to_owned(),
        host_id: original.id.clone(),
        name: original.name.clone(),
        hostname: effective.hostname.clone(),
        port: effective.port,
        username: effective.username.clone(),
        credential_name,
        started_at: now_ms()?,
        connected_at: None,
        ended_at: None,
        active_duration_ms: 0,
        status: ConnectionLogStatus::Connecting,
        info: String::new(),
        exit_code: None,
    };
    let recorder = Arc::new(Recorder {
        app: app.clone(),
        directory: directory.to_path_buf(),
        state: Mutex::new(RecordState {
            record: record.clone(),
            connected_since: None,
            banner: LoginBanner::default(),
            capture_stopped: false,
            revision: 1,
            persisted_revision: 0,
            scope_stopped: false,
        }),
    });
    storage::with_unlocked_storage(app, |current, key| {
        write_record(current, directory, key, record)?;
        recorder
            .state
            .lock()
            .map_err(|_| "连接日志状态不可用。")?
            .persisted_revision = 1;
        RECORDERS
            .lock()
            .map_err(|_| "连接日志注册表不可用。")?
            .insert(session_id.to_owned(), Arc::downgrade(&recorder));
        Ok(())
    })?;
    changed(app)?;
    Ok(recorder)
}

impl Recorder {
    pub(crate) fn authenticated(&self) -> Result<(), String> {
        {
            let mut state = self.state.lock().map_err(|_| "连接日志状态不可用。")?;
            if state.scope_stopped || !state.authenticate(now_ms()?, Instant::now()) {
                return Ok(());
            }
        }
        changed(&self.app)
    }

    pub(crate) fn capture(&self, bytes: &[u8]) -> Result<(), String> {
        self.state
            .lock()
            .map_err(|_| "连接日志状态不可用。")?
            .capture(bytes);
        Ok(())
    }

    pub(crate) fn stop_capture(&self) -> Result<bool, String> {
        let mut state = self.state.lock().map_err(|_| "连接日志状态不可用。")?;
        Ok(state.stop_capture())
    }

    pub(crate) fn checkpoint(&self) -> Result<(), String> {
        if self
            .state
            .lock()
            .map_err(|_| "连接日志状态不可用。")?
            .scope_stopped
        {
            return Ok(());
        }
        let saved = storage::with_unlocked_storage(&self.app, |directory, key| {
            let (record, revision) = {
                let state = self.state.lock().map_err(|_| "连接日志状态不可用。")?;
                if state.scope_stopped {
                    return Ok(());
                }
                (state.snapshot(), state.revision)
            };
            write_record(directory, &self.directory, key, record)?;
            {
                let mut state = self.state.lock().map_err(|_| "连接日志状态不可用。")?;
                state.persisted(revision);
            }
            Ok(())
        });
        let notification = changed(&self.app);
        match (saved, notification) {
            (Err(error), Err(notification)) => Err(format!("{error}；{notification}")),
            (Err(error), _) | (_, Err(error)) => Err(error),
            (Ok(()), Ok(())) => Ok(()),
        }
    }

    pub(crate) fn finish(&self, code: Option<u32>) -> Result<(), String> {
        {
            let mut state = self.state.lock().map_err(|_| "连接日志状态不可用。")?;
            if !state.finish(code, now_ms()?) {
                return Ok(());
            }
        }
        self.checkpoint()
    }
}

// Called while STORAGE_LOCK still owns the old key. Stopping observation never stops SSH.
pub(crate) fn interrupt_directory(directory: &Path, key: Option<&[u8; 32]>) -> Option<String> {
    let mut app = None;
    let updates = (|| -> Result<Vec<(Arc<Recorder>, ConnectionLog, u64)>, String> {
        let mut updates = Vec::new();
        for recorder in recorders(directory)? {
            app = Some(recorder.app.clone());
            let (record, revision) = {
                let mut state = recorder.state.lock().map_err(|_| "连接日志状态不可用。")?;
                if state.scope_stopped {
                    continue;
                }
                let needs_write =
                    state.record.status.active() || state.revision != state.persisted_revision;
                let record = state.stop_scope();
                if !needs_write {
                    continue;
                }
                (record, state.revision)
            };
            updates.push((recorder, record, revision));
        }
        Ok(updates)
    })();
    let result = (|| -> Result<(), String> {
        let updates = updates?;
        if updates.is_empty() {
            return Ok(());
        }
        let key = key.ok_or("原目录未解锁，日志结束状态没有写入。")?;
        let mut records = read_file(directory, key)?;
        for (_, record, _) in &updates {
            upsert(&mut records, record.clone())?;
        }
        write_file(directory, key, &records)?;
        for (recorder, _, revision) in updates {
            recorder
                .state
                .lock()
                .map_err(|_| "连接日志状态不可用。")?
                .persisted_revision = revision;
        }
        Ok(())
    })();
    let notification = match app {
        Some(app) => changed(&app),
        None => Ok(()),
    };
    let result = match (result, notification) {
        (Err(error), Err(notification)) => Err(format!("{error}；{notification}")),
        (Err(error), _) | (_, Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    };
    result
        .err()
        .map(|error| format!("切换目录时连接日志收尾未完成：{error}；旧会话不会写入其他目录。"))
}

fn changed(app: &tauri::AppHandle) -> Result<(), String> {
    app.emit("connection-logs-changed", ())
        .map_err(|error| format!("连接日志更新通知失败：{error}"))
}

#[tauri::command]
pub async fn list_connection_logs(app: tauri::AppHandle) -> Result<Vec<ConnectionLog>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        storage::with_unlocked_storage(&app, |directory, key| {
            let mut records = read_file(directory, key)?;
            merge_current(&mut records, current_records(directory)?)?;
            records.sort_by_key(|record| std::cmp::Reverse(record.started_at));
            Ok(records)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, started_at: u64) -> ConnectionLog {
        ConnectionLog {
            id: id.into(),
            host_id: "original-host".into(),
            name: "生产 # 主机".into(),
            hostname: "example.test".into(),
            port: 22,
            username: "用户#-domain".into(),
            credential_name: Some("当时的凭据".into()),
            started_at,
            connected_at: Some(started_at + 1),
            ended_at: Some(started_at + 10),
            active_duration_ms: 9,
            status: ConnectionLogStatus::Closed,
            info: "Welcome\n欢迎信息".into(),
            exit_code: Some(0),
        }
    }

    #[test]
    fn encrypted_log_file_keeps_snapshots_verbatim_and_rejects_wrong_keys_and_tampering() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let original = vec![record("native-session", 42)];
        write_file(directory.path(), &key, &original).unwrap();
        assert_eq!(read_file(directory.path(), &key).unwrap(), original);
        let path = directory.path().join(storage_files::CONNECTION_LOGS);
        let bytes = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("当时的凭据"));
        assert!(read_file(directory.path(), &crypto::random_key()).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::write(&path, b"corrupt ciphertext").unwrap();
        assert!(read_file(directory.path(), &key).is_err());
    }

    #[test]
    fn maximum_length_quick_connect_names_keep_unicode_and_percent_encoding_in_encrypted_history() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let username = format!("{}a", "界".repeat(85));
        assert_eq!(username.len(), 256);
        let uri_username = format!("{}a", "%E7%95%8C".repeat(85));
        let names: Vec<_> = [
            format!("{username}@host.example:"),
            format!("ssh://{uri_username}@host.example:"),
        ]
        .into_iter()
        .map(|prefix| {
            let zeros = 2048 - prefix.encode_utf16().count() - 2;
            let address = format!("{prefix}{}22", "0".repeat(zeros));
            assert_eq!(address.encode_utf16().count(), 2048);
            address
        })
        .collect();
        assert!(names[0].len() > 2048);
        let records: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(index, name)| ConnectionLog {
                name: name.clone(),
                hostname: "host.example".into(),
                username: username.clone(),
                ..record(&format!("quick-{index}"), index as u64)
            })
            .collect();
        write_file(directory.path(), &key, &records).unwrap();
        assert_eq!(read_file(directory.path(), &key).unwrap(), records);
        let path = directory.path().join(storage_files::CONNECTION_LOGS);
        let original_ciphertext = fs::read(&path).unwrap();
        let mut too_long = record("not-a-supported-input", 3000);
        too_long.name = "界".repeat(2049);
        assert!(write_file(directory.path(), &key, &[too_long]).is_err());
        assert_eq!(fs::read(path).unwrap(), original_ciphertext);
        assert_eq!(read_file(directory.path(), &key).unwrap(), records);
    }

    #[test]
    fn retention_evicts_oldest_finished_record_and_never_discards_active_connections() {
        let mut records: Vec<_> = (0..MAX_RECORDS)
            .map(|index| record(&format!("session-{index}"), index as u64))
            .collect();
        records[0].status = ConnectionLogStatus::Connected;
        records[0].ended_at = None;
        records[0].exit_code = None;
        upsert(&mut records, record("new", 2000)).unwrap();
        assert_eq!(records.len(), MAX_RECORDS);
        assert!(records.iter().any(|record| record.id == "session-0"));
        assert!(!records.iter().any(|record| record.id == "session-1"));
        assert_eq!(records.last().unwrap().id, "new");
        for record in &mut records {
            record.status = ConnectionLogStatus::Connected;
            record.ended_at = None;
            record.exit_code = None;
        }
        let before = records.clone();
        let mut active = record("rejected", 3000);
        active.status = ConnectionLogStatus::Connected;
        active.ended_at = None;
        active.exit_code = None;
        assert!(upsert(&mut records, active).is_err());
        assert_eq!(records, before);
    }

    #[test]
    fn late_finalization_does_not_restore_history_already_evicted_by_retention() {
        let mut records: Vec<_> = (1..=MAX_RECORDS)
            .map(|index| record(&format!("new-{index}"), index as u64 + 100))
            .collect();
        let original = records.clone();
        upsert(&mut records, record("evicted", 1)).unwrap();
        assert_eq!(records, original);
    }

    #[test]
    fn stale_process_records_are_interrupted_without_inventing_an_end_time() {
        let mut stale = record("old-runtime", 100);
        stale.status = ConnectionLogStatus::Connected;
        stale.ended_at = None;
        stale.exit_code = None;
        let original = stale.clone();
        let mut records = vec![stale];
        merge_current(&mut records, Vec::new()).unwrap();
        assert_eq!(records[0].status, ConnectionLogStatus::Interrupted);
        assert_eq!(records[0].ended_at, None);
        assert_eq!(records[0].active_duration_ms, original.active_duration_ms);
        assert_eq!(records[0].credential_name, original.credential_name);
        assert_eq!(records[0].info, original.info);
    }

    #[test]
    fn directory_mismatch_never_reads_or_writes_the_other_store() {
        let old = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let original = vec![record("original", 10)];
        write_file(old.path(), &key, &original).unwrap();
        assert!(write_record(other.path(), old.path(), &key, record("wrong", 20)).is_err());
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
        assert_eq!(read_file(old.path(), &key).unwrap(), original);
    }

    #[test]
    fn live_snapshot_uses_monotonic_duration_and_interrupt_stops_observation() {
        let mut original = record("live", 100);
        original.status = ConnectionLogStatus::Connected;
        original.ended_at = None;
        original.exit_code = None;
        let mut state = RecordState {
            record: original,
            connected_since: Some(Instant::now() - std::time::Duration::from_secs(2)),
            banner: LoginBanner::default(),
            capture_stopped: false,
            revision: 1,
            persisted_revision: 0,
            scope_stopped: false,
        };
        state.banner.push(b"Welcome after authentication\r\n");
        let interrupted = state.interrupt();
        assert_eq!(interrupted.status, ConnectionLogStatus::Interrupted);
        assert!(interrupted.active_duration_ms >= 2000);
        assert_eq!(interrupted.ended_at, None);
        assert_eq!(interrupted.info, "Welcome after authentication\n");
        assert!(state.capture_stopped);
        assert_eq!(state.snapshot(), interrupted);
    }

    #[test]
    fn malformed_logs_fail_instead_of_becoming_an_empty_history() {
        let mut duplicate = record("id", 1);
        assert!(
            validate_bytes(&serde_json::to_vec(&vec![&duplicate, &duplicate]).unwrap()).is_err()
        );
        duplicate.info = "x".repeat(MAX_INFO_BYTES + 1);
        assert!(validate_bytes(&serde_json::to_vec(&vec![duplicate]).unwrap()).is_err());
        assert!(validate_bytes(br#"[{"id":"incomplete"}]"#).is_err());
        assert!(validate_bytes(b"not JSON").is_err());
        assert!(validate_bytes(b"[]").unwrap().is_empty());
    }

    #[test]
    fn authentication_and_first_input_bound_the_banner_without_recording_prompts_or_echo() {
        let mut entry = record("recording", 100);
        entry.status = ConnectionLogStatus::Connecting;
        entry.connected_at = None;
        entry.ended_at = None;
        entry.exit_code = None;
        entry.active_duration_ms = 0;
        let mut state = RecordState {
            record: entry,
            connected_since: None,
            banner: LoginBanner::default(),
            capture_stopped: false,
            revision: 1,
            persisted_revision: 0,
            scope_stopped: false,
        };
        state.capture(b"password: OTP Code: pre-login warning");
        assert!(state.banner.text().is_empty());
        assert_eq!(state.record.status, ConnectionLogStatus::Connecting);
        assert!(state.authenticate(101, Instant::now() - std::time::Duration::from_secs(1)));
        assert!(!state.authenticate(200, Instant::now()));
        state.capture(b"\x1b[32mWelcome after login\x1b[0m\r\n");
        assert!(state.stop_capture());
        assert!(!state.stop_capture());
        state.capture(b"user command echo\r\nsecret password or OTP\r\n");
        assert!(state.finish(Some(0), 1100));
        let finished = state.snapshot();
        assert_eq!(finished.connected_at, Some(101));
        assert_eq!(finished.ended_at, Some(1100));
        assert!(finished.active_duration_ms >= 1000);
        assert_eq!(finished.info, "Welcome after login\n");
        assert_eq!(finished.status, ConnectionLogStatus::Closed);
        assert!(!state.finish(Some(255), 9999));
        assert_eq!(state.snapshot(), finished);
    }

    #[test]
    fn pre_authentication_input_permanently_disables_banner_capture_without_disabling_login_timing()
    {
        let mut entry = record("queued-before-login", 100);
        entry.status = ConnectionLogStatus::Connecting;
        entry.connected_at = None;
        entry.ended_at = None;
        entry.exit_code = None;
        entry.active_duration_ms = 0;
        let mut state = RecordState {
            record: entry,
            connected_since: None,
            banner: LoginBanner::default(),
            capture_stopped: false,
            revision: 1,
            persisted_revision: 0,
            scope_stopped: false,
        };
        state.capture(b"Login banner before authentication");
        assert!(!state.stop_capture());
        assert!(state.capture_stopped);
        let stopped_revision = state.revision;
        assert!(!state.stop_capture());
        assert_eq!(state.revision, stopped_revision);
        assert!(state.authenticate(101, Instant::now() - std::time::Duration::from_secs(1)));
        assert!(!state.capture(b"Welcome\r\nqueued command echo\r\npassword or OTP\r\n"));
        assert_eq!(state.record.status, ConnectionLogStatus::Connected);
        assert!(state.finish(Some(0), 1100));
        let finished = state.snapshot();
        assert_eq!(finished.connected_at, Some(101));
        assert_eq!(finished.ended_at, Some(1100));
        assert!(finished.active_duration_ms >= 1000);
        assert_eq!(finished.status, ConnectionLogStatus::Closed);
        assert!(finished.info.is_empty());
    }

    #[test]
    fn a_concurrent_finish_stays_dirty_after_an_older_checkpoint_and_persists_latest_state() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let mut live = record("concurrent", 100);
        live.status = ConnectionLogStatus::Connected;
        live.ended_at = None;
        live.exit_code = None;
        let state = Arc::new(Mutex::new(RecordState {
            record: live,
            connected_since: Some(Instant::now() - std::time::Duration::from_secs(1)),
            banner: LoginBanner::default(),
            capture_stopped: false,
            revision: 1,
            persisted_revision: 0,
            scope_stopped: false,
        }));
        let (old_snapshot, old_revision) = {
            let state = state.lock().unwrap();
            (state.snapshot(), state.revision)
        };
        let ending = state.clone();
        std::thread::spawn(move || {
            let mut state = ending.lock().unwrap();
            state.capture(b"Welcome before exit");
            assert!(state.finish(Some(0), 1100));
        })
        .join()
        .unwrap();
        write_file(directory.path(), &key, &[old_snapshot]).unwrap();
        let (finished, revision) = {
            let mut state = state.lock().unwrap();
            assert!(!state.persisted(old_revision));
            assert_ne!(state.revision, state.persisted_revision);
            (state.snapshot(), state.revision)
        };
        write_file(directory.path(), &key, std::slice::from_ref(&finished)).unwrap();
        assert!(state.lock().unwrap().persisted(revision));
        assert_eq!(read_file(directory.path(), &key).unwrap(), vec![finished]);
    }

    #[test]
    fn directory_stop_preserves_a_closed_but_unwritten_result_and_stops_every_late_update() {
        let directory = tempfile::tempdir().unwrap();
        let key = crypto::random_key();
        let mut state = RecordState {
            record: record("closing-at-switch", 100),
            connected_since: None,
            banner: LoginBanner::default(),
            capture_stopped: true,
            revision: 3,
            persisted_revision: 1,
            scope_stopped: false,
        };
        let finished = state.stop_scope();
        assert_eq!(finished.status, ConnectionLogStatus::Closed);
        assert_eq!(finished.ended_at, Some(110));
        assert!(state.scope_stopped);
        assert!(!state.finish(Some(255), 9999));
        assert!(!state.capture(b"later secret command"));
        write_file(directory.path(), &key, std::slice::from_ref(&finished)).unwrap();
        assert_eq!(read_file(directory.path(), &key).unwrap(), vec![finished]);
    }
}
