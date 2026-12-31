//! The macOS menu bar. Without it Cmd+C, Cmd+V, Cmd+X and Cmd+A do nothing in a page: wry hands
//! a child webview's key equivalents to the main menu, and a bare AppKit app has none. tao 0.37
//! never sets a main menu itself (its menus moved to the separate `muda` crate), so this one stays.
//!
//! wisp's own shortcuts (switch profile, Cmd+1..9, reload, zoom, find...) live here too. On Linux
//! and Windows a script in each page catches them, but on macOS wry answers NO to
//! `performKeyEquivalent:` for child web views, so Cmd+key never reaches a page; the menu bar is
//! where AppKit offers it next.

use crate::Msg;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, Sel},
    sel,
};
use objc2_app_kit::{NSApplication, NSEventModifierFlags as Mods, NSMenu, NSMenuItem};
use objc2_foundation::NSString;
use tao::event_loop::EventLoopProxy;

/// wisp's own shortcuts, all with Cmd: (menu, title, word for `App::menu`, key). A menu item's tag
/// is its place in this list, which is how a click finds its word.
const SHORTCUTS: [(&str, &str, &str, &str); 24] = [
    ("View", "Reload Page", "reload", "r"),
    ("View", "Zoom In", "zoomin", "="),
    ("View", "Zoom Out", "zoomout", "-"),
    ("View", "Actual Size", "zoom0", "0"),
    ("View", "Find in Page…", "find", "f"),
    ("View", "Print…", "print", "p"),
    ("Go", "Copy Page Link", "copylink", "C"),
    ("View", "Run or Stop Script on This Page", "press", ""),
    ("View", "Show or Hide Console", "console", ""),
    ("Go", "Switch Profile…", "switcher", "k"),
    ("Go", "Open Location…", "address", "l"),
    ("Go", "Back", "back", "["),
    ("Go", "Forward", "fwd", "]"),
    ("Go", "Add or Remove Bookmark", "bookmark", "d"),
    ("Go", "Bookmarks and History…", "bookmarks", "y"),
    ("Go", "Awake Profile 1", "nth1", "1"),
    ("Go", "Awake Profile 2", "nth2", "2"),
    ("Go", "Awake Profile 3", "nth3", "3"),
    ("Go", "Awake Profile 4", "nth4", "4"),
    ("Go", "Awake Profile 5", "nth5", "5"),
    ("Go", "Awake Profile 6", "nth6", "6"),
    ("Go", "Awake Profile 7", "nth7", "7"),
    ("Go", "Awake Profile 8", "nth8", "8"),
    ("Go", "Awake Profile 9", "nth9", "9"),
];

/// AppKit's character for the F12 key.
const F12: &str = "\u{F70F}";

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `Target` has no `dealloc`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WispMenuTarget"]
    #[ivars = EventLoopProxy<Msg>]
    struct Target;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        /// The action of every item in `SHORTCUTS`: hand its word to the event loop.
        #[unsafe(method(wispShortcut:))]
        fn shortcut(&self, sender: Option<&NSMenuItem>) {
            let place = sender.and_then(|item| usize::try_from(item.tag()).ok());
            if let Some(&(_, _, word, _)) = place.and_then(|i| SHORTCUTS.get(i)) {
                let _ = self.ivars().send_event(Msg::Menu(word));
            }
        }
    }
);

/// Install wisp's menu bar. Called once on the main thread after the event loop is built and
/// before the window is created.
///
/// After the event loop, not before: building it makes tao's `NSApplication` subclass the shared
/// application, and an earlier `sharedApplication` call would create a plain one instead.
pub fn install(proxy: EventLoopProxy<Msg>) {
    let mtm = MainThreadMarker::new().expect("the menu bar is installed on the main thread");
    // A menu item holds its target weakly, so this one is kept for the life of the app.
    let target: &'static Target = Box::leak(Box::new({
        let this = Target::alloc(mtm).set_ivars(proxy);
        // SAFETY: NSObject's `init` on a freshly allocated object, as every subclass does.
        let this: Retained<Target> = unsafe { msg_send![super(this), init] };
        this
    }));
    let ours = |menu: &str| -> Vec<Retained<NSMenuItem>> {
        SHORTCUTS
            .iter()
            .enumerate()
            .filter(|(_, (m, ..))| *m == menu)
            .map(|(tag, &(_, title, _, key))| {
                let item = item(mtm, title, sel!(wispShortcut:), key, Mods::Command);
                item.setTag(tag as isize);
                // SAFETY: `Target` implements `wispShortcut:`, the action set just above.
                unsafe { item.setTarget(Some(target)) };
                item
            })
            .collect()
    };
    // The console's item has a key of another kind, and two more that only the hidden items below it hold.
    let console = |key: &str, mods: Mods| {
        let place = SHORTCUTS.iter().position(|(_, _, word, _)| *word == "console").unwrap_or(SHORTCUTS.len());
        let item = item(mtm, "Show or Hide Console", sel!(wispShortcut:), key, mods);
        item.setTag(place as isize);
        // SAFETY: as above.
        unsafe { item.setTarget(Some(target)) };
        item
    };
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
    let mut view = ours("View");
    view.pop(); // the console, which comes next with its own keys
    view.push(console("i", cmd | Mods::Option));
    for (key, mods) in [(F12, none), ("i", Mods::Control | Mods::Option)] {
        let more = console(key, mods);
        more.setHidden(true);
        more.setAllowsKeyEquivalentWhenHidden(true);
        view.push(more);
    }
    view.push(NSMenuItem::separatorItem(mtm));
    view.push(item(mtm, "Enter Full Screen", sel!(toggleFullScreen:), "f", cmd | Mods::Control));
    add_menu(&bar, "View", &view);
    add_menu(&bar, "Go", &ours("Go"));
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

/// A menu item with a nil target, so `action` goes to whatever in the responder chain handles it
/// (wisp's own shortcuts then get `Target` as their target).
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
