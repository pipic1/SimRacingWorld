use super::map::{features_summary, prop_icon};
use super::theme::{Palette, bold, surface_color};
use super::widgets::*;
use super::{Tab, profile};
use crate::state::*;
use eframe::egui::{self, Button, RichText, Sense, TextEdit, Ui, vec2};
use egui_phosphor::regular as icon;
use track_core::*;

pub fn show(ui: &mut Ui, tab: Tab, ed: &mut Editor, narrow: bool, out: &mut Vec<Command>) {
    match tab {
        Tab::Track => track(ui, ed, out),
        Tab::Biome => biome(ui, ed, out),
        Tab::Report => report(ui, ed, narrow, out),
        Tab::Project => project(ui, ed, out),
    }
    ui.add_space(16.0);
}

fn track(ui: &mut Ui, ed: &Editor, out: &mut Vec<Command>) {
    match ed.selection {
        Selection::Point(i) => point(ui, ed, i, out),
        Selection::Prop(i) => prop(ui, ed, i, out),
        Selection::None => {
            ui.add_space(8.0);
            hint(
                ui,
                match (ed.tool, ed.project().points.is_empty()) {
                    (Tool::Place(_), _) => "Touchez la carte pour poser l'objet choisi.",
                    (Tool::Browse, _) => "Touchez un point ou un objet pour le régler.",
                    (Tool::Draw, true) => "Touchez la carte pour poser le départ.",
                    (Tool::Draw, false) => {
                        "Touchez la carte pour prolonger la spéciale, ou la route pour y insérer un point."
                    }
                },
            );
        }
    }

    section(ui, "Tracé");
    let mut closed = ed.project().closed;
    if segmented(ui, &mut closed, &[(false, "Spéciale A → B"), (true, "Circuit fermé")]) {
        out.push(Command::Edit(Edit::SetClosed(closed)));
    }
    let ready = ed.project().points.len() >= 2;
    let reverse = format!("{}  Inverser le sens", icon::ARROWS_LEFT_RIGHT);
    if wide_button(ui, &reverse, ready).clicked() {
        out.push(Command::Edit(Edit::Reverse));
    }

    section(ui, "Routes, chemins & circuits OSM");
    let mut settings = ed.settings.clone();
    if toggle(ui, &mut settings.follow_roads, "Suivre les routes en traçant").changed() {
        out.push(Command::Configure(settings.clone()));
    }
    hint(ui, "Inclut routes, circuits (raceway) et chemins de randonnée (spéciales terre).");
    let busy = ed.is_busy(JobKind::Route);
    let snap = format!("{}  Recaler tout le tracé", icon::MAGNET);
    if wide_button(ui, &snap, ready && !busy).clicked() {
        out.push(Command::SnapTrack);
    }
    satellite_width_option(ui, ed, ready, out);
    let find_circuit = format!("{}  Importer un circuit OSM ici", icon::FLAG_CHECKERED);
    if wide_button(ui, &find_circuit, !busy).clicked() {
        out.push(Command::FindOsmCircuits);
    }
    let charade = format!("{}  Pin : Circuit de Charade (OSM)", icon::MAP_PIN);
    if wide_button(ui, &charade, !busy).clicked() {
        out.push(Command::OpenCharade);
    }
    if !ed.osm_circuits.is_empty() {
        hint(ui, "Circuits OSM détectés autour de la carte :");
        for circuit in &ed.osm_circuits {
            let km = circuit.length_m / 1000.0;
            let shape = if circuit.closed { "fermé" } else { "ouvert" };
            let label = format!(
                "{}  ·  {km:.2} km · {} ({shape})",
                circuit.name,
                circuit.surface.label()
            );
            if wide_button(ui, &label, true).clicked() {
                out.push(Command::ImportOsmCircuit(circuit.clone()));
            }
        }
    }

    section(ui, "Couleur de la route");
    let colors = [(TrackColor::Surface, "Revêtement"), (TrackColor::Slope, "Pente")];
    if segmented(ui, &mut settings.track_color, &colors) {
        out.push(Command::Configure(settings));
    }
    if ed.settings.track_color == TrackColor::Surface {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
            for s in SurfaceType::ALL {
                swatch(ui, s);
                hint(ui, s.label());
                ui.add_space(4.0);
            }
        });
    } else {
        hint(ui, "Bleu : descente · clair : plat · orange : montée (12 % et plus)");
    }
}

/// Option globale d'ajustement des largeurs sur l'ensemble du tracé / circuit depuis le satellite.
fn satellite_width_option(ui: &mut Ui, ed: &Editor, ready: bool, out: &mut Vec<Command>) {
    let has_satellite = ed.project().imagery.is_some();
    let mut match_all = ed.settings.match_width_from_satellite;
    if toggle(ui, &mut match_all, "Adapter toute la route / circuit au satellite").changed() {
        out.push(Command::SetMatchRoadWidthFromSatellite(match_all));
    }
    let widths: Vec<f32> = ed.project().points.iter().filter_map(|p| p.width).collect();
    if match_all && !widths.is_empty() {
        let lo = widths.iter().copied().fold(f32::MAX, f32::min);
        let hi = widths.iter().copied().fold(f32::MIN, f32::max);
        hint(
            ui,
            &format!(
                "Actif sur l'ensemble du tracé ({}/{} pts : {lo:.1} – {hi:.1} m).",
                widths.len(),
                ed.project().points.len()
            ),
        );
    } else if !has_satellite {
        hint(ui, "S'applique à tous les points dès que la photo satellite de la zone est téléchargée.");
    }
    if has_satellite && ready {
        let label = format!("{}  Recalculer tout le tracé (satellite)", icon::RULER);
        if wide_button(ui, &label, true).clicked() {
            out.push(Command::MatchRoadWidthFromSatellite);
        }
    }
}

fn swatch(ui: &mut Ui, s: SurfaceType) {
    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    let stroke = egui::Stroke::new(1.0, Palette::current(ui).dim.gamma_multiply(0.5));
    ui.painter().rect(rect, 3.0, surface_color(s), stroke, egui::StrokeKind::Inside);
}

/// Titre de la sélection, navigation et suppression.
fn selection_header(
    ui: &mut Ui,
    title: String,
    steps: Option<(Option<usize>, Option<usize>)>,
    out: &mut Vec<Command>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).heading());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icon_button(ui, icon::TRASH, "Supprimer (Suppr)", true).clicked() {
                out.push(Command::DeleteSelection);
            }
            if let Some((previous, next)) = steps {
                for (target, symbol, tip) in [
                    (next, icon::CARET_RIGHT, "Point suivant"),
                    (previous, icon::CARET_LEFT, "Point précédent"),
                ] {
                    if icon_button(ui, symbol, tip, target.is_some()).clicked()
                        && let Some(i) = target
                    {
                        out.push(Command::Select(Selection::Point(i)));
                    }
                }
            }
        });
    });
}

fn point(ui: &mut Ui, ed: &Editor, i: usize, out: &mut Vec<Command>) {
    let project = ed.project();
    let Some(before) = project.points.get(i).copied() else { return };
    let n = project.points.len();
    let role = match i {
        0 => " · départ".to_owned(),
        _ if i + 1 == n && !project.closed => " · arrivée".to_owned(),
        _ => format!(" / {n}"),
    };
    let steps = (i.checked_sub(1), (i + 1 < n).then_some(i + 1));
    selection_header(ui, format!("Point {}{role}", i + 1), Some(steps), out);

    let mut pt = before;
    let mut custom = pt.width.is_some();
    if toggle(ui, &mut custom, "Largeur propre à ce point").changed() {
        pt.width = custom.then_some(project.biome.road_width);
    }
    if let Some(w) = &mut pt.width {
        slider(ui, "Largeur", w, 2.0..=12.0, " m", 1);
    }
    ui.label("Revêtement jusqu'au point suivant");
    surface_choice(ui, &mut pt.surface, project.biome.road_surface);
    let mut forced = pt.banking_deg.is_some();
    if toggle(ui, &mut forced, "Imposer le dévers").changed() {
        pt.banking_deg = forced.then_some(0.0);
    }
    if let Some(b) = &mut pt.banking_deg {
        slider(ui, "Dévers (+ = vers la droite)", b, -15.0..=15.0, " °", 1);
    }
    slider(ui, "Remblai / déblai", &mut pt.height_offset, -10.0..=10.0, " m", 1);
    if pt != before {
        out.push(Command::Edit(Edit::SetPoint { index: i, point: pt }));
    }
    if project.closed && i > 0 {
        let text = format!("{}  Faire partir le circuit d'ici", icon::FLAG);
        if wide_button(ui, &text, true).clicked() {
            out.push(Command::Edit(Edit::SetStart(i)));
        }
    }
    hint(ui, &format!("{:.5}, {:.5}", pt.pos.lat, pt.pos.lon));
}

fn surface_choice(ui: &mut Ui, value: &mut Option<SurfaceType>, inherited: SurfaceType) {
    let auto = format!("Comme la spéciale ({})", inherited.label().to_lowercase());
    egui::ComboBox::from_id_salt("revetement")
        .width(ui.available_width())
        .selected_text(value.map_or_else(|| auto.clone(), |s| s.label().into()))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, auto.as_str());
            for s in SurfaceType::ALL {
                ui.selectable_value(value, Some(s), s.label());
            }
        });
}

fn prop(ui: &mut Ui, ed: &Editor, i: usize, out: &mut Vec<Command>) {
    let Some(before) = ed.project().props.get(i).copied() else { return };
    let mut p = before;
    selection_header(ui, format!("{}  {}", prop_icon(p.kind), p.kind.label()), None, out);
    egui::ComboBox::from_id_salt("objet")
        .width(ui.available_width())
        .selected_text(p.kind.label())
        .show_ui(ui, |ui| {
            for k in PropKind::ALL {
                ui.selectable_value(&mut p.kind, k, k.label());
            }
        });
    slider(ui, "Orientation", &mut p.yaw_deg, 0.0..=360.0, " °", 0);
    slider(ui, "Taille", &mut p.scale, 0.3..=3.0, " ×", 2);
    if p != before {
        out.push(Command::Edit(Edit::SetProp { index: i, prop: p }));
    }
}

fn biome(ui: &mut Ui, ed: &Editor, out: &mut Vec<Command>) {
    let before = ed.project().biome;
    let mut b = before;
    ui.add_space(4.0);
    ui.label(RichText::new("Ambiances").font(bold(14.5)));
    for pair in PRESETS.chunks(2) {
        let w = (ui.available_width() + 8.0) / pair.len() as f32 - 8.0;
        ui.horizontal(|ui| {
            for (name, preset) in pair {
                let on = b == *preset;
                let button = Button::selectable(on, *name)
                    .frame_when_inactive(true)
                    .min_size(vec2(w, ui.spacing().interact_size.y + 4.0));
                if ui.add(button).clicked() {
                    b = *preset;
                }
            }
        });
    }

    section(ui, "Route");
    let surfaces = SurfaceType::ALL.map(|s| (s, s.label()));
    segmented(ui, &mut b.road_surface, &surfaces);
    slider(ui, "Largeur", &mut b.road_width, 2.5..=12.0, " m", 1);
    satellite_width_option(ui, ed, ed.project().points.len() >= 2, out);
    percent(ui, "Usure", &mut b.road_wear);
    ui.label(RichText::new("Accotement").color(Palette::current(ui).dim));
    let shoulders = ShoulderKind::ALL.map(|s| (s, s.label()));
    segmented(ui, &mut b.shoulder, &shoulders);
    if b.shoulder != ShoulderKind::None {
        slider(ui, "Largeur de l'accotement", &mut b.shoulder_width, 0.0..=4.0, " m", 1);
    }

    section(ui, "Bords de route");
    percent(ui, "Haies", &mut b.hedge_density);
    percent(ui, "Murets en pierre sèche", &mut b.wall_density);
    toggle(ui, &mut b.guardrails, "Glissières dans les virages exposés");

    section(ui, "Végétation");
    percent(ui, "Densité des forêts", &mut b.forest_density);
    percent(ui, "Feuillus (0 % = conifères)", &mut b.broadleaf_ratio);
    percent(ui, "Buissons et hautes herbes", &mut b.undergrowth_density);
    percent(ui, "Sécheresse", &mut b.dryness);

    section(ui, "Lumière");
    daylight(ui, &mut b.sun, ed.project().origin);
    percent(ui, "Brouillard", &mut b.fog);
    slider(ui, "Altitude des neiges", &mut b.snow_line, 0.0..=4500.0, " m", 0);
    if b != before {
        out.push(Command::Edit(Edit::SetBiome(b)));
    }

    section(ui, "Profil en long");
    let before = ed.project().elevation;
    let mut e = before;
    slider(ui, "Lissage du relief", &mut e.smoothing_m, 0.0..=150.0, " m", 0);
    slider(ui, "Pente maximale", &mut e.max_grade_pct, 4.0..=30.0, " %", 0);
    slider(ui, "Dévers automatique en virage", &mut e.max_banking_deg, 0.0..=10.0, " °", 1);
    if e != before {
        out.push(Command::Edit(Edit::SetElevation(e)));
    }

    section(ui, "Variante");
    let seed = ed.project().seed;
    if wide_button(ui, &format!("{}  Autre variante", icon::DICE_FIVE), true).clicked() {
        out.push(Command::Edit(Edit::SetSeed(seed.wrapping_add(1))));
    }
    hint(ui, &format!("Variante n° {seed} : redistribue la végétation et les détails."));
}

fn report(ui: &mut Ui, ed: &mut Editor, narrow: bool, out: &mut Vec<Command>) {
    let Some(preview) = &ed.preview else {
        hint(ui, "Calcul en cours…");
        return;
    };
    let st = preview.stats.clone();
    let issues = preview.issues.clone();
    if st.length_m > 0.0 {
        stats(ui, &st);
    }
    if narrow {
        section(ui, "Altitude");
        profile::show(ui, ed, 130.0, out);
    }
    section(ui, "Vérification");
    let p = Palette::current(ui);
    if issues.is_empty() {
        ui.label(RichText::new(format!("{}  Rien à signaler", icon::CHECK)).color(p.dim));
    }
    for issue in issues {
        let (symbol, color) = match issue.severity {
            Severity::Error => (icon::WARNING_CIRCLE, p.error),
            Severity::Warning => (icon::WARNING, p.warning),
        };
        let mut text = egui::text::LayoutJob::default();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let part = |c| egui::TextFormat { font_id: font.clone(), color: c, ..Default::default() };
        text.append(symbol, 0.0, part(color));
        text.append(&issue.message, 10.0, part(p.text));
        let Some(i) = issue.point else {
            ui.label(text);
            continue;
        };
        let button = Button::new(text).wrap().min_size(vec2(ui.available_width(), 0.0));
        if ui.add(button).on_hover_text("Montrer le point sur la carte").clicked()
            && let Some(pt) = ed.project().points.get(i)
        {
            out.push(Command::Select(Selection::Point(i)));
            out.push(Command::Center(pt.pos));
        }
    }
}

fn stats(ui: &mut Ui, st: &TrackStats) {
    let minutes = (st.estimated_time_s / 60.0).floor();
    let time = format!("{minutes:.0} min {:02.0} s", (st.estimated_time_s % 60.0).floor());
    let average = st.length_m / st.estimated_time_s.max(1.0) * 3.6;
    let radius =
        if st.min_radius_m > 2000.0 { "—".into() } else { format!("{:.0} m", st.min_radius_m) };
    let cells = [
        ("Longueur", distance(st.length_m)),
        ("Temps estimé", time),
        ("Vitesse moyenne", format!("{average:.0} km/h")),
        ("Pente maximale", format!("{} %", number(st.max_grade_pct, 1))),
        ("Montée", format!("{:.0} m", st.climb_m)),
        ("Descente", format!("{:.0} m", st.descent_m)),
        ("Altitude", format!("{:.0} – {:.0} m", st.min_altitude_m, st.max_altitude_m)),
        ("Rayon minimal", radius),
        ("Virages G / D", format!("{} / {}", st.left_turns, st.right_turns)),
        ("Épingles", st.hairpins.to_string()),
    ];
    let w = (ui.available_width() - 8.0) / 2.0;
    ui.add_space(4.0);
    for pair in cells.chunks(2) {
        ui.horizontal(|ui| {
            for (label, value) in pair {
                stat(ui, w, label, value);
            }
        });
    }

    section(ui, "Revêtements");
    let total: f32 = st.surface_m.iter().sum::<f32>().max(1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
    let mut x = rect.left();
    for (s, m) in SurfaceType::ALL.iter().zip(st.surface_m) {
        let w = rect.width() * m / total;
        let part = egui::Rect::from_min_size(egui::pos2(x, rect.top()), vec2(w, 10.0));
        ui.painter().rect_filled(part, 0.0, surface_color(*s));
        x += w;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
        for (s, m) in SurfaceType::ALL.iter().zip(st.surface_m) {
            if m > 0.0 {
                swatch(ui, *s);
                hint(ui, &format!("{} {:.0} %", s.label(), m / total * 100.0));
                ui.add_space(4.0);
            }
        }
    });
}

fn project(ui: &mut Ui, ed: &Editor, out: &mut Vec<Command>) {
    let before = Info::of(ed.project());
    let mut info = before.clone();
    let p = Palette::current(ui);
    for (label, value, rows) in [
        ("Nom de la spéciale", &mut info.name, 1),
        ("Auteur", &mut info.author, 1),
        ("Pays", &mut info.country, 1),
        ("Région", &mut info.region, 1),
        ("Description", &mut info.description, 3),
    ] {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(label).small().color(p.dim));
            let edit = if rows > 1 {
                TextEdit::multiline(value).desired_rows(rows)
            } else {
                TextEdit::singleline(value)
            };
            ui.add(edit.desired_width(f32::INFINITY).margin(vec2(8.0, 6.0)));
        });
    }
    if info != before {
        out.push(Command::Edit(Edit::SetInfo(info)));
    }

    section(ui, "Relief et OpenStreetMap");
    match &ed.project().terrain {
        Some(t) => {
            let [w, h] = [0, 1].map(|i| (t.max()[i] - t.min[i]) / 1000.0);
            let size = format!("Relief : {} × {} km", number(w, 1), number(h, 1));
            ui.label(format!("{size}, maille de {:.0} m", t.cell));
        }
        None => {
            ui.label("Aucun relief : terrain plat.");
        }
    }
    match &ed.project().panorama {
        Some(h) => {
            let km = h.radii.last().map_or(0.0, |r| r / 1000.0);
            ui.label(format!("Horizon : montagnes visibles jusqu'à {km:.0} km"));
        }
        None => {
            hint(ui, "Horizon absent : téléchargez la zone pour voir les montagnes au loin.");
        }
    }
    ui.label(features_summary(ed));
    let busy = ed.is_busy(JobKind::Area);
    let text = format!("{}  Télécharger la zone", icon::DOWNLOAD_SIMPLE);
    if wide_button(ui, &text, !busy).clicked() {
        out.push(Command::Download);
    }
    hint(
        ui,
        "Remplace le relief, l'horizon et les éléments autour du tracé. Ils sont ensuite enregistrés dans le projet.",
    );
    for a in &ed.project().attributions {
        hint(ui, a);
    }

    section(ui, "Préférences");
    let mut settings = ed.settings.clone();
    toggle(ui, &mut settings.live_sync, "Synchroniser le moteur 3D en direct");
    toggle(ui, &mut settings.binary, "Enregistrer en format compact (binaire)");
    toggle(ui, &mut settings.dark, "Thème sombre");
    if settings != ed.settings {
        out.push(Command::Configure(settings));
    }
}

/// Ambiance toute faite, ou soleil du lieu à une date et une heure.
fn daylight(ui: &mut Ui, sun: &mut SunPreset, place: LatLon) {
    let clock = match *sun {
        SunPreset::Clock { .. } => *sun,
        // Une soirée de juin, pour commencer.
        _ => SunPreset::Clock { day: sun::day_of(6, 21), minute: 20 * 60 },
    };
    let options = SunPreset::ALL.map(|s| (s, s.label()));
    segmented(ui, sun, &options);
    let mut real = matches!(sun, SunPreset::Clock { .. });
    let before = real;
    toggle(ui, &mut real, clock.label());
    if real != before {
        *sun = if real { clock } else { SunPreset::default() };
    }
    let SunPreset::Clock { day, minute } = sun else { return };
    let dim = Palette::current(ui).dim;
    let mut pick = |value: &mut u16, range, text: &dyn Fn(u16) -> String| {
        ui.label(RichText::new(text(*value)).color(dim));
        ui.spacing_mut().slider_width = ui.available_width() - 8.0;
        ui.add(egui::Slider::new(value, range).show_value(false));
    };
    pick(day, 0..=364, &date_label);
    pick(minute, 0..=1439, &|m| format!("{} h {:02}", m / 60, m % 60));
    let (_, height) = sun::sun_angles_deg(place, *day, *minute);
    hint(ui, sky_label(height));
    if wide_button(ui, "Maintenant", true).clicked() {
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        (*day, *minute) = sun::local(place, unix.map_or(0, |d| d.as_secs()));
    }
}

fn date_label(day: u16) -> String {
    const MONTHS: [&str; 12] = [
        "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre",
        "octobre", "novembre", "décembre",
    ];
    let (month, day) = sun::date_of(day);
    format!("{day}{} {}", if day == 1 { "er" } else { "" }, MONTHS[month as usize - 1])
}

fn sky_label(height: f32) -> &'static str {
    match height {
        h if h > 15.0 => "Plein jour",
        h if h > 0.0 => "Soleil bas",
        h if h > -7.0 => "Crépuscule",
        _ => "Nuit de pleine lune",
    }
}
