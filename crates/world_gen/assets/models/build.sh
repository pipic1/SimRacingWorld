#!/bin/sh
# Regénère un modèle : ./build.sh nom… (SCULTA = chemin de bin/sculta.mjs)
set -e
cd "$(dirname "$0")"
for n in "$@"; do
  node "${SCULTA:?chemin de sculta.mjs}" eval --scene --out "$n.glb" ${PREVIEW:+--render "$PREVIEW/$n.png"} "$n.sculta"
done
