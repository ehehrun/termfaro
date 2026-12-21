use crate::{
    device_keys,
    session_pin::{pin_configured, pin_directory},
    session_windows::SessionWindows,
    storage,
};
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path, sync::Mutex};
use tauri::{AppHandle, Manager, WebviewWindow};

const OPT_IN: &str = "touch-id-enabled";
const LOCK_MODE: &str = "unlock-mode";
const INVALID_SETTING: &str = "会话锁设置损坏或不可用。";
const UNAVAILABLE: &str = "当前系统或设备无法使用 Touch ID。";
static PROMPT: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SessionLockMode {
    Pin,
    Biometrics,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum StoredLockMode {
    Pin,
    Biometrics,
    #[serde(skip_serializing)]
    BiometricsOrPassword,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LockPreference {
    mode: Option<StoredLockMode>,
    biometrics_authorized: bool,
}

impl LockPreference {
    fn selected_mode(&self, pin: bool, biometrics: bool) -> Option<SessionLockMode> {
        match self.mode {
            Some(StoredLockMode::Pin) => Some(SessionLockMode::Pin),
            None if pin => Some(SessionLockMode::Pin),
            Some(StoredLockMode::Biometrics) if self.biometrics_authorized => {
                Some(SessionLockMode::Biometrics)
            }
            Some(StoredLockMode::BiometricsOrPassword)
                if self.biometrics_authorized && biometrics =>
            {
                Some(SessionLockMode::Biometrics)
            }
            _ => None,
        }
    }

    fn settings(&self, directory: &Path) -> Result<SessionLockSettings, String> {
        let pin = pin_configured(directory)?;
        let biometrics = platform::available();
        Ok(SessionLockSettings {
            mode: self.selected_mode(pin, biometrics),
            pin,
            biometrics,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionLockSettings {
    mode: Option<SessionLockMode>,
    pin: bool,
    biometrics: bool,
}

#[derive(Serialize)]
pub(crate) struct SessionUnlockMethods {
    pin: bool,
    biometrics: bool,
}

fn read_preference(directory: &Path) -> Result<LockPreference, String> {
    for path in [directory.parent().ok_or(INVALID_SETTING)?, directory] {
        match fs::symlink_metadata(path) {
            Ok(_) => device_keys::check_private_directory(path)?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(LockPreference::default())
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    let setting = directory.join(LOCK_MODE);
    match fs::symlink_metadata(&setting) {
        Ok(metadata) if metadata.is_file() => {
            let data = storage::read_limited(&setting, 1024)?;
            return serde_json::from_slice(&data).map_err(|_| INVALID_SETTING.into());
        }
        Ok(_) => Err(INVALID_SETTING.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }?;
    let biometrics_authorized = match fs::symlink_metadata(directory.join(OPT_IN)) {
        Ok(metadata) if metadata.is_file() && metadata.len() == 0 => true,
        Ok(_) => return Err(INVALID_SETTING.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => return Err(error.to_string()),
    };
    Ok(LockPreference {
        mode: None,
        biometrics_authorized,
    })
}

#[tauri::command]
pub(crate) async fn session_unlock_methods(app: AppHandle) -> Result<SessionUnlockMethods, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let directory = pin_directory(&app)?;
        let preference = read_preference(&directory)?;
        let uses_pin = matches!(preference.mode, None | Some(StoredLockMode::Pin));
        let pin = uses_pin && pin_configured(&directory)?;
        let biometrics = !uses_pin && preference.biometrics_authorized && platform::available();
        let mode = preference.selected_mode(pin, biometrics);
        Ok(SessionUnlockMethods {
            pin: mode == Some(SessionLockMode::Pin) && pin,
            biometrics: mode == Some(SessionLockMode::Biometrics) && biometrics,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn session_lock_settings(
    window: WebviewWindow,
) -> Result<SessionLockSettings, String> {
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<SessionWindows>()
            .pin_settings_owner(window.label())?;
        let directory = pin_directory(&app)?;
        read_preference(&directory)?.settings(&directory)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn set_session_lock_mode(
    window: WebviewWindow,
    mode: SessionLockMode,
    reason: String,
) -> Result<SessionLockSettings, String> {
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _prompt = PROMPT.try_lock().map_err(|_| "正在进行 Touch ID 验证。")?;
        let windows = app.state::<SessionWindows>();
        let owner = windows.pin_settings_owner(window.label())?;
        let directory = pin_directory(&app)?;
        let mut preference = read_preference(&directory)?;
        let mut settings = preference.settings(&directory)?;
        match mode {
            SessionLockMode::Pin if !settings.pin => return Err("请先设置 PIN。".into()),
            SessionLockMode::Biometrics if !settings.biometrics => {
                return Err("Touch ID 当前不可用。".into())
            }
            _ => {}
        }
        if mode == SessionLockMode::Biometrics && !preference.biometrics_authorized {
            authenticate(&reason)?;
            preference.biometrics_authorized = true;
        }
        if !owner.is_alive() {
            return Err("主窗口已关闭。".into());
        }
        windows.pin_settings_owner(window.label())?;
        device_keys::ensure_directory(&directory)?;
        preference.mode = Some(match mode {
            SessionLockMode::Pin => StoredLockMode::Pin,
            SessionLockMode::Biometrics => StoredLockMode::Biometrics,
        });
        let bytes = serde_json::to_vec(&preference).map_err(|error| error.to_string())?;
        storage::atomic_write(&directory.join(LOCK_MODE), &bytes)?;
        settings.mode = Some(mode);
        Ok(settings)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn authenticate_session_biometrics(
    window: WebviewWindow,
    reason: String,
) -> Result<(), String> {
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _prompt = PROMPT.try_lock().map_err(|_| "正在进行 Touch ID 验证。")?;
        let windows = app.state::<SessionWindows>();
        let owner = if window.label() == "main" {
            windows.pin_settings_owner(window.label())?
        } else {
            windows.check_input(window.label())?;
            windows.owner(window.label())?
        };
        // A pane keeps its chosen unlock methods until it is unlocked or closed.
        if !read_preference(&pin_directory(&app)?)?.biometrics_authorized {
            return Err("当前空间尚未启用会话 Touch ID 解锁。".into());
        }
        authenticate(&reason)?;
        if !owner.is_alive() {
            return Err("会话窗口已关闭。".into());
        }
        if window.label() == "main" {
            windows.pin_settings_owner(window.label())?;
        } else {
            windows.check_input(window.label())?;
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn authenticate(reason: &str) -> Result<(), String> {
    if reason.trim().is_empty() || reason.len() > 512 || reason.chars().any(char::is_control) {
        return Err("Touch ID 验证说明无效。".into());
    }
    platform::authenticate(reason)
}

#[cfg(target_os = "macos")]
mod platform {
    use super::UNAVAILABLE;
    use block2::RcBlock;
    use objc2::{
        msg_send,
        rc::{autoreleasepool, Retained},
        runtime::{AnyClass, AnyObject, Bool},
    };
    use objc2_foundation::NSString;
    use std::{ptr, sync::mpsc, time::Duration};

    #[link(name = "LocalAuthentication", kind = "framework")]
    unsafe extern "C" {}

    const BIOMETRIC_POLICY: isize = 1; // LAPolicyDeviceOwnerAuthenticationWithBiometrics
    const TOUCH_ID: isize = 1; // LABiometryTypeTouchID

    fn context() -> Option<Retained<AnyObject>> {
        let class = AnyClass::get(c"LAContext")?;
        // SAFETY: The selectors and Objective-C types match LAContext in the macOS SDK.
        let context: Retained<AnyObject> = unsafe { msg_send![class, new] };
        let available: Bool = unsafe {
            msg_send![&*context, canEvaluatePolicy: BIOMETRIC_POLICY, error: ptr::null_mut::<*mut AnyObject>()]
        };
        if !available.as_bool() {
            return None;
        }
        let biometry: isize = unsafe { msg_send![&*context, biometryType] };
        (biometry == TOUCH_ID).then_some(context)
    }

    pub(super) fn available() -> bool {
        autoreleasepool(|_| context().is_some())
    }

    pub(super) fn authenticate(reason: &str) -> Result<(), String> {
        autoreleasepool(|_| {
            let context = context().ok_or(UNAVAILABLE)?;
            let reason = NSString::from_str(reason);
            let empty = NSString::from_str("");
            let (sender, receiver) = mpsc::channel();
            // LAContext copies the block before returning. The callback captures only a thread-safe sender.
            let reply = RcBlock::new(move |success: Bool, _error: *mut AnyObject| {
                let _ = sender.send(success.as_bool());
            });
            unsafe {
                let _: () = msg_send![&*context, setLocalizedFallbackTitle: &*empty];
                let _: () =
                    msg_send![&*context, setTouchIDAuthenticationAllowableReuseDuration: 0.0_f64];
                let _: () = msg_send![&*context, evaluatePolicy: BIOMETRIC_POLICY, localizedReason: &*reason, reply: &*reply];
            }
            let result = receiver.recv_timeout(Duration::from_secs(60));
            let _: () = unsafe { msg_send![&*context, invalidate] };
            match result {
                Ok(true) => Ok(()),
                Ok(false) => Err("Touch ID 验证未通过或已取消。".into()),
                Err(_) => Err("Touch ID 验证超时。".into()),
            }
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub(super) fn available() -> bool {
        false
    }

    pub(super) fn authenticate(_: &str) -> Result<(), String> {
        Err(super::UNAVAILABLE.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlock_mode_preserves_legacy_touch_id_consent_and_is_scoped_to_the_space() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first").join("session-lock");
        let second = root.path().join("second").join("session-lock");
        assert!(!read_preference(&first).unwrap().biometrics_authorized);
        device_keys::ensure_directory(&first).unwrap();
        storage::atomic_write(&first.join(OPT_IN), &[]).unwrap();
        let legacy = read_preference(&first).unwrap();
        assert!(legacy.mode.is_none());
        assert!(legacy.biometrics_authorized);
        assert_eq!(legacy.selected_mode(true, true), Some(SessionLockMode::Pin));
        assert_eq!(legacy.selected_mode(false, true), None);
        assert!(!read_preference(&second).unwrap().biometrics_authorized);
        storage::atomic_write(&first.join(OPT_IN), b"invalid").unwrap();
        assert!(read_preference(&first).is_err());
        storage::atomic_write(
            &first.join(LOCK_MODE),
            br#"{"mode":"biometricsOrPassword","biometricsAuthorized":true}"#,
        )
        .unwrap();
        let combined = read_preference(&first).unwrap();
        assert_eq!(
            combined.selected_mode(true, true),
            Some(SessionLockMode::Biometrics)
        );
        assert_eq!(combined.selected_mode(true, false), None);
        storage::atomic_write(
            &first.join(LOCK_MODE),
            br#"{"mode":"biometricsOrPassword","biometricsAuthorized":false}"#,
        )
        .unwrap();
        let combined = read_preference(&first).unwrap();
        assert_eq!(combined.selected_mode(true, true), None);
        assert!(serde_json::from_str::<SessionLockMode>(r#""biometricsOrPassword""#).is_err());
        assert!(read_preference(&second).unwrap().mode.is_none());
    }
}
