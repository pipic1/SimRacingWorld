package io.github.pipic1.simracingworld;

import android.app.NativeActivity;
import android.os.Process;

/**
 * Activité dont le processus s'arrête avec elle.
 *
 * Android garde sinon le processus en réserve, mais winit ne crée qu'une boucle d'événements par
 * processus : le lancement suivant planterait. Et comme winit ignore la destruction de l'activité,
 * NativeActivity.onDestroy attendrait sans fin un code Rust qui tourne encore.
 */
abstract class RustActivity extends NativeActivity {
    /** Appelée une fois android_main terminée ; le système sait déjà que l'activité se ferme. */
    @Override
    public void finish() {
        super.finish();
        Process.killProcess(Process.myPid());
    }

    /** Destruction voulue par le système : ne pas passer par NativeActivity, qui bloquerait. */
    @Override
    protected void onDestroy() {
        Process.killProcess(Process.myPid());
        super.onDestroy();
    }
}
