//! Petits composants communs aux panneaux.

use super::theme::{Palette, bold};
use eframe::egui::{
    self, Align, Button, Color32, DragValue, Layout, Response, RichText, Sense, Slider, Stroke, Ui,
    vec2,
};
use std::ops::RangeInclusive;

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(title).font(bold(14.5)));
}

pub fn hint(ui: &mut Ui, text: &str) {
    let dim = Palette::current(ui).dim;
    ui.label(RichText::new(text).small().color(dim));
}

/// Action principale : la seule à porter la couleur d'accent.
pub fn primary(ui: &mut Ui, text: impl Into<String>, enabled: bool) -> Response {
    let p = Palette::current(ui);
    let text = RichText::new(text).font(bold(14.5)).color(p.on_accent);
    ui.add_enabled(enabled, Button::new(text).fill(p.accent))
}

pub fn wide_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y + 2.0);
    ui.add_enabled(enabled, Button::new(text).min_size(size))
}

/// Bouton carré à icône, avec infobulle.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str, enabled: bool) -> Response {
    let h = ui.spacing().interact_size.y;
    ui.add_enabled(
        enabled,
        Button::new(RichText::new(icon).size(18.0)).min_size(vec2(h, h)).frame_when_inactive(false),
    )
    .on_hover_text(tip)
}

/// Libellé à gauche, valeur éditable à droite, curseur dessous.
pub fn slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    unit: &str,
    decimals: usize,
) {
    let dim = Palette::current(ui).dim;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).color(dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let speed = (range.end() - range.start()) / 300.0;
                ui.add(
                    DragValue::new(value)
                        .range(range.clone())
                        .speed(speed)
                        .suffix(unit)
                        .custom_formatter(move |v, _| number(v as f32, decimals))
                        .custom_parser(|s| {
                            let number: String =
                                s.chars().filter(|c| "0123456789.,-".contains(*c)).collect();
                            number.replace(',', ".").parse().ok()
                        }),
                );
            });
        });
        ui.spacing_mut().slider_width = ui.available_width();
        let from_left = *range.start() >= 0.0;
        ui.add(Slider::new(value, range).show_value(false).trailing_fill(from_left));
    });
}

/// Curseur en pourcentage pour une valeur de 0 à 1.
pub fn percent(ui: &mut Ui, label: &str, value: &mut f32) {
    let mut pct = (*value * 100.0).round();
    let before = pct;
    slider(ui, label, &mut pct, 0.0..=100.0, " %", 0);
    if pct != before {
        *value = pct / 100.0;
    }
}

/// Choix exclusif ; la largeur libre est partagée également entre les cellules.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = Palette::current(ui);
    let mut changed = false;
    egui::Frame::new().fill(p.raised).corner_radius(8).inner_margin(2).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let gaps = 2.0 * (options.len() - 1) as f32;
        let font = egui::TextStyle::Button.resolve(ui.style());
        let cells: Vec<_> = options
            .iter()
            .map(|(option, label)| {
                let on = value == option;
                let color = if on { p.text } else { p.dim };
                let galley = ui.painter().layout_no_wrap((*label).into(), font.clone(), color);
                (*option, *label, on, galley)
            })
            .collect();
        let text: f32 = cells.iter().map(|c| c.3.size().x).sum();
        let pad = (ui.available_width() - gaps - text) / options.len() as f32;
        ui.horizontal(|ui| {
            for (option, label, on, galley) in cells {
                let size = vec2(galley.size().x + pad, ui.spacing().interact_size.y - 2.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label)
                });
                if on {
                    let fill = if p.dark { p.hover } else { Color32::WHITE };
                    ui.painter().rect_filled(rect, 6.0, fill);
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 6.0, p.hover.gamma_multiply(0.5));
                }
                if response.has_focus() {
                    let stroke = Stroke::new(1.0, p.accent);
                    ui.painter().rect_stroke(rect, 6.0, stroke, egui::StrokeKind::Inside);
                }
                let at = rect.center() - galley.size() * 0.5;
                ui.painter().galley(at, galley, p.text);
                if response.clicked() && !on {
                    *value = option;
                    changed = true;
                }
            }
        });
    });
    changed
}

pub fn toggle(ui: &mut Ui, value: &mut bool, label: &str) -> Response {
    let p = Palette::current(ui);
    let h = ui.spacing().interact_size.y;
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *value, label));
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout(label.into(), font, p.text, rect.width() - 50.0);
    let y = rect.center().y - galley.size().y * 0.5;
    ui.painter().galley(egui::pos2(rect.left(), y), galley, p.text);
    let knob = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 19.0, rect.center().y),
        vec2(36.0, 20.0),
    );
    let t = ui.ctx().animate_bool(response.id, *value);
    let track = p.hover.lerp_to_gamma(p.accent, t);
    ui.painter().rect_filled(knob, 10.0, track);
    let x = egui::lerp(knob.left() + 10.0..=knob.right() - 10.0, t);
    let dot = if *value { p.on_accent } else { p.dim };
    ui.painter().circle_filled(egui::pos2(x, knob.center().y), 7.0, dot);
    if response.has_focus() {
        let stroke = Stroke::new(1.0, p.accent);
        ui.painter().rect_stroke(knob.expand(2.0), 12.0, stroke, egui::StrokeKind::Outside);
    }
    response
}

/// Valeur mise en avant avec son libellé.
pub fn stat(ui: &mut Ui, width: f32, label: &str, value: &str) {
    let p = Palette::current(ui);
    ui.allocate_ui_with_layout(vec2(width, 44.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.label(RichText::new(value).font(bold(17.0)));
        ui.label(RichText::new(label).small().color(p.dim));
    });
}

/// Nombre avec virgule décimale.
pub fn number(v: f32, decimals: usize) -> String {
    format!("{v:.decimals$}").replace('.', ",")
}

pub fn distance(m: f32) -> String {
    if m < 1000.0 { format!("{m:.0} m") } else { format!("{} km", number(m / 1000.0, 2)) }
}
