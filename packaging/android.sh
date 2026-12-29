#!/bin/bash
# Assemble dist/SimRacingWorld.apk sans Gradle. Usage : android.sh dossier_abi...
# Chaque dossier (arm64-v8a, x86_64) contient libeditor_app.so et libgame_engine.so.
# Signature : $SRW_KEY (PKCS12) et $SRW_KEY_PASS ; sinon une clé d'essai jetable.
set -euo pipefail
cd "$(dirname "$0")/.."
tools=$(ls -d "$ANDROID_HOME"/build-tools/3[5-9]* | sort -V | tail -1)
platform=$(ls -d "$ANDROID_HOME"/platforms/android-3[5-9]* | sort -V | tail -1)/android.jar
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
IFS=. read -r a b c <<< "$version"
T=target/android; rm -rf $T; mkdir -p $T/res/mipmap-xxxhdpi $T/assets/examples $T/classes $T/apk/lib dist
cp -r packaging/android/res/values $T/res/
cp examples/*.rallyproj $T/assets/examples/
python3 packaging/icon.py $T/res/mipmap-xxxhdpi/icone.png
"$tools/aapt2" compile --dir $T/res -o $T/res.zip
"$tools/aapt2" link -I "$platform" --manifest packaging/android/AndroidManifest.xml \
    -A $T/assets \
    --min-sdk-version 28 --target-sdk-version 34 \
    --version-name "$version" --version-code $((a * 10000 + b * 100 + c)) -o $T/base.apk $T/res.zip
javac -nowarn --release 11 -cp "$platform" -d $T/classes $(find packaging/android/java -name '*.java')
"$tools/d8" --release --min-api 28 --lib "$platform" --output $T/apk $(find $T/classes -name '*.class')
for d in "$@"; do cp -r "$d" $T/apk/lib/; done
cp $T/base.apk $T/raw.apk
# -0 : bibliothèques non compressées, chargées directement depuis l'apk.
(cd $T/apk && zip -qr -0 ../raw.apk lib && zip -q ../raw.apk classes.dex)
"$tools/zipalign" -f -P 16 4 $T/raw.apk $T/aligned.apk
if [ -z "${SRW_KEY:-}" ]; then
  export SRW_KEY=$T/test.p12 SRW_KEY_PASS=essai-simracing
  keytool -genkeypair -keystore $SRW_KEY -storetype PKCS12 -storepass $SRW_KEY_PASS -alias srw \
      -keyalg RSA -keysize 2048 -validity 10000 -dname CN=SimRacingWorld 2>/dev/null
  echo "Clé d'essai : cet apk ne pourra pas être mis à jour par un autre."
fi
"$tools/apksigner" sign --ks "$SRW_KEY" --ks-pass env:SRW_KEY_PASS --out dist/SimRacingWorld.apk $T/aligned.apk
"$tools/apksigner" verify --min-sdk-version 28 dist/SimRacingWorld.apk
ls -lh dist/SimRacingWorld.apk
