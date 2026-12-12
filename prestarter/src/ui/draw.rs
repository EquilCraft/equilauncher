//! Drawing of the two screens (GUI design §6.7, mockups H1 and H3).
//!
//! The palette repeats the tokens of `crates/equil-ui/src/theme.rs`: that
//! crate is GPUI-based and cannot be shared with this egui workspace.

use eframe::egui::{
    Align2, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Rect,
    Response, Sense, Stroke, StrokeKind, TextureId, Ui, Vec2, pos2, vec2,
};

use equil_format::project::{EmbeddedFont, EmbeddedFontFile};

use super::text;
use crate::config::Branding;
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
/// The accent of a project that sets no `branding.gold`.
const DEFAULT_GOLD: [u8; 3] = [0xf0, 0xbb, 0x3b];
/// Share of white in the design's `gold_text`, percent.
const GOLD_TEXT_WHITE: u32 = 47;
/// Alpha of the progress fill, of 255.
const GOLD_FILL_ALPHA: u8 = 115;
const RED: Color32 = Color32::from_rgb(0xff, 0x64, 0x67);

const MARGIN: f32 = 24.0;
const MARK_TOP: f32 = 28.0;
/// The side of the mark. The logo is drawn on a square, so it fits the same
/// box as the tile.
const MARK_SIZE: f32 = 48.0;
const NAME_GAP: f32 = 10.0;
const NAME_LINE: f32 = 22.0;
const BAR_TOP: f32 = 126.0;
const BAR_HEIGHT: f32 = 36.0;
const BUTTON_HEIGHT: f32 = 32.0;

const REGULAR: &str = "inter-regular";
const LIGHT: &str = "inter-light";
const MEDIUM: &str = "inter-medium";
const SEMIBOLD: &str = "inter-semibold";

/// What the window shows besides the screens: the name and the accent.
#[derive(Debug, Clone)]
pub struct Look {
    pub name: String,
    pub ui_font: Option<EmbeddedFont>,
    /// The app icon, a PNG; none keeps eframe's own.
    pub icon_png: Option<&'static [u8]>,
    /// The logo, a PNG; none draws the "eq" tile.
    pub mark_png: Option<&'static [u8]>,
    /// The texture of `mark_png`, once the window loaded it.
    pub mark: Option<TextureId>,
    gold: Color32,
    gold_text: Color32,
    gold_fill: Color32,
}

impl Look {
    /// The name is `branding.name`, else `project_name`; the accent is
    /// `branding.gold`, else the default gold.
    pub fn new(project_name: &str, branding: &Branding) -> Self {
        let [r, g, b] = branding.gold.unwrap_or(DEFAULT_GOLD);
        let towards_white = |c: u8| {
            let mixed = (u32::from(c) * (100 - GOLD_TEXT_WHITE) + 255 * GOLD_TEXT_WHITE + 50) / 100;
            // At most 255 by construction.
            u8::try_from(mixed).unwrap_or(u8::MAX)
        };
        Self {
            name: branding
                .name
                .clone()
                .unwrap_or_else(|| project_name.to_owned()),
            ui_font: branding.ui_font,
            icon_png: branding.icon_png,
            mark_png: branding.mark_png,
            mark: None,
            gold: Color32::from_rgb(r, g, b),
            gold_text: Color32::from_rgb(towards_white(r), towards_white(g), towards_white(b)),
            gold_fill: Color32::from_rgba_unmultiplied(r, g, b, GOLD_FILL_ALPHA),
        }
    }
}

/// Window background, for eframe's clear colour.
pub const fn background() -> Color32 {
    BG
}

fn family(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

/// The index of the file whose weight is closest to `weight`; of two equally
/// close, the lighter. `None` if there are no files.
fn closest_face(files: &[EmbeddedFontFile], weight: u16) -> Option<usize> {
    files
        .iter()
        .enumerate()
        .min_by_key(|(i, f)| (f.weight.abs_diff(weight), f.weight, *i))
        .map(|(i, _)| i)
}

/// Installs the faces: Regular as the default, Light, Medium and SemiBold by
/// name. Each face is the project font's file of the closest weight, if the
/// project has a font, with the built-in Inter behind it; the built-in
/// fonts stay behind those as a last fallback.
pub fn install_fonts(ctx: &Context, ui_font: Option<&EmbeddedFont>) {
    ctx.set_fonts(font_definitions(ui_font));
}

fn font_definitions(ui_font: Option<&EmbeddedFont>) -> FontDefinitions {
    let faces: [(&str, u16, &'static [u8]); 4] = [
        (
            REGULAR,
            400,
            include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-Regular.ttf"),
        ),
        (
            LIGHT,
            300,
            include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-Light.ttf"),
        ),
        (
            MEDIUM,
            500,
            include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-Medium.ttf"),
        ),
        (
            SEMIBOLD,
            600,
            include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-SemiBold.ttf"),
        ),
    ];
    let mut fonts = FontDefinitions::default();
    for (name, weight, bytes) in faces {
        fonts
            .font_data
            .insert(name.to_owned(), FontData::from_static(bytes).into());
        let mut chain = Vec::new();
        if let Some(font) = ui_font
            && let Some(i) = closest_face(font.files, weight)
            && let Some(file) = font.files.get(i)
        {
            let key = project_key(i);
            fonts
                .font_data
                .insert(key.clone(), FontData::from_static(file.bytes).into());
            chain.push(key);
        }
        chain.push(name.to_owned());
        if name == REGULAR {
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .splice(0..0, chain);
        } else {
            chain.push(REGULAR.to_owned());
            fonts.families.insert(family(name), chain);
        }
    }
    fonts
}

fn project_key(file: usize) -> String {
    format!("project-{file}")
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
pub fn draw(ui: &mut Ui, look: &Look, lang: Lang, screen: Screen) -> Drawn {
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0, BG);
    draw_brand(ui, area, look);
    match screen {
        Screen::Progress(p) => {
            draw_progress(ui, area, look, lang, &p);
            Drawn::default()
        }
        Screen::Failed(failure) => draw_failure(ui, area, look, lang, failure),
    }
}

/// The logo, or the neutral "eq" tile without one, and the window's name.
fn draw_brand(ui: &Ui, area: Rect, look: &Look) {
    let painter = ui.painter();
    let mark = Rect::from_center_size(
        pos2(area.center().x, area.top() + MARK_TOP + MARK_SIZE / 2.0),
        Vec2::splat(MARK_SIZE),
    );
    if let Some(texture) = look.mark {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture, mark, uv, Color32::WHITE);
    } else {
        painter.rect_filled(mark, CornerRadius::same(10), RAISED);
        painter.text(
            mark.center(),
            Align2::CENTER_CENTER,
            "eq",
            font(20.0, SEMIBOLD),
            IVORY,
        );
    }
    painter.text(
        pos2(area.center().x, mark.bottom() + NAME_GAP + NAME_LINE / 2.0),
        Align2::CENTER_CENTER,
        &look.name,
        font(17.0, LIGHT),
        TEXT,
    );
}

fn draw_progress(ui: &Ui, area: Rect, look: &Look, lang: Lang, p: &Progress) {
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
        painter.rect_filled(filled, radius, look.gold_fill);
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
        look.gold_text,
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

fn draw_failure(ui: &mut Ui, area: Rect, look: &Look, lang: Lang, failure: Failure) -> Drawn {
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
        if button(ui, look, rect, label, primary).clicked() {
            drawn.choice = Some(choice);
        }
    }
    drawn
}

/// A 8 px-radius button: solid gold when primary, a ghost with a strong
/// outline otherwise.
fn button(ui: &mut Ui, look: &Look, rect: Rect, label: &str, primary: bool) -> Response {
    let response = ui.allocate_rect(rect, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let radius = CornerRadius::same(8);
    let label_color = if primary {
        painter.rect_filled(
            rect,
            radius,
            if hovered { look.gold_text } else { look.gold },
        );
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
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Shape, TextureId};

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

    fn look() -> Look {
        Look::new("EquilCraft", &Branding::default())
    }

    fn run_frame(ctx: &Context, lang: Lang, screen: Screen, events: Vec<Event>) -> Drawn {
        let mut drawn = Drawn::default();
        let look = look();
        let output = ctx.run_ui(input(events), |ui| {
            drawn = draw(ui, &look, lang, screen);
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
                install_fonts(&ctx, None);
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
        install_fonts(&ctx, None);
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
            install_fonts(&ctx, None);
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
        install_fonts(&ctx, None);
        let screen = Screen::Failed(Failure::Damaged);
        run_frame(&ctx, Lang::En, screen, Vec::new());
        let drawn = run_frame(&ctx, Lang::En, screen, click(pos2(190.0, 100.0)));
        assert_eq!(drawn.choice, None);
    }

    #[test]
    fn the_progress_screen_has_no_buttons_to_click() {
        let ctx = Context::default();
        install_fonts(&ctx, None);
        let screen = Screen::Progress(Progress::default());
        run_frame(&ctx, Lang::En, screen, Vec::new());
        let drawn = run_frame(&ctx, Lang::En, screen, click(pos2(190.0, 200.0)));
        assert_eq!(drawn.choice, None);
        assert!(drawn.buttons.is_empty());
    }

    fn file(weight: u16) -> EmbeddedFontFile {
        EmbeddedFontFile { weight, bytes: b"" }
    }

    #[test]
    fn the_face_is_the_closest_weight() {
        let files = [file(300), file(700), file(400)];
        assert_eq!(closest_face(&files, 400), Some(2));
        assert_eq!(closest_face(&files, 300), Some(0));
        assert_eq!(closest_face(&files, 600), Some(1));
        assert_eq!(closest_face(&files, 100), Some(0));
        assert_eq!(closest_face(&files, 900), Some(1));
    }

    #[test]
    fn a_tie_goes_to_the_lighter_file() {
        for files in [[file(300), file(500)], [file(500), file(300)]] {
            assert_eq!(
                closest_face(&files, 400).map(|i| files[i].weight),
                Some(300)
            );
        }
    }

    #[test]
    fn a_single_file_serves_every_weight_and_no_file_none() {
        let one = [file(700)];
        for weight in [300, 400, 500, 600] {
            assert_eq!(closest_face(&one, weight), Some(0));
        }
        assert_eq!(closest_face(&[], 400), None);
    }

    #[test]
    fn project_faces_come_before_inter() {
        static FILES: [EmbeddedFontFile; 2] = [
            EmbeddedFontFile {
                weight: 300,
                bytes: b"light",
            },
            EmbeddedFontFile {
                weight: 700,
                bytes: b"bold",
            },
        ];
        let font = EmbeddedFont {
            family: "Demo",
            files: &FILES,
        };
        let defs = font_definitions(Some(&font));
        let chain = |name: &str| defs.families[&family(name)].clone();
        assert_eq!(chain(LIGHT), ["project-0", LIGHT, REGULAR]);
        // 500 is as close to 300 as to 700: the lighter file.
        assert_eq!(chain(MEDIUM), ["project-0", MEDIUM, REGULAR]);
        assert_eq!(chain(SEMIBOLD), ["project-1", SEMIBOLD, REGULAR]);
        let proportional = &defs.families[&FontFamily::Proportional];
        assert_eq!(proportional[..2], ["project-0", REGULAR]);
        assert!(defs.font_data.contains_key("project-1"));
    }

    #[test]
    fn without_a_project_font_only_inter_is_used() {
        let defs = font_definitions(None);
        assert_eq!(defs.families[&family(LIGHT)], [LIGHT, REGULAR]);
        assert_eq!(defs.families[&FontFamily::Proportional][0], REGULAR);
        assert!(!defs.font_data.contains_key("project-0"));
    }

    #[test]
    fn a_project_font_runs_headless() {
        // egui reads the bytes at the first frame; bad ones must not panic the
        // window, but real ones are the Inter files themselves.
        static FILES: [EmbeddedFontFile; 1] = [EmbeddedFontFile {
            weight: 400,
            bytes: include_bytes!("../../../crates/equil-ui/assets/fonts/Inter-Regular.ttf"),
        }];
        let font = EmbeddedFont {
            family: "Demo",
            files: &FILES,
        };
        let ctx = Context::default();
        install_fonts(&ctx, Some(&font));
        for _ in 0..2 {
            run_frame(&ctx, Lang::En, Screen::Failed(Failure::Damaged), Vec::new());
        }
    }

    /// The rectangles painted with `texture` in a frame of `look`.
    fn painted_with(look: &Look, texture: TextureId) -> Vec<Rect> {
        let ctx = Context::default();
        install_fonts(&ctx, None);
        let screen = Screen::Progress(Progress::default());
        let mut output = ctx.run_ui(input(Vec::new()), |ui| {
            draw(ui, look, Lang::En, screen);
        });
        let shapes = std::mem::take(&mut output.shapes);
        output.drop_without_applying_deltas();
        shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Mesh(mesh) if mesh.texture_id == texture => Some(Rect::from_points(
                    &mesh.vertices.iter().map(|v| v.pos).collect::<Vec<_>>(),
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_logo_takes_the_place_of_the_tile() {
        let texture = TextureId::User(7);
        let mut look = look();
        assert!(painted_with(&look, texture).is_empty());
        look.mark = Some(texture);
        let mark = Rect::from_min_size(
            pos2((WINDOW_SIZE[0] - MARK_SIZE) / 2.0, MARK_TOP),
            Vec2::splat(MARK_SIZE),
        );
        assert_eq!(painted_with(&look, texture), [mark]);
    }

    #[test]
    fn the_look_takes_the_name_the_gold_and_the_icon() {
        let plain = look();
        assert_eq!(plain.name, "EquilCraft");
        assert_eq!(plain.gold, Color32::from_rgb(0xf0, 0xbb, 0x3b));
        assert_eq!(plain.gold_text, Color32::from_rgb(0xf7, 0xdb, 0x97));
        let branded = Look::new(
            "EquilCraft",
            &Branding {
                name: Some("Demo".to_owned()),
                gold: Some([0x10, 0x20, 0x30]),
                ui_font: None,
                icon_png: Some(b"icon"),
                mark_png: Some(b"mark"),
            },
        );
        assert!(plain.icon_png.is_none());
        assert!(plain.mark_png.is_none() && plain.mark.is_none());
        assert_eq!(branded.mark_png, Some(b"mark".as_slice()));
        // The texture comes only with the window.
        assert!(branded.mark.is_none());
        assert_eq!(branded.icon_png, Some(b"icon".as_slice()));
        assert_eq!(branded.name, "Demo");
        assert_eq!(branded.gold, Color32::from_rgb(0x10, 0x20, 0x30));
        assert_ne!(branded.gold_text, plain.gold_text);
    }
}
