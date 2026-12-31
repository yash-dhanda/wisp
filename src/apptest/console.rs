//! The developer console on the Mac: docked under the page in front, and on nothing else.

use super::*;
use crate::mac::console;
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags as Mods, NSEventType, NSView};
use objc2_foundation::{NSPoint, NSRect, NSString};
use wry::WebViewExtMacOS;

/// Press a key as AppKit offers it to the menu bar. Whether an item took it.
fn press(key: &str, mods: Mods) -> bool {
    let mtm = objc2::MainThreadMarker::new().unwrap();
    let key = NSString::from_str(key);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::new(0.0, 0.0), mods, 0.0, 0, None, &key, &key, false, 0,
    );
    NSApplication::sharedApplication(mtm).mainMenu().zip(event).is_some_and(|(menu, event)| menu.performKeyEquivalent(&event))
}

/// Where the consoles on screen are in the window of `view`, whosever they are.
fn docked(view: &wry::WebView) -> Vec<NSRect> {
    fn look(v: &NSView, found: &mut Vec<NSRect>) {
        if v.isHidden() {
            return;
        }
        if v.class().name().to_string_lossy().contains("WKInspector") {
            return found.push(whole(v));
        }
        v.subviews().iter().for_each(|v| look(&v, found));
    }
    let mut found = Vec::new();
    if let Some(all) = view.webview().window().and_then(|w| w.contentView()) {
        look(&all, &mut found);
    }
    found
}

/// The frame of `v` in its window.
fn whole(v: &NSView) -> NSRect {
    v.convertRect_toView(v.bounds(), None)
}

impl Lab {
    pub(super) fn console(&mut self) -> Check {
        let base = self.site.base();
        crate::mac::menu::install(self.app.proxy.clone());
        let open = |lab: &Lab, name: &str| lab.app.live.get(name).is_some_and(|p| console::is_open(&p.view));
        let f12 = "\u{F70F}";
        self.check("F12, Cmd+Option+I, Ctrl+Option+I and the sidebar open the console under the page in front, and close it", |lab| {
            for name in ["inspected", "beside"] {
                lab.say(&format!("newprofile:{name}\tnone\t\t\t\t"))?;
                lab.say(&format!("go:{base}/{name}"))?;
                lab.settled(name)?;
            }
            lab.say("open:inspected")?;
            // WebKit docks it only where the page is large enough for both.
            lab.app.host.window.set_inner_size(tao::dpi::LogicalSize::new(1100.0, 750.0));
            lab.idle(500);
            lab.act(|app| app.layout())?;
            for (key, mods) in [(f12, Mods::empty()), (f12, Mods::Function), ("i", Mods::Command | Mods::Option), ("i", Mods::Control | Mods::Option)] {
                for want in [true, false] {
                    ensure(press(key, mods), &format!("nothing in the menu bar takes {key:?} {mods:?}"))?;
                    lab.until("the console", |app, _| (console::is_open(&app.live.get("inspected")?.view) == want).then_some(()))?;
                }
            }
            lab.click("$('o-console').click()")?;
            lab.until("the console", |app, _| console::is_open(&app.live.get("inspected")?.view).then_some(()))?;
            let page = lab.app.live["inspected"].view.webview();
            // SAFETY: a BOOL property of WKWebView, since macOS 13.3.
            let shared: bool = unsafe { objc2::msg_send![&*page, isInspectable] };
            ensure(!shared, "other apps, such as Safari, can look into the page")?;
            ensure(!open(lab, "beside") && !console::is_open(&lab.app.ui), "it opened on more than the page in front")
        })?;
        self.check("the page stays visible above it, beside the sidebar, also when the window changes size", |lab| {
            for size in [(1200.0, 800.0), (1000.0, 700.0), (1300.0, 850.0)] {
                lab.app.host.window.set_inner_size(tao::dpi::LogicalSize::new(size.0, size.1));
                lab.idle(800);
                lab.act(|app| app.layout())?;
                lab.idle(400);
                let view = &lab.app.live["inspected"].view;
                let (page, docks) = (whole(&view.webview()), docked(view));
                let [dock] = docks[..] else { return Err(format!("it is not docked in wisp's window: {docks:?}")) };
                let side = f64::from(crate::SIDEBAR);
                ensure(page.size.width >= size.0 - side - 1.0 && page.size.height > size.1 / 2.0, &format!("{size:?}: the page has {page:?}"))?;
                ensure(dock.origin.x >= side - 0.5 && dock.size.height > 100.0, &format!("{size:?}: the console has {dock:?}"))?;
                let apart = dock.origin.y + dock.size.height <= page.origin.y + 0.5 || page.origin.y + page.size.height <= dock.origin.y + 0.5;
                ensure(apart, &format!("{size:?}: it covers the page: {page:?} {dock:?}"))?;
            }
            Ok(())
        })?;
        self.check("another profile in front shows none of it, and it is there again on the way back", |lab| {
            lab.say("open:beside")?;
            lab.idle(600);
            let left = docked(&lab.app.live["beside"].view);
            ensure(left.is_empty(), &format!("the console of the profile before is still there: {left:?}"))?;
            let (page, all) = (whole(&lab.app.live["beside"].view.webview()), f64::from(lab.app.host.window.inner_size().to_logical::<f32>(lab.app.host.window.scale_factor()).height));
            ensure(page.size.height > all - 60.0, &format!("the other page has only {page:?} of {all}"))?;
            lab.say("open:inspected")?;
            lab.until("the console", |app, _| console::is_open(&app.live.get("inspected")?.view).then_some(()))?;
            ensure(docked(&lab.app.live["inspected"].view).len() == 1, "it is open but not on screen")?;
            lab.say("close:inspected")?;
            lab.idle(600);
            lab.say("open:beside")?;
            ensure(docked(&lab.app.live["beside"].view).is_empty(), "it outlives its profile's sleep")?;
            lab.say("del:inspected")?;
            lab.say("del:beside")
        })
    }
}
