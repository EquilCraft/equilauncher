//! The PRIMARY selection of X11 and Wayland: the text selected last, pasted
//! with a middle click. GPUI has it on Linux and FreeBSD only; elsewhere
//! these do nothing. Callers never hand a password over.

use gpui::App;

/// Offers `text` as the PRIMARY selection.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub fn write(text: String, cx: &App) {
    cx.write_to_primary(gpui::ClipboardItem::new_string(text));
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
pub fn write(_text: String, _cx: &App) {}

/// The text of the PRIMARY selection, if it holds any.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub fn read(cx: &App) -> Option<String> {
    cx.read_from_primary().and_then(|item| item.text())
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
pub fn read(_cx: &App) -> Option<String> {
    None
}
