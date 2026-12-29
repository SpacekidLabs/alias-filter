//! ALIAS FILTER's window, from NAPKIN "ALIAS FILTER · mockups" round 1, layout 1 Wall, in ALIAS's
//! inks: cream paper, red and blue printed over each other.
//!
//! The screen is the incoming sound's spectrum, folded the way the engine folds it: red stayed
//! where it was, blue bounced, pale shows where the bounced part came from. Drag the ceiling, and
//! with FLOOR on, the red floor line. Under it: Ceiling, Reso, Wide, Mix, Output, Floor.
//! Header (mockups round 2, slim header): the title, a hairline and the SpaceKidLabs logo as in
//! the sister plugins, BYPASS, then the preset (its menu also saves). Bypassed, everything under
//! the header steps back. No tooltips, as in ALIAS.
//!
//! Laid out at 460 × 316 points and zoomed to the window.

use crate::ceiling::{fold, Controls, MAX_CEILING, MIN_CEILING};
use crate::presets::{self, differs, Library, Preset, FACTORY};
use crate::update_check::{BannerStyle, UpdateCheck};
use crate::{hz, to_hz, to_oct, AliasFilterParams, Shared, SCOPE};
use nih_plug::prelude::*;
use nih_plug_egui::{create_egui_editor, egui::*, EguiState};
use std::f32::consts::PI;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LAYOUT_W: f32 = 460.;
const LAYOUT_H: f32 = 316.;
pub const WIDTH: f32 = 552.;
pub const HEIGHT: f32 = 379.;
const MIN_WIDTH: f32 = 414.;
const MAX_WIDTH: f32 = 1380.;

const PAPER: Color32 = Color32::from_rgb(243, 236, 220);
const BLUE: Color32 = Color32::from_rgb(31, 58, 168);
const RED: Color32 = Color32::from_rgb(255, 74, 61);
const PINK: Color32 = Color32::from_rgb(244, 220, 204);
const GREY: Color32 = Color32::from_rgb(228, 224, 216);
const HOVER: Color32 = Color32::from_rgb(214, 214, 222);
/// Red under blue.
const BOTH: Color32 = Color32::from_rgb(31, 17, 40);
/// Blue at 16 % on the grey, for where the sound came from.
const PALE: Color32 = Color32::from_rgb(196, 197, 208);

// The header.
const HEAD: f32 = 44.;
const BYPASS_X: f32 = 226.;
const BYPASS_W: f32 = 58.;
const PRESET_X: f32 = 292.;
const PRESET_W: f32 = 152.;
const BAR_Y: f32 = 10.;
const BAR_H: f32 = 24.;

// The screen.
const SX: f32 = 16.;
const SY: f32 = HEAD;
const SW: f32 = 428.;
const SH: f32 = 150.;
const LO: f32 = 50.;
const HI: f32 = 20_000.;
const BANDS: usize = 48;
const FFT: usize = 4096;
const BAR: f32 = 88.;
/// The bars' range in dB.
const RANGE: f32 = 66.;

enum Popup {
    None,
    Menu,
    Save(String),
}

struct View {
    library: Library,
    popup: Popup,
    loaded: Option<Preset>,
    /// Bar heights 0..1: straight, bounced, and what was taken from elsewhere.
    bars: [[f32; 3]; BANDS],
    /// When the bars last moved.
    ticked: Option<Instant>,
    read_at: u64,
    moved: Instant,
    re: Vec<f32>,
    im: Vec<f32>,
    /// The Hann window, worked out once.
    hann: Vec<f32>,
}

impl View {
    fn new(library: Library) -> Self {
        Self { library, popup: Popup::None, loaded: None, bars: [[0.; 3]; BANDS], ticked: None, read_at: 0, moved: Instant::now(), re: vec![0.; FFT], im: vec![0.; FFT], hann: (0..FFT).map(|i| 0.5 - 0.5 * (2. * PI * i as f32 / FFT as f32).cos()).collect() }
    }
}

pub fn create(p: Arc<AliasFilterParams>, shared: Arc<Shared>) -> Option<Box<dyn Editor>> {
    let window = p.editor_state.clone();
    let view = View::new(Library::user());
    create_egui_editor(
        p.editor_state.clone(),
        (view, UpdateCheck::new("alias-filter", "ALIAS FILTER", env!("CARGO_PKG_VERSION"))),
        |ctx, _| style(ctx),
        move |ctx, setter, (view, update)| {
            ctx.request_repaint_after(Duration::from_millis(30));
            let zoom = zoom_for(window.size().0);
            if (ctx.zoom_factor() - zoom).abs() > f32::EPSILON {
                ctx.set_zoom_factor(zoom);
            }
            if view.loaded.is_none() {
                let name = p.preset.read().map(|n| n.trim_end_matches('*').to_string()).unwrap_or_default();
                view.loaded = find(&view.library, &name).or_else(|| Some(presets::capture(&p)));
            }
            // Dev app only: start on a preset, or with its menu open, for screenshots.
            #[cfg(feature = "demo")]
            if let Some(n) = std::env::var("ALIAS_FILTER_PRESET").ok().and_then(|n| n.parse().ok()) {
                std::env::remove_var("ALIAS_FILTER_PRESET");
                load(setter, &p, view, n);
                if std::env::var("ALIAS_FILTER_MENU").is_ok() {
                    view.popup = Popup::Menu;
                }
            }
            window_contents(ctx, setter, &p, &shared, view);
            resize_corner(ctx, &window);
            update.show(ctx, BannerStyle { fill: PAPER, ink: BLUE, accent: RED, line: BLUE });
        },
    )
}

fn window_contents(ctx: &Context, setter: &ParamSetter, p: &AliasFilterParams, shared: &Shared, view: &mut View) {
    CentralPanel::default().frame(Frame::NONE.fill(PAPER)).show(ctx, |ui| {
        let o = ui.max_rect().min;
        screen(ui, o, setter, p, shared, view);
        controls(ui, o, setter, p);
        if p.bypass.value() {
            // Bypassed: everything under the header steps back.
            ui.painter().rect_filled(Rect::from_min_size(o + vec2(0., HEAD), vec2(LAYOUT_W, LAYOUT_H - HEAD)), 0, PAPER.gamma_multiply(0.55));
        }
        header(ui, o, setter, p, view);
    });
}

fn find(library: &Library, name: &str) -> Option<Preset> {
    FACTORY.iter().find(|q| q.name == name).cloned().or_else(|| library.entries.iter().find(|e| e.name == name).map(|e| e.preset.clone()))
}

fn style(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("grotesk".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/space-grotesk-latin-700-normal.ttf"))));
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.entry(fam).or_default().insert(0, "grotesk".into());
    }
    // Space Mono, for the SpaceKidLabs logo only.
    fonts.font_data.insert("mono".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/space-mono-latin-400-normal.ttf"))));
    fonts.families.insert(FontFamily::Name("mono".into()), vec!["mono".into()]);
    ctx.set_fonts(fonts);
    let mut style = (*ctx.style()).clone();
    style.visuals = Visuals::light();
    let v = &mut style.visuals;
    v.override_text_color = Some(BLUE);
    v.panel_fill = PAPER;
    v.window_fill = PAPER;
    v.extreme_bg_color = GREY;
    v.selection.bg_fill = RED.gamma_multiply(0.4);
    v.selection.stroke = Stroke::new(1., BLUE);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
        w.corner_radius = CornerRadius::same(10);
        w.weak_bg_fill = GREY;
        w.fg_stroke = Stroke::new(1.5, BLUE);
    }
    v.widgets.hovered.weak_bg_fill = HOVER;
    ctx.set_style(style);
}

fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

fn set<P: Param>(setter: &ParamSetter, p: &P, v: P::Plain) {
    setter.begin_set_parameter(p);
    setter.set_parameter(p, v);
    setter.end_set_parameter(p);
}

/// Drag up or right, scroll, Shift for fine, double-click to reset.
fn turn<P: Param>(ui: &mut Ui, setter: &ParamSetter, p: &P, rect: Rect) -> Response {
    let response = ui.interact(rect, Id::new(("turn", p.name())), Sense::click_and_drag());
    let id = response.id.with("drag");
    if response.drag_started() {
        setter.begin_set_parameter(p);
        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(rect.center());
        ui.data_mut(|d| d.insert_temp(id, (p.unmodulated_normalized_value(), origin)));
    }
    if response.dragged() || response.drag_stopped() {
        let sens = if ui.input(|i| i.modifiers.shift) { 0.0008 } else { 0.005 };
        if let (Some((value, prev)), Some(pos)) = (ui.data(|d| d.get_temp::<(f32, Pos2)>(id)), response.interact_pointer_pos()) {
            let delta = pos - prev;
            let value = (value + (delta.x - delta.y) * sens).clamp(0., 1.);
            setter.set_parameter_normalized(p, value);
            ui.data_mut(|d| d.insert_temp(id, (value, pos)));
        }
    }
    if response.drag_stopped() {
        setter.end_set_parameter(p);
        ui.data_mut(|d| d.remove::<(f32, Pos2)>(id));
    }
    if response.hovered() {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll != 0. {
            let sens = if ui.input(|i| i.modifiers.shift) { 0.0001 } else { 0.001 };
            set(setter, p, p.preview_plain((p.unmodulated_normalized_value() + scroll * sens).clamp(0., 1.)));
        }
    }
    if response.double_clicked() {
        set(setter, p, p.default_plain_value());
    }
    response
}

/// ALIAS's knob: a red disc printed a little off its blue outline, a blue pointer, name and value.
fn knob<P: Param>(ui: &mut Ui, setter: &ParamSetter, p: &P, c: Pos2, r: f32, label: &str) {
    let half = (r + 12.).min(30.);
    let response = turn(ui, setter, p, Rect::from_min_max(c - vec2(half, r + 4.), c + vec2(half, r + 36.)));
    let hot = response.hovered() || response.dragged();
    let a = PI * 0.75 + PI * 1.5 * p.unmodulated_normalized_value();
    let painter = ui.painter();
    painter.circle_filled(c + vec2(r * 0.09, r * 0.07), r, if hot { Color32::from_rgb(236, 62, 50) } else { RED });
    painter.circle_stroke(c, r, Stroke::new(2.5, BLUE));
    painter.line_segment([c, c + vec2(a.cos(), a.sin()) * (r - 1.)], Stroke::new(3., BLUE));
    painter.circle_filled(c, 2.4, BLUE);
    painter.text(c + vec2(0., r + 13.), Align2::CENTER_CENTER, label, font(11.), BLUE);
    painter.text(c + vec2(0., r + 28.), Align2::CENTER_CENTER, p.normalized_value_to_string(p.unmodulated_normalized_value(), true), font(12.), BLUE);
}

fn controls(ui: &mut Ui, o: Pos2, setter: &ParamSetter, p: &AliasFilterParams) {
    let at = |x: f32, y: f32| o + vec2(x, y);
    knob(ui, setter, &p.ceiling, at(62., 240.), 30., "CEILING");
    knob(ui, setter, &p.reso, at(160., 240.), 20., "RESO");
    knob(ui, setter, &p.wide, at(222., 240.), 20., "WIDE");
    knob(ui, setter, &p.mix, at(284., 240.), 20., "MIX");
    knob(ui, setter, &p.output, at(346., 240.), 20., "OUTPUT");
    let on = p.floor.value();
    let r = Rect::from_min_size(at(380., 227.), vec2(64., 26.));
    let resp = ui.interact(r, Id::new("floor"), Sense::click());
    let fill = if on { BLUE } else if resp.hovered() { HOVER } else { GREY };
    ui.painter().rect_filled(r, 13, fill);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, "FLOOR", font(12.), if on { PAPER } else { BLUE });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() {
        set(setter, &p.floor, !on);
    }
    if on {
        // The floor's height; drag it, or the red line.
        let c = at(412., 266.);
        let resp = turn(ui, setter, &p.floor_oct, Rect::from_center_size(c, vec2(64., 20.)));
        let v = to_hz(p.ceiling.value()) * (-p.floor_oct.value()).exp2();
        ui.painter().text(c, Align2::CENTER_CENTER, hz(v), font(12.), if resp.hovered() || resp.dragged() { RED } else { BLUE });
    }
}

// ---------------------------------------------------------------- the screen

fn along(f: f32) -> f32 {
    (f.max(LO * 0.5) / LO).ln() / (HI / LO).ln()
}

/// Adds `power` at `f` to the bands, shared between the two nearest.
fn put(bands: &mut [[f32; 3]; BANDS], kind: usize, f: f32, power: f32) {
    let x = along(f) * (BANDS - 1) as f32;
    if x <= -1. || x >= BANDS as f32 {
        return;
    }
    let k = x.floor();
    let t = x - k;
    for (i, w) in [(k, 1. - t), (k + 1., t)] {
        if i >= 0. && i < BANDS as f32 {
            bands[i as usize][kind] += power * w;
        }
    }
}

/// The input's spectrum, folded as the engine folds it.
fn analyse(view: &mut View, shared: &Shared, c: &Controls) {
    let written = shared.written.load(Relaxed);
    if written != view.read_at {
        view.read_at = written;
        view.moved = Instant::now();
    }
    let mut bands = [[0f32; 3]; BANDS];
    if written > 0 && view.moved.elapsed() < Duration::from_millis(200) {
        let sr = f32::from_bits(shared.sample_rate.load(Relaxed));
        let start = written as usize + SCOPE - FFT;
        for i in 0..FFT {
            view.re[i] = f32::from_bits(shared.input[(start + i) % SCOPE].load(Relaxed)) * view.hann[i];
            view.im[i] = 0.;
        }
        fft(&mut view.re, &mut view.im);
        let stereo = shared.stereo.load(Relaxed);
        let bin = sr / FFT as f32;
        let level = (4. / FFT as f32).powi(2);
        // Each side's ceiling, floor, and the peak Reso puts just under the ceiling.
        let sides = [0, 1].map(|side| {
            let ceiling = c.ceiling_of(side, stereo, sr);
            (ceiling, c.floor.then(|| ceiling * (-c.floor_oct).exp2()), ceiling * 0.94)
        });
        // Without Wide both sides are the same: work out one, count it whole.
        let (sides, share) = if sides[0] == sides[1] { (&sides[..1], 1.) } else { (&sides[..], 0.5) };
        for k in 1..FFT / 2 {
            // A sine of level 1 comes out as 1 (Hann: half, times N/2; spread over 1.5 bins).
            let power = (view.re[k].powi(2) + view.im[k].powi(2)) * level / 1.5;
            if power < 1e-10 {
                continue;
            }
            // Low bins are wider than a band: spread them out.
            let parts = if k < 60 { 6 } else { 1 };
            for j in 0..parts {
                let f = (k as f32 - 0.5 + (j as f32 + 0.5) / parts as f32) * bin;
                let mut bounced = false;
                for &(ceiling, floor, e) in sides {
                    let (to, n) = fold(f, ceiling, floor);
                    let peak = 1. + 4. * c.reso / (1. + ((to / e - e / to) * (4. + 8.3 * c.reso)).powi(2));
                    put(&mut bands, (n > 0) as usize, to, power * peak * peak * share / parts as f32);
                    bounced |= n > 0;
                }
                if bounced {
                    put(&mut bands, 2, f, power / parts as f32);
                }
            }
        }
    }
    for (now, new) in view.bars.iter_mut().zip(bands) {
        for (v, p) in now.iter_mut().zip(new) {
            let h = ((10. * (p + 1e-12).log10() + RANGE) / RANGE).clamp(0., 1.);
            *v = if h > *v { *v + (h - *v) * 0.84 } else { (*v * 0.74).max(h) };
            if *v < 0.01 {
                *v = 0.;
            }
        }
    }
}

fn screen(ui: &mut Ui, o: Pos2, setter: &ParamSetter, p: &AliasFilterParams, shared: &Shared, view: &mut View) {
    let c = Controls {
        ceiling: to_hz(p.ceiling.value()),
        reso: p.reso.value() / 100.,
        wide: p.wide.value() / 100.,
        mix: p.mix.value() / 100.,
        floor: p.floor.value(),
        floor_oct: p.floor_oct.value(),
    };
    // The bars move about 33 times a second. In between nothing is drawn, unless a control moves.
    if view.ticked.is_none_or(|t| t.elapsed() >= Duration::from_millis(25)) {
        view.ticked = Some(Instant::now());
        analyse(view, shared, &c);
    }
    let r = Rect::from_min_size(o + vec2(SX, SY), vec2(SW, SH));
    let (x0, span, base) = (r.left() + 14., SW - 28., r.bottom() - 14.);
    let x = |f: f32| x0 + along(f) * span;
    let (cx, fx) = (x(c.ceiling), x(c.floor_hz()).max(r.left() + 5.));

    // Paper under the ceiling (and over the floor) is pink, the rest grey.
    let painter = ui.painter().with_clip_rect(r);
    painter.rect_filled(r, 16, GREY);
    let open = Rect::from_min_max(pos2(if c.floor { fx } else { r.left() }, r.top()), pos2(cx, r.bottom()));
    painter.with_clip_rect(open).rect_filled(r, 16, PINK);

    let bar = |cx: f32, h: f32, w: f32, col: Color32| {
        if h > 0.5 {
            painter.rect_filled(Rect::from_min_max(pos2(cx - w / 2., base - h), pos2(cx + w / 2., base)), 2, col);
        }
    };
    for (i, [red, blue, from]) in view.bars.iter().enumerate() {
        let bx = x0 + span * i as f32 / (BANDS - 1) as f32;
        bar(bx, from * BAR, 4.6, PALE);
        // Blue is printed a little beside red, so both read; where they overlap it is dark.
        let (a, b) = (red * BAR, blue * BAR);
        bar(bx - 1.7, a, 4.6, RED);
        bar(bx + 1.7, b, 4.6, BLUE);
        bar(bx, a.min(b), 1.2, BOTH);
    }
    painter.line_segment([pos2(x0, base), pos2(x0 + span, base)], Stroke::new(1.5, BLUE));

    // Before the ceiling's number and the L and R, so it goes behind them when the two lines are close.
    if c.floor {
        painter.line_segment([pos2(fx, r.top() + 12.), pos2(fx, base)], Stroke::new(3., RED));
    }

    let split = shared.stereo.load(Relaxed) && c.wide > 0.004;
    if split {
        for (side, name) in ["L", "R"].into_iter().enumerate() {
            let sx = x(c.ceiling_of(side, true, 96_000.)).clamp(r.left() + 5., r.right() - 5.);
            painter.line_segment([pos2(sx, r.top() + 24.), pos2(sx, base)], Stroke::new(3., BLUE));
            // Close together, the names step apart.
            let gap = (x(c.ceiling_of(1, true, 96_000.)) - x(c.ceiling_of(0, true, 96_000.))).max(0.);
            let push = ((11. - gap) / 2.).max(0.) * if side == 0 { -1. } else { 1. };
            painter.text(pos2(sx + push, r.top() + 15.), Align2::CENTER_CENTER, name, font(11.), BLUE);
        }
    } else {
        painter.line_segment([pos2(cx, r.top() + 24.), pos2(cx, base)], Stroke::new(3., BLUE));
        let tag = Rect::from_center_size(pos2(cx.clamp(r.left() + 40., r.right() - 40.), r.top() + 17.), vec2(68., 20.));
        painter.rect_filled(tag, 10, BLUE);
        painter.text(tag.center(), Align2::CENTER_CENTER, hz(c.ceiling), font(11.), PAPER);
    }

    // Drag the ceiling anywhere, or the floor when it is the nearer line.
    let resp = ui.interact(r, Id::new("screen"), Sense::click_and_drag());
    let grab = Id::new("screen-grab");
    let on_floor = |px: f32| c.floor && (px - fx).abs() < (px - cx).abs();
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if resp.drag_started() {
        if let Some(from) = ui.input(|i| i.pointer.press_origin()) {
            let low = on_floor(from.x);
            if low { setter.begin_set_parameter(&p.floor_oct) } else { setter.begin_set_parameter(&p.ceiling) }
            // The line keeps its distance to the pointer when grabbed near, else it comes over.
            let d = if low { fx - from.x } else { cx - from.x };
            ui.data_mut(|m| m.insert_temp(grab, (low, if d.abs() < 14. { d } else { 0. })));
        }
    }
    if let Some((low, d)) = ui.data(|m| m.get_temp::<(bool, f32)>(grab)) {
        if let (true, Some(pos)) = (resp.dragged(), resp.interact_pointer_pos()) {
            let f = LO * ((HI / LO).ln() * (pos.x + d - x0) / span).exp();
            if low {
                setter.set_parameter(&p.floor_oct, (c.ceiling / f.max(1.)).log2().clamp(1., 6.));
            } else {
                setter.set_parameter(&p.ceiling, to_oct(f.clamp(MIN_CEILING, MAX_CEILING)));
            }
        }
        if resp.drag_stopped() {
            if low { setter.end_set_parameter(&p.floor_oct) } else { setter.end_set_parameter(&p.ceiling) }
            ui.data_mut(|m| m.remove::<(bool, f32)>(grab));
        }
    }
    if resp.double_clicked() {
        match resp.interact_pointer_pos() {
            Some(pos) if on_floor(pos.x) => set(setter, &p.floor_oct, p.floor_oct.default_plain_value()),
            _ => set(setter, &p.ceiling, p.ceiling.default_plain_value()),
        }
    }
}

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1f32, 0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

// ---------------------------------------------------------------- header

/// Tightly set capitals, as the mockup's title. Returns where it ends.
fn title(ui: &Ui, at: Pos2, size: f32, color: Color32) -> f32 {
    let mut job = text::LayoutJob::default();
    job.append("ALIAS FILTER", 0., TextFormat { font_id: font(size), color, extra_letter_spacing: -0.4, ..Default::default() });
    let g = ui.fonts(|f| f.layout_job(job));
    let right = at.x + g.size().x;
    ui.painter().galley(at - vec2(0., g.size().y / 2.), g, color);
    right
}

/// The SpaceKidLabs logo: the Lissajous mark and SPACEKID over LABS in Space Mono, as in the
/// sister plugins. `at` is the mark's left edge, on the middle line. Returns where it ends.
fn spacekidlabs(ui: &Ui, at: Pos2, s: f32, ink: Color32) -> f32 {
    let p = |x: f32, y: f32| pos2(at.x + (x - 16.) * s, at.y + (y - 40.) * s);
    let mark: Vec<Pos2> = (0..=240)
        .map(|i| {
            let t = std::f32::consts::TAU * i as f32 / 240.;
            p(40. + 24. * (3. * t).cos(), 40. + 24. * (2. * t).sin())
        })
        .collect();
    ui.painter().add(Shape::line(mark, Stroke::new(1., ink)));
    let mut right = at.x;
    for (word, size, track, base) in [("SPACEKID", 32., 0.1, 41.92), ("LABS", 16., 1.15, 61.12)] {
        let pitch = size * (0.612 + track);
        for (i, c) in word.chars().enumerate() {
            let g = ui.painter().layout_no_wrap(c.to_string(), FontId::new(size * s, FontFamily::Name("mono".into())), ink);
            let baseline = g.rows.first().and_then(|r| r.glyphs.first()).map_or(0., |gl| gl.pos.y);
            let pos = p(91.2 + pitch * i as f32, base) - vec2(0., baseline);
            right = right.max(pos.x + g.size().x);
            ui.painter().galley(pos, g, ink);
        }
    }
    right
}

/// BYPASS: a pill like FLOOR's, red while bypassed.
fn bypass(ui: &Ui, o: Pos2, setter: &ParamSetter, p: &AliasFilterParams) {
    let on = p.bypass.value();
    let r = Rect::from_min_size(o + vec2(BYPASS_X, BAR_Y), vec2(BYPASS_W, BAR_H));
    let resp = ui.interact(r, Id::new("bypass"), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if on { RED } else if resp.hovered() { HOVER } else { GREY };
    ui.painter().rect_filled(r, BAR_H / 2., fill);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, "BYPASS", font(11.), if on { PAPER } else { BLUE });
    if resp.clicked() {
        set(setter, &p.bypass, !on);
    }
}

fn header(ui: &mut Ui, o: Pos2, setter: &ParamSetter, p: &AliasFilterParams, view: &mut View) {
    let cy = BAR_Y + BAR_H / 2.;
    title(ui, o + vec2(17.3, cy + 1.1), 17., BLUE);
    let end = title(ui, o + vec2(16., cy), 17., RED);
    // A hairline, then the logo in ink.
    let rule = end + 10.;
    ui.painter().line_segment([pos2(rule, o.y + cy - 9.), pos2(rule, o.y + cy + 9.)], Stroke::new(1., BLUE.gamma_multiply(0.45)));
    spacekidlabs(ui, pos2(rule + 9., o.y + cy), 0.24, BLUE);
    bypass(ui, o, setter, p);

    let name = p.preset.read().map(|n| n.clone()).unwrap_or_default();
    let clean = name.trim_end_matches('*').to_string();
    let dirty = view.loaded.as_ref().is_some_and(|q| differs(q, &presets::capture(p)));
    let shown = if dirty { format!("{clean} *") } else { clean.clone() };

    let pill = Rect::from_min_size(o + vec2(PRESET_X, BAR_Y), vec2(PRESET_W, BAR_H));
    let mid = ui.interact(pill.shrink2(vec2(24., 0.)), Id::new("preset"), Sense::click());
    ui.painter().rect_filled(pill, BAR_H / 2., if mid.hovered() { HOVER } else { GREY });
    // The name with a small arrow after it: the menu opens here.
    let g = ui.painter().layout_no_wrap(shown, font(12.), BLUE);
    let room = mid.rect.width() - 14.;
    let w = g.size().x.min(room);
    let left = pill.center().x - (w + 12.) / 2.;
    ui.painter().with_clip_rect(Rect::from_min_size(pos2(left, pill.top()), vec2(room, BAR_H))).galley(pos2(left, pill.center().y - g.size().y / 2.), g, BLUE);
    let tip = pos2(left + w + 8., pill.center().y + 2.);
    ui.painter().add(Shape::convex_polygon(vec![tip + vec2(-3.5, -4.), tip + vec2(3.5, -4.), tip], BLUE, Stroke::NONE));
    let names: Vec<String> = FACTORY.iter().map(|q| q.name.to_string()).chain(view.library.entries.iter().map(|e| e.name.clone())).collect();
    let idx = names.iter().position(|n| *n == clean);
    let mut hot = mid.hovered();
    for (left, sign) in [(true, "<"), (false, ">")] {
        let side = Rect::from_min_size(if left { pill.min } else { pill.right_top() - vec2(24., 0.) }, vec2(24., BAR_H));
        let r = ui.interact(side, Id::new(("step", left)), Sense::click());
        hot |= r.hovered();
        ui.painter().text(side.center(), Align2::CENTER_CENTER, sign, font(if r.hovered() { 16. } else { 13. }), RED);
        if r.clicked() {
            let i = match (idx, left) {
                (Some(i), true) => (i + names.len() - 1) % names.len(),
                (Some(i), false) => (i + 1) % names.len(),
                (None, _) => 0,
            };
            load(setter, p, view, i);
        }
    }
    if hot {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if mid.clicked() {
        view.library.refresh();
        view.popup = if matches!(view.popup, Popup::Menu) { Popup::None } else { Popup::Menu };
    }

    let ctx = ui.ctx().clone();
    let sheet = || Frame::NONE.fill(PAPER).stroke(Stroke::new(2., BLUE)).corner_radius(14).inner_margin(12.);
    match &mut view.popup {
        Popup::None => {}
        Popup::Menu => {
            let (mut pick, mut save) = (None, false);
            let area = Area::new(Id::new("preset-menu")).order(Order::Foreground).fixed_pos(pill.left_bottom() + vec2(0., 4.)).show(&ctx, |ui| {
                sheet().show(ui, |ui| {
                    ui.set_width(pill.width() - 24.);
                    ui.spacing_mut().item_spacing.y = 5.;
                    let row = |ui: &mut Ui, s: &str, col: Color32| {
                        let r = ui.add(Label::new(RichText::new(s).size(13.).color(col)).sense(Sense::click()));
                        if r.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        r.clicked()
                    };
                    save = row(ui, "Save as...", RED);
                    ui.separator();
                    ScrollArea::vertical().max_height(190.).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for (i, n) in names.iter().enumerate() {
                            if i == FACTORY.len() {
                                ui.separator();
                            }
                            if row(ui, n, if Some(i) == idx { RED } else { BLUE }) {
                                pick = Some(i);
                            }
                        }
                    });
                });
            });
            if save {
                view.popup = Popup::Save(if FACTORY.iter().any(|q| q.name == clean) { String::new() } else { clean });
            } else if let Some(i) = pick {
                load(setter, p, view, i);
                view.popup = Popup::None;
            } else if area.response.clicked_elsewhere() && !mid.clicked() {
                view.popup = Popup::None;
            }
        }
        Popup::Save(text) => {
            let mut done = None;
            Area::new(Id::new("preset-save")).order(Order::Foreground).fixed_pos(pill.left_bottom() + vec2(0., 4.)).show(&ctx, |ui| {
                sheet().show(ui, |ui| {
                    ui.set_width(pill.width() - 24.);
                    ui.add(TextEdit::singleline(text).hint_text("Name").desired_width(f32::INFINITY)).request_focus();
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            done = Some(true);
                        }
                        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            done = Some(false);
                        }
                    });
                });
            });
            if let Some(save) = done {
                let q = presets::capture(p);
                if save {
                    if let Some(i) = view.library.save(text, &q) {
                        if let Ok(mut n) = p.preset.write() {
                            *n = view.library.entries[i].name.clone();
                        }
                        view.loaded = Some(q);
                    }
                }
                view.popup = Popup::None;
            }
        }
    }
}

/// Loads entry `i` of the menu (factory first, then the user's).
fn load(setter: &ParamSetter, p: &AliasFilterParams, view: &mut View, i: usize) {
    let (name, q) = if i < FACTORY.len() {
        (FACTORY[i].name.to_string(), FACTORY[i].clone())
    } else if let Some(e) = view.library.entries.get(i - FACTORY.len()) {
        (e.name.clone(), e.preset.clone())
    } else {
        return;
    };
    presets::apply(setter, p, &q);
    if let Ok(mut n) = p.preset.write() {
        *n = name;
    }
    view.loaded = Some(q);
}

// ---------------------------------------------------------------- window size

pub fn zoom_for(window_width: u32) -> f32 {
    (window_width as f32).clamp(MIN_WIDTH, MAX_WIDTH) / LAYOUT_W
}

pub fn window_size_for(width: f32) -> (u32, u32) {
    let width = width.clamp(MIN_WIDTH, MAX_WIDTH);
    (width.round() as u32, (width * LAYOUT_H / LAYOUT_W).round() as u32)
}

/// A grip in the bottom-right corner. Dragging shows the new size; letting go asks the host.
fn resize_corner(ctx: &Context, state: &EguiState) {
    let size = 14.;
    let screen = ctx.screen_rect();
    let corner = Rect::from_min_size(screen.max - vec2(size, size), vec2(size, size));
    let zoom = ctx.pixels_per_point() / ctx.native_pixels_per_point().unwrap_or(1.);
    Area::new(Id::new("resize_corner")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let response = ui.interact(corner, Id::new("resize_grip"), Sense::drag());
        let grab = Id::new("resize_grab");
        let mut wanted = None;
        if let Some(pointer) = response.interact_pointer_pos() {
            let pixels = pointer.x * zoom;
            if response.drag_started() {
                let offset = state.size().0 as f32 - pixels;
                ctx.data_mut(|d| d.insert_temp(grab, offset));
            }
            let offset = ctx.data(|d| d.get_temp::<f32>(grab)).unwrap_or_default();
            wanted = Some(window_size_for(pixels + offset));
        }
        let painter = ui.painter();
        if let Some((w, h)) = wanted.filter(|_| response.dragged()) {
            let outline = Rect::from_min_size(screen.min, vec2(w as f32, h as f32) / zoom);
            painter.rect_stroke(outline.shrink(1.), 0, Stroke::new(2., RED), StrokeKind::Inside);
            let label = format!("{w} × {h}  ·  {:.0}%", zoom_for(w) * 100.);
            let at = outline.max.min(screen.max) - vec2(28., 28.);
            let text = painter.layout_no_wrap(label, font(12.), BLUE);
            let back = Rect::from_min_size(at - text.size(), text.size()).expand(6.);
            painter.rect_filled(back, 10, PAPER);
            painter.rect_stroke(back, 10, Stroke::new(2., BLUE), StrokeKind::Inside);
            painter.galley(back.min + vec2(6., 6.), text, BLUE);
        }
        if response.drag_stopped() {
            if let Some(wanted) = wanted.filter(|&w| w != state.size()) {
                state.set_requested_size(wanted);
            }
        }
        if response.hovered() || response.dragged() {
            ctx.set_cursor_icon(CursorIcon::ResizeNwSe);
        }
        let color = if response.hovered() || response.dragged() { RED } else { BLUE.gamma_multiply(0.6) };
        for i in 1..=3 {
            let d = i as f32 * 3.;
            painter.line_segment([corner.max - vec2(d + 3., 3.), corner.max - vec2(3., d + 3.)], Stroke::new(1.2, color));
        }
    });
}

/// Clicks and drags the window with a made-up mouse, and checks what the host is told.
#[cfg(test)]
mod tests {
    use nih_plug_egui::egui;
    use super::*;
    use nih_plug::prelude::{GuiContext, ParamPtr, PluginApi, PluginState};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Host(Mutex<Vec<(char, String, f32)>>);
    impl GuiContext for Host {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Clap
        }
        fn request_resize(&self) -> bool {
            true
        }
        unsafe fn raw_begin_set_parameter(&self, p: ParamPtr) {
            self.0.lock().unwrap().push(('b', p.name().into(), 0.));
        }
        unsafe fn raw_set_parameter_normalized(&self, p: ParamPtr, v: f32) {
            self.0.lock().unwrap().push(('s', p.name().into(), p.preview_plain(v)));
        }
        unsafe fn raw_end_set_parameter(&self, p: ParamPtr) {
            self.0.lock().unwrap().push(('e', p.name().into(), 0.));
        }
        fn get_state(&self) -> PluginState {
            unimplemented!()
        }
        fn set_state(&self, _: PluginState) {}
    }

    struct Rig {
        ctx: Context,
        host: Host,
        p: AliasFilterParams,
        shared: Shared,
        view: View,
        t: f64,
        drawn: Vec<egui::epaint::ClippedShape>,
    }
    impl Rig {
        fn new(p: AliasFilterParams) -> Self {
            let mut view = View::new(Library::at(std::env::temp_dir().join("alias-filter-no-presets")));
            view.loaded = Some(presets::capture(&p));
            let mut r = Self { ctx: Context::default(), host: Host::default(), p, shared: Shared::default(), view, t: 0., drawn: vec![] };
            style(&r.ctx);
            r.frame(vec![]);
            r.frame(vec![]);
            r
        }
        fn frame(&mut self, events: Vec<Event>) {
            self.t += 0.4;
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(LAYOUT_W, LAYOUT_H))), time: Some(self.t), events, ..Default::default() };
            let (host, p, shared, view) = (&self.host, &self.p, &self.shared, &mut self.view);
            let out = self.ctx.run(input, |ctx| window_contents(ctx, &ParamSetter::new(host), p, shared, view));
            self.drawn = out.shapes;
        }
        /// Presses at the first point, moves through the rest, lets go; returns the edits.
        fn mouse(&mut self, pts: &[(f32, f32)]) -> Vec<(char, String, f32)> {
            let press = |at: (f32, f32), pressed| Event::PointerButton { pos: pos2(at.0, at.1), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.host.0.lock().unwrap().clear();
            self.frame(vec![Event::PointerMoved(pos2(pts[0].0, pts[0].1))]);
            self.frame(vec![press(pts[0], true)]);
            for q in &pts[1..] {
                self.frame(vec![Event::PointerMoved(pos2(q.0, q.1))]);
            }
            self.frame(vec![press(*pts.last().unwrap(), false)]);
            self.frame(vec![]);
            let edits = std::mem::take(&mut *self.host.0.lock().unwrap());
            // Every edit the host hears about is opened and closed.
            let count = |k| edits.iter().filter(|e| e.0 == k).count();
            assert_eq!(count('b'), count('e'), "{edits:?}");
            edits
        }
    }
    fn last(e: &[(char, String, f32)], name: &str) -> f32 {
        e.iter().rev().find(|x| x.0 == 's' && x.1 == name).unwrap_or_else(|| panic!("no {name} in {e:?}")).2
    }
    fn x_of(f: f32) -> f32 {
        SX + 14. + along(f) * (SW - 28.)
    }

    #[test]
    fn every_control_answers_the_mouse() {
        let mut r = Rig::new(AliasFilterParams::default());
        // The ceiling line, grabbed and dragged to 6 kHz; and a grab far away brings it over.
        let e = r.mouse(&[(x_of(2_400.), 120.), (x_of(4_000.), 120.), (x_of(6_000.), 120.)]);
        assert!((to_hz(last(&e, "Ceiling")) / 6_000. - 1.).abs() < 0.02, "{e:?}");
        let e = r.mouse(&[(x_of(300.), 120.), (x_of(400.), 120.), (x_of(500.), 120.)]);
        assert!((to_hz(last(&e, "Ceiling")) / 500. - 1.).abs() < 0.02, "{e:?}");
        // Past the edge it stops at the ends.
        assert!((to_hz(last(&r.mouse(&[(x_of(2_400.), 120.), (300., 120.), (900., 120.)]), "Ceiling")) - MAX_CEILING).abs() < 5.);
        for (x, name) in [(62., "Ceiling"), (160., "Reso"), (222., "Wide"), (346., "Output")] {
            assert!(last(&r.mouse(&[(x, 240.), (x, 230.), (x, 200.)]), name) > 0., "{name}");
        }
        assert!(last(&r.mouse(&[(284., 240.), (284., 250.), (284., 280.)]), "Mix") < 90.);
        assert_eq!(last(&r.mouse(&[(412., 240.)]), "Floor"), 1.);
        assert_eq!(last(&r.mouse(&[(BYPASS_X + BYPASS_W / 2., BAR_Y + BAR_H / 2.)]), "Bypass"), 1.);
        // Next preset, then the menu and its first row under Save.
        let e = r.mouse(&[(PRESET_X + PRESET_W - 12., BAR_Y + BAR_H / 2.)]);
        assert!((last(&e, "Reso") - 60.).abs() < 0.01 && *r.p.preset.read().unwrap() == "Ringing Edge");
        assert!(r.mouse(&[(PRESET_X + PRESET_W / 2., BAR_Y + BAR_H / 2.)]).is_empty() && matches!(r.view.popup, Popup::Menu));
        r.mouse(&[(PRESET_X + 30., BAR_Y + BAR_H + 25.)]);
        assert!(matches!(r.view.popup, Popup::Save(_)));
    }

    #[test]
    fn the_floor_line_drags_when_it_is_nearer() {
        let mut p = AliasFilterParams::default();
        p.floor = BoolParam::new("Floor", true);
        let mut r = Rig::new(p);
        let e = r.mouse(&[(x_of(600.), 120.), (x_of(400.), 120.), (x_of(300.), 120.)]);
        assert!((last(&e, "Floor Distance") - 3.).abs() < 0.05, "{e:?}");
        // It never comes closer than an octave.
        assert_eq!(last(&r.mouse(&[(x_of(600.), 120.), (x_of(900.), 120.), (x_of(2_300.), 120.)]), "Floor Distance"), 1.);
    }

    #[test]
    fn the_floor_line_goes_behind_the_number_and_the_letters() {
        // The ceiling at the top and the floor as near as it gets: its line runs through "20.0 kHz", and with Wide through the L.
        for wide in [0., 100.] {
            let mut p = AliasFilterParams::default();
            p.floor = BoolParam::new("Floor", true);
            p.floor_oct = FloatParam::new("Floor Distance", 1., FloatRange::Linear { min: 1., max: 6. });
            p.ceiling = FloatParam::new("Ceiling", to_oct(MAX_CEILING), FloatRange::Linear { min: to_oct(MIN_CEILING), max: to_oct(MAX_CEILING) });
            p.wide = FloatParam::new("Wide", wide, FloatRange::Linear { min: 0., max: 100. });
            let mut r = Rig::new(p);
            r.shared.stereo.store(true, Relaxed);
            r.frame(vec![]);
            let at = |f: &dyn Fn(&egui::Shape) -> bool| r.drawn.iter().position(|s| f(&s.shape)).expect("not drawn");
            let line = at(&|s| matches!(s, egui::Shape::LineSegment { stroke, .. } if stroke.color == RED && stroke.width == 3.));
            let words = if wide > 0. { vec!["L", "R"] } else { vec!["20.0 kHz"] };
            for w in words {
                assert!(line < at(&|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == w)), "the line is over {w}");
            }
            if wide == 0. {
                let tag = at(&|s| matches!(s, egui::Shape::Rect(q) if q.fill == BLUE && q.rect.size() == vec2(68., 20.)));
                assert!(line < tag, "the line is over the label");
                let (egui::Shape::LineSegment { points, .. }, egui::Shape::Rect(q)) = (&r.drawn[line].shape, &r.drawn[tag].shape) else { panic!() };
                assert!(q.rect.x_range().contains(points[0].x), "they don't meet, so this tests nothing");
            }
        }
    }

    #[test]
    fn the_screen_shows_the_fold_and_goes_still_without_sound() {
        let mut r = Rig::new(AliasFilterParams::default());
        for i in 0..SCOPE {
            r.shared.input[i].store((0.5 * (std::f32::consts::TAU * 3_600. * i as f32 / 48_000.).sin()).to_bits(), Relaxed);
        }
        r.shared.written.store(SCOPE as u64, Relaxed);
        let c = Controls::default();
        for _ in 0..12 {
            analyse(&mut r.view, &r.shared, &c);
        }
        let top = |v: &View, k: usize| (0..BANDS).max_by(|&a, &b| v.bars[a][k].total_cmp(&v.bars[b][k])).unwrap();
        let band = |f: f32| (along(f) * (BANDS - 1) as f32).round() as usize;
        // 3.6 kHz under 2.4 kHz: blue at 1.2 kHz, pale at 3.6 kHz, no red.
        assert_eq!((top(&r.view, 1), top(&r.view, 2)), (band(1_200.), band(3_600.)));
        assert!(r.view.bars[top(&r.view, 1)][1] > 0.8 && r.view.bars.iter().all(|b| b[0] < 0.2));
        std::thread::sleep(Duration::from_millis(210));
        for _ in 0..60 {
            analyse(&mut r.view, &r.shared, &c);
        }
        assert!(r.view.bars.iter().all(|b| *b == [0.; 3]));
    }
}
