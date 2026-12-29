//! Matériau des pictogrammes, jauges et cadrans (voir `glyph.wesl`).

use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    None = 0,
    Pin = 1,
    Car = 2,
    Flag = 3,
    Bend = 4,
    Thermometer = 5,
    Tyre = 6,
    Plan = 7,
    Battery = 9,
    Pump = 10,
    Bar = 11,
    Column = 12,
    Steering = 13,
    Cells = 14,
    Tank = 15,
    Tachometer = 16,
    Crest = 18,
    Surface = 19,
    Arrow = 20,
    Chevron = 21,
    Handbrake = 22,
    Pause = 23,
    Wheel = 24,
}

/// Paramètres propres à chaque figure ; changer une valeur ne renvoie que 64 octets.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    #[uniform(0)]
    pub p: Vec4,
    #[uniform(0)]
    pub q: Vec4,
    #[uniform(0)]
    pub ink: LinearRgba,
    #[uniform(0)]
    pub alt: LinearRgba,
}

impl UiMaterial for Glyph {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/hud/glyph.wesl".into()
    }
}

impl Glyph {
    pub fn new(shape: Shape, ink: Color) -> Self {
        Self {
            p: Vec4::new(shape as u8 as f32, 0.0, 0.0, 0.0),
            q: Vec4::ZERO,
            ink: ink.into(),
            alt: Color::srgba(1.0, 1.0, 1.0, 0.30).into(),
        }
    }

    /// Valeur de jauge, arrondie : une variation invisible ne redessine rien.
    pub fn value(mut self, v: f32) -> Self {
        self.p.y = (v * 500.0).round() / 500.0;
        self
    }

    pub fn params(mut self, z: f32, w: f32) -> Self {
        (self.p.z, self.p.w) = (z, w);
        self
    }

    /// Flèche de virage de `degrees`, cadrée au centre quelle que soit sa forme.
    pub fn bend(degrees: f32, right: bool, ink: Color) -> Self {
        let a = degrees.to_radians();
        // Une épingle se lit mieux serrée, une courbe rapide mieux ample.
        let r = if degrees > 150.0 { 0.42 } else { 0.55 + 0.35 * (1.0 - degrees / 150.0) };
        let reach = if degrees > 150.0 { 0.25 } else { 0.12 };
        let end = Vec2::new(r * (a.cos() - 1.0), -r * a.sin());
        let t = Vec2::new(-a.sin(), -a.cos());
        let n = Vec2::new(-t.y, t.x);
        let head = end + t * reach;
        let mut lo = Vec2::new(-0.17, 0.0);
        let mut hi = Vec2::new(0.17, 1.0);
        let top = if degrees >= 90.0 { Vec2::new(-r, -r - 0.17) } else { end };
        for p in [head + n * 0.42, head - n * 0.42, head + t * 0.62, top] {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let size = (hi - lo).max_element();
        let mid = (lo + hi) * 0.5;
        let mut g = Self::new(Shape::Bend, ink);
        g.p = Vec4::new(g.p.x, a, if right { 1.0 } else { -1.0 }, r);
        g.q = Vec4::new(mid.x, mid.y, 1.92 / size, reach);
        g
    }
}
