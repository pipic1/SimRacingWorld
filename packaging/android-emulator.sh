#!/bin/bash
# Démarre un téléphone Android simulé (serveur GitHub) et attend qu'il soit prêt.
set -euo pipefail
echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666", OPTIONS+="static_node=kvm"' | sudo tee /etc/udev/rules.d/99-kvm4all.rules >/dev/null
sudo udevadm control --reload-rules
sudo udevadm trigger --name-match=kvm
# Le téléphone simulé réserve 7,4 Go : on retire du serveur GitHub, jetable, des outils inutiles ici.
if [ "${GITHUB_ACTIONS:-}" = true ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/share/swift; df -h "$HOME" | tail -1
fi
b=$ANDROID_HOME/cmdline-tools/latest/bin
image="system-images;android-34;default;x86_64"
export ANDROID_AVD_HOME="$HOME/.android/avd"
mkdir -p "$ANDROID_AVD_HOME"
(yes || true) | $b/sdkmanager --install "$image" emulator platform-tools >/dev/null
echo no | $b/avdmanager create avd -n srw -k "$image" -d pixel_6 --force
nohup "$ANDROID_HOME/emulator/emulator" -avd srw -no-window -no-audio -no-boot-anim -no-snapshot -gpu swiftshader_indirect -memory 4096 > /tmp/emulateur.log 2>&1 &
export PATH=$ANDROID_HOME/platform-tools:$PATH
if ! timeout 420 bash -c 'adb wait-for-device; until [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d "\r")" = 1 ]; do sleep 2; done'; then
  tail -40 /tmp/emulateur.log; exit 1
fi
adb shell settings put global window_animation_scale 0
adb shell getprop ro.build.version.release
