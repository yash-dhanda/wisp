//! The engine's own developer console, docked under the page it belongs to. WebKit offers it to an app through
//! `_inspector` only, which wry uses too.

use objc2::{MainThreadMarker, MainThreadOnly, class, msg_send, rc::Retained, runtime::AnyObject, sel};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use wry::{WebView, WebViewExtMacOS};

fn inspector(view: &WebView) -> Option<Retained<AnyObject>> {
    let page = view.webview();
    // SAFETY: asked first whether it is there; it takes nothing and returns an object or nil.
    unsafe {
        let there: bool = msg_send![&*page, respondsToSelector: sel!(_inspector)];
        if there { msg_send![&*page, _inspector] } else { None }
    }
}

pub fn is_open(view: &WebView) -> bool {
    // SAFETY: `isVisible` of WebKit's `_WKInspector` takes nothing and returns a BOOL.
    inspector(view).is_some_and(|i| unsafe { msg_send![&*i, isVisible] })
}

/// How high it is until the user drags it, which WebKit remembers. By itself it takes 500 points, most of a small window.
const HEIGHT: i32 = 280;

pub fn open(view: &WebView) {
    if let Some(i) = inspector(view) {
        let key = NSString::from_str("__WebInspectorPageGroupLevel1__.WebKit2InspectorAttachedHeight");
        // SAFETY: Foundation's own defaults, number and dictionary; a registered default is not saved, and counts
        // only where nothing is.
        unsafe {
            let number: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithInt: HEIGHT];
            let first: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionaryWithObject: &*number, forKey: &*key];
            let all: Retained<AnyObject> = msg_send![class!(NSUserDefaults), standardUserDefaults];
            let () = msg_send![&*all, registerDefaults: &*first];
        }
        // SAFETY: takes and returns nothing.
        unsafe { msg_send![&*i, showConsole] }
    }
}

pub fn close(view: &WebView) {
    if let Some(i) = inspector(view) {
        // SAFETY: takes and returns nothing.
        unsafe { msg_send![&*i, close] }
    }
}

/// The place of one profile's page in the window. The console docks into the view that holds the page's: in the
/// window's own it would lie over the sidebar too, and stay when another profile comes in front.
pub struct Pane(Retained<NSView>);

impl Pane {
    /// Around `view`, where it is now.
    pub fn around(view: &WebView) -> Option<Pane> {
        let (page, mtm) = (view.webview(), MainThreadMarker::new()?);
        // With the console wry also lets other apps look into the page (Safari's Develop menu). Ours does not need that.
        // SAFETY: a BOOL property of WKWebView, asked for first: it came with macOS 13.3.
        unsafe {
            let there: bool = msg_send![&*page, respondsToSelector: sel!(setInspectable:)];
            if there {
                let () = msg_send![&*page, setInspectable: false];
            }
        }
        // SAFETY: on the main thread; the window holds the view that holds the page's.
        let window = unsafe { page.superview() }?;
        let frame = page.frame();
        let pane = NSView::initWithFrame(NSView::alloc(mtm), frame);
        window.addSubview(&pane);
        page.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        pane.addSubview(&page); // takes it out of the window's
        page.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), frame.size));
        Some(Pane(pane))
    }

    pub fn show(&self, on: bool) {
        self.0.setHidden(!on);
    }

    /// `at`: counted from the window's top left.
    pub fn place(&self, at: wry::Rect) {
        // SAFETY: as above.
        let Some(window) = (unsafe { self.0.superview() }) else { return };
        let (from, size) = (at.position.to_logical::<f64>(1.0), at.size.to_logical::<f64>(1.0));
        let bottom = window.bounds().size.height - from.y - size.height;
        self.0.setFrame(NSRect::new(NSPoint::new(from.x, bottom), NSSize::new(size.width, size.height)));
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.0.removeFromSuperview();
    }
}
