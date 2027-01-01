# SimRacingWorld

Éditeur de spéciales de rallye sur données OpenStreetMap / relief réel et moteur de conduite 3D, écrits en Rust (Windows, Linux, Android).

Pour les choix techniques et le découpage en crates, voir [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Installation

### Prérequis
- **Rust ≥ 1.97.1** (édition 2024) via [rustup](https://rustup.rs)
- **Windows** : Build Tools Visual Studio (*Développement Desktop en C++*)
- **Linux** : `libudev-dev`, `libwayland-dev`, `libxkbcommon-dev`

### Compilation

```bash
cargo build --release -p editor_app -p game_engine
```

Pour que le bouton **« Lancer dans le moteur 3D »** de l'éditeur trouve directement le moteur, les deux exécutables (`editor_app` et `game_engine`) doivent être dans le même dossier (c'est le cas dans `target/release/` ou `target/debug/`).

## Commandes

### Éditeur (`editor_app`)

```bash
cargo run --bin editor_app -- [projet.rallyproj|trace.gpx] [--tactile]
```

- `projet.rallyproj` : ouvre directement une spéciale (ex. `examples/alpes.rallyproj`).
- `trace.gpx` : importe une trace GPS GPX (simplifiée automatiquement) en nouvelle spéciale éditable.
- `--tactile` : force la mise en page téléphone (400 × 800) pour les essais sur ordinateur.

Lors du téléchargement de la zone (automatique avant le premier `F5` si le tracé n'a pas encore de relief), l'éditeur récupère en France métropolitaine le relief **IGN RGE ALTI 1 m** (rééchantillonné à 2 m) et l'orthophoto **IGN BD ORTHO** (repli mondial sur Terrarium + Esri World Imagery), ainsi que les bâtiments typés/colorés et le mobilier urbain OpenStreetMap (parkings, voies ferrées, passages piétons, lampadaires, feux, panneaux Stop, abribus, clôtures). La carte de l'éditeur propose les fonds **Relief**, **OSM** et **Satellite**.

### Moteur 3D (`game_engine`)

```bash
cargo run --bin game_engine -- [options]
```

| Option | Rôle |
|---|---|
| `--project <fichier>` | Charge un `.rallyproj` (sans l'option : spéciale de démonstration). |
| `--watch` | Surveille le fichier projet et régénère le monde à chaque modification. |
| `--autopilot` | Active le pilote automatique (rend la main dès que le joueur touche aux commandes). |
| `--quality <low\|medium\|high\|ultra>` | Finesse du rendu et des textures (défaut : celle du menu, `high` au départ). |
| `--clock "<JJ/MM HH:MM>"` | Soleil du lieu à cette date et cette heure légale, nuit comprise. Aussi dans le menu de pause, « Heure et lumière ». |
| `--hud <complet\|leger\|minimal\|masque>` | Affichage à l'écran (défaut : celui du menu). |
| `--camera <chase\|cockpit\|hood\|bumper\|aerial>` | Caméra initiale (défaut : `chase`). |
| `--screenshot <sortie.png>` | Enregistre une capture PNG puis quitte. |
| `--at <mètres>` | Place la voiture à cette distance du départ (avec `--screenshot`). |
| `--time <secondes>` | Simule du pilotage automatique avant la capture (avec `--screenshot`). |
| `--yaw <degrés>` | Impose l'azimut de visée de la caméra depuis le nord (avec `--screenshot`). |
| `--menu <pause\|options\|commandes\|photo\|telemetry\|quitter>` | Ouvre une page du menu sur la capture. |
| `--touch` | Montre les commandes tactiles sur la capture. |
| `--size <LxH>` | Taille de la fenêtre, par exemple `2340x1080`. |

Exemple de capture sur la spéciale alpine :

```bash
cargo run --bin game_engine -- --project examples/alpes.rallyproj --screenshot apercu.png --yaw 230
```

### Tests et vérification

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

### Modèles 3D (Sculta)

Les accessoires de bord de route embarqués dans `crates/world_gen/assets/models/*.glb` sont générés à partir de leurs sources `.sculta` avec [Sculta](https://github.com/wrong-nebula/sculta) :

```bash
npx -y sculta-3d eval --strict --critique --profile visual --scene \
  --out crates/world_gen/assets/models/barrier.glb \
  crates/world_gen/assets/models/barrier.sculta
```

## Contrôles

### Moteur 3D

Les touches clavier sont repérées par leur position physique (ZQSD sur AZERTY = WASD sur QWERTY).

| Action | Clavier | Manette | Tactile |
|---|---|---|---|
| Accélérer / Freiner | `Z` / `S` ou `↑` / `↓` | `RT` / `LT` | `GAZ` / `FREIN` |
| Tourner | `Q` / `D` ou `←` / `→` | Stick gauche / Croix | `<` / `>` |
| Frein à main | `Espace` | `A` / `×` (Sud) | `MAIN` |
| Poussée hybride | `Maj gauche` | `B` / `○` (Est) | `BOOST` |
| Passer un rapport | `A` / `E` (`Q` / `E` en QWERTY) | `LB` / `RB` | — |
| Boîte manuelle / auto | `T` | `X` / `□` (Ouest) | — |
| Changer de caméra | `C` | `Y` / `△` (Nord) | `CAM` |
| Regarder autour de soi | — | Stick droit | — |
| Trajectoire au sol | `L` | Clic stick droit | — |
| Replacer sur la route | `R` | `Select` / `Back` | `RESET` |
| Couper / activer le son | `,` (`M` en QWERTY) | — | — |
| Affichage : complet, léger (transparent), minimal, masqué | `H` | Croix haut | — |
| Sources des données | `F1` | — | — |
| Plein écran | `F11` | — | — |
| Pause / Menu | `Échap` | `Start` | `II` ou bouton Retour |
| Recommencer (à l'arrivée) | `Entrée` | — | — |

Touches et boutons se réassignent dans **Pause › Commandes et calibration** (les flèches restent
toujours actives) ; les réglages sont conservés dans `SimRacingWorld/moteur.cfg` du dossier de
configuration de l'utilisateur.

#### Affichage

Chaque valeur vient de la simulation :

- **Hybride** : une pression donne jusqu'à 3 s de poussée à 100 kW ; lever le pied la coupe. Il faut
  25 % de charge, regagnés au freinage (60 kW au plus).
- **Pneus** : ils chauffent avec le glissement et la charge, refroidissent avec la vitesse. Plein
  rendement entre 60 et 105 °C, jusqu'à 7 % d'adhérence en moins à froid, 12 % en surchauffe, 10 % usés.
- **Freins** : la barre est pleine à 600 °C, où ils commencent à perdre du mordant.
- **Classement** : 15 concurrents fictifs, aux temps déduits du temps estimé du tracé et de sa graine.
  L'écart affiché est celui sur le premier d'entre eux, au même endroit de la spéciale.
- **Trajectoire** : chevrons verts (libre), blancs (à surveiller) ou rouges (freiner).

*Pause › Options* règle l'affichage (complet, minimal, masqué), la trajectoire, les volumes et la
qualité. Le mode photo enregistre ses PNG dans `Images/SimRacingWorld` (ou `Pictures`).

### Éditeur

| Raccourci | Action |
|---|---|
| `D` / `V` | Outil Tracer / Parcourir |
| `F` | Recadrer la carte sur le tracé |
| `Suppr` / `Retour` | Supprimer le point ou l'accessoire sélectionné |
| `Échap` | Désélectionner et passer en mode Parcourir |
| `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Maj+Z`) | Annuler / Rétablir |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+I` / `Ctrl+S` / `Ctrl+Maj+S` | Nouveau / Ouvrir / Importer GPX / Enregistrer / Enregistrer sous |
| `Ctrl+E` | Exporter (glTF 2.0 ou Assetto Corsa) |
| `F5` | Lancer ou mettre à jour dans le moteur 3D |

## Packaging Android

La CI assemble un APK autonome sans Gradle (`packaging/android.sh`) contenant l'éditeur, le moteur 3D et les spéciales d'exemple (`examples/`).
