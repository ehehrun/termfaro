use crate::{session_windows::SessionWindows, storage};
use std::{collections::VecDeque, sync::Mutex};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Default)]
pub(crate) struct Requests(Mutex<VecDeque<String>>);

impl Requests {
    #[cfg(any(target_os = "macos", test))]
    fn enqueue(&self) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|error| error.to_string())?
            .push_back(uuid::Uuid::new_v4().to_string());
        Ok(())
    }

    fn claim(&self) -> Result<Option<String>, String> {
        Ok(self
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .front()
            .cloned())
    }

    pub(crate) fn consume(&self, id: &str) -> Result<(), String> {
        let mut requests = self.0.lock().map_err(|error| error.to_string())?;
        if requests.front().is_none_or(|request| request != id) {
            return Err("Dock 新建终端请求已处理或已过期。".into());
        }
        requests.pop_front();
        Ok(())
    }
}

pub(crate) fn initialize(app: &AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        platform::initialize(app)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(())
    }
}

pub(crate) fn cleanup() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        platform::cleanup()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn claim_dock_local_terminal_request(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<Option<String>, String> {
    if window.label() != "main" {
        return Err("仅主窗口可以处理 Dock 新建终端请求。".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let windows = app.state::<SessionWindows>();
        if !windows.main_is_ready()? || windows.check_transfer_access().is_err() {
            return Ok(None);
        }
        if app
            .state::<Requests>()
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .is_empty()
        {
            return Ok(None);
        }
        storage::with_unlocked_storage(&app, |_, _| app.state::<Requests>().claim())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn set_dock_local_terminal_title(
    window: WebviewWindow,
    title: String,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("仅主窗口可以设置 Dock 菜单。".into());
    }
    if title.trim().is_empty() || title.len() > 256 || title.chars().any(char::is_control) {
        return Err("Dock 菜单标题无效。".into());
    }
    #[cfg(target_os = "macos")]
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        window
            .run_on_main_thread(move || {
                let _ = sender.send(platform::set_title(&title));
            })
            .map_err(|error| error.to_string())?;
        receiver.await.map_err(|error| error.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("仅 macOS 支持 Dock 菜单。".into())
    }
}

#[cfg(target_os = "macos")]
fn enqueue(app: &AppHandle) {
    use tauri::{Emitter, EventTarget};

    if let Err(error) = app.state::<Requests>().enqueue() {
        eprintln!("Termfaro Dock terminal request: {error}");
        return;
    }
    if let Err(error) = app.emit_to(
        EventTarget::webview_window("main"),
        "dock-new-local-terminal-requested",
        (),
    ) {
        eprintln!("Termfaro Dock terminal notification: {error}");
    }
    if app.get_webview_window("main").is_none()
        || app
            .state::<SessionWindows>()
            .check_transfer_access()
            .is_err()
    {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(error) = crate::session_windows::show_main_window(&app, false) {
                eprintln!("Termfaro Dock terminal unlock window: {error}");
            }
        });
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
    use objc2_foundation::{ns_string, MainThreadMarker, NSObject, NSString};
    use std::{cell::RefCell, ptr};
    use tauri::AppHandle;

    const MAIN_THREAD_REQUIRED: &str = "Dock 菜单必须在主线程更新。";

    thread_local! {
        static DOCK: RefCell<Option<DockMenu>> = const { RefCell::new(None) };
    }

    define_class!(
        #[unsafe(super = NSObject)]
        #[thread_kind = MainThreadOnly]
        #[ivars = AppHandle]
        struct DockActions;

        impl DockActions {
            // The Dock can dispatch the action with a nil sender.
            #[unsafe(method(termfaroNewLocalTerminal:))]
            fn new_local_terminal(&self, _sender: Option<&AnyObject>) {
                super::enqueue(self.ivars());
            }
        }
    );

    impl DockActions {
        fn new(mtm: MainThreadMarker, app: AppHandle) -> Retained<Self> {
            let target = Self::alloc(mtm).set_ivars(app);
            // SAFETY: NSObject's initializer with initialized subclass ivars.
            unsafe { msg_send![super(target), init] }
        }
    }

    struct DockMenu {
        menu: Retained<NSMenu>,
        item: Retained<NSMenuItem>,
        // NSMenuItem does not retain its target.
        _target: Retained<DockActions>,
    }

    impl Drop for DockMenu {
        fn drop(&mut self) {
            // SAFETY: Clear the non-owning target before its strong owner is dropped.
            unsafe { self.item.setTarget(None) };
        }
    }

    unsafe extern "C-unwind" fn application_dock_menu(
        _delegate: &AnyObject,
        _selector: Sel,
        _application: &NSApplication,
    ) -> *mut NSMenu {
        DOCK.with(|dock| {
            dock.borrow().as_ref().map_or(ptr::null_mut(), |dock| {
                Retained::as_ptr(&dock.menu).cast_mut()
            })
        })
    }

    fn add_dock_method(class: &AnyClass) -> Result<(), String> {
        let selector = sel!(applicationDockMenu:);
        if class.instance_method(selector).is_some() {
            return Err("应用已有 Dock 菜单实现，未覆盖原有实现。".into());
        }
        // SAFETY: The function's ABI matches the public NSApplicationDelegate
        // applicationDockMenu: method (@ return, id receiver, SEL, id parameter).
        let implementation = unsafe {
            std::mem::transmute::<
                unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSApplication) -> *mut NSMenu,
                Imp,
            >(application_dock_menu)
        };
        // SAFETY: Only add the absent public selector; never replace a method,
        // change the delegate object, or access Tao's private fields.
        let added = unsafe {
            objc2::ffi::class_addMethod(
                ptr::from_ref(class).cast_mut(),
                selector,
                implementation,
                c"@@:@".as_ptr(),
            )
        };
        if !added.as_bool() {
            return Err("无法注册 Dock 菜单回调。".into());
        }
        Ok(())
    }

    pub(super) fn initialize(app: &AppHandle) -> Result<(), String> {
        let mtm = MainThreadMarker::new().ok_or(MAIN_THREAD_REQUIRED)?;
        let application = NSApplication::sharedApplication(mtm);
        let delegate = application.delegate().ok_or("应用代理尚未初始化。")?;
        let delegate: &AnyObject = (*delegate).as_ref();
        add_dock_method(delegate.class())?;
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("Termfaro"));
        menu.setAutoenablesItems(false);
        let target = DockActions::new(mtm, app.clone());
        // SAFETY: The target implements this selector with the NSMenuItem action ABI.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                ns_string!("New Local Terminal"),
                Some(sel!(termfaroNewLocalTerminal:)),
                ns_string!(""),
            )
        };
        // SAFETY: DOCK retains the target for the item's entire lifetime.
        unsafe { item.setTarget(Some(&target)) };
        item.setEnabled(true);
        menu.addItem(&item);
        DOCK.with(|dock| {
            *dock.borrow_mut() = Some(DockMenu {
                menu,
                item,
                _target: target,
            });
        });
        Ok(())
    }

    pub(super) fn set_title(title: &str) -> Result<(), String> {
        let _mtm = MainThreadMarker::new().ok_or(MAIN_THREAD_REQUIRED)?;
        let item = DOCK
            .with(|dock| dock.borrow().as_ref().map(|dock| dock.item.clone()))
            .ok_or("Dock 菜单尚未初始化。")?;
        item.setTitle(&NSString::from_str(title));
        Ok(())
    }

    pub(super) fn cleanup() -> Result<(), String> {
        let _mtm = MainThreadMarker::new().ok_or(MAIN_THREAD_REQUIRED)?;
        let dock = DOCK.with(|dock| dock.borrow_mut().take());
        drop(dock);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2::{runtime::ClassBuilder, ClassType};
        use std::ffi::CString;

        #[test]
        fn dock_callback_only_adds_the_missing_selector() {
            let name =
                CString::new(format!("TermfaroDockTest{}", uuid::Uuid::new_v4().simple())).unwrap();
            let class = ClassBuilder::new(&name, NSObject::class())
                .unwrap()
                .register();
            let selector = sel!(applicationDockMenu:);
            assert!(class.instance_method(selector).is_none());
            add_dock_method(class).unwrap();
            let original = class.instance_method(selector).unwrap().implementation();
            assert!(add_dock_method(class).unwrap_err().contains("未覆盖"));
            let after = class.instance_method(selector).unwrap().implementation();
            assert!(std::ptr::fn_addr_eq(original, after));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_keep_distinct_fifo_requests_until_consumed() {
        let requests = Requests::default();
        requests.enqueue().unwrap();
        requests.enqueue().unwrap();
        let expected = requests.0.lock().unwrap().clone();
        assert_eq!(expected.len(), 2);
        assert_ne!(expected[0], expected[1]);
        for id in expected {
            uuid::Uuid::parse_str(&id).unwrap();
            assert_eq!(requests.claim().unwrap(), Some(id.clone()));
            assert_eq!(requests.claim().unwrap(), Some(id.clone()));
            requests.consume(&id).unwrap();
        }
        assert_eq!(requests.claim().unwrap(), None);
    }

    #[test]
    fn consume_rejects_out_of_order_and_repeated_requests_without_losing_the_next() {
        let requests = Requests::default();
        requests.enqueue().unwrap();
        requests.enqueue().unwrap();
        let expected = requests.0.lock().unwrap().clone();
        assert!(requests.consume(&expected[1]).is_err());
        assert_eq!(requests.claim().unwrap(), Some(expected[0].clone()));
        requests.consume(&expected[0]).unwrap();
        assert!(requests.consume(&expected[0]).is_err());
        assert_eq!(requests.claim().unwrap(), Some(expected[1].clone()));
        requests.consume(&expected[1]).unwrap();
        assert!(requests.consume(&expected[1]).is_err());
        assert_eq!(requests.claim().unwrap(), None);
    }
}
