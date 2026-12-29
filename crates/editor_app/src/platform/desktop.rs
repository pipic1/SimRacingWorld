use super::Pick;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub const TOUCH: bool = false;
/// Sélecteurs de fichiers du système disponibles.
pub const HAS_BROWSER: bool = true;

pub fn data_dir() -> PathBuf {
    let var = |name| env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))
    };
    base.unwrap_or_else(env::temp_dir).join("SimRacingWorld")
}

pub fn geo_config() -> geo_osm::Config {
    geo_osm::Config::default()
}

/// Moteur 3D lancé par l'éditeur.
#[derive(Default)]
pub struct Engine(Option<Child>);

impl Engine {
    pub fn is_running(&mut self) -> bool {
        self.0.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    pub fn launch(&mut self, project: &Path) -> Result<(), String> {
        let exe = find_engine().ok_or(
            "Le moteur 3D est introuvable : placez « game_engine » à côté de l'éditeur, ou dans le PATH.",
        )?;
        let child = Command::new(&exe)
            .arg("--project")
            .arg(project)
            .arg("--watch")
            .spawn()
            .map_err(|e| format!("Impossible de lancer {} : {e}", exe.display()))?;
        self.0 = Some(child);
        Ok(())
    }
}

fn find_engine() -> Option<PathBuf> {
    let name = format!("game_engine{}", env::consts::EXE_SUFFIX);
    let beside = env::current_exe().ok().and_then(|e| e.parent().map(Path::to_owned));
    let path = env::var_os("PATH").unwrap_or_default();
    beside.into_iter().chain(env::split_paths(&path)).map(|d| d.join(&name)).find(|p| p.is_file())
}

/// Bloquant : à appeler hors du thread d'interface.
pub fn browse(pick: Pick, folder: &Path, name: &str) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_directory(folder);
    let project = |d: rfd::FileDialog| d.add_filter("Projet de spéciale", &["rallyproj"]);
    match pick {
        Pick::Open => project(dialog).set_title("Ouvrir une spéciale").pick_file(),
        Pick::ImportGpx => {
            dialog.add_filter("Trace GPS", &["gpx"]).set_title("Importer une trace GPX").pick_file()
        }
        Pick::Save => {
            project(dialog).set_title("Enregistrer la spéciale").set_file_name(name).save_file()
        }
        Pick::ExportFolder => dialog.set_title("Dossier d'export").pick_folder(),
    }
}
