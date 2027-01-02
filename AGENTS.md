# SimRacingWorld — Mémoire Projet & Règles Agent

## Identité du projet & Stack
- **Moteur** : Rust (édition 2024, `rust-version = 1.97.1`), **Bevy `0.20.1`** (Vulkan sur Windows, RTX 5070 en dev local).
- **Workspace** :
  - `crates/track_core` : modèle `.rallyproj`, spline, surface, biomes, spéciale démo embarquée (`assets/demo.rallyproj`).
  - `crates/world_gen` : génération procédurale (relief, routes/profils, barrières/glissières, végétation, modèles, panorama).
  - `crates/game_engine` : rendu Bevy, physique 6-DOF, shaders `.wesl`, particules, caméra, audio, HUD, mode photo, capture `--screenshot`.
  - `crates/exporters` : export Assetto Corsa / glTF / FBX (ne pas casser `MaterialId` ni le mode `verges: None` de `road.rs`).
  - `crates/geo_osm` & `crates/editor_app` : import OSM/DEM et éditeur de spéciales (`eframe`).
- **Git** : branche active `claude/busy-dirac-uh2vli`. **Ne jamais fusionner vers `main` ni créer de tag sans accord explicite de l'utilisateur.**

## Pièges critiques à ne JAMAIS réintroduire (mémoire des sessions)
1. **`ColorGrading` Bevy 0.20** (`crates/game_engine/src/camera.rs`) :
   - **Jamais de `lift < 0` ni de `contrast > 1` dans `ColorGradingSection`** : ils s'appliquent en espace linéaire HDR avant le tonemapping et écrasent instantanément les sous-bois et l'asphalte à l'ombre en noir pur (`#000000`).
   - Utiliser `Tonemapping::AgX` par défaut (`settings.aces = false`) avec un ajustement multiplicatif doux (`shadows.gain ~ 0.88`, `midtones.gain = 1.0`, `highlights.gain ~ 1.05`, `gamma ~ 1.00–1.02`).
2. **Vernis voiture (`car.rs`, `gloss.rs`, `gloss.wesl`)** :
   - **Ne pas activer `StandardMaterial::clearcoat` de Bevy sur la voiture ni sur `car_aero`** : le clearcoat natif échantillonne uniquement le ciel nu de l'`EnvironmentMapLight` même en forêt, ce qui blanchit les pièces sombres/carbone (aileron et diffuseur deviennent tout blancs !).
   - Les reflets réalistes du décor (arbres, ciel, route) sont gérés par `GlossMaterial` (`gloss.wesl` + caméra 5 faces `Watcher`), avec `max_share` borné sur les pièces sombres.
   - **La voiture ne doit jamais redevenir grise** (demande explicite de l'utilisateur) : livrée rouge vif, blanc et noir (`livery.rs`, testée par `livery_is_vivid`). Garder le reflet de face du vernis bas (`coat(paint, 0.045, …)` : au-delà, le ciel voile la couleur) et la boue de `mud.wesl` en simple voile hors du bas de caisse.
   - Caisse : `bodywork.rs` (contour vu de dessus + profils en hauteur) et `livery.rs` partagent les mêmes coordonnées `(s, hauteur)` ; prises d'air et optiques y sont creusées et peintes par les mêmes fonctions. La boue garde l'ancien dépliage (`side_uv`/`top_uv` de `car.rs`), que lit `mud.wesl`. Après une retouche de la caisse, relancer `bake_light`.
3. **Brouillard & premier plan** (`crates/game_engine/src/scene.rs`) :
   - Par temps clair (`sky.fog_density < 0.0015`), utiliser `FogFalloff::ExponentialSquared` pour garder l'asphalte du premier plan net (`< 0,05 %` à 30 m) et n'installer la brume bleutée que sur les reliefs lointains. Réserver `Exponential` au brouillard météo dense.
   - Ombre du relief (`umbra.rs`) : maillage simplifié sur un calque que seul le soleil voit, `cull_mode: Face::Front`. Ne pas repasser en `Face::Back` (pentes tachées) ni rendre le terrain détaillé projeteur en `High`.
   - La brume volumétrique de Bevy ignore l'ombre des nuages : `camera.rs::veil` règle `FogVolume::light_intensity` ; densité dans `Sky::mist`. Trop dense à midi, elle voile tous les fonds.
   - Éblouissement du soleil : dans `film.wesl`, pas par le `Bloom` (il écrase les très petites sources). Il reconnaît le disque à son blanc pur : garder `sky.rs::DISK` assez haut.
   - Lumière indirecte (`bounce.rs`) : Bevy ne garde que 8 volumes par vue et fait leur moyenne pondérée. Ne pas dépasser `ACTIVE` tronçons, garder des poids très inférieurs à 1 pour le volume large et le lointain.
   - `TerrainGrid::is_consistent` relit toute la grille : jamais dans une boucle ni à chaque image.
   - Objets dans les ombres (`loading.rs::Shade`, `scene.rs::Cast`) : arbres et grands buissons projettent la forme de leur LOD1, sur le calque que seul le soleil voit ; haies et rochers (`Cell::solid`) projettent par le maillage fusionné de leur case, faces arrière seulement. Ne pas rendre projeteurs les niveaux visibles (jusqu'à trois fois plus d'objets d'ombre). Herbe, fougères et buissons de moins de 1,2 m n'en projettent pas : l'herbe est assise par l'assombrissement de son pied (`trees.rs::tuft`).
   - Herbe : elle pèse moins de 1 % des triangles, ne pas y chercher des i/s. `flora.rs::funnel` garde tout jusqu'à 3 m du bitume (demande explicite de l'utilisateur) et 28 % au-delà de 5 m ; les larges nappes (`grass_e/f/g`, prés et accotements) n'y passent pas et gardent un pied plus clair, sinon elles font des paquets sombres isolés.
   - Ombres douces (`shadow.rs`) : le shader d'ombre de Bevy est complété au chargement. Un test échoue si une mise à jour de Bevy déplace le code visé. Ne pas activer `soft_shadow_size` : sa formule laisse des coutures entre cascades.
   - `Sky::sun_dir` est l'astre qui éclaire (lune la nuit), toujours au-dessus de l'horizon ; le vrai soleil reste dans `Air::sun`. Sous `DUSK`, l'exposition ne rattrape volontairement que 55 % de la lumière perdue, sinon la nuit ressemble au jour.
   - Villages (`village.rs`) : les vitres des maisons sortent du générateur avec `MaterialId::Water` et sont triées au chargement (éteintes ou allumées) ; ne pas leur rendre la matière de l'eau. Seuls les `ACTIVE` lampadaires les plus proches éclairent, sans ombres portées.
   - `SunPreset` est rangé par rang dans les `.rallyproj` : n'ajouter de variante qu'à la fin.
   - Suite des travaux sur la lumière : `docs/TODO_LUMIERE.md`.
   - Survols d'avant-course (`flyover.rs`, joués par `intro.rs`) : plans obliques seulement, jamais à la verticale (les arbres lointains montrent leurs plans croisés). Changer de plan uniquement sous le fondu noir (flou de mouvement et TAA). Capture : `--screenshot x.png --flyover <secondes>`.
   - Coût des ombres (`shadow.rs::ShadowReach`, `umbra.rs`) : Bevy refait toutes les cascades pour chaque caméra active. Donner un `ShadowReach` à toute nouvelle caméra annexe. La voiture est sur son propre calque (`car_layer`) ; son ombre vient d'un seul maillage à deux faces (`caster_layer`) : avec les seules faces extérieures, un soleil bas traverse la caisse.
   - Transitions de niveaux (`fade.rs`) : la trame tourne avec la gigue du TAA. Ne pas la faire dépendre du numéro d'image, les caméras sans TAA scintilleraient.
   - Sol lointain (`decimate.rs`, `ground.rs::LEVELS`) : les bords de case ne bougent pas et tous les niveaux d'une case partagent la même `Aabb`, sinon des fentes ou des trous apparaissent.
   - Feux arrière (`car.rs::rear_glow`) : la lumière suit la hauteur du soleil ; une valeur de jour gardée la nuit inonde la scène de rouge.
4. **Espaces colorimétriques** (`crates/game_engine/src/assets.rs`) :
   - `albedo` → `Rgba8UnormSrgb` ; `orm` (AO/roughness/metallic) et `normal` → `Rgba8Unorm` linéaire. Ne pas casser cette séparation.
5. **Shaders `.wesl`** :
   - Embarqués via `embedded_asset!`, uniformes/textures d'extension en `@group(constants::MATERIAL_BIND_GROUP) @binding(100+)`.
   - Toujours écrire des vecteurs explicites (`vec2(...)`) dans l'arithmétique WGSL. Mots réservés à éviter comme noms : `patch`, `meta`, `smooth`… (erreur seulement à l'exécution, matière noire).
   - Sur le maillage asphalte (`road.rs` → `tarmac.wesl`), `VertexOutput.color.a` encode `1.0 - apex_cut` (débordement terre/gravier à l'intérieur des virages serrés ; `1.0` par défaut = aucun débordement).
   - Le même alpha porte aussi les rues (`road.rs`, `STREET`/`KERB`/`FOOTWAY`) : `20 − distance à la bordure` sur la chaussée d'un village, `40` sur la bordure, `60` sur le trottoir. Bordure et trottoir du moteur sont en `MaterialId::Asphalt` et dessinés par `tarmac.wesl` (joints au mètre, caniveau sale) ; l'export (`verges: None`) garde `Plaster`.
   - Rugosité du bitume sec : `0,55` dans les traces de roues à `0,90` ailleurs. Ne pas remettre un plancher à 0,78 (aspect plastique). En contrepartie, garder `sheen` : sans lui, le ciel rasant blanchit le goudron et la route paraît mouillée.
   - Joints et fissures du bitume (`TarmacParams::aged`) : un centimètre, interrompus et gris. Larges et noirs, ils dessinaient une grille.
   - Accotements (`flora.rs`, `SWATHS`) : nappes d'herbe qui se recouvrent, fusionnées dans les cases d'herbe ; sans elles le bord de route redevient une pelouse de golf.
   - Feuillages `.glb` : `leaf.rs` + `leaf*.wesl`. `plant_tint` existe en Rust et en WESL et les deux calculs doivent rester identiques, sinon la teinte saute quand une plante passe de l'instance à la case fusionnée.
   - Couleur des feuillages (`crown.rs`) : les textures des `.glb` sont trop claires et trop jaunes, `grade` les ramène vers une vraie feuille ; `shade` assombrit le cœur des houppiers dans les couleurs de sommets ; `leaf_light.wesl` ajoute l'ombre propre au-delà des ombres portées. Sans ces trois étapes, les forêts lointaines redeviennent vert citron (défaut signalé par l'utilisateur).
   - Textures glTF : Bevy n'en fait pas les mipmaps, `vegetation.rs` les ajoute (`assets::with_mips`) puis retouche les matériaux pour qu'ils les relient.
   - Talus (`world_gen/src/banks.rs`) : la roche se pose en masses jointives prises dans la terre, jamais en pierres isolées semées au hasard (demande explicite de l'utilisateur). Toute la pierre du décor est **un seul modèle** (`world_gen/src/rocks.rs`, `rock_0..3.glb`, 35 Ko) instancié, tourné et étiré : ne pas ajouter d'autres modèles de roche (demande explicite). Sa matière est triplanaire en espace monde (`rock.wesl`). Là où la roche domine, `cliffs.rs` redresse le déblai (`relief.rs`) et monte une paroi continue de grands blocs imbriqués plutôt qu'un amas.
   - Jonction route/herbe : la terre du bas-côté est la fonction `rim_soil`, copiée à l'identique dans `tarmac.wesl` et `ground.wesl` (entre `<bas-cote>` et `</bas-cote>`, test `verge_soil_is_the_same_on_both_sides`), en coordonnées monde et avec le même éclairage : sinon la couture des deux maillages se voit (défaut signalé par l'utilisateur). Ne retoucher qu'ensemble.
   - Fossé : le terrain reste sous l'accotement creusé jusqu'à 1 m au-delà (`relief.rs::shape`, `beside`) ; `road.rs::link` recouvre cette tranchée d'une bande fine qui suit le vrai talus. Sans elle, une arête pointue et des dents de scie apparaissent dans le fossé (défaut signalé par l'utilisateur, test `verge_joins_the_bank_without_a_trench`).
   - Talus (`relief.rs::shape`) : départ du déblai arrondi sur `EASE` et pied ondulé de ±0,4 m ; pas d'angle vif, la grille de 1 m le découpe en accordéon.
   - Herbe de `ground.wesl` : ne pas renforcer sa normal map ni lui rendre le relief par dérivées d'écran (< 25 m) : effet « papier froissé » sous les phares (`Layer::turf` les atténue).
   - Glissières (`world_gen/src/barriers.rs::beam`) : la lisse suit le profil lissé de la route, jamais l'altitude du terrain à son pied (demande explicite de l'utilisateur) ; seuls les poteaux descendent jusqu'au sol.
   - `ground.wesl` : la couche `BANK` (terre des talus) est ajoutée après `ground::LAYERS` dans `loading.rs` ; garder l'ordre des deux côtés.
6. **Build & Sandbox Windows** :
   - `cargo check -p game_engine -p world_gen -p exporters --tests` fonctionne dans le sandbox (rapide, ~3 s).
   - Le linkage (`cargo run`, `cargo test`) utilise Visual Studio Build Tools (`C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools`) et les opérations `.git` / `git push` nécessitent d'exécuter hors sandbox (`BypassSandbox: true`).
   - `editor_app` lance `game_engine.exe` depuis le même dossier `target\debug\` ou `target\release\` : garder les deux binaires alignés.

## Workflow de vérification obligatoire
- Après chaque changement de code Rust : `cargo check -p world_gen -p game_engine -p exporters --tests`.
- Coût d'une vue sans carte graphique : `--screenshot x.png --audit` relève entités, dessins et triangles par passe ; `--also ABSCISSE,SECONDES[,AZIMUT]` enchaîne plusieurs vues sans recharger.
- Après tout changement visuel (éclairage, shader, végétation, route, HUD) : capturer au moins une image via `game_engine --screenshot` et **l'inspecter visuellement** avant de conclure (voir le skill `render-verify`).
- Skills du projet disponibles dans `.agents/skills/` :
  - `render-verify` : captures GPU de référence et grille de contrôle visuel/perf.
  - `bevy-rendering-tuning` : réglages éclairage, AgX, brume, voiture, particules et HUD.
  - `roadside-worldgen` : shader 3 zones route/accotement, micro-relief profil, végétation étagée et décors de rallye.
