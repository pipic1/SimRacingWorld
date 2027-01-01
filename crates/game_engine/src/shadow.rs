//! Ombres du soleil nettes au pied de l'obstacle, floues au loin.
//!
//! Le soleil n'est pas un point : la pénombre s'élargit d'un centimètre par mètre entre
//! l'obstacle et le sol. Bevy a bien une ombre à pénombre variable, mais sa formule est celle d'une
//! lampe proche : sous un soleil, elle dépend de la cascade et laisse une couture à chaque
//! frontière. Le calcul d'ici la remplace dans son propre shader, en mètres.
//!
//! Il ne sert qu'aux caméras en `ShadowFilteringMethod::Temporal`, dont le TAA lisse le grain ;
//! les autres, les phares et la brume gardent le filtre d'origine.

use bevy::prelude::*;
use bevy::shader::{Shader, Source};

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
        app.add_systems(PreUpdate, soften);
    }
}

fn soften(mut events: MessageReader<AssetEvent<Shader>>, mut shaders: ResMut<Assets<Shader>>) {
    for event in events.read() {
        let AssetEvent::Added { id } = event else { continue };
        let Some(shader) = shaders.get(*id) else { continue };
        let path = shader.path.clone();
        // Le même nom existe ailleurs : seul celui de Bevy PBR compte.
        if !(path.ends_with(TARGET) && path.contains("bevy_pbr")) {
            continue;
        }
        let Source::Wesl(source) = &shader.source else { continue };
        match softened(source) {
            Some(text) => {
                let dependencies = shader.file_dependencies.clone();
                let mut next = Shader::from_wesl(text, path);
                next.file_dependencies = dependencies;
                let _ = shaders.insert(*id, next);
            }
            None => warn!("ombres douces absentes : le shader d'ombre de Bevy a changé"),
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
        let text = (0..500)
            .find_map(|_| {
                app.update();
                std::thread::sleep(std::time::Duration::from_millis(5));
                let shaders = app.world().resource::<Assets<Shader>>();
                shaders.iter().find_map(|(_, s)| match &s.source {
                    Source::Wesl(t) if t.contains("fn soft_sun_shadow(") => Some(t.to_string()),
                    _ => None,
                })
            })
            .expect("le shader d'ombre de Bevy a changé");
        assert!(text.contains("@else\n    return sample_shadow_map("));
        assert!(text.contains("return soft_sun_shadow("));
        assert!(softened(&text).is_none(), "complété deux fois");
        assert!(softened("fn autre() {}").is_none());
    }
}
