//! Taking the window in and out of full screen.
//!
//! Left to itself, macOS fades a picture of the window before into one after,
//! and both are dim on the way: the video went dark for half a second. So on a
//! Mac the window itself is grown to the screen, and drawn all the way, by
//! answering the questions macOS asks a window's delegate about its own movement.
//! The change waits for the frame to end: inside one, drawing is skipped.

use eframe::egui::{Context, ViewportCommand};

/// Fills the screen with the window, or gives it its old size back.
pub fn set(ctx: &Context, on: bool) {
    #[cfg(target_os = "macos")]
    if macos::toggle_after_frame(on) {
        return;
    }
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "typed bindings for these few AppKit calls need another crate"
)]
mod macos {
    use std::ffi::CStr;
    use std::sync::{Mutex, Once};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{MainThreadMarker, class, ffi, msg_send, sel};
    use objc2_foundation::{NSArray, NSEdgeInsets, NSRect};

    /// `NSWindowStyleMaskFullScreen`.
    const FULL_SCREEN: usize = 1 << 14;

    /// Whether the change was asked for, or isn't needed. False without a window.
    pub fn toggle_after_frame(on: bool) -> bool {
        if MainThreadMarker::new().is_none() {
            return false;
        }
        // SAFETY: on the main thread, with the selectors' documented types; the
        // window outlives the call, and AppKit keeps it until the delayed one.
        unsafe {
            let app: Option<Retained<AnyObject>> =
                msg_send![class!(NSApplication), sharedApplication];
            let Some(app) = app else { return false };
            let windows: Retained<NSArray<AnyObject>> = msg_send![&*app, windows];
            let main = windows.iter().find(|window| {
                let can: bool = msg_send![&**window, canBecomeMainWindow];
                can
            });
            let Some(window) = main else { return false };
            MOVEMENT.call_once(|| own_movement(&window));
            let style: usize = msg_send![&*window, styleMask];
            if (style & FULL_SCREEN != 0) != on {
                let (): () = msg_send![
                    &*window,
                    performSelector: sel!(toggleFullScreen:),
                    withObject: None::<&AnyObject>,
                    afterDelay: 0.0_f64
                ];
            }
        }
        true
    }

    /// How long the window takes to grow or shrink.
    const SECS: f64 = 0.28;

    static MOVEMENT: Once = Once::new();

    /// Where the window was before it filled the screen.
    static BEFORE: Mutex<Option<NSRect>> = Mutex::new(None);

    /// Teaches the window's delegate, which winit made, to answer macOS's
    /// questions about moving in and out of full screen. Without the answers
    /// macOS goes on fading, so a failure here is only less pretty.
    fn own_movement(window: &AnyObject) {
        // SAFETY: on the main thread. Each function has the argument and return
        // types of the selector it answers, as its type string says, and
        // `transmute` only drops them from the pointer's type, as `Imp` wants.
        unsafe {
            let delegate: Option<Retained<AnyObject>> = msg_send![window, delegate];
            let Some(delegate) = delegate else { return };
            let class = std::ptr::from_ref::<AnyClass>(delegate.class()).cast_mut();
            let add = |name: Sel, answer: Imp, types: &CStr| -> Bool {
                ffi::class_addMethod(class, name, answer, types.as_ptr())
            };
            let which: Which = windows_to_enter;
            let enter: Animate = animate_in;
            let which_out: Which = windows_to_exit;
            let exit: Animate = animate_out;
            add(
                sel!(customWindowsToEnterFullScreenForWindow:),
                std::mem::transmute::<Which, Imp>(which),
                c"@@:@",
            );
            add(
                sel!(window:startCustomAnimationToEnterFullScreenWithDuration:),
                std::mem::transmute::<Animate, Imp>(enter),
                c"v@:@d",
            );
            add(
                sel!(customWindowsToExitFullScreenForWindow:),
                std::mem::transmute::<Which, Imp>(which_out),
                c"@@:@",
            );
            add(
                sel!(window:startCustomAnimationToExitFullScreenWithDuration:),
                std::mem::transmute::<Animate, Imp>(exit),
                c"v@:@d",
            );
            // A window asks what its delegate can answer when it is given one.
            let (): () = msg_send![window, setDelegate: None::<&AnyObject>];
            let (): () = msg_send![window, setDelegate: &*delegate];
        }
    }

    type Which = unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> *mut AnyObject;
    type Animate = unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, f64);

    /// `window` alone in a list, for macOS: it takes part in the movement.
    fn only(window: &AnyObject) -> *mut AnyObject {
        // SAFETY: a class method that returns a list keeping its one object.
        let list: Retained<AnyObject> =
            unsafe { msg_send![class!(NSArray), arrayWithObject: window] };
        Retained::autorelease_return(list)
    }

    unsafe extern "C-unwind" fn windows_to_enter(
        _: &AnyObject,
        _: Sel,
        window: &AnyObject,
    ) -> *mut AnyObject {
        // SAFETY: the selector's documented type.
        let frame: NSRect = unsafe { msg_send![window, frame] };
        BEFORE.lock().map_or(std::ptr::null_mut(), |mut before| {
            *before = Some(frame);
            only(window)
        })
    }

    unsafe extern "C-unwind" fn windows_to_exit(
        _: &AnyObject,
        _: Sel,
        window: &AnyObject,
    ) -> *mut AnyObject {
        if BEFORE.lock().is_ok_and(|before| before.is_some()) {
            only(window)
        } else {
            std::ptr::null_mut()
        }
    }

    unsafe extern "C-unwind" fn animate_in(_: &AnyObject, _: Sel, window: &AnyObject, _: f64) {
        if let Some(screen) = screen_of(window) {
            move_to(window, true, screen);
        }
    }

    unsafe extern "C-unwind" fn animate_out(_: &AnyObject, _: Sel, window: &AnyObject, _: f64) {
        let before = BEFORE.lock().ok().and_then(|mut before| before.take());
        if let Some(before) = before {
            move_to(window, false, before);
        }
    }

    /// The part of its screen a full-screen window has: all but the camera's.
    fn screen_of(window: &AnyObject) -> Option<NSRect> {
        // SAFETY: the selectors' documented types; the insets are asked for only
        // where macOS has them.
        unsafe {
            let screen: Option<Retained<AnyObject>> = msg_send![window, screen];
            let screen = screen?;
            let mut frame: NSRect = msg_send![&*screen, frame];
            let has_insets: bool = msg_send![&*screen, respondsToSelector: sel!(safeAreaInsets)];
            if has_insets {
                let insets: NSEdgeInsets = msg_send![&*screen, safeAreaInsets];
                frame.size.height -= insets.top;
            }
            Some(frame)
        }
    }

    /// Moves the window's edges to `frame`; it draws itself on the way.
    fn move_to(window: &AnyObject, full: bool, frame: NSRect) {
        // SAFETY: on the main thread, where macOS starts these movements, with
        // the selectors' documented types.
        unsafe {
            let style: usize = msg_send![window, styleMask];
            let style = if full {
                style | FULL_SCREEN
            } else {
                style & !FULL_SCREEN
            };
            let (): () = msg_send![window, setStyleMask: style];
            let (): () = msg_send![class!(NSAnimationContext), beginGrouping];
            let context: Retained<AnyObject> =
                msg_send![class!(NSAnimationContext), currentContext];
            let (): () = msg_send![&*context, setDuration: SECS];
            let animator: Retained<AnyObject> = msg_send![window, animator];
            let (): () = msg_send![&*animator, setFrame: frame, display: true];
            let (): () = msg_send![class!(NSAnimationContext), endGrouping];
        }
    }
}
