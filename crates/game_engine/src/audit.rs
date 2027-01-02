//! Relevé du coût de la scène au moment d'une capture (`--audit`) : ce que voient la caméra et
//! chaque cascade du soleil, en entités, en dessins distincts et en triangles.
//!
//! Aucune cadence d'image n'a de sens sur un rendu logiciel ; ces comptes, eux, sont les mêmes sur
//! toutes les machines et se comparent d'une version à l'autre.

use crate::camera::GameCamera;
use crate::foliage::FoliageMaterial;
use crate::gloss::GlossMaterial;
use crate::ground::GroundMaterial;
use crate::leaf::LeafMaterial;
use crate::rock::RockMaterial;
use crate::scene::Sun;
use crate::tarmac::TarmacMaterial;
use bevy::asset::UntypedAssetId;
use bevy::camera::visibility::{CascadesVisibleEntities, VisibilitySystems, VisibleEntities};
use bevy::light::SimulationLightSystems;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use std::time::Instant;

pub struct AuditPlugin;

impl Plugin for AuditPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Labels>().init_resource::<Triangles>().add_systems(
            PostUpdate,
            (weigh, report)
                .chain()
                .after(VisibilitySystems::CheckVisibility)
                .after(SimulationLightSystems::CheckLightVisibility),
        );
    }
}

/// Nom de ce que montre chaque maillage, rempli par `scene.rs` s'il y a un relevé.
#[derive(Resource, Default)]
pub struct Labels(pub HashMap<AssetId<Mesh>, String>);

/// Triangles de chaque maillage, relevés avant que Bevy ne les remette à la carte graphique.
#[derive(Resource, Default)]
struct Triangles(HashMap<AssetId<Mesh>, usize>);

fn weigh(meshes: Res<Assets<Mesh>>, mut known: ResMut<Triangles>) {
    for (id, mesh) in meshes.iter() {
        if let Ok(Some(indices)) = mesh.try_indices_option() {
            known.0.entry(id).or_insert(indices.len() / 3);
        }
    }
}

type Coats<'a> = (
    &'a Mesh3d,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a MeshMaterial3d<LeafMaterial>>,
    Option<&'a MeshMaterial3d<FoliageMaterial>>,
    Option<&'a MeshMaterial3d<GroundMaterial>>,
    Option<&'a MeshMaterial3d<TarmacMaterial>>,
    Option<&'a MeshMaterial3d<RockMaterial>>,
    Option<&'a MeshMaterial3d<GlossMaterial>>,
);

/// Matière d'une entité et famille sous laquelle la compter.
fn coat(c: &<Coats<'_> as bevy::ecs::query::QueryData>::Item<'_, '_>) -> (&'static str, Option<UntypedAssetId>) {
    let (_, plain, leaf, windy, ground, tarmac, rock, gloss) = c;
    plain
        .map(|m| ("standard", m.id().untyped()))
        .or(leaf.map(|m| ("feuillage .glb", m.id().untyped())))
        .or(windy.map(|m| ("herbe et feuilles", m.id().untyped())))
        .or(ground.map(|m| ("sol", m.id().untyped())))
        .or(tarmac.map(|m| ("bitume", m.id().untyped())))
        .or(rock.map(|m| ("roche", m.id().untyped())))
        .or(gloss.map(|m| ("vernis", m.id().untyped())))
        .map_or(("autre", None), |(n, id)| (n, Some(id)))
}

#[derive(Default)]
struct Bill {
    entities: usize,
    triangles: usize,
    draws: HashSet<(AssetId<Mesh>, Option<UntypedAssetId>)>,
    kinds: HashMap<&'static str, (usize, usize)>,
    /// Entités et triangles par modèle.
    models: HashMap<String, (usize, usize)>,
}

impl Bill {
    fn of(seen: impl Iterator<Item = Entity>, all: &Query<Coats>, weights: &Triangles, labels: &Labels) -> Self {
        let mut bill = Self::default();
        for c in seen.filter_map(|e| all.get(e).ok()) {
            let (kind, id) = coat(&c);
            let n = weights.0.get(&c.0.id()).copied().unwrap_or(0);
            bill.entities += 1;
            bill.triangles += n;
            bill.draws.insert((c.0.id(), id));
            let line = bill.kinds.entry(kind).or_default();
            line.0 += 1;
            line.1 += n;
            // Voiture et relief des ombres n'ont pas de nom : leur poids suffit à les reconnaître.
            let name = labels.0.get(&c.0.id()).cloned();
            let line = bill.models.entry(name.unwrap_or_else(|| format!("? {kind} {n}"))).or_default();
            line.0 += 1;
            line.1 += n;
        }
        bill
    }

    fn show(&self, name: &str) {
        let mut kinds: Vec<_> = self.kinds.iter().collect();
        kinds.sort_by_key(|(_, (_, n))| std::cmp::Reverse(*n));
        let kinds: Vec<_> =
            kinds.iter().map(|(k, (e, n))| format!("{k} {e} / {:.0} k", *n as f32 / 1e3)).collect();
        info!(
            "audit {name} : {} entités, {} dessins distincts, {:.0} k triangles ({})",
            self.entities,
            self.draws.len(),
            self.triangles as f32 / 1e3,
            kinds.join(", "),
        );
        let mut models: Vec<_> = self.models.iter().collect();
        models.sort_by_key(|(_, (_, n))| std::cmp::Reverse(*n));
        let models: Vec<_> = models
            .iter()
            .take(18)
            .map(|(k, (e, n))| format!("{k} {e} / {:.0} k", *n as f32 / 1e3))
            .collect();
        info!("audit {name}, plus lourds : {}", models.join(", "));
    }
}

/// Une image sur sept : la dernière ligne avant la capture décrit la scène en place.
fn report(
    mut frame: Local<u32>,
    mut before: Local<Option<Instant>>,
    (weights, labels): (Res<Triangles>, Res<Labels>),
    all: Query<Coats>,
    entities: Query<Entity, With<Mesh3d>>,
    camera: Single<(Entity, &VisibleEntities), With<GameCamera>>,
    others: Query<(Entity, &VisibleEntities), With<Camera>>,
    sun: Single<&CascadesVisibleEntities, With<Sun>>,
) {
    let (eye, seen) = camera.into_inner();
    if entities.iter().len() < 500 {
        return;
    }
    *frame += 1;
    let spent = before.replace(Instant::now()).map_or(0.0, |t| t.elapsed().as_secs_f32());
    info!("audit image {} : {spent:.2} s", *frame);
    if *frame % 7 != 0 {
        return;
    }
    Bill::of(entities.iter(), &all, &weights, &labels).show("monde");
    Bill::of(seen.entities.values().flatten().copied(), &all, &weights, &labels).show("caméra");
    for (k, cascade) in sun.entities.get(&eye).into_iter().flatten().enumerate() {
        Bill::of(cascade.entities.iter().copied(), &all, &weights, &labels)
            .show(&format!("ombre {k}"));
    }
    // Bevy refait toutes les cascades pour chaque caméra active, reflets et rétroviseur compris.
    for (view, seen) in &others {
        if view == eye {
            continue;
        }
        let Some(cascades) = sun.entities.get(&view) else { continue };
        Bill::of(seen.entities.values().flatten().copied(), &all, &weights, &labels)
            .show("caméra annexe");
        for (k, cascade) in cascades.iter().enumerate() {
            Bill::of(cascade.entities.iter().copied(), &all, &weights, &labels)
                .show(&format!("caméra annexe, ombre {k}"));
        }
    }
}
