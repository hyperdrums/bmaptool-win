//! POP-TECH theme: achromatic base, neon accents used only for meaning,
//! cut corners and hard offset shadows (after Notice-Me-Senpai's ui-design.md).
use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, Sense, Shadow, Shape,
    Stroke, Ui, Vec2, pos2, vec2,
};
use std::path::PathBuf;

pub const BG: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0A);
pub const PANEL: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x1E);
pub const ELEV: Color32 = Color32::from_rgb(0x30, 0x30, 0x30);
pub const LINE: Color32 = Color32::from_rgb(0x4A, 0x4A, 0x4A);
pub const TEXT: Color32 = Color32::WHITE;
pub const MUTED: Color32 = Color32::from_rgb(0xBD, 0xBD, 0xBD);
pub const LIME: Color32 = Color32::from_rgb(0xC8, 0xF0, 0x00);
pub const LIME_EDGE: Color32 = Color32::from_rgb(0x8F, 0xAE, 0x00);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x24, 0x42);
pub const DANGER_EDGE: Color32 = Color32::from_rgb(0xB3, 0x19, 0x2E);
pub const DANGER_TEXT: Color32 = Color32::from_rgb(0xFF, 0x62, 0x5C);
pub const SOON: Color32 = Color32::from_rgb(0xFF, 0xE0, 0x00);
pub const CREAM: Color32 = Color32::from_rgb(0xF5, 0xF1, 0xE7);
const SHADOW: Color32 = Color32::BLACK;

/// Corner cut for panels / small elements.
pub const CUT: f32 = 13.0;
pub const CUT_SM: f32 = 9.0;

pub fn bold() -> FontFamily {
    FontFamily::Name("pop-bold".into())
}
pub fn mono_bold() -> FontFamily {
    FontFamily::Name("pop-mono-bold".into())
}

/// Hexagon with the top-right and bottom-left corners cut off.
pub fn cut_poly(r: Rect, c: f32) -> Vec<Pos2> {
    let c = c.min(r.height() / 2.0).min(r.width() / 2.0);
    vec![
        r.left_top(),
        pos2(r.right() - c, r.top()),
        pos2(r.right(), r.top() + c),
        r.right_bottom(),
        pos2(r.left() + c, r.bottom()),
        pos2(r.left(), r.bottom() - c),
    ]
}
pub fn cut_shape(r: Rect, c: f32, fill: Color32) -> Shape {
    Shape::convex_polygon(cut_poly(r, c), fill, Stroke::NONE)
}

/// Loads Segoe UI / Consolas with Yu Gothic as the Japanese fallback; keeps
/// egui's bundled fonts last for emoji.
pub fn fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut load = |key: &str, file: &str| -> bool {
        match std::fs::read(PathBuf::from(&root).join("Fonts").join(file)) {
            Ok(b) => {
                defs.font_data
                    .insert(key.into(), egui::FontData::from_owned(b).into());
                true
            }
            Err(_) => false,
        }
    };
    let have = |ok: bool, k: &str| ok.then(|| k.to_owned());
    let ui = have(load("ui", "segoeui.ttf"), "ui");
    let ui_b = have(load("ui-bi", "segoeuiz.ttf"), "ui-bi");
    let mono = have(load("mono", "consola.ttf"), "mono");
    let mono_b = have(load("mono-bi", "consolaz.ttf"), "mono-bi");
    let jp = ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"]
        .iter()
        .find(|f| load("jp", f))
        .map(|_| "jp".to_owned());
    let jp_b = have(load("jp-b", "YuGothB.ttc"), "jp-b").or_else(|| jp.clone());

    let base = defs.families[&FontFamily::Proportional].clone();
    let chain = |a: &Option<String>, b: &Option<String>| -> Vec<String> {
        a.iter()
            .chain(b)
            .cloned()
            .chain(base.iter().cloned())
            .collect()
    };
    let prop = chain(&ui, &jp);
    let monos = chain(&mono, &jp);
    let bolds = chain(&ui_b, &jp_b);
    let mono_bolds = chain(&mono_b, &jp_b);
    defs.families.insert(FontFamily::Proportional, prop);
    defs.families.insert(FontFamily::Monospace, monos);
    defs.families.insert(bold(), bolds);
    defs.families.insert(mono_bold(), mono_bolds);
    ctx.set_fonts(defs);
}

pub fn apply(ctx: &egui::Context) {
    fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        let hard = Shadow {
            offset: [4, 4],
            blur: 0,
            spread: 0,
            color: SHADOW,
        };
        v.window_shadow = hard;
        v.popup_shadow = Shadow {
            offset: [3, 3],
            ..hard
        };
        v.extreme_bg_color = Color32::from_rgb(0x14, 0x14, 0x15);
        v.text_edit_bg_color = Some(ELEV);
        v.faint_bg_color = Color32::from_rgb(0x26, 0x26, 0x28);
        v.hyperlink_color = LIME;
        v.warn_fg_color = SOON;
        v.error_fg_color = DANGER_TEXT;
        v.weak_text_color = Some(MUTED);
        v.selection.bg_fill = Color32::from_rgb(0x4A, 0x5C, 0x00);
        v.selection.stroke = Stroke::new(2.0, LIME);
        v.text_cursor.stroke = Stroke::new(2.0, LIME);
        let w = &mut v.widgets;
        for wv in [
            &mut w.noninteractive,
            &mut w.inactive,
            &mut w.hovered,
            &mut w.active,
            &mut w.open,
        ] {
            wv.corner_radius = CornerRadius::ZERO;
            wv.expansion = 0.0;
            wv.fg_stroke = Stroke::new(1.0, TEXT);
        }
        w.noninteractive.bg_fill = PANEL;
        w.noninteractive.weak_bg_fill = PANEL;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.inactive.bg_fill = LINE;
        w.inactive.weak_bg_fill = ELEV;
        w.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x6A, 0x6A, 0x6A));
        w.hovered.bg_fill = LIME;
        w.hovered.weak_bg_fill = LINE;
        w.hovered.bg_stroke = Stroke::new(1.0, LIME);
        w.active.bg_fill = LIME;
        w.active.weak_bg_fill = LINE;
        w.active.bg_stroke = Stroke::new(2.0, LIME);
        w.open.bg_fill = ELEV;
        w.open.weak_bg_fill = ELEV;
        w.open.bg_stroke = Stroke::new(1.0, LIME);

        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 4.0);
        s.spacing.interact_size.y = 24.0;
        let mut sc = egui::style::ScrollStyle::thin();
        sc.bar_width = 8.0;
        sc.floating_width = 8.0;
        s.spacing.scroll = sc;
        s.text_styles.insert(
            egui::TextStyle::Monospace,
            FontId::new(12.5, FontFamily::Monospace),
        );
        s.text_styles.insert(
            egui::TextStyle::Body,
            FontId::new(13.5, FontFamily::Proportional),
        );
        s.text_styles.insert(
            egui::TextStyle::Button,
            FontId::new(13.5, FontFamily::Proportional),
        );
    });
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Achromatic plate; turns lime on hover.
    Normal,
    /// Coral plate for destructive actions; stays coral on hover.
    Danger,
}

/// Cut-corner button with a 3px edge, hard shadow and hover lift.
pub fn button(ui: &mut Ui, text: &str, kind: Kind) -> Response {
    let font = FontId::new(14.0, bold());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), TEXT);
    let pad = vec2(11.0, 4.0);
    let face = galley.size() + vec2(pad.x * 2.0, pad.y + 7.0);
    let (rect, resp) = ui.allocate_exact_size(face + vec2(3.0, 3.0), Sense::click());
    let enabled = ui.is_enabled();
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let hover = enabled && resp.hovered();
    let down = enabled && resp.is_pointer_button_down_on();
    let off = if down {
        vec2(2.0, 3.0)
    } else if hover {
        vec2(0.0, -2.0)
    } else {
        Vec2::ZERO
    };
    let base = Rect::from_min_size(rect.min, face);
    let f = base.translate(off);
    let (fill, edge, fg) = match (kind, hover || down) {
        (Kind::Normal, false) => (ELEV, LINE, TEXT),
        (Kind::Normal, true) => (LIME, LIME_EDGE, Color32::BLACK),
        (Kind::Danger, _) => (DANGER, DANGER_EDGE, TEXT),
    };
    let alpha = if enabled { 1.0 } else { 0.45 };
    let p = ui.painter();
    p.add(cut_shape(
        base.translate(vec2(3.0, 3.0)),
        CUT_SM,
        SHADOW.gamma_multiply(alpha),
    ));
    p.add(cut_shape(f, CUT_SM, edge.gamma_multiply(alpha)));
    let inner = Rect::from_min_max(f.min, f.max - vec2(3.0, 3.0));
    p.add(cut_shape(inner, CUT_SM - 1.5, fill.gamma_multiply(alpha)));
    let fg = if enabled { fg } else { fg.gamma_multiply(0.6) };
    p.galley(pos2(f.left() + pad.x, f.top() + pad.y - 0.5), galley, fg);
    resp
}

pub fn button_enabled(ui: &mut Ui, enabled: bool, text: &str, kind: Kind) -> Response {
    ui.add_enabled_ui(enabled, |ui| button(ui, text, kind))
        .inner
}

/// Square check box: lime when checked (accent-color), lime ring on hover.
pub fn check(ui: &mut Ui, value: &mut bool, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        FontId::new(13.5, FontFamily::Proportional),
        TEXT,
    );
    let bx = 16.0;
    let h = galley.size().y.max(bx);
    let (rect, mut resp) =
        ui.allocate_exact_size(vec2(bx + 8.0 + galley.size().x, h), Sense::click());
    let enabled = ui.is_enabled();
    if enabled && resp.clicked() {
        *value = !*value;
        resp.mark_changed();
    }
    let a = if enabled { 1.0 } else { 0.45 };
    let b = Rect::from_min_size(pos2(rect.left(), rect.center().y - bx / 2.0), vec2(bx, bx));
    let p = ui.painter();
    let hover = enabled && resp.hovered();
    if *value {
        p.rect_filled(b, 0.0, LIME.gamma_multiply(a));
        p.add(Shape::line(
            vec![
                pos2(b.left() + 3.5, b.center().y),
                pos2(b.left() + 6.5, b.bottom() - 4.0),
                pos2(b.right() - 3.5, b.top() + 4.0),
            ],
            Stroke::new(2.0, Color32::BLACK.gamma_multiply(a)),
        ));
    } else {
        p.rect_filled(b, 0.0, ELEV.gamma_multiply(a));
    }
    p.rect_stroke(
        b,
        0.0,
        Stroke::new(
            if hover { 2.0 } else { 1.0 },
            if hover { LIME } else { MUTED.gamma_multiply(a) },
        ),
        egui::StrokeKind::Inside,
    );
    p.galley(
        pos2(b.right() + 8.0, rect.center().y - galley.size().y / 2.0),
        galley,
        if enabled {
            TEXT
        } else {
            TEXT.gamma_multiply(0.5)
        },
    );
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Cut-corner panel with a 5px left rule and a dot pattern, titled with a
/// muted index and a bold label.
pub fn section<R>(ui: &mut Ui, index: &str, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let bg = ui.painter().add(Shape::Noop);
    let out = egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 18,
            right: 14,
            top: 10,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(index)
                        .font(FontId::new(12.0, mono_bold()))
                        .color(LIME),
                );
                ui.label(
                    egui::RichText::new(title)
                        .font(FontId::new(14.0, bold()))
                        .color(TEXT),
                );
            });
            ui.add_space(4.0);
            add(ui)
        });
    let r = out.response.rect;
    let mut shapes = vec![cut_shape(r, CUT, PANEL)];
    shapes.push(Shape::convex_polygon(
        vec![
            r.left_top(),
            pos2(r.left() + 5.0, r.top()),
            pos2(r.left() + 5.0, r.bottom() - CUT + 5.0),
            pos2(r.left(), r.bottom() - CUT),
        ],
        LINE,
        Stroke::NONE,
    ));
    let dot = LINE.gamma_multiply(0.6);
    let (x1, y0) = (r.right() - 10.0, r.top() + 4.0);
    let mut y = y0 + 6.0;
    while y < y0 + 84.0 && y < r.bottom() - 4.0 {
        let mut x = x1 - 84.0 + 6.0;
        while x < x1 {
            shapes.push(Shape::circle_filled(pos2(x, y), 1.0, dot));
            x += 12.0;
        }
        y += 12.0;
    }
    ui.painter().set(bg, Shape::Vec(shapes));
    ui.add_space(10.0);
    out.inner
}

/// Diagonal cream/charcoal hazard stripes (120deg, 11px cream / 6px gap).
pub fn hazard(p: &egui::Painter, r: Rect) {
    p.rect_filled(r, 0.0, BG);
    let slant = r.height() * 0.577;
    let (period, w) = (17.0 / 0.866, 11.0 / 0.866);
    let p = p.with_clip_rect(r);
    let mut x = r.left() - period;
    while x < r.right() + period {
        p.add(Shape::convex_polygon(
            vec![
                pos2(x + slant, r.top()),
                pos2(x + slant + w, r.top()),
                pos2(x + w, r.bottom()),
                pos2(x, r.bottom()),
            ],
            CREAM,
            Stroke::NONE,
        ));
        x += period;
    }
}

/// Title band: wordmark on the left, mono label on the right, hazard strip below.
pub fn title_band(ui: &mut Ui, label: &str) {
    let full = ui.max_rect();
    let p = ui.painter();
    p.rect_filled(full, 0.0, BG);
    let strip = Rect::from_min_max(pos2(full.left(), full.bottom() - 7.0), full.right_bottom());
    hazard(p, strip);
    let cy = (full.top() + strip.top()) / 2.0;
    let mut job = egui::text::LayoutJob::default();
    let fmt = |size: f32, fam: FontFamily, c: Color32, sp: f32| egui::TextFormat {
        font_id: FontId::new(size, fam),
        color: c,
        extra_letter_spacing: sp,
        valign: egui::Align::Center,
        ..Default::default()
    };
    job.append("/", 0.0, fmt(24.0, mono_bold(), LIME, 0.0));
    job.append("BMAP", 6.0, fmt(22.0, mono_bold(), TEXT, 1.0));
    job.append("TOOL", 0.0, fmt(22.0, mono_bold(), MUTED, 1.0));
    job.append("-WIN", 4.0, fmt(13.0, mono_bold(), LIME, 1.5));
    let g = p.layout_job(job);
    p.galley(pos2(full.left() + 12.0, cy - g.size().y / 2.0), g, TEXT);
    let mut job = egui::text::LayoutJob::default();
    job.append(label, 0.0, fmt(11.0, mono_bold(), MUTED, 1.4));
    let g = p.layout_job(job);
    p.galley(
        pos2(full.right() - 14.0 - g.size().x, cy - g.size().y / 2.0),
        g,
        MUTED,
    );
}

/// Banner for a warning: coral left rule on a faint coral wash.
pub fn alert(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let wash = Color32::from_rgb(0x28, 0x0D, 0x10);
    let bg = ui.painter().add(Shape::Noop);
    let r = egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 14,
            right: 10,
            top: 6,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(add);
        })
        .response
        .rect;
    ui.painter().set(
        bg,
        Shape::Vec(vec![
            Shape::rect_filled(r, 0.0, wash),
            Shape::rect_filled(
                Rect::from_min_max(r.left_top(), pos2(r.left() + 4.0, r.bottom())),
                0.0,
                DANGER,
            ),
        ]),
    );
}

/// Lime progress bar with moving stripes while running.
pub fn progress(ui: &mut Ui, frac: f32) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
    let p = ui.painter();
    p.add(cut_shape(r.translate(vec2(3.0, 3.0)), CUT_SM, SHADOW));
    p.add(cut_shape(r, CUT_SM, ELEV));
    let fw = r.width() * frac.clamp(0.0, 1.0);
    if fw > 0.5 {
        let f = Rect::from_min_size(r.min, vec2(fw, r.height()));
        let clip = p.with_clip_rect(f);
        clip.add(cut_shape(r, CUT_SM, LIME));
        let t = ui.input(|i| i.time) as f32;
        let shift = (t * 24.0) % 16.0;
        let mut x = r.left() - 32.0 + shift;
        while x < f.right() {
            clip.add(Shape::convex_polygon(
                vec![
                    pos2(x + 9.0, r.top()),
                    pos2(x + 15.0, r.top()),
                    pos2(x + 6.0, r.bottom()),
                    pos2(x, r.bottom()),
                ],
                LIME_EDGE,
                Stroke::NONE,
            ));
            x += 16.0;
        }
    }
    let txt = format!("{:.1}%", frac * 100.0);
    let font = FontId::new(12.0, mono_bold());
    let g = p.layout_no_wrap(txt, font, TEXT);
    let pos = pos2(
        r.right() - 8.0 - g.size().x,
        r.center().y - g.size().y / 2.0,
    );
    let fg = if pos.x + g.size().x < r.left() + fw {
        Color32::BLACK
    } else {
        TEXT
    };
    p.galley(pos, g, fg);
}

/// Small muted mono caption.
pub fn caption(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .font(FontId::new(11.0, FontFamily::Monospace))
        .color(MUTED)
}
