//! Interface egui : affiche l'état et produit des commandes.

mod dialogs;
mod map;
mod panels;
mod profile;
mod theme;
mod widgets;

use crate::platform::{self, Pick};
use crate::state::*;
use dialogs::Dialog;
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Frame, Key, KeyboardShortcut, Layout, Margin,
    Modifiers, Panel, RichText, ScrollArea, Stroke, Ui, vec2,
};
use egui_phosphor::regular as icon;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use theme::{Palette, bold};
use track_core::Severity;
use widgets::{icon_button, primary};

/// Largeur sous laquelle le panneau passe en bas de l'écran.
const NARROW: f32 = 760.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Track,
    Biome,
    Report,
    Project,
}

const TABS: [(Tab, &str, &str); 4] = [
    (Tab::Track, icon::PATH, "Tracé"),
    (Tab::Biome, icon::LEAF, "Ambiance"),
    (Tab::Report, icon::GAUGE, "Bilan"),
    (Tab::Project, icon::SLIDERS_HORIZONTAL, "Projet"),
];

pub struct App {
    editor: Editor,
    map: map::MapUi,
    tab: Tab,
    /// Panneau du bas déplié (écran étroit).
    sheet: bool,
    dialog: Option<Dialog>,
    title: String,
    dark: Option<bool>,
    touch: bool,
}

impl App {
    pub fn new(ctx: &egui::Context, open: Option<PathBuf>, touch: bool) -> Self {
        theme::install_fonts(ctx);
        let waker = ctx.clone();
        Self {
            editor: Editor::start(Arc::new(move || waker.request_repaint()), open),
            map: map::MapUi::default(),
            tab: Tab::Track,
            sheet: false,
            dialog: None,
            title: String::new(),
            dark: None,
            touch,
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, narrow: bool, out: &mut Vec<Command>) {
        let p = Palette::current(ui);
        let (ed, touch) = (&self.editor, self.touch);
        let mut dialog = None;
        ui.horizontal(|ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            let menu = Button::new(RichText::new(icon::LIST).size(20.0)).frame_when_inactive(false);
            egui::containers::menu::MenuButton::from_button(menu).ui(ui, |ui| {
                ui.set_min_width(230.0);
                let item = |ui: &mut Ui, symbol: &str, label: &str, keys: &str| {
                    let text = format!("{symbol}   {label}");
                    let keys = if touch { "" } else { keys };
                    let button = Button::new(text).shortcut_text(keys).min_size(vec2(230.0, 0.0));
                    let hit = ui.add(button.frame_when_inactive(false)).clicked();
                    if hit {
                        ui.close();
                    }
                    hit
                };
                if item(ui, icon::FILE_PLUS, "Nouveau projet…", "Ctrl+N") {
                    dialog = Some(Dialog::new_project(ed));
                }
                if item(ui, icon::FOLDER_OPEN, "Ouvrir…", "Ctrl+O") {
                    dialog = Some(Dialog::open(ed));
                }
                if platform::HAS_BROWSER
                    && item(ui, icon::PATH, "Importer une trace GPX…", "Ctrl+I")
                {
                    dialog =
                        dialogs::guard(ed, Command::Browse(Pick::ImportGpx, String::new()), out);
                }
                if item(ui, icon::MOUNTAINS, "Charger la démo", "") {
                    dialog = dialogs::guard(ed, Command::Demo, out);
                }
                if let Some(path) = platform::example("alpes")
                    && item(ui, icon::MOUNTAINS, "Exemple : Alpes", "")
                {
                    dialog = dialogs::guard(ed, Command::OpenExample(path), out);
                }
                ui.separator();
                if item(ui, icon::FLOPPY_DISK, "Enregistrer", "Ctrl+S") {
                    dialog = save(ed, out);
                }
                if item(ui, icon::FLOPPY_DISK, "Enregistrer sous…", "Ctrl+Maj+S") {
                    dialog = Some(Dialog::save_as(ed, None));
                }
                ui.separator();
                if item(ui, icon::DOWNLOAD_SIMPLE, "Télécharger la zone", "") {
                    out.push(Command::Download);
                }
                if item(ui, icon::EXPORT, "Exporter…", "Ctrl+E") {
                    dialog = Some(Dialog::export());
                }
            });
            if icon_button(ui, icon::ARROW_U_UP_LEFT, "Annuler (Ctrl+Z)", ed.doc.can_undo())
                .clicked()
            {
                out.push(Command::Undo);
            }
            if icon_button(ui, icon::ARROW_U_UP_RIGHT, "Rétablir (Ctrl+Y)", ed.doc.can_redo())
                .clicked()
            {
                out.push(Command::Redo);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let text = match (narrow, ed.engine_running()) {
                    (true, _) => format!("{}  Rouler", icon::PLAY),
                    (false, true) => format!("{}  Mettre à jour le moteur 3D", icon::PLAY),
                    (false, false) => format!("{}  Lancer dans le moteur 3D", icon::PLAY),
                };
                let why = "Le tracé contient des erreurs : voir l'onglet Bilan.";
                let button = primary(ui, text, !ed.has_errors());
                if button.on_hover_text("F5").on_disabled_hover_text(why).clicked() {
                    out.push(Command::Launch);
                }
                if !narrow {
                    let busy = ed.is_busy(JobKind::Export);
                    let text = format!("{}  Exporter", icon::EXPORT);
                    if ui.add_enabled(!busy, Button::new(text)).clicked() {
                        dialog = Some(Dialog::export());
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let title = RichText::new(ed.title()).font(bold(15.0)).color(p.text);
                    let label = ui.add(egui::Label::new(title).truncate());
                    if ed.doc.is_dirty() {
                        label.on_hover_text(
                            "Modifications non enregistrées (reprises au prochain démarrage)",
                        );
                    }
                });
            });
        });
        if dialog.is_some() {
            self.dialog = dialog;
        }
    }

    /// Onglets ; en mode étroit, toucher l'onglet actif replie le panneau.
    fn tabs(&mut self, ui: &mut Ui, narrow: bool) {
        let p = Palette::current(ui);
        // Pastille sur le bilan quand la vérification a quelque chose à dire.
        let worst =
            self.editor.preview.as_ref().and_then(|v| v.issues.iter().map(|i| i.severity).max());
        let alert = worst.map(|s| if s == Severity::Error { p.error } else { p.warning });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let w = (ui.available_width() - 6.0) / 4.0;
            for (tab, symbol, label) in TABS {
                let on = self.tab == tab && (!narrow || self.sheet);
                let size = vec2(w, if narrow { 48.0 } else { 46.0 });
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label)
                });
                let color = if on { p.accent } else { p.dim };
                if response.hovered() || response.has_focus() {
                    ui.painter().rect_filled(rect, 8.0, p.raised.gamma_multiply(0.7));
                }
                let icon_at = rect.center_top() + vec2(0.0, 15.0);
                let font = egui::FontId::proportional(19.0);
                ui.painter().text(icon_at, Align2::CENTER_CENTER, symbol, font, color);
                let text_at = rect.center_bottom() - vec2(0.0, 11.0);
                let font = egui::FontId::proportional(12.0);
                let ink = if on { p.text } else { p.dim };
                ui.painter().text(text_at, Align2::CENTER_CENTER, label, font, ink);
                if let (Tab::Report, Some(color)) = (tab, alert) {
                    ui.painter().circle_filled(icon_at + vec2(12.0, -7.0), 4.0, color);
                }
                if response.clicked() {
                    self.sheet = !(self.sheet && self.tab == tab);
                    self.tab = tab;
                }
            }
        });
    }

    fn panel(&mut self, ui: &mut Ui, narrow: bool, out: &mut Vec<Command>) {
        ScrollArea::vertical().id_salt(self.tab as u8).auto_shrink([false, false]).show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin { left: 16, right: 16, top: 10, bottom: 0 })
                .show(ui, |ui| panels::show(ui, self.tab, &mut self.editor, narrow, out));
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context, out: &mut Vec<Command>) {
        if self.dialog.is_some() {
            return;
        }
        let ctrl = |key| KeyboardShortcut::new(Modifiers::COMMAND, key);
        let shift = |key| KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, key);
        let pressed = |s: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&s));
        if pressed(shift(Key::S)) {
            self.dialog = Some(Dialog::save_as(&self.editor, None));
        }
        if pressed(ctrl(Key::S)) {
            self.dialog = save(&self.editor, out);
        }
        if pressed(ctrl(Key::N)) {
            self.dialog = Some(Dialog::new_project(&self.editor));
        }
        if pressed(ctrl(Key::O)) {
            self.dialog = Some(Dialog::open(&self.editor));
        }
        if platform::HAS_BROWSER && pressed(ctrl(Key::I)) {
            self.dialog =
                dialogs::guard(&self.editor, Command::Browse(Pick::ImportGpx, String::new()), out);
        }
        if pressed(ctrl(Key::E)) {
            self.dialog = Some(Dialog::export());
        }
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            out.push(Command::Launch);
        }
        // Dans un champ de texte, ces touches appartiennent à la saisie.
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if pressed(shift(Key::Z)) || pressed(ctrl(Key::Y)) {
            out.push(Command::Redo);
        }
        if pressed(ctrl(Key::Z)) {
            out.push(Command::Undo);
        }
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Delete) || key(Key::Backspace) {
            out.push(Command::DeleteSelection);
        }
        if key(Key::Escape) {
            out.push(Command::Select(Selection::None));
            out.push(Command::SetTool(Tool::Browse));
        }
        if key(Key::D) {
            out.push(Command::SetTool(Tool::Draw));
        }
        if key(Key::V) {
            out.push(Command::SetTool(Tool::Browse));
        }
        if key(Key::F) {
            out.push(Command::Fit);
        }
    }

    /// Tâches en cours et messages, au bas de la carte.
    fn notices(&self, ctx: &egui::Context, map: egui::Rect, out: &mut Vec<Command>) {
        let ed = &self.editor;
        if ed.jobs.is_empty() && ed.notices.is_empty() {
            return;
        }
        let at = map.center_bottom() - vec2(0.0, 64.0);
        let area = egui::Area::new(egui::Id::unique("messages")).order(egui::Order::Foreground);
        area.pivot(Align2::CENTER_BOTTOM).fixed_pos(at).constrain_to(map).show(ctx, |ui| {
            let p = Palette::current(ui);
            let width = (map.width() - 24.0).min(420.0);
            ui.set_width(width);
            let card = Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(12, 6));
            for job in &ed.jobs {
                let status = job.status();
                card.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(&status.label);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, icon::X, "Annuler", true).clicked() {
                                out.push(Command::Cancel(job.id));
                            }
                        });
                    });
                    if let Some(f) = status.fraction {
                        let bar = egui::ProgressBar::new(f).desired_height(5.0).fill(p.accent);
                        ui.add(bar);
                    }
                });
            }
            for (i, n) in ed.notices.iter().enumerate() {
                let (symbol, color) = match n.kind {
                    NoticeKind::Info => (icon::CHECK, p.accent),
                    NoticeKind::Warning => (icon::WARNING, p.warning),
                    NoticeKind::Error => (icon::WARNING_CIRCLE, p.error),
                };
                card.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(symbol).size(18.0).color(color));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, icon::X, "Fermer", true).clicked() {
                                out.push(Command::DismissNotice(i));
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(&n.text).wrap());
                            });
                        });
                    });
                });
            }
        });
    }
}

/// Enregistre sur place, ou demande un nom.
fn save(ed: &Editor, out: &mut Vec<Command>) -> Option<Dialog> {
    if ed.doc.path.is_none() {
        return Some(Dialog::save_as(ed, None));
    }
    out.push(Command::Save);
    None
}

impl eframe::App for App {
    #[cfg(target_os = "android")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some([left, top, right, bottom]) = platform::insets() {
            let k = ctx.pixels_per_point();
            let [left, top, right, bottom] = [left, top, right, bottom].map(|v| v as f32 / k);
            raw.safe_area_insets =
                Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { left, right, top, bottom }));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let tiles = self.editor.poll();
        self.map.add_tiles(&ctx, tiles);
        let dark = self.editor.settings.dark;
        if self.dark != Some(dark) {
            self.dark = Some(dark);
            theme::apply(&ctx, dark, self.touch);
        }
        let mut out = Vec::new();
        self.shortcuts(&ctx, &mut out);

        let p = Palette::of(dark);
        let safe = ctx.content_rect();
        ui.painter().rect_filled(ui.max_rect(), 0.0, p.bar);
        let mut root = ui.new_child(egui::UiBuilder::new().max_rect(safe));
        let ui = &mut root;
        let narrow = safe.width() < NARROW;
        let bar = Frame::new().fill(p.bar).inner_margin(Margin::symmetric(8, 7));
        Panel::top("barre").frame(bar).show(ui, |ui| self.top_bar(ui, narrow, &mut out));
        let side = Frame::new().fill(p.panel);
        if narrow {
            let height = if self.sheet { (safe.height() * 0.5).min(420.0) } else { 56.0 };
            Panel::bottom("feuille").frame(side).resizable(false).exact_size(height).show(
                ui,
                |ui| {
                    ui.add_space(4.0);
                    self.tabs(ui, true);
                    if self.sheet {
                        self.panel(ui, true, &mut out);
                    }
                },
            );
        } else {
            Panel::right("panneau").frame(side).resizable(false).exact_size(336.0).show(ui, |ui| {
                Frame::new()
                    .inner_margin(Margin { left: 10, right: 10, top: 8, bottom: 0 })
                    .show(ui, |ui| self.tabs(ui, false));
                self.panel(ui, false, &mut out);
            });
            let frame = side.inner_margin(Margin::symmetric(12, 6));
            Panel::bottom("profil").frame(frame).resizable(false).exact_size(146.0).show(
                ui,
                |ui| {
                    profile::show(ui, &mut self.editor, ui.available_height(), &mut out);
                },
            );
        }
        let map = CentralPanel::no_frame().show(ui, |ui| {
            let rect = ui.max_rect();
            self.map.show(ui, &mut self.editor, self.touch, &mut out);
            rect
        });
        let map = map.inner;
        self.notices(&ctx, map, &mut out);
        if let Some(d) = self.dialog.take() {
            self.dialog = dialogs::show(&ctx, d, &mut self.editor, &mut out);
        }
        let idle = ctx.input(|i| !i.pointer.any_down()) && !ctx.egui_wants_keyboard_input();
        let hover = self.editor.next_hover.take();
        let changed = !out.is_empty() || self.editor.hover != hover;
        self.editor.hover = hover;
        for command in out {
            self.editor.run(command);
        }
        if idle {
            self.editor.run(Command::Seal);
        }
        let title = format!("{} — SimRacingWorld", self.editor.title());
        // Chaque commande de fenêtre provoque une image : seulement au changement.
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if changed {
            ctx.request_repaint();
        }
        if let Some(delay) = self.editor.tick(Instant::now(), ctx.input(|i| i.focused)) {
            ctx.request_repaint_after(delay);
        }
    }

    fn on_exit(&mut self) {
        self.editor.shutdown();
    }
}
