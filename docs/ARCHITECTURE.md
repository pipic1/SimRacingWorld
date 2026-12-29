# Architecture

## Crates

| Crate | Rôle | Dépend de |
|---|---|---|
| `track_core` | Modèle `TrackProject`, spline `Centerline`, statistiques, validation, format `.rallyproj` | — |
| `geo_osm` | Overpass, relief Terrarium, snapping, cache disque | `track_core` |
| `world_gen` | `TrackProject` → `World` (maillages, instances, collisions, textures PBR) | `track_core` |
| `exporters` | `World` → glTF 2.0 et dossier Assetto Corsa | `world_gen` |
| `editor_app` | Éditeur (egui) | tous sauf le moteur |
| `game_engine` | Jeu (Bevy) | `track_core`, `world_gen` |

Les types publics n'exposent ni `glam`, ni egui, ni Bevy : chaque application garde
ses propres versions sans conflit.

## Repère

`x` = est, `y` = haut, `z` = sud, en mètres depuis `TrackProject::origin`. C'est le
repère de Bevy et de glTF. Les caps se comptent depuis le nord, dans le sens horaire.

## Choix techniques

- **egui plutôt que GPUI.** GPUI 0.3 ne cible que Linux, macOS et Windows, or Android est
  requis. eframe 0.38 y fonctionne déjà dans Fission280, avec `NativeActivity` et un APK
  assemblé sans Gradle. L'état et les commandes de l'éditeur ne contiennent aucun type
  egui : seule la couche `ui` serait à réécrire pour changer de bibliothèque.
- **postcard plutôt que bincode.** bincode n'est plus maintenu : sa version 3.0.0 est une
  coquille vide qui refuse de compiler. Le format postcard n'est pas auto-descriptif,
  donc tout changement du modèle impose d'incrémenter `SCHEMA_VERSION`.
- **Projet autonome.** Relief et données OSM sont copiés dans le `.rallyproj` : le moteur
  et les exports n'ont jamais besoin du réseau.

## Éditeur → moteur

Le fichier est le protocole ; il n'y a pas de socket.

1. L'éditeur écrit un projet de session (fichier temporaire puis renommage atomique).
2. Il lance `game_engine --project <fichier> --watch`, cherché à côté de son exécutable.
3. Le moteur surveille la date et la taille du fichier. Quand elles changent, il regénère le
   monde en tâche de fond et le remplace. Un fichier invalide laisse l'ancien monde en place.

Sur Android, les deux applications sont deux activités du même APK. Elles partagent leur
dossier de fichiers ; l'éditeur démarre le moteur par un `Intent` interne.
