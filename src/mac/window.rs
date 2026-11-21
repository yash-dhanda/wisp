//! macOS window chrome: transparent title bar with the traffic lights over the sidebar.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSColor, NSWindow};
use objc2_foundation::NSArray;
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    platform::macos::{WindowBuilderExtMacOS, WindowExtMacOS},
    window::{Window, WindowBuilder},
};

/// Logical px kept clear above the page view (the profile's webview), under the title bar.
/// The sidebar always starts at the very top; only the page view is pushed down by this.
/// 0 because the transparent title bar only draws the traffic lights: webviews under it still
/// get every click, and the lights sit over the sidebar, never over the page.
pub const TITLEBAR: u32 = 0;

/// Sidebar ground from `ui.html` (sRGB), light and dark.
const GROUND_LIGHT: [u8; 3] = [0xeb, 0xea, 0xee];
const GROUND_DARK: [u8; 3] = [0x1e, 0x1e, 0x21];

/// Window options applied before the window is built.
pub fn configure(builder: WindowBuilder) -> WindowBuilder {
    builder
        // Title bar drawn over the content, with nothing in it but the traffic lights; the
        // sidebar's own 38 px `#drag` strip moves the window.
        .with_titlebar_transparent(true)
        .with_fullsize_content_view(true)
        .with_title_hidden(true)
        // tao (on each redraw of the content view) puts the close button's left edge at x and
        // makes the title bar container `button height + y` tall, pinned to the window top.
        // AppKit keeps the buttons a fixed distance above that container's bottom, so a
        // button's top lands at `y - that distance`. On macOS 27 the buttons are 14 px tall and
        // sit 9 px up (measured), so y = 21 puts them at 12..26 px from the top, centred in the
        // sidebar's 38 px strip. x = 14 is the strip's left inset from the shared contract.
        // ponytail: macOS 14 and 15 use a shorter title bar, so there the lights sit 2 to 4 px
        // low. Read the close button's frame at startup if that ever matters.
        .with_traffic_light_inset(LogicalPosition::new(14.0, 21.0))
        // The sidebar plus a page no narrower than a large phone, a width sites still lay out.
        .with_min_inner_size(LogicalSize::new(crate::SIDEBAR + 480, 480))
}

/// Anything that needs the built window (for example its background color).
/// The window paints its background wherever no webview has drawn yet (a live resize, launch),
/// so it uses the sidebar's ground instead of flashing white or black.
pub fn after_build(window: &Window) {
    // SAFETY: `ns_window()` is the NSWindow tao owns for `window`, alive for this whole call,
    // and main() runs this on the main thread, where AppKit objects may be used.
    let ns_window = unsafe { &*window.ns_window().cast::<NSWindow>() };
    ns_window.setBackgroundColor(Some(&ground()));
}

/// The sidebar ground as one color AppKit resolves for the current appearance, so switching
/// the system between light and dark repaints the window without any code here.
fn ground() -> Retained<NSColor> {
    let srgb = |[r, g, b]: [u8; 3]| {
        let unit = |v: u8| f64::from(v) / 255.0;
        NSColor::colorWithSRGBRed_green_blue_alpha(unit(r), unit(g), unit(b), 1.0)
    };
    let (light, dark) = (srgb(GROUND_LIGHT), srgb(GROUND_DARK));
    // SAFETY: AppKit's constant appearance names, valid for the life of the process.
    let (aqua, dark_aqua) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let names = NSArray::from_slice(&[aqua, dark_aqua]);
    let provider = RcBlock::new(move |appearance: NonNull<NSAppearance>| -> NonNull<NSColor> {
        // SAFETY: AppKit passes an appearance that is alive for the duration of the call.
        let appearance = unsafe { appearance.as_ref() };
        // Best match also maps high-contrast and vibrant variants onto light or dark.
        let best = appearance.bestMatchFromAppearancesWithNames(&names);
        NonNull::from(if best.is_some_and(|n| *n == *dark_aqua) { &*dark } else { &*light })
    });
    // SAFETY: the block returns one of the two colors it owns; they live as long as the block,
    // which the returned color keeps.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &provider) }
}
