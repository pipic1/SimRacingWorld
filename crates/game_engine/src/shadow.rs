//! Ombres du soleil nettes au pied de l'obstacle, floues au loin.
//!
//! Le soleil n'est pas un point : la pénombre s'élargit d'un centimètre par mètre entre
//! l'obstacle et le sol. Bevy a bien une ombre à pénombre variable, mais sa formule est celle d'une
//! lampe proche : sous un soleil, elle dépend de la cascade et laisse une couture à chaque
//! frontière. Le calcul d'ici la remplace dans son propre shader, en mètres.
//!
//! Il ne sert qu'aux caméras en `ShadowFilteringMethod::Temporal`, dont le TAA lisse le grain ;
//! les autres, les phares et la brume gardent le filtre d'origine.
//!
//! Bevy refait toutes les cascades pour chaque caméra active. [`ShadowReach`] limite ce que
//! paient les petites caméras annexes, reflets et rétroviseur.

use bevy::camera::primitives::{CascadesFrusta, Frustum};
use bevy::light::SimulationLightSystems;
use bevy::prelude::*;
use bevy::shader::{Shader, Source};
use bevy::shape::{HalfSpace, ViewFrustum};

/// Shader de Bevy complété, et les deux endroits où il l'est.
const TARGET: &str = "render/shadows.wesl";
const IMPORT: &str = "import bevy_render::{\n";
const CALL: &str = "    return sample_shadow_map(
        light_local.xy,
        light_local.z,
        array_index,
        frag_coord_xy,
        texel_size,
    );
}

fn fetch_directional_shadow(";

const SOFT: &str = include_str!("shadow.wesl");

pub struct ShadowPlugin;

impl Plugin for ShadowPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreUpdate, complete).add_systems(
            PostUpdate,
            bound
                .after(SimulationLightSystems::UpdateLightFrusta)
                .before(SimulationLightSystems::CheckLightVisibility),
        );
    }
}

/// Nombre de cascades proches où une caméra annexe fait dessiner des ombres. Au-delà, rien n'y est
/// projeté : ce qu'elle voit y reçoit le soleil sans obstacle.
#[derive(Component, Clone, Copy)]
pub struct ShadowReach(pub usize);

/// Vide les cascades lointaines des caméras annexes : un volume que rien ne touche remplace le
/// leur, sur le processeur comme sur la carte graphique.
fn bound(cameras: Query<(Entity, &ShadowReach)>, mut suns: Query<&mut CascadesFrusta>) {
    for mut sun in &mut suns {
        for (camera, reach) in &cameras {
            if let Some(cascades) = sun.frusta.get_mut(&camera) {
                cascades.iter_mut().skip(reach.0).for_each(|f| *f = nowhere());
            }
        }
    }
}

fn nowhere() -> Frustum {
    // Il faudrait se trouver au-dessus d'un million de kilomètres.
    Frustum(ViewFrustum { half_spaces: [HalfSpace::new(vec4(0.0, 1.0, 0.0, -1e9)); 6] })
}

/// Complète les shaders de Bevy dès qu'ils sont chargés.
fn complete(mut events: MessageReader<AssetEvent<Shader>>, mut shaders: ResMut<Assets<Shader>>) {
    for event in events.read() {
        let AssetEvent::Added { id } = event else { continue };
        let Some(shader) = shaders.get(*id) else { continue };
        let path = shader.path.clone();
        // Le même nom existe ailleurs : seuls ceux de Bevy PBR comptent.
        if !path.contains("bevy_pbr") {
            continue;
        }
        let Source::Wesl(source) = &shader.source else { continue };
        let text = if path.ends_with(TARGET) {
            softened(source)
        } else if path.ends_with(crate::fade::TARGET) {
            crate::fade::animated(source)
        } else {
            continue;
        };
        match text {
            Some(text) => {
                let dependencies = shader.file_dependencies.clone();
                let mut next = Shader::from_wesl(text, path);
                next.file_dependencies = dependencies;
                let _ = shaders.insert(*id, next);
            }
            None => warn!("{path} laissé tel quel : ce shader de Bevy a changé"),
        }
    }
}

fn softened(source: &str) -> Option<String> {
    // Une copie de travail de Bevy peut avoir des fins de ligne Windows.
    let source = source.replace("\r\n", "\n");
    let ready = source.contains("fn soft_sun_shadow(");
    if ready || source.matches(CALL).count() != 1 || !source.contains(IMPORT) {
        return None;
    }
    let call = CALL.replacen("    return ", "    @else\n    return ", 1);
    let soft = "    @if(SHADOW_FILTER_METHOD_TEMPORAL && !NO_ARRAY_TEXTURES_SUPPORT)
    return soft_sun_shadow(
        light_id, cascade_index, light_local.xy, light_local.z, array_index, surface_normal,
        frag_coord_xy,
    );
";
    let text = source.replacen(CALL, &format!("{soft}{call}"), 1).replacen(
        IMPORT,
        &format!("import package::render::utils::interleaved_gradient_noise;\n\n{IMPORT}"),
        1,
    );
    Some(format!("{text}\n{}", SOFT.replace("\r\n", "\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_casts_in_a_dropped_cascade() {
        use bevy::camera::primitives::Aabb;
        let hill = Aabb::from_min_max(Vec3::splat(-5_000.0), Vec3::splat(5_000.0));
        let at = bevy::math::Affine3A::from_translation(vec3(300.0, 900.0, -40.0));
        assert!(!nowhere().intersects_obb(&hill, &at, false, true));
        assert!(!nowhere().intersects_obb(&hill, &at, false, false));
    }

    /// Échoue si une mise à jour de Bevy déplace le code visé.
    #[test]
    fn bevy_shadow_shader_is_softened_once_loaded() {
        use bevy::render::{
            RenderPlugin,
            settings::{RenderCreation, WgpuSettings},
        };
        let mut app = App::new();
        // Les shaders embarqués se chargent sans carte graphique ni fenêtre.
        let settings = WgpuSettings { backends: None, ..default() };
        app.add_plugins(
            DefaultPlugins
                .set(RenderPlugin {
                    render_creation: RenderCreation::Automatic(Box::new(settings)),
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::log::LogPlugin>(),
        )
        .add_plugins(ShadowPlugin);
        let mut load = |mark: &str| {
            (0..500)
                .find_map(|_| {
                    app.update();
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    let shaders = app.world().resource::<Assets<Shader>>();
                    shaders.iter().find_map(|(_, s)| match &s.source {
                        Source::Wesl(t) if t.contains(mark) => Some(t.to_string()),
                        _ => None,
                    })
                })
                .unwrap_or_else(|| panic!("le shader de Bevy a changé : {mark}"))
        };
        let text = load("fn soft_sun_shadow(");
        let faded = load("fn fade_turn(");
        assert!(crate::fade::animated(&faded).is_none(), "complété deux fois");
        assert!(text.contains("@else\n    return sample_shadow_map("));
        assert!(text.contains("return soft_sun_shadow("));
        assert!(softened(&text).is_none(), "complété deux fois");
        assert!(softened("fn autre() {}").is_none());
    }
}
