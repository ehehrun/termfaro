use crate::{device_keys, session_windows::SessionWindows, storage};
use argon2::{Algorithm, Argon2, Params, Version};
use p256::elliptic_curve::subtle::ConstantTimeEq;
use rand::{rngs::OsRng, RngCore};
use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, WebviewWindow};
use zeroize::Zeroizing;

const PIN_FILE: &str = "pin-verifier";
const FORMAT_VERSION: u8 = 1;
const HASH_OFFSET: usize = 1 + 16;
const HASH_BYTES: usize = 32;
const RECORD_BYTES: usize = HASH_OFFSET + HASH_BYTES;
const INVALID_RECORD: &str = "会话 PIN 数据损坏或不可用。";

#[derive(Default)]
struct Attempts {
    delay: Duration,
    retry_at: Option<Instant>,
}

impl Attempts {
    fn authenticate(&mut self, verify: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        if self.retry_at.is_some_and(|time| time > Instant::now()) {
            return Err("会话解锁尝试次数过多，请稍后再试。".into());
        }
        let result = verify();
        if result.is_ok() {
            *self = Self::default();
        } else {
            self.delay = (self.delay * 2).clamp(Duration::from_secs(1), Duration::from_secs(30));
            self.retry_at = Some(Instant::now() + self.delay);
        }
        result
    }
}

static ATTEMPTS: Mutex<Attempts> = Mutex::new(Attempts {
    delay: Duration::ZERO,
    retry_at: None,
});

fn validate_pin(pin: &str) -> Result<(), String> {
    if (4..=6).contains(&pin.len()) && pin.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        Ok(())
    } else {
        Err("会话 PIN 必须是 4–6 位数字或英文字母，区分大小写。".into())
    }
}

fn hash_pin(pin: &str, salt: &[u8]) -> Result<Zeroizing<[u8; HASH_BYTES]>, String> {
    let params = Params::new(65_536, 3, 1, Some(HASH_BYTES)).map_err(|error| error.to_string())?;
    let mut output = Zeroizing::new([0; HASH_BYTES]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pin.as_bytes(), salt, output.as_mut())
        .map_err(|error| format!("无法校验会话 PIN：{error}"))?;
    Ok(output)
}

fn read_verifier(directory: &Path) -> Result<Option<[u8; RECORD_BYTES]>, String> {
    let security = directory.parent().ok_or(INVALID_RECORD)?;
    for directory in [security, directory] {
        match fs::symlink_metadata(directory) {
            Ok(_) => device_keys::check_private_directory(directory)?,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        }
    }
    let path = directory.join(PIN_FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(INVALID_RECORD.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let mut file = options.open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() != RECORD_BYTES as u64 {
        return Err(INVALID_RECORD.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.nlink() != 1
        {
            return Err(INVALID_RECORD.into());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(INVALID_RECORD.into()); // FILE_ATTRIBUTE_REPARSE_POINT
        }
    }
    let mut record = [0; RECORD_BYTES];
    file.read_exact(&mut record)
        .map_err(|error| error.to_string())?;
    if record[0] != FORMAT_VERSION || file.read(&mut [0]).map_err(|error| error.to_string())? != 0 {
        return Err(INVALID_RECORD.into());
    }
    Ok(Some(record))
}

fn new_verifier(pin: &str) -> Result<[u8; RECORD_BYTES], String> {
    let mut record = [0; RECORD_BYTES];
    record[0] = FORMAT_VERSION;
    OsRng.fill_bytes(&mut record[1..HASH_OFFSET]);
    let hash = hash_pin(pin, &record[1..HASH_OFFSET])?;
    record[HASH_OFFSET..].copy_from_slice(hash.as_ref());
    Ok(record)
}

fn verify_pin(
    pin: &str,
    record: &[u8; RECORD_BYTES],
    attempts: &mut Attempts,
) -> Result<(), String> {
    validate_pin(pin)?;
    attempts.authenticate(|| {
        let hash = hash_pin(pin, &record[1..HASH_OFFSET])?;
        if bool::from(hash.as_ref().ct_eq(&record[HASH_OFFSET..])) {
            Ok(())
        } else {
            Err("会话 PIN 不正确。".into())
        }
    })
}

pub(crate) fn pin_directory(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(data) = crate::profiles::storage_directory(app)? {
        storage::with_unlocked_storage(app, |_, _| Ok(()))?;
        return Ok(data.parent().ok_or(INVALID_RECORD)?.join("session-lock"));
    }
    Ok(device_keys::directory(app)?.with_file_name("session-lock"))
}

pub(crate) fn pin_configured(directory: &Path) -> Result<bool, String> {
    let _attempts = ATTEMPTS.lock().map_err(|error| error.to_string())?;
    Ok(read_verifier(directory)?.is_some())
}

#[tauri::command]
pub(crate) async fn save_session_pin(
    app: AppHandle,
    window: WebviewWindow,
    pin: String,
    current_pin: Option<String>,
) -> Result<(), String> {
    let pin = Zeroizing::new(pin);
    let current_pin = current_pin.map(Zeroizing::new);
    let label = window.label().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let windows = app.state::<SessionWindows>();
        let owner = windows.pin_settings_owner(&label)?;
        validate_pin(&pin)?;
        let directory = pin_directory(&app)?;
        let mut attempts = ATTEMPTS.lock().map_err(|error| error.to_string())?;
        match (read_verifier(&directory)?, current_pin) {
            (Some(record), Some(current)) => verify_pin(&current, &record, &mut attempts)?,
            (Some(_), None) => return Err("请输入当前会话 PIN。".into()),
            (None, Some(_)) => return Err("会话 PIN 尚未设置。".into()),
            (None, None) => {}
        }
        let record = new_verifier(&pin)?;
        device_keys::ensure_directory(&directory)?;
        if !owner.is_alive() {
            return Err("主窗口已关闭。".into());
        }
        windows.pin_settings_owner(&label)?;
        storage::atomic_write(&directory.join(PIN_FILE), &record)?;
        *attempts = Attempts::default();
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn verify_session_pin(app: AppHandle, pin: String) -> Result<(), String> {
    let pin = Zeroizing::new(pin);
    tauri::async_runtime::spawn_blocking(move || {
        let directory = pin_directory(&app)?;
        let mut attempts = ATTEMPTS.lock().map_err(|error| error.to_string())?;
        let record = read_verifier(&directory)?.ok_or("会话 PIN 尚未设置。")?;
        verify_pin(&pin, &record, &mut attempts)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_preserves_leading_zeroes_and_throttles_wrong_attempts() {
        for invalid in ["123", "1234567", "１２３４", "1234 ", "A@b1", "Abé1"] {
            assert!(validate_pin(invalid).is_err());
        }
        let record = new_verifier("001234").unwrap();
        let mut attempts = Attempts::default();
        assert!(verify_pin("1234", &record, &mut attempts).is_err());
        assert!(verify_pin("001234", &record, &mut attempts).is_err());
        attempts.retry_at = None;
        verify_pin("001234", &record, &mut attempts).unwrap();
        assert_eq!(attempts.delay, Duration::ZERO);
    }

    #[test]
    fn alphanumeric_pin_is_case_sensitive() {
        let record = new_verifier("0aBc9").unwrap();
        let mut attempts = Attempts::default();
        assert_eq!(
            verify_pin("0Abc9", &record, &mut attempts),
            Err("会话 PIN 不正确。".into())
        );
        assert!(verify_pin("0aBc9", &record, &mut attempts).is_err());
        attempts.retry_at = None;
        verify_pin("0aBc9", &record, &mut attempts).unwrap();
    }

    #[test]
    fn missing_verifier_leaves_storage_absent_but_corrupt_record_fails_closed() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join("security/session-lock");
        assert!(read_verifier(&directory).unwrap().is_none());
        assert!(!directory.exists());
        device_keys::ensure_directory(&directory).unwrap();
        let path = directory.join(PIN_FILE);
        storage::atomic_write(&path, b"damaged").unwrap();
        assert!(read_verifier(&directory).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"damaged");
    }
}
