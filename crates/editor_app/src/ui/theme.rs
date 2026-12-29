use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    Visuals, vec2,
};
use track_core::SurfaceType;

/// Palette désaturée ; une seule couleur d'accent, la terre cuite.
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bar: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub warning: Color32,
    pub error: Color32,
}

const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const DARK: Palette = Palette {
    dark: true,
    bar: c(0x1b2023),
    panel: c(0x22282b),
    raised: c(0x2f363a),
    hover: c(0x3a4247),
    line: c(0x343c40),
    text: c(0xe0e4e4),
    dim: c(0x98a3a6),
    accent: c(0xdc9468),
    on_accent: c(0x22160e),
    warning: c(0xd9b469),
    error: c(0xe0827a),
};

const LIGHT: Palette = Palette {
    dark: false,
    bar: c(0xeeece7),
    panel: c(0xf8f7f4),
    raised: c(0xe8e5df),
    hover: c(0xdcd8d0),
    line: c(0xdcd8d0),
    text: c(0x2b2f31),
    dim: c(0x666d70),
    accent: c(0xad5a35),
    on_accent: c(0xffffff),
    warning: c(0x8f6410),
    error: c(0xb23c33),
};

impl Palette {
    pub fn of(dark: bool) -> Self {
        if dark { DARK } else { LIGHT }
    }

    pub fn current(ui: &egui::Ui) -> Self {
        Self::of(ui.visuals().dark_mode)
    }

    /// Fond translucide des commandes posées sur la carte.
    pub fn overlay(&self) -> Color32 {
        self.panel.gamma_multiply(0.94)
    }
}

pub fn surface_color(s: SurfaceType) -> Color32 {
    match s {
        SurfaceType::Asphalt => c(0xe9e6df),
        SurfaceType::Gravel => c(0xe0b878),
        SurfaceType::Dirt => c(0xb87c55),
        SurfaceType::Grass => c(0x9cc27c),
    }
}

/// Descente bleue, plat clair, montée terre cuite ; saturation atteinte à 12 %.
pub fn slope_color(grade: f32) -> Color32 {
    let t = (grade / 0.12).clamp(-1.0, 1.0);
    let end = if t < 0.0 { c(0x5b9bc9) } else { c(0xd8643c) };
    c(0xe9e6df).lerp_to_gamma(end, t.abs())
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        f.font_data.insert(name.into(), FontData::from_static(bytes).into());
    };
    add("source", include_bytes!("../../assets/SourceSans3-Regular.ttf"));
    add("source-bold", include_bytes!("../../assets/SourceSans3-Semibold.ttf"));
    f.families.entry(FontFamily::Proportional).or_default().insert(0, "source".into());
    egui_phosphor::add_to_fonts(&mut f, egui_phosphor::Variant::Regular);
    let mut bold = f.families[&FontFamily::Proportional].clone();
    bold.insert(0, "source-bold".into());
    f.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(f);
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn apply(ctx: &egui::Context, dark: bool, touch: bool) {
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    let p = Palette::of(dark);
    ctx.all_styles_mut(move |s| {
        let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
        v.panel_fill = p.panel;
        v.window_fill = p.panel;
        v.window_stroke = Stroke::new(1.0, p.line);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = if p.dark { p.bar } else { Color32::WHITE };
        v.faint_bg_color = p.raised.gamma_multiply(0.5);
        v.override_text_color = Some(p.text);
        v.selection.bg_fill = p.accent.gamma_multiply(if p.dark { 0.55 } else { 0.45 });
        v.selection.stroke = Stroke::new(1.0, p.accent);
        v.hyperlink_color = p.accent;
        v.warn_fg_color = p.warning;
        v.error_fg_color = p.error;
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        for (w, bg) in [
            (&mut v.widgets.noninteractive, p.panel),
            (&mut v.widgets.inactive, p.raised),
            (&mut v.widgets.hovered, p.hover),
            (&mut v.widgets.active, p.hover),
            (&mut v.widgets.open, p.raised),
        ] {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.corner_radius = CornerRadius::same(8);
            w.fg_stroke = Stroke::new(1.0, p.text);
            w.bg_stroke = Stroke::NONE;
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
        s.visuals = v;
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(20);
        s.interaction.selectable_labels = false;
        let size = if touch { 40.0 } else { 30.0 };
        s.spacing.interact_size = vec2(size, size);
        s.spacing.button_padding = if touch { vec2(12.0, 9.0) } else { vec2(10.0, 5.0) };
        s.spacing.slider_rail_height = 4.0;
        s.spacing.icon_width = if touch { 22.0 } else { 18.0 };
        let more = if touch { 1.0 } else { 0.0 };
        for (style, font) in [
            (TextStyle::Body, FontId::proportional(14.5 + more)),
            (TextStyle::Button, FontId::proportional(14.5 + more)),
            (TextStyle::Small, FontId::proportional(12.5 + more)),
            (TextStyle::Heading, bold(18.0 + more)),
        ] {
            s.text_styles.insert(style, font);
        }
    });
}
