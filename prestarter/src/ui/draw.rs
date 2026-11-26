//! Drawing of the two screens (GUI design §6.7, mockups H1 and H3).
//!
//! The palette repeats the tokens of `crates/equil-ui/src/theme.rs`: that
//! crate is GPUI-based and cannot be shared with this egui workspace.

use eframe::egui::{
    Align2, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Rect,
    Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use super::text;
use crate::model::{Choice, Failure, Lang, Progress, Screen};

/// The window's inner size, logical pixels.
pub const WINDOW_SIZE: [f32; 2] = [380.0, 236.0];

const BG: Color32 = Color32::from_rgb(0x02, 0x02, 0x02);
const SURFACE_2: Color32 = Color32::from_rgb(0x0e, 0x0e, 0x0f);
const RAISED: Color32 = Color32::from_rgb(0x15, 0x15, 0x15);
const LINE_STRONG: Color32 = Color32::from_rgb(0x3a, 0x33, 0x2a);
const TEXT: Color32 = Color32::from_rgb(0xec, 0xe8, 0xe1);
const IVORY: Color32 = Color32::from_rgb(0xe6, 0xdf, 0xd1);
const MUTED: Color32 = Color32::from_rgb(0x8f, 0x8b, 0x84);
const GOLD: Color32 = Color32::from_rgb(0xf0, 0xbb, 0x3b);
/// The gold mixed 47 % towards white (the design's `gold_text`).
const GOLD_TEXT: Color32 = Color32::from_rgb(0xf7, 0xdb, 0x97);
const GOLD_FILL: Color32 = Color32::from_rgba_premultiplied(108, 84, 27, 115);
const RED: Color32 = Color32::from_rgb(0xff, 0x64, 0x67);

const MARGIN: f32 = 24.0;
const MARK_TOP: f32 = 28.0;
const MARK_SIZE: f32 = 48.0;
const NAME_GAP: f32 = 10.0;
const NAME_LINE: f32 = 22.0;
const BAR_TOP: f32 = 126.0;
const BAR_HEIGHT: f32 = 36.0;
const BUTTON_HEIGHT: f32 = 32.0;

const LIGHT: &str = "inter-light";
const MEDIUM: &str = "inter-medium";
const SEMIBOLD: &str = "inter-semibold";

/// Window background, for eframe's clear colour.
pub const fn background() -> Color32 {
    BG
}

fn family(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

/// Installs Inter (Regular as the default, Light, Medium and SemiBold by
/// name). The built-in fonts stay behind them as a fallback.
pub fn install_fonts(ctx: &Context) {
    let faces: [(&str, &'static [u8]); 4] = [
        (
            "inter-regular",
            include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-Regular.ttf"),
        ),
        (
            LIGHT,
            include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-Light.ttf"),
        ),
        (
            MEDIUM,
            include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-Medium.ttf"),
        ),
        (
            SEMIBOLD,
            include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-SemiBold.ttf"),
        ),
    ];
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in faces {
        fonts
            .font_data
            .insert(name.to_owned(), FontData::from_static(bytes).into());
    }
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter-regular".to_owned());
    for name in [LIGHT, MEDIUM, SEMIBOLD] {
        fonts.families.insert(
            family(name),
            vec![name.to_owned(), "inter-regular".to_owned()],
        );
    }
    ctx.set_fonts(fonts);
}

fn font(size: f32, face: &str) -> FontId {
    FontId::new(size, family(face))
}

/// What one frame produced.
#[derive(Debug, Default)]
pub struct Drawn {
    /// The button clicked in this frame.
    pub choice: Option<Choice>,
    /// Where each button is, for tests.
    pub buttons: Vec<(Choice, Rect)>,
}

/// Draws `screen` over the whole of `ui`'s rectangle.
pub fn draw(ui: &mut Ui, project_name: &str, lang: Lang, screen: Screen) -> Drawn {
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0, BG);
    draw_brand(ui, area, project_name);
    match screen {
        Screen::Progress(p) => {
            draw_progress(ui, area, lang, &p);
            Drawn::default()
        }
        Screen::Failed(failure) => draw_failure(ui, area, lang, failure),
    }
}

/// The neutral "eq" mark and the project name. The branded logo comes with M8.
fn draw_brand(ui: &Ui, area: Rect, project_name: &str) {
    let painter = ui.painter();
    let mark = Rect::from_center_size(
        pos2(area.center().x, area.top() + MARK_TOP + MARK_SIZE / 2.0),
        Vec2::splat(MARK_SIZE),
    );
    painter.rect_filled(mark, CornerRadius::same(10), RAISED);
    painter.text(
        mark.center(),
        Align2::CENTER_CENTER,
        "eq",
        font(20.0, SEMIBOLD),
        IVORY,
    );
    painter.text(
        pos2(area.center().x, mark.bottom() + NAME_GAP + NAME_LINE / 2.0),
        Align2::CENTER_CENTER,
        project_name,
        font(17.0, LIGHT),
        TEXT,
    );
}

fn draw_progress(ui: &Ui, area: Rect, lang: Lang, p: &Progress) {
    let painter = ui.painter();
    let track = Rect::from_min_size(
        pos2(area.left() + MARGIN, area.top() + BAR_TOP),
        vec2(area.width() - 2.0 * MARGIN, BAR_HEIGHT),
    );
    let radius = CornerRadius::same(10);
    painter.rect_filled(track, radius, SURFACE_2);
    let filled = Rect::from_min_size(
        track.min,
        vec2(track.width() * text::fraction(p), track.height()),
    );
    if filled.width() > 0.0 {
        painter.rect_filled(filled, radius, GOLD_FILL);
    }
    painter.rect_stroke(
        track,
        radius,
        Stroke::new(1.0, LINE_STRONG),
        StrokeKind::Inside,
    );
    painter.text(
        pos2(track.right() - 14.0, track.center().y),
        Align2::RIGHT_CENTER,
        text::percent_text(p, lang),
        font(14.0, SEMIBOLD),
        GOLD_TEXT,
    );
    let left = track.left();
    painter.text(
        pos2(left, track.bottom() + 12.0),
        Align2::LEFT_TOP,
        text::downloading(lang),
        font(13.0, SEMIBOLD),
        IVORY,
    );
    painter.text(
        pos2(left, track.bottom() + 32.0),
        Align2::LEFT_TOP,
        text::progress_numbers(p, lang),
        font(12.0, MEDIUM),
        MUTED,
    );
}

fn draw_failure(ui: &mut Ui, area: Rect, lang: Lang, failure: Failure) -> Drawn {
    let cx = area.center().x;
    let title_y = area.top() + 142.0;
    let painter = ui.painter().clone();

    // A red "!" in a ring, then the title; the pair is centred as a whole.
    let title = painter.layout_no_wrap(
        text::failed_title(lang).to_owned(),
        font(14.0, SEMIBOLD),
        IVORY,
    );
    let icon = 16.0;
    let gap = 8.0;
    let left = cx - (icon + gap + title.size().x) / 2.0;
    let center = pos2(left + icon / 2.0, title_y);
    painter.circle_stroke(center, icon / 2.0 - 0.75, Stroke::new(1.5, RED));
    painter.line_segment(
        [center + vec2(0.0, -3.5), center + vec2(0.0, 0.5)],
        Stroke::new(1.5, RED),
    );
    painter.circle_filled(center + vec2(0.0, 3.5), 1.0, RED);
    painter.galley(
        pos2(left + icon + gap, title_y - title.size().y / 2.0),
        title,
        IVORY,
    );
    painter.text(
        pos2(cx, title_y + 24.0),
        Align2::CENTER_CENTER,
        text::failure_body(failure, lang),
        font(12.0, MEDIUM),
        MUTED,
    );

    let (close_w, retry_w, gap) = (88.0, 112.0, 10.0);
    let top = area.top() + 186.0;
    let close = Rect::from_min_size(
        pos2(cx - (close_w + gap + retry_w) / 2.0, top),
        vec2(close_w, BUTTON_HEIGHT),
    );
    let retry = Rect::from_min_size(pos2(close.right() + gap, top), vec2(retry_w, BUTTON_HEIGHT));
    let mut drawn = Drawn::default();
    let buttons = [
        (Choice::Close, close, text::close_label(lang), false),
        (Choice::Retry, retry, text::retry_label(lang), true),
    ];
    for (choice, rect, label, primary) in buttons {
        drawn.buttons.push((choice, rect));
        if button(ui, rect, label, primary).clicked() {
            drawn.choice = Some(choice);
        }
    }
    drawn
}

/// A 8 px-radius button: solid gold when primary, a ghost with a strong
/// outline otherwise.
fn button(ui: &mut Ui, rect: Rect, label: &str, primary: bool) -> Response {
    let response = ui.allocate_rect(rect, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let radius = CornerRadius::same(8);
    let label_color = if primary {
        painter.rect_filled(rect, radius, if hovered { GOLD_TEXT } else { GOLD });
        BG
    } else {
        if hovered {
            painter.rect_filled(rect, radius, RAISED);
        }
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, if hovered { MUTED } else { LINE_STRONG }),
            StrokeKind::Inside,
        );
        TEXT
    };
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font(13.0, SEMIBOLD),
        label_color,
    );
    if hovered {
        ui.set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
    }
    response
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    use super::*;

    fn input(events: Vec<Event>) -> RawInput {
        RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]),
            )),
            events,
            ..RawInput::default()
        }
    }

    fn run_frame(ctx: &Context, lang: Lang, screen: Screen, events: Vec<Event>) -> Drawn {
        let mut drawn = Drawn::default();
        let output = ctx.run_ui(input(events), |ui| {
            drawn = draw(ui, "EquilCraft", lang, screen);
        });
        output.drop_without_applying_deltas();
        drawn
    }

    fn click(pos: Pos2) -> Vec<Event> {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        vec![Event::PointerMoved(pos), button(true), button(false)]
    }

    fn all_screens() -> Vec<Screen> {
        vec![
            Screen::Progress(Progress::default()),
            Screen::Progress(Progress {
                done: 15_623_373,
                total: 25_165_824,
                bytes_per_sec: 3_355_443,
            }),
            Screen::Progress(Progress {
                done: 10,
                total: 10,
                bytes_per_sec: 0,
            }),
            Screen::Failed(Failure::Damaged),
            Screen::Failed(Failure::Unavailable),
        ]
    }

    #[test]
    fn every_screen_runs_headless_in_both_languages() {
        for lang in [Lang::En, Lang::Ru] {
            for screen in all_screens() {
                let ctx = Context::default();
                install_fonts(&ctx);
                // Two passes: the first one only builds the fonts.
                for _ in 0..2 {
                    let drawn = run_frame(&ctx, lang, screen, Vec::new());
                    assert_eq!(drawn.choice, None);
                    let expected = usize::from(matches!(screen, Screen::Failed(_))) * 2;
                    assert_eq!(drawn.buttons.len(), expected, "{screen:?}");
                }
            }
        }
    }

    #[test]
    fn buttons_stay_inside_the_window() {
        let ctx = Context::default();
        install_fonts(&ctx);
        let drawn = run_frame(&ctx, Lang::Ru, Screen::Failed(Failure::Damaged), Vec::new());
        let window = Rect::from_min_size(Pos2::ZERO, vec2(WINDOW_SIZE[0], WINDOW_SIZE[1]));
        for (_, rect) in drawn.buttons {
            assert!(window.contains_rect(rect), "{rect:?}");
        }
    }

    #[test]
    fn clicking_a_button_maps_to_its_choice() {
        for (target, expected) in [
            (Choice::Retry, Choice::Retry),
            (Choice::Close, Choice::Close),
        ] {
            let ctx = Context::default();
            install_fonts(&ctx);
            let screen = Screen::Failed(Failure::Unavailable);
            let first = run_frame(&ctx, Lang::En, screen, Vec::new());
            let rect = first
                .buttons
                .iter()
                .find(|(c, _)| *c == target)
                .map(|(_, r)| *r)
                .expect("button drawn");
            let drawn = run_frame(&ctx, Lang::En, screen, click(rect.center()));
            assert_eq!(drawn.choice, Some(expected));
        }
    }

    #[test]
    fn clicking_outside_the_buttons_chooses_nothing() {
        let ctx = Context::default();
        install_fonts(&ctx);
        let screen = Screen::Failed(Failure::Damaged);
        run_frame(&ctx, Lang::En, screen, Vec::new());
        let drawn = run_frame(&ctx, Lang::En, screen, click(pos2(190.0, 100.0)));
        assert_eq!(drawn.choice, None);
    }

    #[test]
    fn the_progress_screen_has_no_buttons_to_click() {
        let ctx = Context::default();
        install_fonts(&ctx);
        let screen = Screen::Progress(Progress::default());
        run_frame(&ctx, Lang::En, screen, Vec::new());
        let drawn = run_frame(&ctx, Lang::En, screen, click(pos2(190.0, 200.0)));
        assert_eq!(drawn.choice, None);
        assert!(drawn.buttons.is_empty());
    }
}
