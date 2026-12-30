//! Réglages du joueur, conservés dans un fichier texte `clé = valeur`.

use crate::Quality;
use bevy::prelude::*;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum HudLevel {
    #[value(name = "complet")]
    Full,
    /// Tout, sur des panneaux presque transparents.
    #[value(name = "leger")]
    Light,
    /// Chrono, notes et compte-tours.
    #[value(name = "minimal")]
    Minimal,
    #[value(name = "masque")]
    Off,
}

impl HudLevel {
    pub const ALL: [Self; 4] = [Self::Full, Self::Light, Self::Minimal, Self::Off];

    /// Opacité des fonds, de 0 à 1 : les textes restent toujours pleins.
    pub fn veil(self) -> f32 {
        if self == Self::Light { 0.36 } else { 1.0 }
    }

    /// Niveau suivant, en boucle.
    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Complet",
            Self::Light => "Léger, transparent",
            Self::Minimal => "Minimal",
            Self::Off => "Masqué",
        }
    }
}

/// Actions associables à une touche et à un bouton de manette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Throttle,
    Brake,
    Left,
    Right,
    Handbrake,
    Boost,
    ShiftUp,
    ShiftDown,
    Gearbox,
    Camera,
    Reset,
    Line,
    Mute,
    Hud,
}

impl Act {
    pub const ALL: [Self; 14] = [
        Self::Throttle,
        Self::Brake,
        Self::Left,
        Self::Right,
        Self::Handbrake,
        Self::Boost,
        Self::ShiftUp,
        Self::ShiftDown,
        Self::Gearbox,
        Self::Camera,
        Self::Reset,
        Self::Line,
        Self::Mute,
        Self::Hud,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Throttle => "Accélérer",
            Self::Brake => "Freiner / reculer",
            Self::Left => "Tourner à gauche",
            Self::Right => "Tourner à droite",
            Self::Handbrake => "Frein à main",
            Self::Boost => "Poussée hybride",
            Self::ShiftUp => "Rapport supérieur",
            Self::ShiftDown => "Rapport inférieur",
            Self::Gearbox => "Boîte manuelle / auto",
            Self::Camera => "Changer de caméra",
            Self::Reset => "Replacer sur la route",
            Self::Line => "Trajectoire au sol",
            Self::Mute => "Couper le son",
            Self::Hud => "Affichage à l'écran",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Throttle => "accelerer",
            Self::Brake => "freiner",
            Self::Left => "gauche",
            Self::Right => "droite",
            Self::Handbrake => "frein_main",
            Self::Boost => "hybride",
            Self::ShiftUp => "rapport_plus",
            Self::ShiftDown => "rapport_moins",
            Self::Gearbox => "boite",
            Self::Camera => "camera",
            Self::Reset => "replacer",
            Self::Line => "trajectoire",
            Self::Mute => "muet",
            Self::Hud => "affichage",
        }
    }

    fn defaults(self) -> (KeyCode, Option<GamepadButton>) {
        use GamepadButton as B;
        match self {
            Self::Throttle => (KeyCode::KeyW, Some(B::RightTrigger2)),
            Self::Brake => (KeyCode::KeyS, Some(B::LeftTrigger2)),
            Self::Left => (KeyCode::KeyA, Some(B::DPadLeft)),
            Self::Right => (KeyCode::KeyD, Some(B::DPadRight)),
            Self::Handbrake => (KeyCode::Space, Some(B::South)),
            Self::Boost => (KeyCode::ShiftLeft, Some(B::East)),
            Self::ShiftUp => (KeyCode::KeyE, Some(B::RightTrigger)),
            Self::ShiftDown => (KeyCode::KeyQ, Some(B::LeftTrigger)),
            Self::Gearbox => (KeyCode::KeyT, Some(B::West)),
            Self::Camera => (KeyCode::KeyC, Some(B::North)),
            Self::Reset => (KeyCode::KeyR, Some(B::Select)),
            Self::Line => (KeyCode::KeyL, Some(B::RightThumb)),
            Self::Mute => (KeyCode::KeyM, None),
            Self::Hud => (KeyCode::KeyH, Some(B::DPadUp)),
        }
    }
}

macro_rules! table {
    ($name:ident, $kind:ident, [$($v:ident => $l:literal),+ $(,)?]) => {
        /// `(valeur, nom enregistré, libellé)`.
        const $name: &[($kind, &str, &str)] = &[$(($kind::$v, stringify!($v), $l)),+];
    };
}

// Libellés d'un clavier français tant que la disposition réelle est inconnue.
table!(KEYS, KeyCode, [
    KeyA => "Q", KeyB => "B", KeyC => "C", KeyD => "D", KeyE => "E", KeyF => "F", KeyG => "G",
    KeyH => "H", KeyI => "I", KeyJ => "J", KeyK => "K", KeyL => "L", KeyM => ",", KeyN => "N",
    KeyO => "O", KeyP => "P", KeyQ => "A", KeyR => "R", KeyS => "S", KeyT => "T", KeyU => "U",
    KeyV => "V", KeyW => "Z", KeyX => "X", KeyY => "Y", KeyZ => "W",
    Digit1 => "1", Digit2 => "2", Digit3 => "3", Digit4 => "4", Digit5 => "5", Digit6 => "6",
    Digit7 => "7", Digit8 => "8", Digit9 => "9", Digit0 => "0",
    ArrowUp => "Haut", ArrowDown => "Bas", ArrowLeft => "Gauche", ArrowRight => "Droite",
    Space => "Espace", ShiftLeft => "Maj gauche", ShiftRight => "Maj droite",
    ControlLeft => "Ctrl gauche", ControlRight => "Ctrl droite", AltLeft => "Alt",
    AltRight => "Alt Gr", Tab => "Tab", Backspace => "Retour arr.", Semicolon => "M",
    Quote => "ù", Comma => ";", Period => ":", Slash => "!", Backslash => "*",
    BracketLeft => "^", BracketRight => "$", IntlBackslash => "<", Backquote => "²",
    Minus => ")", Equal => "=", Insert => "Inser", Delete => "Suppr", Home => "Origine",
    End => "Fin", PageUp => "Page préc.", PageDown => "Page suiv.",
    Numpad0 => "Pavé 0", Numpad1 => "Pavé 1", Numpad2 => "Pavé 2", Numpad3 => "Pavé 3",
    Numpad4 => "Pavé 4", Numpad5 => "Pavé 5", Numpad6 => "Pavé 6", Numpad7 => "Pavé 7",
    Numpad8 => "Pavé 8", Numpad9 => "Pavé 9", NumpadAdd => "Pavé +", NumpadSubtract => "Pavé -",
    NumpadEnter => "Pavé Entrée",
]);

table!(PADS, GamepadButton, [
    South => "A", East => "B", West => "X", North => "Y", LeftTrigger => "LB",
    RightTrigger => "RB", LeftTrigger2 => "LT", RightTrigger2 => "RT", Select => "Select",
    LeftThumb => "Stick G", RightThumb => "Stick D", DPadUp => "Croix haut",
    DPadDown => "Croix bas", DPadLeft => "Croix gauche", DPadRight => "Croix droite",
]);

pub fn key_label(key: KeyCode) -> &'static str {
    KEYS.iter().find(|k| k.0 == key).map_or("?", |k| k.2)
}

pub fn key_allowed(key: KeyCode) -> bool {
    KEYS.iter().any(|k| k.0 == key)
}

pub fn pad_label(button: Option<GamepadButton>) -> &'static str {
    PADS.iter().find(|b| Some(b.0) == button).map_or("—", |b| b.2)
}

pub fn pad_allowed(button: GamepadButton) -> bool {
    PADS.iter().any(|b| b.0 == button)
}

#[derive(Resource, Debug, Clone, PartialEq)]
pub struct Settings {
    /// Volumes de 0 à 1.
    pub master: f32,
    pub engine: f32,
    pub effects: f32,
    pub quality: Quality,
    pub hud: HudLevel,
    /// Trajectoire peinte sur la route.
    pub line: bool,
    /// Occlusion ambiante à l'écran (et ombres de contact en qualité haute).
    pub occlusion: bool,
    /// Brume volumétrique, en qualité haute.
    pub volumetrics: bool,
    /// Flou de mouvement.
    pub blur: bool,
    /// Rendu des couleurs ACES ; sinon AgX.
    pub aces: bool,
    /// Poussière et projections.
    pub particles: bool,
    /// Ombres portées du soleil.
    pub shadows: bool,
    pub fullscreen: bool,
    /// Synchronisation verticale.
    pub vsync: bool,
    /// Correction de luminosité, en diaphragmes, -1 à 1.
    pub brightness: f32,
    /// Champ de vision ajouté à celui de chaque caméra, en degrés, -10 à 20.
    pub fov: f32,
    /// Multiplicateur de braquage, 0,5 à 1,5.
    pub sensitivity: f32,
    /// Zone morte du stick, 0 à 0,4.
    pub deadzone: f32,
    keys: [KeyCode; Act::ALL.len()],
    pads: [Option<GamepadButton>; Act::ALL.len()],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            master: 1.0,
            engine: 1.0,
            effects: 1.0,
            quality: if cfg!(target_os = "android") { Quality::Low } else { Quality::High },
            hud: HudLevel::Full,
            line: false,
            occlusion: true,
            volumetrics: true,
            blur: true,
            aces: false,
            particles: true,
            shadows: true,
            fullscreen: false,
            vsync: true,
            brightness: 0.0,
            fov: 0.0,
            sensitivity: 1.0,
            deadzone: 0.08,
            keys: Act::ALL.map(|a| a.defaults().0),
            pads: Act::ALL.map(|a| a.defaults().1),
        }
    }
}

impl Settings {
    pub fn key(&self, act: Act) -> KeyCode {
        self.keys[act as usize]
    }

    pub fn pad(&self, act: Act) -> Option<GamepadButton> {
        self.pads[act as usize]
    }

    /// Associe une touche ; l'action qui l'utilisait reçoit l'ancienne en échange.
    pub fn bind_key(&mut self, act: Act, key: KeyCode) {
        let old = std::mem::replace(&mut self.keys[act as usize], key);
        for (i, k) in self.keys.iter_mut().enumerate() {
            if *k == key && i != act as usize {
                *k = old;
            }
        }
    }

    pub fn bind_pad(&mut self, act: Act, button: GamepadButton) {
        let old = self.pads[act as usize].replace(button);
        for (i, b) in self.pads.iter_mut().enumerate() {
            if *b == Some(button) && i != act as usize {
                *b = old;
            }
        }
    }

    pub fn reset_controls(&mut self) {
        let fresh = Self::default();
        (self.keys, self.pads) = (fresh.keys, fresh.pads);
        (self.sensitivity, self.deadzone) = (fresh.sensitivity, fresh.deadzone);
    }

    fn encode(&self) -> String {
        let quality = match self.quality {
            Quality::Low => "basse",
            Quality::Medium => "moyenne",
            Quality::High => "haute",
            Quality::Ultra => "ultra",
        };
        let hud = match self.hud {
            HudLevel::Full => "complet",
            HudLevel::Light => "leger",
            HudLevel::Minimal => "minimal",
            HudLevel::Off => "masque",
        };
        let mut out = format!(
            "volume = {:.2}\nvolume_moteur = {:.2}\nvolume_effets = {:.2}\nqualite = {quality}\n\
             hud = {hud}\ntrajectoire = {}\nsensibilite = {:.2}\nzone_morte = {:.2}\n",
            self.master,
            self.engine,
            self.effects,
            if self.line { "oui" } else { "non" },
            self.sensitivity,
            self.deadzone,
        );
        let yes = |v: bool| if v { "oui" } else { "non" };
        out += &format!(
            "occlusion = {}\nbrume_volumetrique = {}\nflou = {}\nrendu = {}\n",
            yes(self.occlusion),
            yes(self.volumetrics),
            yes(self.blur),
            if self.aces { "aces" } else { "agx" },
        );
        out += &format!("particules = {}\nombres = {}\n", yes(self.particles), yes(self.shadows),);
        out += &format!(
            "plein_ecran = {}\nsynchro_verticale = {}\nluminosite = {:.2}\nchamp_vision = {:.0}\n",
            yes(self.fullscreen),
            yes(self.vsync),
            self.brightness,
            self.fov,
        );
        for act in Act::ALL {
            if let Some(k) = KEYS.iter().find(|k| k.0 == self.key(act)) {
                out += &format!("touche.{} = {}\n", act.slug(), k.1);
            }
            let pad = PADS.iter().find(|b| Some(b.0) == self.pad(act)).map_or("aucun", |b| b.1);
            out += &format!("manette.{} = {pad}\n", act.slug());
        }
        out
    }

    /// Ignore ce qu'elle ne comprend pas : un fichier abîmé ne bloque jamais le jeu.
    fn decode(text: &str) -> Self {
        let mut s = Self::default();
        let within = |v: &str, lo: f32, hi: f32| {
            v.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi))
        };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim());
            let act = |slug: &str| Act::ALL.into_iter().find(|a| a.slug() == slug);
            match key {
                "volume" => s.master = within(value, 0.0, 1.0).unwrap_or(s.master),
                "volume_moteur" => s.engine = within(value, 0.0, 1.0).unwrap_or(s.engine),
                "volume_effets" => s.effects = within(value, 0.0, 1.0).unwrap_or(s.effects),
                "sensibilite" => s.sensitivity = within(value, 0.5, 1.5).unwrap_or(1.0),
                "zone_morte" => s.deadzone = within(value, 0.0, 0.4).unwrap_or(s.deadzone),
                "trajectoire" => s.line = value != "non",
                "occlusion" => s.occlusion = value != "non",
                "brume_volumetrique" => s.volumetrics = value != "non",
                "flou" => s.blur = value != "non",
                "rendu" => s.aces = value != "agx",
                "particules" => s.particles = value != "non",
                "ombres" => s.shadows = value != "non",
                "plein_ecran" => s.fullscreen = value == "oui",
                "synchro_verticale" => s.vsync = value != "non",
                "luminosite" => s.brightness = within(value, -1.0, 1.0).unwrap_or(0.0),
                "champ_vision" => s.fov = within(value, -10.0, 20.0).unwrap_or(0.0),
                "qualite" => {
                    s.quality = match value {
                        "basse" => Quality::Low,
                        "moyenne" => Quality::Medium,
                        "ultra" => Quality::Ultra,
                        _ => Quality::High,
                    }
                }
                "hud" => {
                    s.hud = match value {
                        "leger" => HudLevel::Light,
                        "minimal" => HudLevel::Minimal,
                        "masque" => HudLevel::Off,
                        _ => HudLevel::Full,
                    }
                }
                _ => {
                    if let Some(act) = key.strip_prefix("touche.").and_then(act)
                        && let Some(k) = KEYS.iter().find(|k| k.1 == value)
                    {
                        s.keys[act as usize] = k.0;
                    }
                    if let Some(act) = key.strip_prefix("manette.").and_then(act) {
                        s.pads[act as usize] = PADS.iter().find(|b| b.1 == value).map(|b| b.0);
                    }
                }
            }
        }
        s
    }

    /// `None` si aucun fichier n'existe encore.
    pub fn load() -> Option<Self> {
        Some(Self::decode(&std::fs::read_to_string(path()?).ok()?))
    }

    pub fn save(&self) {
        // Les tests ne touchent pas aux réglages du développeur.
        if cfg!(test) {
            return;
        }
        let Some(path) = path() else { return };
        let write = || {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
            std::fs::write(&path, self.encode())
        };
        if let Err(e) = write() {
            warn!("réglages non enregistrés dans {} : {e}", path.display());
        }
    }
}

#[cfg(target_os = "android")]
pub fn private_dir() -> Option<PathBuf> {
    bevy::android::ANDROID_APP.get()?.internal_data_path()
}

fn path() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    let dir = private_dir()?;
    #[cfg(not(target_os = "android"))]
    let dir = {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let base = if cfg!(windows) {
            var("APPDATA")?
        } else {
            var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?
        };
        base.join("SimRacingWorld")
    };
    Some(dir.join("moteur.cfg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_survive_garbage() {
        let mut s = Settings {
            hud: HudLevel::Minimal,
            master: 0.4,
            quality: Quality::Ultra,
            fullscreen: true,
            vsync: false,
            brightness: -0.3,
            fov: 15.0,
            ..default()
        };
        s.bind_key(Act::Boost, KeyCode::KeyC);
        s.bind_pad(Act::Mute, GamepadButton::South);
        assert_eq!(s.key(Act::Camera), KeyCode::ShiftLeft, "échange attendu");
        assert_eq!(s.pad(Act::Handbrake), None);
        assert_eq!(Settings::decode(&s.encode()), s);
        assert_eq!(
            Settings::decode("volume = NaN\n???\nzone_morte = 9"),
            Settings { deadzone: 0.4, ..default() }
        );
    }
}
