use super::theme::{Palette, bold};
use super::widgets::*;
use crate::platform::{self, Pick};
use crate::state::*;
use eframe::egui::{self, Align, Id, Layout, Modal, RichText, ScrollArea, TextEdit, Ui, vec2};
use egui_phosphor::regular as icon;
use exporters::ExportOptions;
use std::path::PathBuf;
use track_core::LatLon;

pub enum Dialog {
    New {
        name: String,
        place: String,
    },
    Open {
        files: Vec<PathBuf>,
    },
    SaveAs {
        name: String,
        then: Option<Command>,
    },
    Export(ExportRequest),
    /// Le projet courant serait perdu.
    Confirm(Command),
}

impl Dialog {
    pub fn new_project(ed: &Editor) -> Self {
        Self::New { name: "Nouvelle spéciale".into(), place: coordinates(ed) }
    }

    pub fn open(ed: &Editor) -> Self {
        Self::Open { files: known_projects(ed) }
    }

    pub fn save_as(ed: &Editor, then: Option<Command>) -> Self {
        let name = match &ed.doc.path {
            Some(p) => p.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            None => safe_name(&ed.project().name),
        };
        Self::SaveAs { name, then }
    }

    pub fn export() -> Self {
        Self::Export(ExportRequest {
            kind: ExportKind::Gltf,
            folder: platform::exports_dir(),
            options: ExportOptions::default(),
        })
    }
}

fn coordinates(ed: &Editor) -> String {
    let c = from_mercator(ed.view.center);
    format!("{:.4}, {:.4}", c.lat, c.lon)
}

/// « 45.870, 3.035 », tel que copié depuis un site de cartographie.
fn parse_place(text: &str) -> Option<LatLon> {
    let parts: Vec<_> = text
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    let [lat, lon] = parts[..] else { return None };
    let p = LatLon::new(lat.parse().ok()?, lon.parse().ok()?);
    p.is_valid().then_some(p)
}

/// Projets récents puis ceux du dossier de l'application.
fn known_projects(ed: &Editor) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> =
        ed.settings.recent.iter().filter(|p| p.is_file()).cloned().collect();
    let entries = std::fs::read_dir(platform::projects_dir()).into_iter().flatten().flatten();
    let mut own: Vec<_> = entries
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| {
                e.eq_ignore_ascii_case("rallyproj") || e.eq_ignore_ascii_case("gpx")
            })
        })
        .filter(|p| !files.contains(p))
        .collect();
    own.sort();
    files.extend(own);
    files
}

/// Affiche la boîte ouverte ; renvoie celle à montrer ensuite.
pub fn show(
    ctx: &egui::Context,
    dialog: Dialog,
    ed: &mut Editor,
    out: &mut Vec<Command>,
) -> Option<Dialog> {
    let screen = ctx.content_rect();
    let mut dialog = Some(dialog);
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(20);
    let response = Modal::new(Id::unique("dialogue")).frame(frame).show(ctx, |ui| {
        ui.set_width((screen.width() - 64.0).min(400.0));
        ui.set_max_height(screen.height() - 120.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        if let Some(d) = dialog.take() {
            dialog = content(ui, d, ed, out);
        }
    });
    if response.should_close() { None } else { dialog }
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(bold(19.0)));
}

/// Boutons alignés à droite, action principale en dernier. Renvoie `(fermer, valider)`.
fn buttons(ui: &mut Ui, action: &str, enabled: bool) -> (bool, bool) {
    ui.add_space(6.0);
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    let enter = enabled && ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        let ok = primary(ui, action, enabled).clicked() || enter;
        (ui.button("Annuler").clicked(), ok)
    })
    .inner
}

fn field(ui: &mut Ui, label: &str, value: &mut String) -> egui::Response {
    let dim = Palette::current(ui).dim;
    ui.label(RichText::new(label).small().color(dim));
    ui.add(TextEdit::singleline(value).desired_width(f32::INFINITY).margin(vec2(8.0, 6.0)))
}

fn content(ui: &mut Ui, dialog: Dialog, ed: &mut Editor, out: &mut Vec<Command>) -> Option<Dialog> {
    match dialog {
        Dialog::New { mut name, mut place } => {
            title(ui, "Nouveau projet");
            field(ui, "Nom", &mut name);
            field(ui, "Latitude, longitude", &mut place);
            ui.horizontal(|ui| {
                if ui.button(format!("{}  Centre de la carte", icon::CROSSHAIR)).clicked() {
                    place = coordinates(ed);
                }
                if ui.button(format!("{}  Circuit de Charade", icon::MAP_PIN)).clicked() {
                    name = "Circuit de Charade".into();
                    place = format!("{:.4}, {:.4}", CHARADE.lat, CHARADE.lon);
                }
            });
            let origin = parse_place(&place);
            if origin.is_none() {
                let p = Palette::current(ui);
                ui.label(RichText::new("Exemple attendu : 45.870, 3.035").color(p.warning));
            }
            hint(ui, "Ce lieu devient l'origine du projet et ne change plus ensuite.");
            let (cancel, ok) = buttons(ui, "Créer", origin.is_some());
            if let (true, Some(origin)) = (ok, origin) {
                return guard(ed, Command::New { name, origin }, out);
            }
            (!cancel).then_some(Dialog::New { name, place })
        }
        Dialog::Open { files } => {
            title(ui, "Ouvrir une spéciale");
            let mut chosen = None;
            if files.is_empty() {
                hint(ui, "Aucun projet enregistré pour l'instant.");
            }
            ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for f in &files {
                    let name = f.file_stem().unwrap_or_default().to_string_lossy();
                    let button = wide_button(ui, &name, true);
                    if button.on_hover_text(f.display().to_string()).clicked() {
                        chosen = Some(f.clone());
                    }
                }
            });
            if let Some(path) = chosen {
                return guard(ed, Command::Open(path), out);
            }
            let (cancel, browse) = ui
                .horizontal(|ui| {
                    let cancel = ui.button("Annuler").clicked();
                    let text = format!("{}  Parcourir…", icon::FOLDER_OPEN);
                    (cancel, platform::HAS_BROWSER && ui.button(text).clicked())
                })
                .inner;
            if browse {
                return guard(ed, Command::Browse(Pick::Open, String::new()), out);
            }
            (!cancel).then_some(Dialog::Open { files })
        }
        Dialog::SaveAs { mut name, then } => {
            title(ui, "Enregistrer la spéciale");
            field(ui, "Nom du fichier", &mut name);
            let file = safe_name(&name);
            let path = platform::projects_dir().join(format!("{file}.rallyproj"));
            if path.is_file() && ed.doc.path.as_ref() != Some(&path) {
                let p = Palette::current(ui);
                ui.label(RichText::new("Ce nom existe déjà : il sera remplacé.").color(p.warning));
            }
            if platform::HAS_BROWSER {
                hint(ui, &format!("Dossier : {}", platform::projects_dir().display()));
                if ui.button(format!("{}  Autre emplacement…", icon::FOLDER_OPEN)).clicked() {
                    out.push(Command::Browse(Pick::Save, format!("{file}.rallyproj")));
                    return None;
                }
            }
            let (cancel, ok) = buttons(ui, "Enregistrer", !name.trim().is_empty());
            if ok {
                out.push(Command::SaveTo(path));
                out.extend(then);
                return None;
            }
            (!cancel).then_some(Dialog::SaveAs { name, then })
        }
        Dialog::Export(mut r) => {
            title(ui, "Exporter");
            let kinds = [(ExportKind::Gltf, "glTF (.glb)"), (ExportKind::Assetto, "Assetto Corsa")];
            segmented(ui, &mut r.kind, &kinds);
            hint(
                ui,
                match r.kind {
                    ExportKind::Gltf => {
                        "Un seul fichier avec ses textures, pour Blender, Unity, Godot ou Unreal."
                    }
                    ExportKind::Assetto => "Un dossier de circuit à finaliser dans ksEditor.",
                },
            );
            ui.label("Taille des textures");
            let sizes = [(512, "512"), (1024, "1024"), (2048, "2048")];
            segmented(ui, &mut r.options.texture_size, &sizes);
            toggle(ui, &mut r.options.include_vegetation, "Inclure la végétation");
            if let Some(folder) = ed.export_folder.take() {
                r.folder = folder;
            }
            hint(ui, &format!("Dossier : {}", r.folder.display()));
            if platform::HAS_BROWSER
                && ui.button(format!("{}  Changer de dossier…", icon::FOLDER_OPEN)).clicked()
            {
                out.push(Command::Browse(Pick::ExportFolder, String::new()));
            }
            let (cancel, ok) = buttons(ui, "Exporter", !ed.is_busy(JobKind::Export));
            if ok {
                out.push(Command::Export(r));
                return None;
            }
            (!cancel).then_some(Dialog::Export(r))
        }
        Dialog::Confirm(command) => {
            title(ui, "Modifications non enregistrées");
            ui.label(format!("« {} » a changé depuis son enregistrement.", ed.project().name));
            ui.add_space(6.0);
            let save = primary(ui, "Enregistrer d'abord", true).clicked();
            let discard = ui.button("Continuer sans enregistrer").clicked();
            let cancel = ui.button("Annuler").clicked();
            if save && ed.doc.path.is_none() {
                return Some(Dialog::save_as(ed, Some(command)));
            }
            if save {
                out.push(Command::Save);
            }
            if save || discard {
                out.push(command);
                return None;
            }
            (!cancel).then_some(Dialog::Confirm(command))
        }
    }
}

/// Exécute la commande, ou demande d'abord quoi faire des modifications en cours.
pub fn guard(ed: &Editor, command: Command, out: &mut Vec<Command>) -> Option<Dialog> {
    if ed.doc.is_dirty() {
        return Some(Dialog::Confirm(command));
    }
    out.push(command);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_coordinates_are_understood() {
        let p = LatLon::new(45.87, 3.035);
        for s in ["45.870, 3.035", " 45.87 3.035 ", "45.87;3.035"] {
            assert_eq!(parse_place(s), Some(p), "{s}");
        }
        for s in ["", "45.87", "91, 3", "a, b", "1, 2, 3"] {
            assert_eq!(parse_place(s), None, "{s}");
        }
    }
}
