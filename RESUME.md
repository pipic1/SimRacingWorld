# État d'avancement

Branche `claude/busy-dirac-uh2vli`. Ne pas fusionner vers `main` ni créer de tag sans accord explicite.
Historique détaillé et installation Windows : [docs/REPRISE.md](docs/REPRISE.md).
Mémoire technique et skills agent : [AGENTS.md](AGENTS.md) et `.agents/skills/`.

## Lots intégrés et vérifiés

- **Éclairage, Atmosphère & Post-Processing** : `Tonemapping::AgX` par défaut avec `ColorGrading` multiplicatif sans écrasement des ombres, `Bloom::NATURAL`, 4 cascades d'ombres dès `High` (185 m / 240 m en Ultra), ratio `DirectionalLight` / `EnvironmentMapLight` + `IrradianceVolume` calibré, `FogFalloff::ExponentialSquared` par temps clair (zéro délavage au premier plan, brume bleutée au loin), `VolumetricFog` optimisé (16/24 pas) et anneau montagneux alpin procédural (`vista_ring`) en repli sans panorama DEM.
- **Caméra, Voiture & Particules** : poursuite dynamique 3/4 (décalage latéral en virage/dérive, FOV dynamique `56° → 75°`, secousses surface/glisse, `MotionBlur` `shutter_angle: 0.25`), roulis/tangage visuel `BodySpring` avec compensation sur les moyeux, ombre de contact bi-couche châssis + 4 roues (`GroundShade`), reflets temps réel `gloss.wesl` + boue mate `mud.wesl`, panaches de poussière arrière (`dust.rs` + `soft.wesl` forward-scattering) et projections de gravillons (`debris.rs`).
- **Voiture refaite** : caisse d'un seul tenant (`bodywork.rs` : ailes élargies, prises d'air et optiques creusées), livrée rouge, blanc et noir (`livery.rs`, 2048², avec occlusion et rugosité), feux à LED, aileron, lame, diffuseur (`car_aero.sculta`) et jantes à doubles branches (`car_rim.sculta`). Reflet de face et boue contenus pour que la couleur ne grisaille plus.
- **Végétation modelée** : arbres, buissons et fougères lus dans `assets/models/vegetation/` (`vegetation.rs`, voir `SOURCES.md` dans ce dossier), matière `leaf.rs` / `leaf*.wesl` (teinte par plante, contre-jour, vent), modèles procéduraux gardés en repli.
- **Talus et falaises** : un seul bloc scanné (`rocks.rs`, 4 niveaux de détail) instancié partout avec une matière triplanaire (`rock.wesl` : mousse, neige) ; parois continues sur les tronçons rocheux (`cliffs.rs`), blocs rares ailleurs (`banks.rs`), racines des arbres de crête (`roots.rs`), public en surplomb derrière une rubalise (`scenery.rs::balconies`). Terre : texture `earth_*`.
- **Bords de route réalistes & Décors** : shader `tarmac.wesl` en 3 zones + `height_lerp` + lignes blanches usées/craquelées + débordement terre/gravier dans les cordes de virage (`TarmacParams` exposés), bombé central (~3–4 cm) + léger fossé rural (`SWALE` 12 cm), étagement de l'herbe (0–20 cm touffes sèches `grass_dry`, 20 cm–1 m variée, pied des murets/haies `grass_wall`) + cailloux 3D (`stone`), glissières en acier galvanisé patiné, rubalises animées au vent (`tape.rs` / `tape.wesl`) + spectateurs, et variation de teinte par instance sur les arbres/buissons/haies (`merge_instance_tinted`).
- **HUD et menu pause** : panneaux gris-bleu sombre translucides (`rgba(13, 18, 26, 0.86)`) à coins arrondis (`6 px`) et ombre portée discrète (lisibles sur nuages clairs), notes de copilote épurées sans halo excessif, barre de progression colorée vert/rouge en direct, mini-carte topographique, compte-tours vectoriel, mode photo et télémétrie.

## Commandes utiles

```powershell
cargo check -p world_gen -p game_engine -p exporters --tests
cargo test --workspace --locked
cargo build --release -p game_engine -p editor_app
.\target\debug\game_engine.exe --quality high --time 4.5 --screenshot preview.png
.\target\debug\game_engine.exe --project examples\alpes.rallyproj --quality high --at 400 --time 7.0 --screenshot alpes.png
```

> Attention : `editor_app` lance `game_engine.exe` situé dans le **même dossier** (`target\debug\` ou `target\release\`). Compiler les deux binaires dans le même profil pour éviter de lancer un ancien exécutable.
