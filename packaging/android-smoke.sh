#!/bin/bash
# Installe l'apk dans l'émulateur en cours, ouvre l'éditeur puis le moteur.
# Usage : android-smoke.sh fichier.apk dossier_images (il faut « adb root »)
set -euo pipefail
export PATH=$ANDROID_HOME/platform-tools:$PATH
p=io.github.pipic1.simracingworld; o=$2; mkdir -p "$o"
trap 'adb logcat -d > "$o/logcat.txt" 2>/dev/null || true' EXIT
# check <image> <processus> <attente s>
check() {
  sleep "$3"; adb exec-out screencap -p > "$o/$1.png"
  if ! adb shell pidof "$2" > /dev/null; then
    echo "$2 s'est arrêté"; adb logcat -d | grep -aE 'RustStdout|AndroidRuntime|DEBUG|panicked|bevy|wgpu' | tail -60; exit 1
  fi
  [ "$(stat -c %s "$o/$1.png")" -gt 15000 ] || { echo "image vide : $1"; exit 1; }
}
# Pas de carte graphique : un petit écran suffit.
adb shell wm size 540x1200; adb shell wm density 210
adb install -r "$1"; adb logcat -G 8M; adb logcat -c
adb shell am start -W -n $p/.EditorActivity; check editeur $p 20
adb root; sleep 3; adb wait-for-device
adb shell am start -W -n $p/.GameActivity; check moteur $p:engine 120
echo "éditeur et moteur vivants"
