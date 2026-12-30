//! Quit from the Dock, and a log out, send `terminate:`, which ends wisp where it stands, with the
//! last changes unsent. So tao's application delegate is given an `applicationShouldTerminate:`: it
//! answers "later", the event loop quits as it does when the window closes, and then `allow`s it.

use crate::Msg;
use objc2::{
    MainThreadMarker, ffi, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use objc2_app_kit::NSApplication;
use std::cell::RefCell;
use tao::event_loop::EventLoopProxy;

/// `NSTerminateLater`: not yet, an answer follows.
pub const LATER: usize = 2;
/// `NSTerminateNow`.
const NOW: usize = 1;

thread_local!(static LOOP: RefCell<Option<EventLoopProxy<Msg>>> = const { RefCell::new(None) });

fn delegate() -> Option<Retained<AnyObject>> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    // SAFETY: `delegate` returns an object or nil.
    unsafe { msg_send![&app, delegate] }
}

extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
    LOOP.with_borrow(|to| match to {
        Some(to) if to.send_event(Msg::Quit).is_ok() => LATER,
        _ => NOW,
    })
}

extern "C-unwind" fn may_quit(_: &AnyObject, _: Sel) {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(true);
    }
}

/// Called once on the main thread after the event loop is built, which is what makes the delegate.
pub fn install(proxy: EventLoopProxy<Msg>) {
    LOOP.set(Some(proxy));
    let Some(delegate) = delegate() else { return };
    let class = (delegate.class() as *const AnyClass).cast_mut();
    // SAFETY: each function has the arguments and the result its type encoding names, and a class
    // that has the method already keeps its own.
    unsafe {
        let ask = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize, Imp>(should_terminate);
        ffi::class_addMethod(class, sel!(applicationShouldTerminate:), ask, c"Q@:@".as_ptr());
        let reply = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel), Imp>(may_quit);
        ffi::class_addMethod(class, sel!(wispMayQuit), reply, c"v@:".as_ptr());
    }
}

/// Let AppKit end wisp now. It is told on a later turn of the run loop, because ending runs the
/// event loop once more, which cannot happen from inside it.
pub fn allow() {
    if let Some(delegate) = delegate() {
        // SAFETY: the delegate has `wispMayQuit`, which takes nothing; it is queued, not run here.
        unsafe {
            let _: () = msg_send![&delegate, performSelectorOnMainThread: sel!(wispMayQuit), withObject: None::<&AnyObject>, waitUntilDone: false];
        }
    }
}

/// What AppKit asks on a Quit from the Dock, without ending anything: for the app test. A delegate
/// that does not answer means now.
pub fn ask() -> usize {
    let (Some(mtm), Some(delegate)) = (MainThreadMarker::new(), delegate()) else { return NOW };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: the delegate is asked only when it has the method, which takes the application.
    unsafe {
        let has: bool = msg_send![&delegate, respondsToSelector: sel!(applicationShouldTerminate:)];
        if has { msg_send![&delegate, applicationShouldTerminate: &*app] } else { NOW }
    }
}

/// Keep the data stores of these pages until wisp ends. WebKit writes a new cookie some ten seconds after a site
/// sets it, and a store let go before that takes the sign-in along. Only for quitting: otherwise a store that
/// outlives its page brings its open connections to a page that may have a new proxy.
pub fn keep_stores<'a>(views: impl Iterator<Item = &'a wry::WebView>) {
    use wry::WebViewExtMacOS;
    for view in views {
        // SAFETY: on the main thread, where the app's loop runs.
        std::mem::forget(unsafe { view.webview().configuration().websiteDataStore() });
    }
}
