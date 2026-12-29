//! Profil altimétrique, synchronisé avec la carte par `Editor::hover`.

use super::theme::{Palette, slope_color, surface_color};
use super::widgets::{distance, number};
use crate::state::*;
use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Pos2, Sense, Shape, Stroke, Ui, pos2, vec2,
};
use track_core::Centerline;

pub fn show(ui: &mut Ui, ed: &mut Editor, height: f32, out: &mut Vec<Command>) {
    let p = Palette::current(ui);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    let painter = ui.painter().with_clip_rect(rect);
    let small = FontId::proportional(11.5);
    let line = ed.preview.as_ref().and_then(|v| v.line.as_ref());
    let Some(line) = line else {
        let text = "Le profil apparaît dès que le tracé compte deux points.";
        painter.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), p.dim);
        return;
    };
    let plot = egui::Rect::from_min_max(rect.min + vec2(46.0, 22.0), rect.max - vec2(10.0, 18.0));
    if plot.width() < 40.0 || plot.height() < 10.0 {
        return;
    }
    let (lo, hi) = line
        .samples
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), s| (a.min(s.pos[1]), b.max(s.pos[1])));
    // Une route plate reste plate : l'échelle couvre toujours au moins 20 m.
    let pad = ((20.0 - (hi - lo)) * 0.5).max((hi - lo) * 0.06);
    let (bottom, top) = (lo - pad, hi + pad);
    let y = |h: f32| egui::remap(h, bottom..=top, plot.bottom()..=plot.top());
    let x = |d: f32| plot.left() + d / line.length * plot.width();

    for h in [lo, hi] {
        let stroke = Stroke::new(1.0, p.line);
        painter.hline(plot.x_range(), y(h), stroke);
        let at = pos2(plot.left() - 6.0, y(h));
        painter.text(at, Align2::RIGHT_CENTER, format!("{h:.0} m"), small.clone(), p.dim);
        if hi - lo < 1.0 {
            break;
        }
    }
    curve(&painter, ed, line, plot, &p, &y);

    let step = nice_step(line.length / (plot.width() / 90.0));
    let mut d = 0.0;
    while d <= line.length {
        let at = pos2(x(d), plot.bottom() + 4.0);
        let align = if d == 0.0 { Align2::LEFT_TOP } else { Align2::CENTER_TOP };
        if at.x < plot.right() - 16.0 {
            // Pas rond : une décimale suffit au-delà du kilomètre.
            let km = number(d / 1000.0, if step < 100.0 { 2 } else { 1 });
            let label = if d < 1000.0 { distance(d) } else { format!("{km} km") };
            painter.text(at, align, label, small.clone(), p.dim);
        }
        d += step;
    }

    if let Some(pos) = response.interact_pointer_pos().or(response.hover_pos()) {
        let t = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        ed.next_hover = Some(t * line.length);
        if response.clicked() {
            let s = line.sample_at(t * line.length);
            let center = ed.project().projection().to_latlon([s.pos[0], s.pos[2]]);
            out.push(Command::Center(center));
        }
    }
    if let Some(d) = ed.hover {
        let s = line.sample_at(d);
        let at = pos2(x(d), y(s.pos[1]));
        painter.vline(at.x, plot.y_range(), Stroke::new(1.0, p.accent));
        painter.circle(at, 4.0, p.accent, Stroke::new(1.5, p.panel));
        let text =
            format!("{} · {:.0} m · {} %", distance(d), s.pos[1], number(s.grade * 100.0, 1));
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.5), p.text);
        let half = galley.size().x * 0.5;
        let cx = at.x.clamp(rect.left() + half + 4.0, rect.right() - half - 4.0);
        painter.galley(pos2(cx - half, rect.top() + 3.0), galley, p.text);
    }
}

fn curve(
    painter: &egui::Painter,
    ed: &Editor,
    line: &Centerline,
    plot: egui::Rect,
    p: &Palette,
    y: &dyn Fn(f32) -> f32,
) {
    // Un sommet par point d'écran suffit, quelle que soit la longueur.
    let columns = plot.width().ceil() as usize;
    // Le remplissage est posé sous la ligne, une fois ses couleurs connues.
    let below = painter.add(Shape::Noop);
    let mut fill = Mesh::default();
    let mut previous: Option<Pos2> = None;
    for c in 0..=columns {
        let t = c as f32 / columns as f32;
        let s = line.sample_at((t * line.length).min(line.length - 0.01));
        let at = pos2(plot.left() + t * plot.width(), y(s.pos[1]));
        let color = match ed.settings.track_color {
            TrackColor::Slope => slope_color(s.grade),
            TrackColor::Surface => surface_color(s.surface),
        };
        // Sur fond clair, les teintes pâles de la carte seraient illisibles.
        let ink =
            if p.dark { color } else { color.lerp_to_gamma(Color32::from_rgb(70, 60, 50), 0.4) };
        fill.colored_vertex(at, ink.gamma_multiply(0.30));
        fill.colored_vertex(pos2(at.x, plot.bottom()), ink.gamma_multiply(0.05));
        if let Some(before) = previous {
            let k = (c * 2) as u32;
            fill.add_triangle(k - 2, k - 1, k);
            fill.add_triangle(k - 1, k + 1, k);
            painter.line_segment([before, at], Stroke::new(2.0, ink));
        }
        previous = Some(at);
    }
    painter.set(below, Shape::mesh(fill));
}

fn nice_step(min: f32) -> f32 {
    let scale = 10f32.powf(min.max(1.0).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|k| k * scale).find(|s| *s >= min).unwrap_or(min)
}
