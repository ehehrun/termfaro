use crate::{
    serial::SerialSessions,
    telnet::TelnetSessions,
    terminal::{Sessions, TerminalEvent},
    terminal_events::{TerminalEvents, WindowOwner},
    vnc::{FrameSize, VncSessions, VncTransfer},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};
use tauri::{
    ipc::{Channel, Response},
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

const MAX_PAYLOAD: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferProtocol {
    Telnet,
    Vnc,
}

enum TransferEvents {
    Terminal(TerminalEvents),
    Telnet(TerminalEvents),
    Vnc(VncTransfer),
}

impl TransferEvents {
    fn owner_alive(&self) -> Result<bool, String> {
        match self {
            Self::Terminal(events) | Self::Telnet(events) => events.owner_alive(),
            Self::Vnc(transfer) => transfer.owner_alive(),
        }
    }

    fn cancel(&self, ticket: &str) -> Result<(), String> {
        match self {
            Self::Terminal(events) | Self::Telnet(events) => events.cancel(ticket),
            Self::Vnc(transfer) => transfer.cancel(ticket),
        }
    }

    fn validate_payload(&self, payload: &Value) -> Result<(), String> {
        let kind = payload
            .pointer("/session/request/kind")
            .and_then(Value::as_str);
        let valid = match self {
            Self::Vnc(_) => kind == Some("vnc") && payload.get("terminal").is_none(),
            Self::Telnet(_) => {
                kind == Some("telnet") && payload.get("terminal").is_some_and(Value::is_object)
            }
            Self::Terminal(_) => {
                matches!(kind, Some("ssh" | "local" | "serial"))
                    && payload.get("terminal").is_some_and(Value::is_object)
            }
        };
        if !valid {
            return Err("会话类型与窗口快照不匹配。".into());
        }
        Ok(())
    }
}

enum ClaimedChannel {
    Terminal(Channel<TerminalEvent>),
    Vnc,
}

struct Transfer {
    id: String,
    serial: bool,
    source: String,
    events: TransferEvents,
    target: Option<WindowOwner>,
    payload: Option<Value>,
    channel: Option<ClaimedChannel>,
    return_announced: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MainPresentation {
    Hidden,
    Showing,
    Shown,
}

struct StateData {
    owners: HashMap<String, WindowOwner>,
    transfers: HashMap<String, Transfer>,
    local_windows: HashMap<String, Value>,
    open_settings: bool,
    main_ready: bool,
    main_presentation: MainPresentation,
}

impl StateData {
    fn take_return_announcements(
        &mut self,
        access_blocked: bool,
        only_ticket: Option<&str>,
    ) -> Vec<String> {
        if !self.main_ready || self.main_presentation != MainPresentation::Shown || access_blocked {
            return Vec::new();
        }
        self.transfers
            .iter_mut()
            .filter_map(|(ticket, transfer)| {
                if only_ticket.is_some_and(|only| only != ticket.as_str())
                    || transfer.return_announced
                    || transfer.payload.is_none()
                    || transfer
                        .target
                        .as_ref()
                        .is_none_or(|target| target.label != "main" || !target.is_alive())
                {
                    return None;
                }
                transfer.return_announced = true;
                Some(ticket.clone())
            })
            .collect()
    }
}

#[derive(Clone)]
pub(crate) struct SessionWindows(Arc<Mutex<StateData>>, Arc<AtomicBool>);

impl Default for SessionWindows {
    fn default() -> Self {
        let main = WindowOwner::new("main".into());
        Self(
            Arc::new(Mutex::new(StateData {
                owners: HashMap::from([("main".into(), main)]),
                transfers: HashMap::new(),
                local_windows: HashMap::new(),
                open_settings: false,
                main_ready: false,
                main_presentation: MainPresentation::Hidden,
            })),
            Arc::new(AtomicBool::new(true)),
        )
    }
}

impl SessionWindows {
    fn present_main(
        &self,
        label: &str,
        show: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        if label != "main" {
            return Err("仅主窗口可以确认首次显示。".into());
        }
        let owner = {
            let mut state = self.0.lock().map_err(|error| error.to_string())?;
            let owner = state
                .owners
                .get("main")
                .filter(|owner| owner.is_alive())
                .cloned()
                .ok_or("主窗口已关闭。")?;
            match state.main_presentation {
                MainPresentation::Shown => return Ok(false),
                MainPresentation::Showing => return Err("主窗口正在显示，请稍后再试。".into()),
                MainPresentation::Hidden => state.main_presentation = MainPresentation::Showing,
            }
            owner
        };
        let result = show();
        let mut state = self.0.lock().map_err(|error| error.to_string())?;
        if !owner.is_alive() {
            return Err("主窗口已关闭。".into());
        }
        state.main_presentation = if result.is_ok() {
            MainPresentation::Shown
        } else {
            MainPresentation::Hidden
        };
        result?;
        Ok(true)
    }

    pub(crate) fn main_is_ready(&self) -> Result<bool, String> {
        self.0
            .lock()
            .map(|state| state.main_ready)
            .map_err(|error| error.to_string())
    }

    pub fn owner(&self, label: &str) -> Result<WindowOwner, String> {
        self.0
            .lock()
            .map_err(|error| error.to_string())?
            .owners
            .get(label)
            .filter(|owner| owner.is_alive())
            .cloned()
            .ok_or_else(|| "会话窗口已关闭。".into())
    }

    pub fn check_input(&self, label: &str) -> Result<(), String> {
        if label.starts_with("session-") && self.1.load(Ordering::Acquire) {
            return Err("请先在主窗口解锁应用。".into());
        }
        Ok(())
    }

    pub(crate) fn check_transfer_access(&self) -> Result<(), String> {
        if self.1.load(Ordering::Acquire) {
            return Err("请先解锁应用。".into());
        }
        Ok(())
    }

    pub(crate) fn pin_settings_owner(&self, label: &str) -> Result<WindowOwner, String> {
        if label != "main" {
            return Err("请在主窗口设置会话 PIN。".into());
        }
        if self.1.load(Ordering::Acquire) {
            return Err("请先在主窗口解锁应用。".into());
        }
        self.owner(label)
    }

    pub fn destroyed(&self, app: &AppHandle, label: &str) -> Result<(), String> {
        let tickets = {
            let mut state = self.0.lock().map_err(|error| error.to_string())?;
            if let Some(owner) = state.owners.remove(label) {
                owner.close();
            }
            state.local_windows.remove(label);
            if label == "main" {
                state.main_ready = false;
                state.main_presentation = MainPresentation::Hidden;
                state.open_settings = false;
            }
            state
                .transfers
                .iter()
                .filter_map(|(ticket, transfer)| {
                    (transfer.source == label
                        || transfer
                            .target
                            .as_ref()
                            .is_some_and(|target| target.label == label))
                    .then_some(ticket.clone())
                })
                .collect::<Vec<_>>()
        };
        let mut errors = Vec::new();
        for ticket in tickets {
            if let Err(error) = cancel_transfer(
                app,
                self,
                &ticket,
                None,
                Some("会话移动的窗口已关闭。".into()),
            ) {
                errors.push(error);
            }
        }
        if let Err(error) = app.state::<Sessions>().close_window(label) {
            errors.push(error);
        }
        if let Err(error) = app.state::<SerialSessions>().close_window(label) {
            errors.push(error);
        }
        if let Err(error) = app.state::<TelnetSessions>().close_window(label) {
            errors.push(error);
        }
        if let Err(error) = app.state::<VncSessions>().close_all_for_window(label) {
            errors.push(error);
        }
        if label == "main" {
            if let Err(error) = app.state::<crate::health_scan::HealthScans>().close_all() {
                errors.push(error);
            }
            if let Err(error) =
                tauri::async_runtime::block_on(app.state::<crate::files::Files>().close_all())
            {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

pub(crate) fn show_main_window(app: &AppHandle, settings: bool) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        let (pending, presented) = {
            let windows = app.state::<SessionWindows>();
            let mut state = windows.0.lock().map_err(|error| error.to_string())?;
            let pending = settings && !state.main_ready;
            if pending {
                state.open_settings = true;
            }
            (pending, state.main_presentation == MainPresentation::Shown)
        };
        if presented {
            window
                .show()
                .and_then(|()| window.set_focus())
                .map_err(|error| error.to_string())?;
        }
        if settings && !pending {
            app.emit_to(
                tauri::EventTarget::webview_window("main"),
                "open-settings",
                (),
            )
            .map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .ok_or("主窗口配置不存在。")?;
    let windows = app.state::<SessionWindows>();
    let previously_blocked = {
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        if state.owners.contains_key("main") {
            return Err("主窗口正在关闭或创建，请稍后再试。".into());
        }
        state
            .owners
            .insert("main".into(), WindowOwner::new("main".into()));
        state.open_settings = settings;
        state.main_presentation = MainPresentation::Hidden;
        windows.1.swap(true, Ordering::AcqRel)
    };
    let created = WebviewWindowBuilder::from_config(app, config)
        .and_then(|builder| builder.visible(false).build());
    match created {
        Ok(_) => Ok(()),
        Err(error) => {
            let mut state = windows.0.lock().map_err(|error| error.to_string())?;
            if let Some(owner) = state.owners.remove("main") {
                owner.close();
            }
            state.open_settings = false;
            windows.1.store(previously_blocked, Ordering::Release);
            Err(error.to_string())
        }
    }
}

#[tauri::command]
pub fn present_main_window(
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
) -> Result<(), String> {
    let first = windows.present_main(window.label(), || {
        window.show().map_err(|error| error.to_string())
    })?;
    let focus = if first {
        window.set_focus().map_err(|error| error.to_string())
    } else {
        Ok(())
    };
    let returns = announce_pending_returns(window.app_handle(), &windows, None);
    focus.and(returns)
}

#[tauri::command]
pub fn main_window_ready(
    app: AppHandle,
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("仅主窗口可以确认应用入口。".into());
    }
    let settings = {
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        state.main_ready = true;
        std::mem::take(&mut state.open_settings)
    };
    if settings {
        app.emit_to(
            tauri::EventTarget::webview_window("main"),
            "open-settings",
            (),
        )
        .map_err(|error| error.to_string())?;
    }
    announce_pending_returns(&app, &windows, None)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferNotice<'a> {
    transfer_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn announce_pending_returns(
    app: &AppHandle,
    windows: &SessionWindows,
    only_ticket: Option<&str>,
) -> Result<(), String> {
    let tickets = {
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        state.take_return_announcements(windows.1.load(Ordering::Acquire), only_ticket)
    };
    let mut errors = Vec::new();
    for ticket in tickets {
        if let Err(error) = app.emit_to(
            tauri::EventTarget::webview_window("main"),
            "session-window-return-ready",
            TransferNotice {
                transfer_id: &ticket,
                error: None,
            },
        ) {
            let message = format!("主窗口无法接收会话：{error}");
            if let Err(cleanup) =
                cancel_transfer(app, windows, &ticket, None, Some(message.clone()))
            {
                errors.push(cleanup);
            }
            errors.push(message);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

fn cancel_transfer(
    app: &AppHandle,
    windows: &SessionWindows,
    ticket: &str,
    actor: Option<&str>,
    error: Option<String>,
) -> Result<(), String> {
    let transfer = {
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        let Some(transfer) = state.transfers.get(ticket) else {
            return Ok(());
        };
        if actor.is_some_and(|label| {
            label != transfer.source
                && transfer
                    .target
                    .as_ref()
                    .is_none_or(|target| target.label != label)
        }) {
            return Err("此窗口不能取消该会话移动。".into());
        }
        state.transfers.remove(ticket).unwrap()
    };
    let mut errors = Vec::new();
    if let Err(error) = transfer.events.cancel(ticket) {
        errors.push(error);
    }
    if let Err(error) = app.emit_to(
        tauri::EventTarget::webview_window(&transfer.source),
        "session-window-transfer-cancelled",
        TransferNotice {
            transfer_id: ticket,
            error: error.clone(),
        },
    ) {
        errors.push(error.to_string());
    }
    if let Some(target) = transfer.target {
        if target.label == "main" {
            if let Err(error) = app.emit_to(
                tauri::EventTarget::webview_window("main"),
                "session-window-transfer-cancelled",
                TransferNotice {
                    transfer_id: ticket,
                    error,
                },
            ) {
                errors.push(error.to_string());
            }
        } else {
            target.close();
            windows
                .0
                .lock()
                .map_err(|error| error.to_string())?
                .owners
                .remove(&target.label);
            if let Some(window) = app.get_webview_window(&target.label) {
                if let Err(error) = window.destroy() {
                    errors.push(error.to_string());
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

#[tauri::command]
pub async fn prepare_session_transfer(
    app: AppHandle,
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    id: String,
    serial: bool,
    protocol: Option<TransferProtocol>,
) -> Result<String, String> {
    if serial && protocol.is_some() {
        return Err("会话传输类型无效。".into());
    }
    {
        let state = windows.0.lock().map_err(|error| error.to_string())?;
        if windows.1.load(Ordering::Acquire) {
            return Err("请先解锁应用。".into());
        }
        if state.transfers.len() >= 16 {
            return Err("正在移动的会话过多。".into());
        }
    }
    let source = window.label().to_owned();
    windows.owner(&source)?;
    let ticket = uuid::Uuid::new_v4().to_string();
    let prepared_ticket = ticket.clone();
    let prepared_source = source.clone();
    let prepared_id = id.clone();
    let native = app.clone();
    let events = tauri::async_runtime::spawn_blocking(move || {
        let events = match protocol {
            Some(TransferProtocol::Telnet) => {
                TransferEvents::Telnet(native.state::<TelnetSessions>().prepare_transfer(
                    &prepared_id,
                    &prepared_source,
                    &prepared_ticket,
                )?)
            }
            Some(TransferProtocol::Vnc) => {
                TransferEvents::Vnc(native.state::<VncSessions>().prepare_transfer(
                    &prepared_id,
                    &prepared_source,
                    &prepared_ticket,
                )?)
            }
            None if serial => {
                TransferEvents::Terminal(native.state::<SerialSessions>().prepare_transfer(
                    &prepared_id,
                    &prepared_source,
                    &prepared_ticket,
                )?)
            }
            None => TransferEvents::Terminal(native.state::<Sessions>().prepare_transfer(
                &prepared_id,
                &prepared_source,
                &prepared_ticket,
            )?),
        };
        Ok::<_, String>(events)
    })
    .await
    .map_err(|error| error.to_string())??;
    {
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        if windows.1.load(Ordering::Acquire)
            || !events.owner_alive()?
            || state.transfers.len() >= 16
        {
            events.cancel(&ticket)?;
            return Err("应用状态已改变，会话仍保留在原窗口。".into());
        }
        state.transfers.insert(
            ticket.clone(),
            Transfer {
                id,
                serial,
                source,
                events,
                target: None,
                payload: None,
                channel: None,
                return_announced: false,
            },
        );
    }
    let deadline_ticket = ticket.clone();
    let deadline_windows = windows.inner().clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let pending = deadline_windows
            .0
            .lock()
            .map(|state| state.transfers.contains_key(&deadline_ticket));
        match pending {
            Ok(true) => {
                if let Err(error) = cancel_transfer(
                    &app,
                    &deadline_windows,
                    &deadline_ticket,
                    None,
                    Some("会话移动超时，会话保留在原窗口。".into()),
                ) {
                    eprintln!("Termfaro session window timeout: {error}");
                }
            }
            Ok(false) => {}
            Err(error) => eprintln!("Termfaro session window timeout state: {error}"),
        }
    });
    Ok(ticket)
}

fn build_session_window(
    app: &AppHandle,
    window: &WebviewWindow,
    label: &str,
    title: &str,
) -> tauri::Result<WebviewWindow> {
    let loaded_url = Arc::new(OnceLock::new());
    let reload_url = loaded_url.clone();
    let reload_app = app.clone();
    let reload_label = label.to_owned();
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title(title)
        .inner_size(1100.0, 720.0)
        .min_inner_size(640.0, 400.0)
        .visible(false)
        .on_page_load(move |_, page| {
            if page.url().scheme() != "about" {
                let _ = loaded_url.set(page.url().clone());
            }
        })
        .on_navigation(move |url| {
            let Some(initial) = reload_url.get() else {
                return true;
            };
            if url == initial {
                if let Err(error) = reload_app.emit_to(
                    tauri::EventTarget::webview_window(&reload_label),
                    "session-window-reload-requested",
                    (),
                ) {
                    eprintln!("Termfaro session window reload: {error}");
                }
            }
            false
        });
    let geometry = if window.label().starts_with("session-") {
        window
            .scale_factor()
            .ok()
            .zip(window.outer_position().ok())
            .zip(window.inner_size().ok())
    } else {
        None
    };
    let builder = if let Some(((scale, position), size)) = geometry {
        let position = position.to_logical::<f64>(scale);
        let size = size.to_logical::<f64>(scale);
        builder
            .position(position.x, position.y)
            .inner_size(size.width, size.height)
    } else {
        builder.center()
    };
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(14.0, 22.0));
    builder.build()
}

#[tauri::command]
pub async fn open_session_window(
    app: AppHandle,
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    transfer_id: String,
    payload: Value,
) -> Result<String, String> {
    let title = checked_payload_title(&payload)?.to_owned();
    let label = format!("session-{}", uuid::Uuid::new_v4());
    {
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        if windows.1.load(Ordering::Acquire) {
            return Err("请先解锁应用。".into());
        }
        let transfer = state
            .transfers
            .get_mut(&transfer_id)
            .ok_or("会话移动请求已结束。")?;
        if transfer.source != window.label() {
            return Err("只有原窗口可以创建此会话窗口。".into());
        }
        if transfer.target.is_some() {
            return Err("此会话的独立窗口已经创建。".into());
        }
        transfer.events.validate_payload(&payload)?;
        let owner = WindowOwner::new(label.clone());
        transfer.target = Some(owner.clone());
        transfer.payload = Some(payload);
        state.owners.insert(label.clone(), owner);
    }
    let created = build_session_window(&app, &window, &label, &title);
    if let Err(error) = created {
        if let Some(owner) = windows
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .owners
            .remove(&label)
        {
            owner.close();
        }
        let message = format!("无法创建独立窗口：{error}");
        return match cancel_transfer(
            &app,
            &windows,
            &transfer_id,
            Some(window.label()),
            Some(message.clone()),
        ) {
            Ok(()) => Err(message),
            Err(cleanup) => Err(format!("{message}；{cleanup}")),
        };
    }
    if let Err(error) = windows.owner(&label) {
        if let Some(window) = app.get_webview_window(&label) {
            window
                .destroy()
                .map_err(|cleanup| format!("{error}；无法关闭过期窗口：{cleanup}"))?;
        }
        return Err(error);
    }
    Ok(label)
}

fn checked_payload_title(payload: &Value) -> Result<&str, String> {
    let title = payload
        .pointer("/session/title")
        .and_then(Value::as_str)
        .ok_or("会话窗口快照缺少名称。")?;
    if title.len() > 1024 || title.contains('\0') {
        return Err("会话窗口名称无效。".into());
    }
    if serde_json::to_vec(payload)
        .map_err(|error| error.to_string())?
        .len()
        > MAX_PAYLOAD
    {
        return Err("会话窗口快照不能超过 8 MiB。".into());
    }
    Ok(title)
}

fn check_local_window_payload(payload: &Value) -> Result<(), String> {
    checked_payload_title(payload)?;
    if payload.pointer("/session/request") != Some(&serde_json::json!({"kind": "local"}))
        || payload.get("terminal").is_some()
        || payload.pointer("/session/status").and_then(Value::as_str) != Some("starting")
    {
        return Err("新建本地终端只能启动默认本地 Shell。".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn open_local_terminal_window(
    app: AppHandle,
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    request_id: String,
    mut payload: Value,
) -> Result<String, String> {
    if window.label() != "main" {
        return Err("请从主窗口新建本地终端。".into());
    }
    check_local_window_payload(&payload)?;
    windows.check_transfer_access()?;
    let storage_app = app.clone();
    let directory = tauri::async_runtime::spawn_blocking(move || {
        crate::storage::with_unlocked_storage(&storage_app, |directory, _| {
            Ok(directory.to_path_buf())
        })
    })
    .await
    .map_err(|error| error.to_string())??;
    let directory = serde_json::to_value(directory).map_err(|error| error.to_string())?;
    payload["sourceDirectory"] = directory.clone();
    payload["session"]["expectedDirectory"] = directory;
    let title = checked_payload_title(&payload)?.to_owned();
    let label = format!("session-{request_id}");
    {
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        windows.check_transfer_access()?;
        if !state.main_ready {
            return Err("主窗口尚未就绪。".into());
        }
        if state.owners.get(&label).is_some_and(WindowOwner::is_alive) {
            return Ok(label);
        }
        app.state::<crate::dock_menu::Requests>()
            .consume(&request_id)?;
        if state.local_windows.len() >= 16 {
            return Err("正在创建的终端窗口过多，请稍后重试。".into());
        }
        let owner = WindowOwner::new(label.clone());
        state.owners.insert(label.clone(), owner);
        state.local_windows.insert(label.clone(), payload);
    }
    if let Err(error) = build_session_window(&app, &window, &label, &title) {
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        state.local_windows.remove(&label);
        if let Some(owner) = state.owners.remove(&label) {
            owner.close();
        }
        return Err(format!("无法创建独立窗口：{error}"));
    }
    if let Err(error) = windows.owner(&label) {
        if let Some(window) = app.get_webview_window(&label) {
            window
                .destroy()
                .map_err(|cleanup| format!("{error}；{cleanup}"))?;
        }
        return Err(error);
    }
    Ok(label)
}

#[tauri::command]
pub async fn return_session_window(
    app: AppHandle,
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    transfer_id: String,
    payload: Value,
) -> Result<(), String> {
    let source = window.label().to_owned();
    if !source.starts_with("session-") {
        return Err("仅独立会话窗口可以移回主窗口。".into());
    }
    checked_payload_title(&payload)?;
    let windows = windows.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        {
            let state = windows.0.lock().map_err(|error| error.to_string())?;
            if windows.1.load(Ordering::Acquire) {
                return Err("请先在主窗口解锁应用。".into());
            }
            let transfer = state
                .transfers
                .get(&transfer_id)
                .ok_or("会话移动请求已结束。")?;
            if transfer.source != source || transfer.target.is_some() {
                return Err("此窗口不能移回该会话。".into());
            }
        }
        if app.get_webview_window("main").is_none() {
            show_main_window(&app, false)?;
        }
        {
            let mut state = windows.0.lock().map_err(|error| error.to_string())?;
            let target = state
                .owners
                .get("main")
                .filter(|owner| owner.is_alive())
                .ok_or("主窗口已关闭。")?
                .clone();
            let transfer = state
                .transfers
                .get_mut(&transfer_id)
                .ok_or("会话移动请求已结束。")?;
            if transfer.source != source
                || transfer.target.is_some()
                || !transfer.events.owner_alive()?
            {
                return Err("此窗口不能移回该会话。".into());
            }
            transfer.events.validate_payload(&payload)?;
            transfer.target = Some(target);
            transfer.payload = Some(payload);
        }
        announce_pending_returns(&app, &windows, Some(&transfer_id))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimedSession {
    payload: Value,
    id: String,
    serial: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame_size: Option<FrameSize>,
    transfer_id: String,
    access_blocked: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum ClaimedWindow {
    Transfer(ClaimedSession),
    Local {
        payload: Value,
        start: &'static str,
        #[serde(rename = "accessBlocked")]
        access_blocked: bool,
    },
}

#[tauri::command]
pub fn claim_session_window(
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    transfer_id: Option<String>,
    on_event: Channel<TerminalEvent>,
    on_vnc_event: Channel<Response>,
) -> Result<ClaimedWindow, String> {
    let mut state = windows.0.lock().map_err(|error| error.to_string())?;
    let access_blocked = windows.1.load(Ordering::Acquire);
    if window.label() == "main" {
        if !state.main_ready || access_blocked {
            return Err("请先在主窗口解锁应用。".into());
        }
        if transfer_id.is_none() {
            return Err("主窗口缺少会话移动标识。".into());
        }
    }
    if transfer_id.is_none() {
        let owner = state.owners.get(window.label()).ok_or("会话窗口已关闭。")?;
        if !owner.is_alive() {
            return Err("会话窗口已关闭。".into());
        }
        if let Some(payload) = state.local_windows.remove(window.label()) {
            return Ok(ClaimedWindow::Local {
                payload,
                start: "local",
                access_blocked,
            });
        }
    }
    let (ticket, transfer) = state
        .transfers
        .iter_mut()
        .find(|(ticket, transfer)| {
            transfer_id.as_ref().is_none_or(|id| id == *ticket)
                && transfer
                    .target
                    .as_ref()
                    .is_some_and(|target| target.label == window.label() && target.is_alive())
        })
        .ok_or("此窗口没有待接收的会话。")?;
    if transfer.channel.is_some() {
        return Err("此窗口已经领取过会话。".into());
    }
    let (channel, frame_size) = match &transfer.events {
        TransferEvents::Vnc(vnc) => {
            let target = transfer.target.as_ref().unwrap().clone();
            (
                ClaimedChannel::Vnc,
                Some(vnc.claim(ticket, target, on_vnc_event)?),
            )
        }
        TransferEvents::Terminal(_) | TransferEvents::Telnet(_) => {
            (ClaimedChannel::Terminal(on_event), None)
        }
    };
    let payload = transfer.payload.take().ok_or("会话窗口快照不可用。")?;
    transfer.channel = Some(channel);
    Ok(ClaimedWindow::Transfer(ClaimedSession {
        payload,
        id: transfer.id.clone(),
        serial: transfer.serial,
        frame_size,
        transfer_id: ticket.clone(),
        access_blocked,
    }))
}

#[tauri::command]
pub async fn commit_session_window(
    app: AppHandle,
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    transfer_id: String,
) -> Result<(), String> {
    let windows = windows.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        {
            let state = windows.0.lock().map_err(|error| error.to_string())?;
            if windows.1.load(Ordering::Acquire) {
                return Err("请先在主窗口解锁应用。".into());
            }
            let transfer = state
                .transfers
                .get(&transfer_id)
                .ok_or("会话移动请求已结束。")?;
            if !transfer
                .target
                .as_ref()
                .is_some_and(|target| target.label == window.label() && target.is_alive())
            {
                return Err("此窗口不能接收该会话。".into());
            }
            if window.label() == "main" && state.main_presentation != MainPresentation::Shown {
                return Err("主窗口尚未完成首次显示。".into());
            }
            if transfer.channel.is_none() {
                return Err("请先接收会话快照。".into());
            }
        }
        // Native window operations can wait on the event loop, whose Destroyed handler
        // also needs this registry. Recheck the ticket after showing without the lock.
        window
            .show()
            .and_then(|()| window.set_focus())
            .map_err(|error| format!("无法显示独立窗口：{error}"))?;
        let mut state = windows.0.lock().map_err(|error| error.to_string())?;
        if windows.1.load(Ordering::Acquire) {
            return Err("请先在主窗口解锁应用。".into());
        }
        if window.label() == "main" && state.main_presentation != MainPresentation::Shown {
            return Err("主窗口尚未完成首次显示。".into());
        }
        let transfer = state
            .transfers
            .get(&transfer_id)
            .ok_or("会话移动请求已结束。")?;
        let target = transfer
            .target
            .as_ref()
            .filter(|target| target.label == window.label() && target.is_alive())
            .ok_or("此窗口不能接收该会话。")?
            .clone();
        let channel = transfer.channel.as_ref().ok_or("请先接收会话快照。")?;
        let notify = || {
            app.emit_to(
                tauri::EventTarget::webview_window(&transfer.source),
                "session-window-transferred",
                TransferNotice {
                    transfer_id: &transfer_id,
                    error: None,
                },
            )
            .map_err(|error| error.to_string())
        };
        match (&transfer.events, channel) {
            (TransferEvents::Vnc(vnc), ClaimedChannel::Vnc) => {
                vnc.commit(&transfer_id, notify)?;
            }
            (TransferEvents::Telnet(_), ClaimedChannel::Terminal(channel)) => {
                app.state::<TelnetSessions>().commit_transfer(
                    &transfer.id,
                    &transfer_id,
                    target,
                    channel.clone(),
                    notify,
                )?;
            }
            (TransferEvents::Terminal(_), ClaimedChannel::Terminal(channel)) if transfer.serial => {
                app.state::<SerialSessions>().commit_transfer(
                    &transfer.id,
                    &transfer_id,
                    target,
                    channel.clone(),
                    notify,
                )?;
            }
            (TransferEvents::Terminal(_), ClaimedChannel::Terminal(channel)) => {
                app.state::<Sessions>().commit_transfer(
                    &transfer.id,
                    &transfer_id,
                    target,
                    channel.clone(),
                    notify,
                )?;
            }
            _ => return Err("会话传输类型无效。".into()),
        }
        state.transfers.remove(&transfer_id);
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn cancel_session_transfer(
    app: AppHandle,
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    transfer_id: String,
    error: Option<String>,
) -> Result<(), String> {
    if error.as_ref().is_some_and(|error| error.len() > 2048) {
        return Err("窗口错误说明过长。".into());
    }
    cancel_transfer(&app, &windows, &transfer_id, Some(window.label()), error)
}

#[derive(Clone, Serialize)]
struct Access {
    blocked: bool,
}

#[tauri::command]
pub fn update_session_window_access(
    app: AppHandle,
    window: WebviewWindow,
    windows: State<'_, SessionWindows>,
    blocked: bool,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("应用访问保护仅由主窗口管理。".into());
    }
    let labels = {
        let state = windows.0.lock().map_err(|error| error.to_string())?;
        windows.1.store(blocked, Ordering::Release);
        state
            .owners
            .keys()
            .filter(|label| label.starts_with("session-"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut errors = Vec::new();
    for label in labels {
        if let Err(error) = app.emit_to(
            tauri::EventTarget::webview_window(&label),
            "session-window-access",
            Access { blocked },
        ) {
            errors.push(error.to_string());
        }
    }
    if !blocked {
        if let Err(error) = announce_pending_returns(&app, &windows, None) {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_presentation_is_independent_of_entry_readiness_and_releases_its_lock() {
        let windows = SessionWindows::default();
        {
            let mut state = windows.0.lock().unwrap();
            assert_eq!(state.main_presentation, MainPresentation::Hidden);
            state.main_ready = true;
            assert_eq!(state.main_presentation, MainPresentation::Hidden);
        }
        assert!(windows
            .present_main("main", || {
                let state = windows
                    .0
                    .try_lock()
                    .expect("Native show must run outside the state lock");
                assert_eq!(state.main_presentation, MainPresentation::Showing);
                assert!(state.main_ready);
                assert!(windows.1.load(Ordering::Acquire));
                Ok(())
            })
            .unwrap());
        assert!(!windows
            .present_main("main", || panic!(
                "Repeated presentation must not show or focus again"
            ))
            .unwrap());
    }

    #[test]
    fn main_presentation_failure_retries_without_resetting_a_replacement_window() {
        let windows = SessionWindows::default();
        assert_eq!(
            windows
                .present_main("main", || Err("show failed".into()))
                .unwrap_err(),
            "show failed"
        );
        assert_eq!(
            windows.0.lock().unwrap().main_presentation,
            MainPresentation::Hidden
        );
        assert!(windows.present_main("main", || Ok(())).unwrap());

        windows.0.lock().unwrap().main_presentation = MainPresentation::Hidden;
        assert!(windows
            .present_main("main", || {
                let mut state = windows.0.lock().unwrap();
                state.owners.remove("main").unwrap().close();
                state
                    .owners
                    .insert("main".into(), WindowOwner::new("main".into()));
                state.main_presentation = MainPresentation::Shown;
                Err("old window was destroyed".into())
            })
            .is_err());
        assert_eq!(
            windows.0.lock().unwrap().main_presentation,
            MainPresentation::Shown
        );
    }

    #[test]
    fn main_presentation_rejects_child_and_closed_owners_before_native_show() {
        let windows = SessionWindows::default();
        assert!(windows
            .present_main("session-child", || panic!("Child cannot reveal main"))
            .is_err());
        windows.owner("main").unwrap().close();
        assert!(windows
            .present_main("main", || panic!("Closed owner cannot reveal main"))
            .is_err());
        assert_eq!(
            windows.0.lock().unwrap().main_presentation,
            MainPresentation::Hidden
        );
    }

    #[test]
    fn main_show_in_flight_cannot_announce_returns_or_complete_twice() {
        let windows = SessionWindows::default();
        windows.0.lock().unwrap().main_ready = true;
        windows
            .present_main("main", || {
                let mut state = windows.0.lock().unwrap();
                assert_eq!(state.main_presentation, MainPresentation::Showing);
                assert!(state.take_return_announcements(false, None).is_empty());
                drop(state);
                assert!(windows
                    .present_main("main", || panic!("Duplicate show"))
                    .is_err());
                Ok(())
            })
            .unwrap();
        assert_eq!(
            windows.0.lock().unwrap().main_presentation,
            MainPresentation::Shown
        );

        windows.0.lock().unwrap().main_presentation = MainPresentation::Hidden;
        assert!(windows
            .present_main("main", || {
                let mut state = windows.0.lock().unwrap();
                state.owners.remove("main").unwrap().close();
                state
                    .owners
                    .insert("main".into(), WindowOwner::new("main".into()));
                state.main_presentation = MainPresentation::Hidden;
                Ok(())
            })
            .is_err());
        assert_eq!(
            windows.0.lock().unwrap().main_presentation,
            MainPresentation::Hidden
        );
    }

    #[test]
    fn configured_main_window_is_created_hidden_before_application_setup() {
        let config: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let main = config["app"]["windows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|window| window["label"] == "main")
            .unwrap();
        assert_eq!(main["visible"], false);
    }

    #[test]
    fn fresh_session_start_respects_the_application_gate_even_when_the_owner_is_alive() {
        let windows = SessionWindows::default();
        windows.0.lock().unwrap().owners.insert(
            "session-fresh".into(),
            WindowOwner::new("session-fresh".into()),
        );
        assert!(windows.owner("session-fresh").is_ok());
        assert!(windows.check_input("session-fresh").is_err());
        assert!(windows.check_input("main").is_ok());
        windows.1.store(false, Ordering::Release);
        assert!(windows.check_input("session-fresh").is_ok());
        windows.1.store(true, Ordering::Release);
        assert!(windows.check_input("session-fresh").is_err());
    }

    #[test]
    fn fresh_local_windows_reject_profiles_commands_and_transfer_snapshots() {
        let valid = serde_json::json!({
            "session": {"title": "本地终端", "status": "starting", "request": {"kind": "local"}}
        });
        check_local_window_payload(&valid).unwrap();
        for request in [
            serde_json::json!({"kind": "ssh"}),
            serde_json::json!({"kind": "local", "profile": null}),
            serde_json::json!({"kind": "local", "profile": {"startupCommand": "echo unintended"}}),
            serde_json::json!({"kind": "local", "command": "echo unintended"}),
        ] {
            let mut invalid = valid.clone();
            invalid["session"]["request"] = request;
            assert!(check_local_window_payload(&invalid).is_err());
        }
        let mut invalid = valid.clone();
        invalid["terminal"] = serde_json::json!({});
        assert!(check_local_window_payload(&invalid).is_err());
        let mut invalid = valid;
        invalid["session"]["status"] = "running".into();
        assert!(check_local_window_payload(&invalid).is_err());
    }

    #[test]
    fn fresh_claim_has_no_fabricated_transfer_and_old_claim_fields_remain_unchanged() {
        let payload = serde_json::json!({"session": {"title": "Local"}});
        let fresh = serde_json::to_value(ClaimedWindow::Local {
            payload: payload.clone(),
            start: "local",
            access_blocked: true,
        })
        .unwrap();
        assert_eq!(
            fresh,
            serde_json::json!({
                "payload": payload, "start": "local", "accessBlocked": true
            })
        );
        let transferred = serde_json::to_value(ClaimedWindow::Transfer(ClaimedSession {
            payload: payload.clone(),
            id: "native-id".into(),
            serial: false,
            frame_size: None,
            transfer_id: "ticket".into(),
            access_blocked: false,
        }))
        .unwrap();
        assert_eq!(
            transferred,
            serde_json::json!({
                "payload": payload, "id": "native-id", "serial": false,
                "transferId": "ticket", "accessBlocked": false
            })
        );
    }

    #[test]
    fn main_return_waits_for_unlock_and_ready_then_announces_once() {
        let windows = SessionWindows::default();
        let mut state = windows.0.lock().unwrap();
        let source = WindowOwner::new("session-source".into());
        let main = state.owners["main"].clone();
        let closed_main = WindowOwner::new("main".into());
        closed_main.close();
        let transfer = |target| Transfer {
            id: "session".into(),
            serial: false,
            source: source.label.clone(),
            events: TransferEvents::Terminal(TerminalEvents::new(
                source.clone(),
                Channel::new(|_| Ok(())),
            )),
            target: Some(target),
            payload: Some(Value::Null),
            channel: None,
            return_announced: false,
        };
        state
            .transfers
            .insert("return".into(), transfer(main.clone()));
        state
            .transfers
            .insert("other-return".into(), transfer(main));
        state.transfers.insert(
            "outbound".into(),
            transfer(WindowOwner::new("session-target".into())),
        );
        state
            .transfers
            .insert("closed-target".into(), transfer(closed_main));
        assert!(state.take_return_announcements(false, None).is_empty());
        state.main_ready = true;
        assert!(state.take_return_announcements(false, None).is_empty());
        state.main_presentation = MainPresentation::Showing;
        assert!(state.take_return_announcements(false, None).is_empty());
        state.main_presentation = MainPresentation::Shown;
        assert!(state.take_return_announcements(true, None).is_empty());
        assert_eq!(
            state.take_return_announcements(false, Some("return")),
            ["return"]
        );
        assert_eq!(
            state.take_return_announcements(false, None),
            ["other-return"]
        );
        assert!(state.take_return_announcements(false, None).is_empty());
    }
}
