#!/bin/bash
# Variables de compilation croisée pour Android 9 (API 28) et plus.
# Usage : packaging/android-env.sh aarch64|x86_64 >> "$GITHUB_ENV"
#    ou : export $(packaging/android-env.sh aarch64)
set -euo pipefail
case ${1:-} in
  aarch64) abi=arm64-v8a ;;
  x86_64) abi=x86_64 ;;
  *) echo "architecture attendue : aarch64 ou x86_64" >&2; exit 1 ;;
esac
ndk=${ANDROID_NDK_ROOT:-${ANDROID_NDK_LATEST_HOME:?NDK introuvable}}
target=$1-linux-android
bin=$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin
name=${target//-/_}
cat <<END
SRW_ABI=$abi
SRW_TARGET=$target
CC_$name=$bin/${target}28-clang
CXX_$name=$bin/${target}28-clang++
AR_$name=$bin/llvm-ar
CARGO_TARGET_${name^^}_LINKER=$bin/${target}28-clang
CARGO_TARGET_${name^^}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384
END
