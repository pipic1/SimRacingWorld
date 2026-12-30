//! Briques communes à l'affichage et aux menus : polices, couleurs, panneaux.
//!
//! Les dimensions sont en pixels d'une maquette de 1280 × 720 ; `UiScale` les adapte.

use super::glyph::Glyph;
use bevy::prelude::*;
use bevy::text::{FontFeatureTag, FontFeatures};

pub const INK: Color = Color::srgb(0.97, 0.975, 0.98);
pub const DIM: Color = Color::srgba(0.86, 0.88, 0.91, 0.78);
pub const FAINT: Color = Color::srgba(0.86, 0.88, 0.91, 0.50);
pub const PANEL: Color = Color::srgba(13.0 / 255.0, 18.0 / 255.0, 26.0 / 255.0, 0.86);
pub const EDGE: Color = Color::srgba(0.62, 0.70, 0.80, 0.0);
pub const RULE: Color = Color::srgba(0.75, 0.80, 0.88, 0.18);
pub const ORANGE: Color = Color::srgb(0.965, 0.620, 0.220);
pub const HOT: Color = Color::srgb(0.925, 0.355, 0.130);
pub const GREEN: Color = Color::srgb(0.330, 0.780, 0.330);
pub const RED: Color = Color::srgb(0.950, 0.420, 0.290);
pub const BLUE: Color = Color::srgb(0.110, 0.530, 0.920);

/// Texte et son style.
pub type Label = (Text, (TextFont, TextColor, TextLayout));

#[derive(Resource, Clone)]
pub struct Kit {
    medium: Handle<Font>,
    bold: Handle<Font>,
}

impl FromWorld for Kit {
    fn from_world(world: &mut World) -> Self {
        let mut fonts = world.resource_mut::<Assets<Font>>();
        let mut load = |bytes: &[u8]| fonts.add(Font::from_bytes(bytes.to_vec()));
        Self {
            medium: load(include_bytes!("fonts/Inter-Medium.otf")),
            bold: load(include_bytes!("fonts/Inter-Bold.otf")),
        }
    }
}

impl Kit {
    fn style(
        &self,
        font: &Handle<Font>,
        size: f32,
        color: Color,
    ) -> (TextFont, TextColor, TextLayout) {
        (
            TextFont {
                font: font.into(),
                font_size: FontSize::Px(size),
                weight: FontWeight(if *font == self.bold { 700 } else { 500 }),
                // Chiffres de même largeur : un chrono qui ne tremble pas.
                font_features: FontFeatures::builder()
                    .enable(FontFeatureTag::TABULAR_FIGURES)
                    .build(),
                ..default()
            },
            TextColor(color),
            TextLayout::no_wrap(),
        )
    }

    pub fn text(&self, text: impl Into<String>, size: f32, color: Color) -> Label {
        (Text::new(text.into()), self.style(&self.medium, size, color))
    }

    pub fn bold(&self, text: impl Into<String>, size: f32, color: Color) -> Label {
        (Text::new(text.into()), self.style(&self.bold, size, color))
    }

    /// Texte centré sur un point d'un cadran.
    pub fn centered(&self, parent: &mut ChildSpawnerCommands, at: Vec2, content: impl Bundle) {
        parent
            .spawn(Node {
                position_type: PositionType::Absolute,
                left: px(at.x - 60.0),
                top: px(at.y - 40.0),
                width: px(120.0),
                height: px(80.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            })
            .with_child(content);
    }
}

pub fn size(w: f32, h: f32) -> Node {
    Node { width: px(w), height: px(h), flex_shrink: 0.0, ..default() }
}

/// Filet horizontal.
pub fn rule() -> impl Bundle {
    (Node { width: percent(100.0), height: px(1.0), ..default() }, BackgroundColor(RULE))
}

pub fn row(gap: f32) -> Node {
    Node { align_items: AlignItems::Center, column_gap: px(gap), ..default() }
}

/// Panneau dont le fond peut s'éclaircir.
#[derive(Component)]
pub struct Pane;

/// Fond gris-bleu très sombre semi-transparent à coins arrondis et légère ombre portée,
/// lisible même sur les nuages clairs.
pub fn panel(node: Node) -> impl Bundle {
    (
        Pane,
        BackgroundColor(PANEL),
        BorderColor::all(EDGE),
        BoxShadow::new(
            Color::srgba(0.0, 0.0, 0.0, 0.42),
            px(0.0),
            px(3.0),
            px(0.0),
            px(8.0),
        ),
        Node { border: UiRect::ZERO, border_radius: BorderRadius::all(px(6.0)), ..node },
    )
}

/// Écrit seulement si le texte change : sa mise en page est coûteuse.
pub fn put(text: &mut Mut<Text>, value: &str) {
    if text.0 != value {
        text.0 = value.into();
    }
}

pub fn tint(color: &mut Mut<TextColor>, value: Color) {
    if color.0 != value {
        color.0 = value;
    }
}

/// Remplace une figure si elle a changé.
pub fn draw(glyphs: &mut Assets<Glyph>, node: &MaterialNode<Glyph>, value: Glyph) {
    if glyphs.get(&node.0).is_some_and(|g| *g != value)
        && let Some(mut glyph) = glyphs.get_mut(&node.0)
    {
        *glyph = value;
    }
}
