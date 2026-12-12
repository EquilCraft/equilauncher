//! Shared widgets: buttons, notes, banners, cards, dialogs, switches, heads,
//! scrollbars and the brand mark. Every one draws with the tokens of `theme`.

pub mod brand;
pub mod button;
pub mod card;
pub mod contacts;
pub mod details;
pub mod dialog;
pub mod error_dialog;
pub mod head;
pub mod note;
pub mod overlay;
pub mod scrollbar;
pub mod spinner;
pub mod switch;
pub mod tag;

use gpui::{App, ClickEvent, Window};

pub use brand::{
    BacklightImage, BrandFont, BrandFonts, Branding, Logo, backlight_box, brand_mark, demo_badge,
};
pub use button::{Button, ButtonKind};
pub use card::card;
pub use contacts::contacts;
pub use details::{SharedHandler, details};
pub use dialog::dialog;
pub use error_dialog::{ButtonHandler, DialogContent, error_dialog};
pub use head::{HeadSource, head};
pub use note::{NoteKind, banner, note};
pub use overlay::modal_overlay;
pub use scrollbar::{Scrollbars, scrollbars};
pub use spinner::spinner;
pub use switch::switch;
pub use tag::{TagKind, tag};

/// A click handler, as `Button::on_click` and the banner's close take it.
pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
/// A handler without an event, such as a modal's dismissal.
pub type Handler = Box<dyn Fn(&mut Window, &mut App) + 'static>;
