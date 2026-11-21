//! The macOS menu bar. Without it Cmd+C, Cmd+V, Cmd+X and Cmd+A do nothing in a page: wry hands
//! a child webview's key equivalents to the main menu, and a bare AppKit app has none. tao 0.37
//! never sets a main menu itself (its menus moved to the separate `muda` crate), so this one stays.

use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::Sel, sel};
use objc2_app_kit::{NSApplication, NSEventModifierFlags as Mods, NSMenu, NSMenuItem};
use objc2_foundation::NSString;

/// Install wisp's menu bar. Called once on the main thread after the event loop is built and
/// before the window is created.
///
/// After the event loop, not before: building it makes tao's `NSApplication` subclass the shared
/// application, and an earlier `sharedApplication` call would create a plain one instead.
pub fn install() {
    let mtm = MainThreadMarker::new().expect("the menu bar is installed on the main thread");
    let cmd = Mods::Command;
    let none = Mods::empty();
    let bar = NSMenu::new(mtm);
    // Every item has a nil target, so AppKit sends its action up the responder chain: the focused
    // web view, then the key window, then the application. That is how WKWebView receives `copy:`.
    //
    // Quit and Close Window send `performClose:`, not `terminate:`. The key window then asks its
    // delegate `windowShouldClose:`, tao turns that into `CloseRequested`, and main.rs saves every
    // profile's last page before it exits. `terminate:` would end the process without saving.
    // ponytail: Quit acts on the key window, so with the About panel in front it closes the panel,
    // and while the window is minimized Quit is greyed out (the Dock's Quit still works, unsaved).
    add_menu(&bar, "wisp", &[
        item(mtm, "About wisp", sel!(orderFrontStandardAboutPanel:), "", none),
        NSMenuItem::separatorItem(mtm),
        item(mtm, "Hide wisp", sel!(hide:), "h", cmd),
        item(mtm, "Hide Others", sel!(hideOtherApplications:), "h", cmd | Mods::Option),
        item(mtm, "Show All", sel!(unhideAllApplications:), "", none),
        NSMenuItem::separatorItem(mtm),
        item(mtm, "Quit wisp", sel!(performClose:), "q", cmd),
    ]);
    add_menu(&bar, "Edit", &[
        item(mtm, "Undo", sel!(undo:), "z", cmd),
        item(mtm, "Redo", sel!(redo:), "z", cmd | Mods::Shift),
        NSMenuItem::separatorItem(mtm),
        item(mtm, "Cut", sel!(cut:), "x", cmd),
        item(mtm, "Copy", sel!(copy:), "c", cmd),
        item(mtm, "Paste", sel!(paste:), "v", cmd),
        item(mtm, "Select All", sel!(selectAll:), "a", cmd),
    ]);
    add_menu(&bar, "View", &[
        item(mtm, "Enter Full Screen", sel!(toggleFullScreen:), "f", cmd | Mods::Control),
    ]);
    let window = add_menu(&bar, "Window", &[
        item(mtm, "Minimize", sel!(performMiniaturize:), "m", cmd),
        item(mtm, "Zoom", sel!(performZoom:), "", none),
        NSMenuItem::separatorItem(mtm),
        item(mtm, "Close Window", sel!(performClose:), "w", cmd),
    ]);

    let app = NSApplication::sharedApplication(mtm);
    app.setMainMenu(Some(&bar));
    // Lets AppKit list the open windows at the bottom of this menu.
    app.setWindowsMenu(Some(&window));
}

/// Append a menu called `title` holding `items` to the menu bar, and return it.
fn add_menu(bar: &NSMenu, title: &str, items: &[Retained<NSMenuItem>]) -> Retained<NSMenu> {
    let title = NSString::from_str(title);
    let menu = NSMenu::initWithTitle(NSMenu::alloc(bar.mtm()), &title);
    for item in items {
        menu.addItem(item);
    }
    let holder = NSMenuItem::new(bar.mtm());
    holder.setTitle(&title);
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    menu
}

/// A menu item with a nil target, so `action` goes to whatever in the responder chain handles it.
/// `key` is the shortcut's key ("" for none), pressed together with `mods`.
fn item(mtm: MainThreadMarker, title: &str, action: Sel, key: &str, mods: Mods) -> Retained<NSMenuItem> {
    let (title, key) = (NSString::from_str(title), NSString::from_str(key));
    // SAFETY: `action` comes from `sel!`, so it is a valid registered selector, and every one used
    // here is a standard AppKit action that takes a single `sender` argument.
    let item =
        unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &title, Some(action), &key) };
    item.setKeyEquivalentModifierMask(mods);
    item
}
