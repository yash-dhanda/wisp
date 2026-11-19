//! macOS window chrome: transparent title bar with the traffic lights over the sidebar.
//! STUB: phase 3 fills this in. Keep these signatures.

use tao::window::{Window, WindowBuilder};

/// Logical px kept clear above the page view (the profile's webview), under the title bar.
/// The sidebar always starts at the very top; only the page view is pushed down by this.
pub const TITLEBAR: u32 = 0;

/// Window options applied before the window is built.
pub fn configure(builder: WindowBuilder) -> WindowBuilder {
    builder
}

/// Anything that needs the built window (for example its background color).
pub fn after_build(_window: &Window) {}
