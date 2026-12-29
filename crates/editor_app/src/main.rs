#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() {
    editor_app::main();
}

/// Sur Android, l'entrée est `android_main`, dans la bibliothèque.
#[cfg(target_os = "android")]
fn main() {}
