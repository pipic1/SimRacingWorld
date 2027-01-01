//! Source unique de vérité d'une spéciale : modèle sérialisable, géométrie de la
//! ligne centrale, validation et format `.rallyproj`.
//!
//! **Repère local** (identique à Bevy et glTF, main droite, Y vers le haut) :
//! `x` = est, `y` = altitude, `z` = sud, en mètres depuis [`TrackProject::origin`].

mod centerline;
mod demo;
mod geo;
pub mod gpx;
mod imagery;
mod io;
mod model;
mod panorama;
mod stats;
pub mod sun;
mod terrain;
mod validate;

pub use centerline::{Centerline, Nearest, TrackSample};
pub use demo::demo_project;
pub use geo::{LatLon, Projection};
pub use imagery::AerialImagery;
pub use io::{ProjectError, ProjectFormat};
pub use model::*;
pub use panorama::Panorama;
pub use stats::TrackStats;
pub use terrain::TerrainGrid;
pub use validate::{Issue, Severity, validate};
