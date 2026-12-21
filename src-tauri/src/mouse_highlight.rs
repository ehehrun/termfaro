use crate::storage::MouseHighlightSettings;

#[tauri::command]
pub async fn apply_mouse_highlight(
    window: tauri::WebviewWindow,
    settings: MouseHighlightSettings,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("仅主窗口可以设置桌面鼠标高亮。".into());
    }
    settings.validate()?;
    #[cfg(target_os = "macos")]
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        window
            .run_on_main_thread(move || {
                let _ = sender.send(platform::apply(&settings));
            })
            .map_err(|error| error.to_string())?;
        receiver.await.map_err(|error| error.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        if settings.enabled {
            Err("当前平台尚不支持桌面鼠标高亮。".into())
        } else {
            Ok(())
        }
    }
}

pub fn cleanup() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        platform::clear()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::MouseHighlightSettings;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
    use objc2_app_kit::{
        NSBackingStoreType, NSBezierPath, NSColor, NSEvent, NSEventMask, NSPanel,
        NSScreenSaverWindowLevel, NSView, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
        NSWindowStyleMask,
    };
    use objc2_core_foundation::{
        kCFRunLoopCommonModes, CFRetained, CFRunLoop, CFRunLoopActivity, CFRunLoopObserver,
    };
    use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};
    use std::cell::{Cell, RefCell};
    use std::ptr::NonNull;
    use std::rc::Rc;

    const MAIN_THREAD_REQUIRED: &str = "桌面鼠标高亮必须在主线程更新。";

    thread_local! {
        static OVERLAY: RefCell<Option<Rc<Overlay>>> = const { RefCell::new(None) };
    }

    define_class!(
        #[unsafe(super = NSView)]
        #[thread_kind = MainThreadOnly]
        #[ivars = RefCell<Retained<NSColor>>]
        struct HighlightView;

        impl HighlightView {
            #[unsafe(method(drawRect:))]
            fn draw_rect(&self, _dirty_rect: NSRect) {
                self.ivars().borrow().setFill();
                NSBezierPath::bezierPathWithOvalInRect(self.bounds()).fill();
            }
        }
    );

    impl HighlightView {
        fn new(mtm: MainThreadMarker, color: Retained<NSColor>, size: f64) -> Retained<Self> {
            let view = Self::alloc(mtm).set_ivars(RefCell::new(color));
            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size, size));
            // SAFETY: NSView's designated initializer, with initialized subclass ivars.
            unsafe { msg_send![super(view), initWithFrame: frame] }
        }
    }

    struct Overlay {
        panel: Retained<NSPanel>,
        view: Retained<HighlightView>,
        global_monitor: Retained<AnyObject>,
        observer: CFRetained<CFRunLoopObserver>,
        run_loop: CFRetained<CFRunLoop>,
        size: Cell<f64>,
        position: Cell<NSPoint>,
    }

    impl Overlay {
        fn new(mtm: MainThreadMarker, settings: &MouseHighlightSettings) -> Result<Self, String> {
            let run_loop = CFRunLoop::main().ok_or("无法取得主线程事件循环。")?;
            let observer_handler = RcBlock::new(
                |_observer: *mut CFRunLoopObserver, _activity: CFRunLoopActivity| sample_position(),
            );
            // SAFETY: Core Foundation copies this valid block; the observer is
            // installed only on the main run loop, where AppKit is available.
            let observer = unsafe {
                CFRunLoopObserver::with_handler(
                    None,
                    observer_activities().bits(),
                    true,
                    0,
                    Some(&observer_handler),
                )
            }
            .ok_or("无法创建鼠标位置观察器。")?;
            let global_handler = RcBlock::new(|_event: NonNull<NSEvent>| sample_position());
            let global_monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
                event_mask(),
                &global_handler,
            )
            .ok_or("无法监听桌面鼠标移动。")?;
            let size = settings.size.unwrap_or(32.0);
            let position = NSEvent::mouseLocation();
            let frame = NSRect::new(origin(position, size), NSSize::new(size, size));
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                NSBackingStoreType::Buffered,
                false,
            );
            // SAFETY: The retained panel is owned here, never auto-released by close.
            unsafe { panel.setReleasedWhenClosed(false) };
            panel.setOpaque(false);
            panel.setBackgroundColor(Some(&NSColor::clearColor()));
            panel.setHasShadow(false);
            panel.setIgnoresMouseEvents(true);
            panel.setHidesOnDeactivate(false);
            panel.setCanHide(false);
            panel.setExcludedFromWindowsMenu(true);
            panel.setBecomesKeyOnlyIfNeeded(true);
            panel.setWorksWhenModal(true);
            panel.setLevel(NSScreenSaverWindowLevel);
            let mut behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle;
            if objc2::available!(macos = 13.0) {
                behavior |= NSWindowCollectionBehavior::CanJoinAllApplications;
            }
            panel.setCollectionBehavior(behavior);
            panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
            let view = HighlightView::new(mtm, color(settings), size);
            panel.setContentView(Some(&view));
            panel.setAlphaValue(settings.opacity);

            Ok(Self {
                panel,
                view,
                global_monitor,
                observer,
                run_loop,
                size: Cell::new(size),
                position: Cell::new(position),
            })
        }

        fn start(&self) {
            // Observe existing input-loop activity, including native tracking loops;
            // no timer, event source, or explicit wake-up is added.
            self.run_loop
                .add_observer(Some(&self.observer), unsafe { kCFRunLoopCommonModes });
            self.panel.orderFrontRegardless();
        }

        fn update_position(&self) {
            let position = NSEvent::mouseLocation();
            if position != self.position.get() {
                self.position.set(position);
                self.panel.setFrameOrigin(origin(position, self.size.get()));
            }
        }

        fn update(&self, settings: &MouseHighlightSettings) {
            let size = settings.size.unwrap_or(32.0);
            self.size.set(size);
            let position = NSEvent::mouseLocation();
            self.position.set(position);
            self.panel.setFrame_display(
                NSRect::new(origin(position, size), NSSize::new(size, size)),
                true,
            );
            self.view.setFrameSize(NSSize::new(size, size));
            *self.view.ivars().borrow_mut() = color(settings);
            self.view.setNeedsDisplay(true);
            self.panel.setAlphaValue(settings.opacity);
        }
    }

    impl Drop for Overlay {
        fn drop(&mut self) {
            // SAFETY: This token came from NSEvent's monitor API, and the main-thread
            // owner removes it exactly once before releasing the panel.
            unsafe { NSEvent::removeMonitor(&self.global_monitor) };
            self.run_loop
                .remove_observer(Some(&self.observer), unsafe { kCFRunLoopCommonModes });
            self.observer.invalidate();
            self.panel.close();
        }
    }

    fn event_mask() -> NSEventMask {
        NSEventMask::MouseMoved
            | NSEventMask::LeftMouseDragged
            | NSEventMask::RightMouseDragged
            | NSEventMask::OtherMouseDragged
    }

    fn observer_activities() -> CFRunLoopActivity {
        CFRunLoopActivity::BeforeSources | CFRunLoopActivity::AfterWaiting
    }

    fn sample_position() {
        let overlay = OVERLAY.with(|overlay| overlay.borrow().clone());
        if let Some(overlay) = overlay {
            overlay.update_position();
        }
    }

    fn origin(position: NSPoint, size: f64) -> NSPoint {
        NSPoint::new(position.x - size / 2.0, position.y - size / 2.0)
    }

    fn color(settings: &MouseHighlightSettings) -> Retained<NSColor> {
        // The shared settings validator has already checked the exact #RRGGBB format.
        let rgb = u32::from_str_radix(&settings.color[1..], 16).expect("validated highlight color");
        NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from((rgb >> 16) & 0xff) / 255.0,
            f64::from((rgb >> 8) & 0xff) / 255.0,
            f64::from(rgb & 0xff) / 255.0,
            1.0,
        )
    }

    pub(super) fn apply(settings: &MouseHighlightSettings) -> Result<(), String> {
        let mtm = MainThreadMarker::new().ok_or(MAIN_THREAD_REQUIRED)?;
        if !settings.enabled {
            return clear();
        }
        let current = OVERLAY.with(|overlay| overlay.borrow().clone());
        if let Some(overlay) = current {
            overlay.update(settings);
            return Ok(());
        }
        let overlay = Rc::new(Overlay::new(mtm, settings)?);
        OVERLAY.with(|current| *current.borrow_mut() = Some(overlay.clone()));
        overlay.start();
        Ok(())
    }

    pub(super) fn clear() -> Result<(), String> {
        let _mtm = MainThreadMarker::new().ok_or(MAIN_THREAD_REQUIRED)?;
        let overlay = OVERLAY.with(|overlay| overlay.borrow_mut().take());
        drop(overlay);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn desktop_coordinates_remain_centered_for_all_sizes_and_display_origins() {
            for (position, size, expected) in [
                (NSPoint::new(0.0, 0.0), 32.0, NSPoint::new(-16.0, -16.0)),
                (
                    NSPoint::new(-1200.0, 900.0),
                    16.0,
                    NSPoint::new(-1208.0, 892.0),
                ),
                (
                    NSPoint::new(3024.5, -100.5),
                    96.0,
                    NSPoint::new(2976.5, -148.5),
                ),
            ] {
                assert_eq!(origin(position, size), expected);
            }
        }

        #[test]
        fn monitor_observes_mouse_movement_and_all_drags_without_keyboard_events() {
            let mask = event_mask();
            assert!(mask.contains(NSEventMask::MouseMoved));
            assert!(mask.contains(NSEventMask::LeftMouseDragged));
            assert!(mask.contains(NSEventMask::RightMouseDragged));
            assert!(mask.contains(NSEventMask::OtherMouseDragged));
            assert_eq!(mask.bits().count_ones(), 4);
            assert!(!mask
                .intersects(NSEventMask::KeyDown | NSEventMask::KeyUp | NSEventMask::FlagsChanged));
        }

        #[test]
        fn late_callbacks_do_not_sample_the_desktop_or_reinstall_after_cleanup() {
            assert!(OVERLAY.with(|overlay| overlay.borrow().is_none()));
            sample_position();
            assert!(OVERLAY.with(|overlay| overlay.borrow().is_none()));
        }

        #[test]
        fn common_observer_runs_for_pending_tracking_input_and_stops_after_removal() {
            use objc2_core_foundation::{
                CFRunLoopRunResult, CFRunLoopSource, CFRunLoopSourceContext, CFString,
            };
            use std::ffi::c_void;
            use std::ptr;

            unsafe extern "C-unwind" fn perform(_info: *mut c_void) {}

            let observed = Rc::new(Cell::new(CFRunLoopActivity::empty()));
            let observer_observed = observed.clone();
            let handler = RcBlock::new(
                move |_observer: *mut CFRunLoopObserver, activity: CFRunLoopActivity| {
                    observer_observed.set(observer_observed.get() | activity);
                },
            );
            // SAFETY: The observer owns a copy of the block and its captured Rc.
            let observer = unsafe {
                CFRunLoopObserver::with_handler(
                    None,
                    observer_activities().bits(),
                    true,
                    0,
                    Some(&handler),
                )
            }
            .unwrap();
            let mut context = CFRunLoopSourceContext {
                version: 0,
                info: ptr::null_mut(),
                retain: None,
                release: None,
                copyDescription: None,
                equal: None,
                hash: None,
                schedule: None,
                cancel: None,
                perform: Some(perform),
            };
            // SAFETY: This source has a static no-op callback and no user-info pointer.
            let source = unsafe { CFRunLoopSource::new(None, 0, &mut context) }.unwrap();
            let run_loop = CFRunLoop::current().unwrap();
            let tracking = CFString::from_str("NSEventTrackingRunLoopMode");
            run_loop.add_common_mode(Some(&tracking));
            run_loop.add_observer(Some(&observer), unsafe { kCFRunLoopCommonModes });
            run_loop.add_source(Some(&source), Some(&tracking));
            source.signal();
            let first_result = CFRunLoop::run_in_mode(Some(&tracking), 0.0, true);
            let first_observed = observed.get();
            run_loop.remove_observer(Some(&observer), unsafe { kCFRunLoopCommonModes });
            observer.invalidate();
            observed.set(CFRunLoopActivity::empty());
            source.signal();
            let second_result = CFRunLoop::run_in_mode(Some(&tracking), 0.0, true);
            run_loop.remove_source(Some(&source), Some(&tracking));
            source.invalidate();

            assert_eq!(first_result, CFRunLoopRunResult::HandledSource);
            assert!(first_observed.contains(CFRunLoopActivity::BeforeSources));
            assert_eq!(second_result, CFRunLoopRunResult::HandledSource);
            assert!(observed.get().is_empty());
            assert!(!run_loop.contains_observer(Some(&observer), Some(&tracking)));
            assert!(!observer.is_valid());
        }
    }
}
