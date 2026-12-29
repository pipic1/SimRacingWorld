//! Carte interactive : tuiles, tracé, décor, et gestes à la souris ou au doigt.

use super::theme::{Palette, slope_color, surface_color};
use super::widgets::{self, icon_button};
use crate::state::*;
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, TextureHandle, Ui,
    Vec2, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use egui_phosphor::regular as icon;
use std::collections::HashMap;
use track_core::{FeatureKind, LatLon, PlacedProp, PropKind};

/// Budget des textures de la carte.
const MAX_TEXTURE_BYTES: usize = 96 << 20;

struct Cached {
    texture: TextureHandle,
    bytes: usize,
    used: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Pan,
    Point { index: usize, grab: Vec2 },
    Prop { index: usize, grab: Vec2 },
}

#[derive(Default)]
pub struct MapUi {
    textures: HashMap<TileKey, Cached>,
    frame: u64,
    drag: Option<Drag>,
    /// Geste à plusieurs doigts en cours : ni clic ni déplacement de point.
    pinching: bool,
    /// Au moins une tuile OSM ou satellite est à l'écran.
    osm_drawn: bool,
    sat_drawn: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Point(usize),
    Prop(usize),
    /// Distance depuis le départ.
    Line(f32),
}

pub fn prop_icon(kind: PropKind) -> &'static str {
    match kind {
        PropKind::HayBale => icon::GRAINS,
        PropKind::TireStack => icon::STACK,
        PropKind::RoadSign => icon::SIGNPOST,
        PropKind::StartArch => icon::BRIDGE,
        PropKind::Tree => icon::TREE,
        PropKind::Rock => icon::MOUNTAINS,
    }
}

fn arr(p: Pos2, rect: Rect) -> [f32; 2] {
    [p.x - rect.left(), p.y - rect.top()]
}

impl MapUi {
    pub fn add_tiles(&mut self, ctx: &egui::Context, tiles: Vec<(TileKey, Pixels)>) {
        for (key, p) in tiles {
            let size = p.size.map(|v| v as usize);
            if size[0] == 0 || p.rgba.len() != size[0] * size[1] * 4 {
                continue;
            }
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &p.rgba);
            let texture = ctx.load_texture("tuile", image, egui::TextureOptions::LINEAR);
            self.textures.insert(key, Cached { texture, bytes: p.rgba.len(), used: self.frame });
        }
    }

    pub fn show(&mut self, ui: &mut Ui, ed: &mut Editor, touch: bool, out: &mut Vec<Command>) {
        self.frame += 1;
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        ed.view.size = [rect.width(), rect.height()];
        if ed.fit_pending {
            ed.fit_pending = false;
            fit(ed);
        }
        let hit = self.interact(ui, rect, &response, ed, touch, out);
        let painter = ui.painter().with_clip_rect(rect);
        let p = Palette::current(ui);
        painter.rect_filled(rect, 0.0, p.bar);
        self.tiles(ui, &painter, rect, ed);
        graticule(&painter, rect, ed, &p);
        extent(&painter, rect, ed, &p);
        ghost(ui, &painter, rect, &response, ed, hit, &p);
        track(&painter, rect, ed);
        points(&painter, rect, ed, hit, touch, &p);
        end_labels(&painter, rect, ed, &p);
        props(&painter, rect, ed, hit, &p);
        hover_mark(&painter, rect, ed, &p);
        self.controls(ui, rect, ed, touch, out);
    }

    fn interact(
        &mut self,
        ui: &Ui,
        rect: Rect,
        response: &Response,
        ed: &mut Editor,
        touch: bool,
        out: &mut Vec<Command>,
    ) -> Option<Hit> {
        let reach = if touch { 24.0 } else { 11.0 };
        let (multi, any_touch) = ui.input(|i| (i.multi_touch(), i.any_touches()));
        if let Some(m) = multi.filter(|m| rect.contains(m.center_pos)) {
            self.pinching = true;
            self.drag = None;
            ed.view.pan(m.translation_delta.into());
            ed.view.zoom_at(arr(m.center_pos, rect), f64::from(m.zoom_delta.max(0.01)).log2());
            return None;
        }
        if self.pinching {
            // Attend que tous les doigts soient levés.
            self.pinching = any_touch;
            return None;
        }

        if response.hovered()
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let levels = f64::from(scroll) / 200.0 + f64::from(zoom).log2();
            if levels.abs() > 1e-4 {
                ed.view.zoom_at(arr(pos, rect), levels);
            }
        }

        let origin = ui.input(|i| i.pointer.press_origin());
        if response.drag_started() {
            let primary = response.drag_started_by(egui::PointerButton::Primary);
            let at = origin.unwrap_or(rect.center());
            let target = primary.then(|| hit_test(ed, rect, at, reach)).flatten();
            let grab = |pos: LatLon| screen(ed, rect, pos) - at;
            self.drag = Some(match target {
                Some(Hit::Point(index)) => {
                    out.push(Command::Select(Selection::Point(index)));
                    Drag::Point { index, grab: grab(ed.project().points[index].pos) }
                }
                Some(Hit::Prop(index)) => {
                    out.push(Command::Select(Selection::Prop(index)));
                    Drag::Prop { index, grab: grab(ed.project().props[index].pos) }
                }
                _ => Drag::Pan,
            });
        }
        if let (true, Some(pos)) = (response.dragged(), response.interact_pointer_pos()) {
            match self.drag {
                Some(Drag::Pan) => ed.view.pan(response.drag_delta().into()),
                Some(Drag::Point { index, grab }) => {
                    let pos = ed.view.to_latlon(arr(pos + grab, rect));
                    out.push(Command::Edit(Edit::MovePoint { index, pos }));
                }
                Some(Drag::Prop { index, grab }) => {
                    if let Some(prop) = ed.project().props.get(index) {
                        let pos = ed.view.to_latlon(arr(pos + grab, rect));
                        let prop = PlacedProp { pos, ..*prop };
                        out.push(Command::Edit(Edit::SetProp { index, prop }));
                    }
                }
                None => {}
            }
        }
        if response.drag_stopped() {
            self.drag = None;
        }

        // Au doigt, il n'y a pas de survol : la cible est cherchée au moment de l'appui.
        let pointer = response.interact_pointer_pos().or(response.hover_pos());
        let hit = pointer.and_then(|pos| hit_test(ed, rect, pos, reach));
        if let (Some(pos), true) = (response.hover_pos(), self.drag.is_none()) {
            ed.next_hover = line_hit(ed, rect, pos, 28.0).map(|(d, _)| d);
        }
        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            out.push(match (hit, ed.tool) {
                (Some(Hit::Point(i)), _) => Command::Select(Selection::Point(i)),
                (Some(Hit::Prop(i)), _) => Command::Select(Selection::Prop(i)),
                (_, Tool::Place(kind)) => place(ed, rect, at, kind),
                (Some(Hit::Line(d)), Tool::Draw) => Command::InsertAt(d),
                (None, Tool::Draw) => Command::Extend(ed.view.to_latlon(arr(at, rect))),
                (_, Tool::Browse) => Command::Select(Selection::None),
            });
        }
        if response.secondary_clicked() && !touch {
            match hit {
                Some(Hit::Point(i)) => out.push(Command::Edit(Edit::DeletePoint(i))),
                Some(Hit::Prop(i)) => out.push(Command::Edit(Edit::DeleteProp(i))),
                _ => {}
            }
        }
        let cursor = match (self.drag, hit, ed.tool) {
            (Some(Drag::Pan), ..) => egui::CursorIcon::Grabbing,
            (_, Some(Hit::Point(_) | Hit::Prop(_)), _) => egui::CursorIcon::Move,
            (_, Some(Hit::Line(_)), Tool::Draw) => egui::CursorIcon::Copy,
            (_, _, Tool::Browse) => egui::CursorIcon::Grab,
            _ => egui::CursorIcon::Crosshair,
        };
        if response.hovered() {
            ui.ctx().set_cursor_icon(cursor);
        }
        hit
    }

    fn tiles(&mut self, ui: &Ui, painter: &egui::Painter, rect: Rect, ed: &Editor) {
        let dark = ui.visuals().dark_mode;
        let px = if ui.ctx().pixels_per_point() > 1.25 { 512 } else { 256 };
        let relief = Layer::Relief { scene: ed.scene_id(), dark, px };
        let mut missing: Vec<(f32, TileKey)> = Vec::new();
        let online_layer = match ed.settings.base_map {
            BaseMap::Osm => Some(Layer::Osm),
            BaseMap::Satellite => Some(Layer::Satellite),
            BaseMap::Relief => None,
        };
        self.osm_drawn = false;
        self.sat_drawn = false;
        // Sans réseau, le relief embarqué comble les tuiles absentes.
        if online_layer.is_none() || ed.tiles.network_error().is_some() {
            self.layer(painter, rect, ed, relief, Color32::WHITE, &mut missing);
        }
        if let Some(layer) = online_layer {
            let tint =
                if dark && layer == Layer::Osm { Color32::from_gray(205) } else { Color32::WHITE };
            self.layer(painter, rect, ed, layer, tint, &mut missing);
        }
        missing.sort_by(|a, b| a.0.total_cmp(&b.0));
        ed.tiles.want(missing.into_iter().map(|m| m.1));

        let mut total: usize = self.textures.values().map(|t| t.bytes).sum();
        if total > MAX_TEXTURE_BYTES {
            let mut old: Vec<_> = self.textures.iter().map(|(k, t)| (t.used, *k)).collect();
            old.sort_unstable_by_key(|o| o.0);
            for (used, key) in old {
                if total <= MAX_TEXTURE_BYTES || used == self.frame {
                    break;
                }
                total -= self.textures.remove(&key).map_or(0, |t| t.bytes);
            }
        }
    }

    fn layer(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        ed: &Editor,
        layer: Layer,
        tint: Color32,
        missing: &mut Vec<(f32, TileKey)>,
    ) {
        let max = match layer {
            Layer::Osm => 19.0,
            Layer::Satellite => 18.0,
            Layer::Relief { .. } => 20.0,
        };
        let z = ed.view.zoom.round().clamp(0.0, max) as u8;
        let count = 1u32 << z;
        let n = f64::from(count);
        let lo = ed.view.screen_to_world([0.0, 0.0]);
        let hi = ed.view.screen_to_world(ed.view.size);
        let index = |v: f64| (v * n).floor().clamp(0.0, n - 1.0) as u32;
        for y in index(lo[1])..=index(hi[1]) {
            for x in index(lo[0])..=index(hi[0]) {
                let corner = |dx: u32, dy: u32| {
                    let w = [f64::from(x + dx) / n, f64::from(y + dy) / n];
                    rect.min + Vec2::from(ed.view.world_to_screen(w))
                };
                let area = Rect::from_min_max(corner(0, 0), corner(1, 1));
                let key = TileKey { layer, z, x, y };
                if !self.textures.contains_key(&key) {
                    missing.push((area.center().distance(rect.center()), key));
                }
                // À défaut de la tuile, un ancêtre agrandi évite les trous.
                for up in 0..=5 {
                    let Some(parent) = key.parent(up) else { break };
                    if let Some(t) = self.textures.get_mut(&parent) {
                        t.used = self.frame;
                        self.osm_drawn |= layer == Layer::Osm;
                        self.sat_drawn |= layer == Layer::Satellite;
                        let side = f64::from(1u32 << up);
                        let u = |v: u32, d: u32| {
                            ((f64::from(v % (1 << up)) + f64::from(d)) / side) as f32
                        };
                        let uv = Rect::from_min_max(pos2(u(x, 0), u(y, 0)), pos2(u(x, 1), u(y, 1)));
                        painter.image(t.texture.id(), area, uv, tint);
                        break;
                    }
                }
            }
        }
    }

    fn controls(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        ed: &mut Editor,
        touch: bool,
        out: &mut Vec<Command>,
    ) {
        let p = Palette::current(ui);
        let inner = rect.shrink(12.0);
        let bar = |ui: &mut Ui, id: &str, anchor: Align2, add: &mut dyn FnMut(&mut Ui)| {
            egui::Area::new(ui.scope_id().with(id))
                .order(egui::Order::Middle)
                .constrain_to(rect)
                .pivot(anchor)
                .fixed_pos(anchor.pos_in_rect(&inner))
                .show(ui.ctx(), |ui| {
                    egui::Frame::new()
                        .fill(p.overlay())
                        .stroke(Stroke::new(1.0, p.line))
                        .corner_radius(10)
                        .inner_margin(4)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                            add(ui);
                        });
                });
        };

        bar(ui, "outils", Align2::LEFT_TOP, &mut |ui| {
            let tools = [
                (Tool::Draw, icon::PEN_NIB, "Tracer : ajouter ou insérer des points (D)"),
                (Tool::Browse, icon::HAND, "Parcourir la carte sans rien ajouter (V)"),
            ];
            for (tool, symbol, tip) in tools {
                if tool_button(ui, symbol, tip, ed.tool == tool) {
                    out.push(Command::SetTool(tool));
                }
            }
            let (symbol, placing) = match ed.tool {
                Tool::Place(kind) => (prop_icon(kind), true),
                _ => (icon::TREE, false),
            };
            let button = egui::Button::selectable(placing, egui::RichText::new(symbol).size(20.0))
                .min_size(Vec2::splat(40.0));
            egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
                for kind in PropKind::ALL {
                    let text = format!("{}  {}", prop_icon(kind), kind.label());
                    if ui.selectable_label(ed.tool == Tool::Place(kind), text).clicked() {
                        out.push(Command::SetTool(Tool::Place(kind)));
                        ui.close();
                    }
                }
            });
            if ed.selection != Selection::None
                && tool_button(ui, icon::TRASH, "Supprimer la sélection (Suppr)", false)
            {
                out.push(Command::DeleteSelection);
            }
        });

        bar(ui, "zoom", Align2::RIGHT_BOTTOM, &mut |ui| {
            let center = [rect.width() * 0.5, rect.height() * 0.5];
            // Au doigt, le pincement suffit : seul le recadrage reste affiché.
            if !touch && icon_button(ui, icon::PLUS, "Zoomer", true).clicked() {
                ed.view.zoom_at(center, 1.0);
            }
            if !touch && icon_button(ui, icon::MINUS, "Dézoomer", true).clicked() {
                ed.view.zoom_at(center, -1.0);
            }
            if icon_button(ui, icon::CORNERS_OUT, "Voir tout le tracé (F)", true).clicked() {
                out.push(Command::Fit);
            }
        });

        bar(ui, "fond", Align2::RIGHT_TOP, &mut |ui| {
            ui.set_width(220.0);
            let mut settings = ed.settings.clone();
            let options = [
                (BaseMap::Relief, "Relief"),
                (BaseMap::Osm, "OSM"),
                (BaseMap::Satellite, "Satellite"),
            ];
            if widgets::segmented(ui, &mut settings.base_map, &options) {
                out.push(Command::Configure(settings));
            }
            let online = ed.settings.base_map != BaseMap::Relief;
            if online && ed.tiles.network_error().is_some() {
                ui.set_width(220.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Hors ligne").small().color(p.warning));
                    let retry = icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Réessayer", true);
                    if retry.clicked() {
                        out.push(Command::RetryTiles);
                    }
                });
            }
        });

        footer(ui, rect, ed, self.osm_drawn, self.sat_drawn, &p);
    }
}

fn tool_button(ui: &mut Ui, symbol: &str, tip: &str, on: bool) -> bool {
    let text = egui::RichText::new(symbol).size(20.0);
    ui.add(egui::Button::selectable(on, text).min_size(Vec2::splat(40.0)))
        .on_hover_text(tip)
        .clicked()
}

/// Source de ce qui est réellement affiché : Satellite, OpenStreetMap, sinon le relief.
fn credit(ed: &Editor, osm_tiles: bool, sat_tiles: bool) -> Option<String> {
    if sat_tiles {
        return Some("IGN BD ORTHO / © Esri World Imagery".into());
    }
    let project = ed.project();
    // La démo contient des éléments fictifs, d'identifiant négatif.
    if osm_tiles || project.features.iter().any(|f| f.osm_id > 0) {
        return Some("© OpenStreetMap contributors".into());
    }
    let relief = project.attributions.iter().find(|a| a.starts_with("Relief"));
    // Première phrase seulement ; la mention complète est dans l'onglet Projet.
    let text = relief.or(project.attributions.first())?;
    Some(text.split(". ").next().unwrap_or(text).to_owned())
}

/// Échelle et mention de source.
fn footer(ui: &Ui, rect: Rect, ed: &Editor, osm_tiles: bool, sat_tiles: bool, p: &Palette) {
    let painter = ui.painter().with_clip_rect(rect);
    let mut baseline = rect.bottom() - 10.0;
    if let Some(text) = credit(ed, osm_tiles, sat_tiles) {
        let mut job = LayoutJob::simple(text, FontId::proportional(11.5), p.text, 0.0);
        // Une ligne au plus, sans passer sous les boutons de zoom.
        job.wrap = TextWrapping::truncate_at_width((rect.width() - 90.0).clamp(80.0, 460.0));
        let galley = painter.layout_job(job);
        let at = pos2(rect.left() + 12.0, baseline - galley.size().y);
        let pill = Rect::from_min_size(at, galley.size()).expand2(vec2(6.0, 2.0));
        painter.rect_filled(pill, 5.0, p.overlay());
        painter.galley(at, galley, p.text);
        baseline = pill.top() - 10.0;
    }

    let mpp = ed.view.meters_per_point();
    let Some(length) =
        [5e5, 2e5, 1e5, 5e4, 2e4, 1e4, 5e3, 2e3, 1e3, 500., 200., 100., 50., 20., 10., 5., 2.]
            .into_iter()
            .find(|m| m / mpp <= 110.0)
    else {
        return;
    };
    let w = (length / mpp) as f32;
    let label =
        if length < 1000.0 { format!("{length} m") } else { format!("{} km", length / 1000.0) };
    let galley = painter.layout_no_wrap(label, FontId::proportional(11.5), p.text);
    let at = pos2(rect.left() + 12.0, baseline - galley.size().y - 5.0);
    let size = vec2(w.max(galley.size().x), galley.size().y + 5.0);
    painter.rect_filled(Rect::from_min_size(at, size).expand2(vec2(6.0, 3.0)), 5.0, p.overlay());
    let y = at.y + size.y;
    painter.galley(at, galley, p.text);
    painter.line_segment([pos2(at.x, y), pos2(at.x + w, y)], Stroke::new(2.0, p.text));
}

fn screen(ed: &Editor, rect: Rect, p: LatLon) -> Pos2 {
    rect.min + Vec2::from(ed.view.to_screen(p))
}

fn fit(ed: &mut Editor) {
    let proj = ed.project().projection();
    let mut pts: Vec<_> = ed.project().points.iter().map(|p| mercator(p.pos)).collect();
    if pts.len() < 2
        && let Some(t) = &ed.project().terrain
    {
        pts.extend([t.min, t.max()].map(|c| mercator(proj.to_latlon(c))));
    }
    let margin = (ed.view.size[0].min(ed.view.size[1]) * 0.12).clamp(24.0, 80.0);
    if pts.len() >= 2 {
        ed.view.fit(pts, margin);
    } else if let Some(p) = pts.first() {
        ed.view.center = *p;
    }
}

/// Point de l'axe le plus proche : distance depuis le départ et écart en points d'écran.
fn line_hit(ed: &Editor, rect: Rect, at: Pos2, reach: f32) -> Option<(f32, f32)> {
    let line = ed.preview.as_ref()?.line.as_ref()?;
    let [x, z] = ed.project().projection().to_local(ed.view.to_latlon(arr(at, rect)));
    let mpp = ed.view.meters_per_point() as f32;
    let n = line.nearest(x, z, reach * mpp)?;
    Some((n.distance, n.gap / mpp))
}

fn hit_test(ed: &Editor, rect: Rect, at: Pos2, reach: f32) -> Option<Hit> {
    let nearest = |items: &mut dyn Iterator<Item = LatLon>| {
        items
            .enumerate()
            .map(|(i, p)| (i, screen(ed, rect, p).distance(at)))
            .filter(|h| h.1 <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
    };
    let mut points: Vec<_> = ed.project().points.iter().map(|p| p.pos).collect();
    // Le point sélectionné l'emporte quand plusieurs se superposent.
    if let Selection::Point(i) = ed.selection
        && points.get(i).is_some_and(|p| screen(ed, rect, *p).distance(at) <= reach)
    {
        return Some(Hit::Point(i));
    }
    let prop = nearest(&mut ed.project().props.iter().map(|p| p.pos));
    let point = if points_visible(ed) { nearest(&mut points.drain(..)) } else { None };
    match (point, prop) {
        (Some(a), Some(b)) if b.1 < a.1 => Some(Hit::Prop(b.0)),
        (Some(a), _) => Some(Hit::Point(a.0)),
        (None, Some(b)) => Some(Hit::Prop(b.0)),
        (None, None) => line_hit(ed, rect, at, reach * 0.8).map(|(d, _)| Hit::Line(d)),
    }
}

/// Écart moyen entre points de contrôle, en points d'écran.
fn point_spacing(ed: &Editor) -> f32 {
    let n = ed.project().points.len();
    let length = ed.preview.as_ref().and_then(|p| p.line.as_ref()).map_or(0.0, |l| l.length);
    if n < 3 { f32::MAX } else { length / ed.view.meters_per_point() as f32 / n as f32 }
}

/// Trop serrés, les points masqueraient le tracé : seule la ligne reste.
fn points_visible(ed: &Editor) -> bool {
    point_spacing(ed) > 7.0
}

fn place(ed: &Editor, rect: Rect, at: Pos2, kind: PropKind) -> Command {
    let pos = ed.view.to_latlon(arr(at, rect));
    let [x, z] = ed.project().projection().to_local(pos);
    let line = ed.preview.as_ref().and_then(|p| p.line.as_ref());
    // Près de la route, l'objet se tourne dans son sens.
    let yaw = line
        .and_then(|l| l.nearest(x, z, 30.0).map(|n| l.interpolate(n.index, n.t).heading()))
        .unwrap_or(0.0);
    let yaw_deg = yaw.to_degrees().rem_euclid(360.0).round();
    Command::Edit(Edit::AddProp(PlacedProp { kind, pos, yaw_deg, scale: 1.0 }))
}

/// Quadrillage métrique : donne l'échelle tant qu'aucun fond n'est disponible.
fn graticule(painter: &egui::Painter, rect: Rect, ed: &Editor, p: &Palette) {
    let online = ed.settings.base_map != BaseMap::Relief && ed.tiles.network_error().is_none();
    if ed.project().terrain.is_some() || online {
        return;
    }
    let mpp = ed.view.meters_per_point() as f32;
    let Some(step) =
        [10., 50., 100., 500., 1e3, 5e3, 1e4, 1e5].into_iter().find(|s| s / mpp > 45.0)
    else {
        return;
    };
    let center = screen(ed, rect, ed.project().origin);
    let step = step / mpp;
    let stroke = Stroke::new(1.0, p.line);
    let lines = |origin: f32, lo: f32, hi: f32| {
        let first = ((lo - origin) / step).ceil() as i64;
        let last = ((hi - origin) / step).floor() as i64;
        (first..=last).map(move |i| origin + i as f32 * step)
    };
    for x in lines(center.x, rect.left(), rect.right()) {
        painter.vline(x, rect.y_range(), stroke);
    }
    for y in lines(center.y, rect.top(), rect.bottom()) {
        painter.hline(rect.x_range(), y, stroke);
    }
}

/// Limite des données embarquées.
fn extent(painter: &egui::Painter, rect: Rect, ed: &Editor, p: &Palette) {
    let Some(t) = &ed.project().terrain else { return };
    let proj = ed.project().projection();
    let at = |x, z| screen(ed, rect, proj.to_latlon([x, z]));
    let (a, b) = (t.min, t.max());
    let ring = [at(a[0], a[1]), at(b[0], a[1]), at(b[0], b[1]), at(a[0], b[1]), at(a[0], a[1])];
    if Rect::from_two_pos(ring[0], ring[2]).contains_rect(rect) {
        return;
    }
    let stroke = Stroke::new(1.0, p.dim.gamma_multiply(0.7));
    painter.extend(Shape::dashed_line(&ring, stroke, 6.0, 5.0));
}

/// Segment provisoire entre la fin du tracé et le pointeur.
fn ghost(
    ui: &Ui,
    painter: &egui::Painter,
    rect: Rect,
    response: &Response,
    ed: &Editor,
    hit: Option<Hit>,
    p: &Palette,
) {
    let (Some(at), Some(last)) = (response.hover_pos(), ed.project().points.last()) else { return };
    let idle = !response.dragged() && !ui.input(|i| i.any_touches());
    if ed.tool == Tool::Draw && hit.is_none() && idle {
        let from = screen(ed, rect, last.pos);
        let stroke = Stroke::new(1.5, p.accent.gamma_multiply(0.8));
        painter.extend(Shape::dashed_line(&[from, at], stroke, 5.0, 5.0));
        painter.circle_stroke(at, 4.0, stroke);
    }
}

fn track(painter: &egui::Painter, rect: Rect, ed: &Editor) {
    let Some(preview) = &ed.preview else { return };
    let Some(line) = &preview.line else { return };
    let by_slope = ed.settings.track_color == TrackColor::Slope;
    let color = |i: usize| {
        let s = &line.samples[i % line.samples.len()];
        if by_slope {
            // Paliers de 2 % : les tronçons de même couleur sont tracés d'un seul trait.
            slope_color((s.grade * 50.0).round() / 50.0)
        } else {
            surface_color(s.surface)
        }
    };
    let n = preview.path.len();
    let count = if line.closed { n + 1 } else { n };
    let view = rect.expand(60.0);
    let mut runs: Vec<(Color32, Vec<Pos2>)> = Vec::new();
    let mut previous: Option<(Pos2, Color32, bool)> = None;
    for i in 0..count {
        let at = rect.min + Vec2::from(ed.view.world_to_screen(preview.path[i % n]));
        let c = color(i);
        if let Some((last, last_color, was_open)) = previous {
            // Allège le tracé vu de loin, sans jamais sauter un changement de couleur.
            if last.distance_sq(at) < 2.0 && i + 1 < count && c == last_color {
                continue;
            }
            let visible = view.intersects(Rect::from_two_pos(last, at));
            if visible {
                match runs.last_mut() {
                    Some((rc, pts)) if *rc == last_color && was_open => pts.push(at),
                    _ => runs.push((last_color, vec![last, at])),
                }
            }
            previous = Some((at, c, visible));
        } else {
            previous = Some((at, c, false));
        }
    }
    let real = (ed.project().biome.road_width as f64 / ed.view.meters_per_point()) as f32;
    let width = real.clamp(4.0, 60.0);
    let casing = Color32::from_rgba_unmultiplied(24, 26, 26, 200);
    for (_, pts) in &runs {
        painter.line(pts.clone(), Stroke::new(width + 3.0, casing));
    }
    for (c, pts) in runs {
        painter.line(pts, Stroke::new(width, c));
    }

    // Chevrons du sens de course.
    let spacing = 150.0 * ed.view.meters_per_point() as f32;
    let mut d = spacing * 0.5;
    while d < line.length {
        let k = ((d / line.step) as usize).min(n - 1);
        let at = rect.min + Vec2::from(ed.view.world_to_screen(preview.path[k]));
        if rect.contains(at) {
            let f = Vec2::from(line.samples[k].forward);
            let r = f.rot90();
            let s = (width * 0.7).clamp(5.5, 13.0);
            let back = at - f * s * 0.6;
            let arrow = vec![at + f * s, back + r * s * 0.8, back - r * s * 0.8];
            let edge = Stroke::new(1.2, Color32::from_rgb(38, 38, 38));
            painter.add(Shape::convex_polygon(arrow, Color32::from_rgb(250, 248, 244), edge));
        }
        d += spacing;
    }
}

/// Étiquettes de départ et d'arrivée.
fn end_labels(painter: &egui::Painter, rect: Rect, ed: &Editor, p: &Palette) {
    let Some(preview) = &ed.preview else { return };
    let Some(line) = &preview.line else { return };
    let n = preview.path.len();
    let ends = [(0, icon::FLAG, "Départ"), (n - 1, icon::FLAG_CHECKERED, "Arrivée")];
    for (i, symbol, label) in ends.into_iter().take(if line.closed { 1 } else { 2 }) {
        let at = rect.min + Vec2::from(ed.view.world_to_screen(preview.path[i]));
        let galley = painter.layout_no_wrap(
            format!("{symbol} {label}"),
            FontId::proportional(13.0),
            if i == 0 { p.on_accent } else { p.text },
        );
        let min = at + vec2(-galley.size().x * 0.5, -galley.size().y - 18.0);
        let pill = Rect::from_min_size(min, galley.size()).expand2(vec2(8.0, 3.0));
        let fill = if i == 0 { p.accent } else { p.panel };
        painter.rect_filled(pill, 9.0, fill);
        painter.galley(min, galley, p.text);
    }
}

fn points(
    painter: &egui::Painter,
    rect: Rect,
    ed: &Editor,
    hit: Option<Hit>,
    touch: bool,
    p: &Palette,
) {
    let visible = points_visible(ed);
    // Vus de loin, les points rapetissent pour laisser voir la route.
    let shrink = (point_spacing(ed) / 26.0).clamp(0.55, 1.0);
    let more = if touch { 1.5 } else { 0.0 };
    for (i, pt) in ed.project().points.iter().enumerate() {
        let selected = ed.selection == Selection::Point(i);
        let at = screen(ed, rect, pt.pos);
        if !(visible || selected) || !rect.expand(20.0).contains(at) {
            continue;
        }
        let hot = hit == Some(Hit::Point(i));
        let r = if selected || hot { 6.5 + more } else { (4.5 + more) * shrink };
        if selected {
            painter.circle_filled(at, r + 6.0, p.accent.gamma_multiply(0.35));
        }
        let fill = if selected { p.accent } else { Color32::from_rgb(250, 248, 244) };
        painter.circle(at, r, fill, Stroke::new(1.5, Color32::from_rgb(38, 38, 38)));
    }
}

fn props(painter: &egui::Painter, rect: Rect, ed: &Editor, hit: Option<Hit>, p: &Palette) {
    let far = ed.view.meters_per_point() > 1.2;
    for (i, prop) in ed.project().props.iter().enumerate() {
        let at = screen(ed, rect, prop.pos);
        if !rect.expand(20.0).contains(at) {
            continue;
        }
        let selected = ed.selection == Selection::Prop(i);
        let hot = hit == Some(Hit::Prop(i));
        // De loin, une pastille suffit.
        if far && !selected && !hot {
            painter.circle(at, 4.0, p.panel, Stroke::new(1.5, p.accent));
            continue;
        }
        let r = if selected || hot { 13.0 } else { 11.0 };
        let (fill, ink) = if selected { (p.accent, p.on_accent) } else { (p.panel, p.text) };
        // Pointe indiquant l'orientation.
        let yaw = prop.yaw_deg.to_radians();
        let dir = vec2(yaw.sin(), -yaw.cos());
        let side = dir.rot90() * 4.5;
        let base = at + dir * (r - 1.0);
        let tip = vec![base + side, base + dir * 6.0, base - side];
        painter.add(Shape::convex_polygon(tip, fill, Stroke::NONE));
        painter.circle(at, r, fill, Stroke::new(1.0, p.line));
        painter.text(
            at,
            Align2::CENTER_CENTER,
            prop_icon(prop.kind),
            FontId::proportional(14.0),
            ink,
        );
    }
}

fn hover_mark(painter: &egui::Painter, rect: Rect, ed: &Editor, p: &Palette) {
    let line = ed.preview.as_ref().and_then(|v| v.line.as_ref());
    let (Some(d), Some(line)) = (ed.hover, line) else { return };
    let s = line.sample_at(d);
    let pos = ed.project().projection().to_latlon([s.pos[0], s.pos[2]]);
    let at = screen(ed, rect, pos);
    painter.circle_stroke(at, 9.0, Stroke::new(2.5, p.accent));
}

/// Description courte des données embarquées.
pub fn features_summary(ed: &Editor) -> String {
    let mut out = Vec::new();
    if let Some(t) = &ed.project().terrain {
        out.push(format!("Relief {:.0} m", t.cell));
    }
    if ed.project().imagery.is_some() {
        out.push("Photo aérienne".into());
    }
    let count =
        |f: fn(&FeatureKind) -> bool| ed.project().features.iter().filter(|x| f(&x.kind)).count();
    let parts = [
        (count(|k| matches!(k, FeatureKind::Building { .. })), "bâtiments"),
        (count(|k| matches!(k, FeatureKind::Forest { .. })), "forêts"),
        (count(|k| matches!(k, FeatureKind::Road { .. })), "routes"),
        (count(|k| matches!(k, FeatureKind::Parking)), "parkings"),
        (
            count(|k| matches!(k, FeatureKind::Water | FeatureKind::Stream { .. })),
            "plans et cours d'eau",
        ),
        (
            count(|k| {
                matches!(
                    k,
                    FeatureKind::Hedge | FeatureKind::Wall { .. } | FeatureKind::Fence { .. }
                )
            }),
            "haies, murs et clôtures",
        ),
    ];
    for (n, l) in parts {
        if n > 0 {
            out.push(format!("{n} {l}"));
        }
    }
    if out.is_empty() { "Aucun élément OSM".into() } else { out.join(" · ") }
}
