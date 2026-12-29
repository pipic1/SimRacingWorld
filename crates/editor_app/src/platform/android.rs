use super::Pick;
use jni::objects::{JObject, JString, JValue};
use jni::{JavaVM, jni_sig, jni_str};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use winit::platform::android::activity::AndroidApp;

pub const TOUCH: bool = true;
/// Pas de sélecteur système : les projets vivent dans le dossier interne.
pub const HAS_BROWSER: bool = false;

static APP: OnceLock<AndroidApp> = OnceLock::new();

pub fn init(app: AndroidApp) {
    // Seul échec possible : activité recréée dans le même processus.
    let _ = APP.set(app);
}

pub fn data_dir() -> PathBuf {
    APP.get().and_then(AndroidApp::internal_data_path).unwrap_or_else(std::env::temp_dir)
}

pub fn geo_config() -> geo_osm::Config {
    geo_osm::Config::new(data_dir().join("cache"))
}

/// Marges couvertes par les barres du système et le clavier, en pixels :
/// gauche, haut, droite, bas.
pub fn insets() -> Option<[i32; 4]> {
    let app = APP.get()?;
    let (r, w) = (app.content_rect(), app.native_window()?);
    (r.right > r.left && r.bottom > r.top).then(|| {
        [r.left, r.top, w.width() - r.right, w.height() - r.bottom].map(|v| v.max(0))
    })
}

/// Le moteur est une activité du même APK, dans son propre processus.
#[derive(Default)]
pub struct Engine {
    started: bool,
}

impl Engine {
    /// L'activité est `singleTask` : la redémarrer la ramène au premier plan. On ne sait
    /// pas si elle vit encore, mais écrire la session ne coûte rien.
    pub fn is_running(&mut self) -> bool {
        self.started
    }

    pub fn launch(&mut self, _project: &Path) -> Result<(), String> {
        start_engine().map_err(|e| format!("Le moteur 3D n'a pas démarré : {e}"))?;
        self.started = true;
        Ok(())
    }
}

fn start_engine() -> jni::errors::Result<()> {
    let Some(app) = APP.get() else {
        return Err(jni::errors::Error::NullPtr("activité"));
    };
    // SAFETY : la machine virtuelle et l'activité vivent aussi longtemps que `app`, et la
    // référence globale de l'activité n'est qu'empruntée (`JObject` ne la libère pas).
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
        let package = env
            .call_method(
                &activity,
                jni_str!("getPackageName"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        let class = JString::from_str(env, "io.github.pipic1.simracingworld.GameActivity")?;
        env.call_method(
            &intent,
            jni_str!("setClassName"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&package), JValue::Object(&class)],
        )?;
        env.call_method(
            &activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })
}

pub fn browse(_: Pick, _: &Path, _: &str) -> Option<PathBuf> {
    None
}
