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
use objc2_web_kit::WKWebsiteDataStore;
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};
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

// WebKit writes a new cookie to disk some ten seconds after a site sets it, and one not yet written is lost when
// its store is gone and wisp ends. So the store of a profile put to sleep is held a while, and a quit inside that
// time keeps it to the end. A page with a new proxy never gets a held store: it is given a store of its own.
thread_local!(static HELD: RefCell<Vec<([u8; 16], Instant, Retained<WKWebsiteDataStore>)>> = const { RefCell::new(Vec::new()) });

/// How long a store is held after its page closed.
pub const HELD_FOR: Duration = Duration::from_secs(60);

fn store(view: &wry::WebView) -> Retained<WKWebsiteDataStore> {
    use wry::WebViewExtMacOS;
    // SAFETY: on the main thread, where the app's loop runs.
    unsafe { view.webview().configuration().websiteDataStore() }
}

/// The page of the profile whose store is `id` is about to close.
pub fn hold(id: [u8; 16], view: &wry::WebView) {
    let_go_older(HELD_FOR);
    let store = store(view);
    HELD.with_borrow_mut(|held| {
        held.retain(|h| h.0 != id);
        held.push((id, Instant::now(), store));
    });
}

/// Let go of the stores held for `age` or longer.
pub fn let_go_older(age: Duration) {
    HELD.with_borrow_mut(|held| held.retain(|h| h.1.elapsed() < age));
}

/// Let go of one store, so that WebKit can remove it.
pub fn let_go(id: &[u8; 16]) {
    HELD.with_borrow_mut(|held| held.retain(|h| h.0 != *id));
}

/// Keep the data stores of these pages, and the held ones, until wisp ends. Only for quitting.
pub fn keep_stores<'a>(views: impl Iterator<Item = &'a wry::WebView>) {
    for view in views {
        std::mem::forget(store(view));
    }
    HELD.take().into_iter().for_each(|h| std::mem::forget(h.2));
}
