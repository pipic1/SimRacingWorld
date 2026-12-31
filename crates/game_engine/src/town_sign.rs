//! Panneaux français d'entrée et sortie d'agglomération (EB10 / EB20) nommés d'après OSM.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use world_gen::TownSign;

/// Spawne tous les panneaux d'entrée/sortie de village sous `root`.
pub fn spawn_all(
    commands: &mut Commands,
    root: Entity,
    signs: &[TownSign],
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    if signs.is_empty() {
        return;
    }
    let pole_mesh = meshes.add(Cylinder::new(0.034, 2.25));
    let pole_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.56, 0.58, 0.60),
        metallic: 0.72,
        perceptual_roughness: 0.36,
        ..default()
    });
    let back_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.46, 0.48, 0.50),
        metallic: 0.55,
        perceptual_roughness: 0.48,
        ..default()
    });
    let plate_w = 1.18f32;
    let plate_h = 0.44f32;
    let face_mesh = meshes.add(Rectangle::new(plate_w, plate_h));
    let box_mesh = meshes.add(Cuboid::new(plate_w, plate_h, 0.028));

    for sign in signs {
        let tex = images.add(sign_image(&sign.name, sign.exit));
        let face_mat = materials.add(StandardMaterial {
            base_color_texture: Some(tex),
            perceptual_roughness: 0.38,
            metallic: 0.04,
            ..default()
        });
        let parent = commands
            .spawn((
                Transform::from_translation(Vec3::from_array(sign.pos))
                    .with_rotation(Quat::from_rotation_y(sign.yaw)),
                Visibility::default(),
                ChildOf(root),
            ))
            .id();
        // Poteau galvanisé.
        commands.spawn((
            Mesh3d(pole_mesh.clone()),
            MeshMaterial3d(pole_mat.clone()),
            Transform::from_xyz(0.0, 1.12, 0.0),
            ChildOf(parent),
        ));
        // Caisson métallique du panneau.
        commands.spawn((
            Mesh3d(box_mesh.clone()),
            MeshMaterial3d(back_mat.clone()),
            Transform::from_xyz(0.0, 2.02, 0.0),
            ChildOf(parent),
        ));
        // Face avant tournée vers le pilote qui arrive (+Z en repère local panneau = -forward).
        commands.spawn((
            Mesh3d(face_mesh.clone()),
            MeshMaterial3d(face_mat),
            Transform::from_xyz(0.0, 2.02, 0.016),
            ChildOf(parent),
        ));
    }
}

/// Rasterise un panneau EB10 (entrée) ou EB20 (sortie, barré rouge) en RGBA8 sRGB.
fn sign_image(raw_name: &str, exit: bool) -> Image {
    const W: usize = 512;
    const H: usize = 192;
    let mut buf = vec![242u8; W * H * 4];
    for p in buf.chunks_exact_mut(4) {
        p[0] = 240;
        p[1] = 240;
        p[2] = 236;
        p[3] = 255;
    }

    let set_px = |buf: &mut [u8], x: usize, y: usize, c: [u8; 3]| {
        if x < W && y < H {
            let i = (y * W + x) * 4;
            buf[i] = c[0];
            buf[i + 1] = c[1];
            buf[i + 2] = c[2];
        }
    };

    // Liseré rouge réglementaire (marge 8 px, épaisseur 16 px).
    let red = [196u8, 28, 32];
    for y in 0..H {
        for x in 0..W {
            let in_outer = x >= 8 && x < W - 8 && y >= 8 && y < H - 8;
            let in_inner = x >= 24 && x < W - 24 && y >= 24 && y < H - 24;
            if in_outer && !in_inner {
                set_px(&mut buf, x, y, red);
            }
        }
    }

    // Texte majuscule centré en police bitmap 5×7 grasse.
    let label = clean_label(raw_name);
    let chars: Vec<char> = label.chars().take(18).collect();
    if !chars.is_empty() {
        let avail_w = (W - 76) as f32;
        let step_units = chars.len() * 6 - 1;
        let scale = ((avail_w / step_units as f32).floor() as usize).clamp(4, 12);
        let text_w = step_units * scale;
        let text_h = 7 * scale;
        let start_x = (W.saturating_sub(text_w)) / 2;
        let start_y = (H.saturating_sub(text_h)) / 2;
        let ink = [22u8, 24, 28];
        for (ci, ch) in chars.iter().enumerate() {
            let rows = glyph(*ch);
            let ox = start_x + ci * 6 * scale;
            for (ry, bits) in rows.iter().enumerate() {
                for rx in 0..5 {
                    if (bits >> (4 - rx)) & 1 != 0 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                set_px(&mut buf, ox + rx * scale + dx, start_y + ry * scale + dy, ink);
                            }
                        }
                    }
                }
            }
        }
    }

    // Barre diagonale rouge (panneau EB20 de sortie d'agglomération).
    if exit {
        let slash = [198u8, 26, 30];
        let wf = W as f32;
        let hf = H as f32;
        for y in 16..H - 16 {
            for x in 16..W - 16 {
                // Diagonale bas-gauche -> haut-droite.
                let nx = x as f32 / wf;
                let ny = 1.0 - y as f32 / hf;
                if (nx - ny).abs() < 0.055 {
                    set_px(&mut buf, x, y, slash);
                }
            }
        }
    }

    Image::new(
        Extent3d { width: W as u32, height: H as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        buf,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

fn clean_label(s: &str) -> String {
    s.trim()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'À' | 'Â' | 'Ä' => 'A',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'î' | 'ï' | 'Î' | 'Ï' => 'I',
            'ô' | 'ö' | 'Ô' | 'Ö' => 'O',
            'ù' | 'û' | 'ü' | 'Ù' | 'Û' | 'Ü' => 'U',
            'ç' | 'Ç' => 'C',
            'œ' | 'Œ' => 'E',
            _ => c.to_ascii_uppercase(),
        })
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '\''))
        .collect()
}

/// Police bitmap 5×7 (5 bits par ligne, MSB à gauche).
fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '-' => [0b00000, 0b00000, 0b00000, 0b01110, 0b00000, 0b00000, 0b00000],
        '\'' => [0b00100, 0b00100, 0b01000, 0b00000, 0b00000, 0b00000, 0b00000],
        _ => [0; 7],
    }
}
