# Plan : passage à un rendu rallye réaliste

Cible : Bevy 0.20.1, PC. Android garde le rendu actuel (`Quality::Low`). Le HUD ne change pas.
Les valeurs ci-dessous sont des points de départ, les coûts des estimations non mesurées.
Budget proposé, à confirmer : au moins 120 i/s en `High` à 1080p.

## Audit

| Sujet | Aujourd'hui | Manque |
|---|---|---|
| Image (`camera.rs`) | AgX, bloom, MSAA 4x | AO, anticrénelage temporel, flou, vignette, grain |
| Lumière (`scene.rs`, `sky.rs`) | Ciel et IBL cuits au chargement, CSM (4 cascades, 260 m) | L'ambiance à 2,25 bouche les ombres ; le terrain ne projette aucune ombre |
| Brume | `DistanceFog` exponentiel | Brume de hauteur, rayons volumétriques |
| Sol naturel (`ground.wesl`) | 6 couches, anti-répétition, projection sur les pentes | Humidité, contraste de rugosité ; orthophoto délavée en village |
| Route (`road.rs`, `textures.rs`) | `StandardMaterial` par surface, teinte par sommet | Traces de gomme, poussière, humidité, détail proche |
| Voiture (`car.rs`) | Clearcoat 0,8, couche de boue uniforme, ombre de contact en quad | Boue par zones, occlusion des passages de roue |
| Particules (`dust.rs`) | 260 billboards CPU, un seul appel de rendu | Fondu doux à la profondeur, projection de gravier |
| Caméra (`camera.rs`) | FOV 46 à 60°, amorti en lacet | Décentrage en virage, roulis, secousses |

L'aspect plat vient surtout de la lumière : ambiance forte et aucune occlusion. L'étape 1 passe donc en premier.

**Limite.** L'image de référence doit beaucoup à ses contenus : forêt dense, herbes, rochers, voiture très détaillée.
Les shaders seuls ne les remplacent pas, et un village ne ressemblera pas à un col boisé.

## Étape 0 : relief et matière (priorité, avant l'étape 1)

Les textures PBR avec normales existent déjà (`textures.rs`, `ground.wesl`). Une normale ne change pas la silhouette :
il manque surtout de la géométrie.

Constats dans le code :

- `relief.rs` : un déblai a une pente d'environ 0,72 près de la route. `terrain.rs` ne met de la roche qu'au-delà
  d'environ 0,78 : la plupart des talus restent donc lisses et herbeux.
- `ground.wesl` : l'orthophoto recouvre la roche et les éboulis (seule la neige est épargnée).
  Sur une pente, on voit une photo prise du dessus, étirée.
- `flora.rs` : pas d'herbe dans les zones résidentielles, d'où des bords nus en village.

Travaux, dans `world_gen` sauf mention :

1. Pentes : éboulis dès 0,55, roche dès 0,70, avec bruit, prioritaires sur l'orthophoto (`ground.wesl`).
2. Talus en relief : maille plus fine près de la route, sommets déplacés par un bruit à crêtes
   (amplitude 0,2 à 0,8 m), nul à moins de 1,5 m de la chaussée.
3. Rochers et cailloux instanciés sur les pentes et au pied des talus (nouvelles variantes Sculta).
4. Bords de route : lisière d'asphalte cassée, gravier qui déborde, touffes d'herbe serrées,
   y compris en village à densité réduite.
5. Matières : textures scannées CC0 (ambientCG, Poly Haven) pour roche, éboulis, gravier, asphalte et terre,
   à la place du procédural sur PC. À valider : quelques dizaines de Mo en plus.

Densité : forte au bord du tracé, réduite au-delà de 6 m, presque nulle après 15 m.

Contrôle : un virage en déblai, de face et en rasant. La silhouette du talus doit être irrégulière.

## Étape 1 : lumière, atmosphère, image (fort impact, coût moyen)

Fichiers : `camera.rs`, `scene.rs`, `sky.rs`, `foliage.rs`, `foliage.wesl`, `settings.rs`.

- MSAA remplacé par TAA (`Medium`, `High`). Bevy l'exige pour le SSAO.
  - Le feuillage passe d'`AlphaToCoverage` à `Mask(0.5)`.
  - `foliage.wesl` doit aussi alimenter les prepasses (profondeur, normales, vitesses), sinon le vent laisse des traînées.
- `ScreenSpaceAmbientOcclusion` : qualité `Medium` ou `High`, épaisseur d'objet 0,25.
- `ContactShadows` en `High` : longueur 0,3 m, 16 pas.
- `EnvironmentMapLight.intensity` : de 2,25 à 1,4. Exposition à réajuster ensuite.
- `Tonemapping::AcesFitted` (contraste 1,0, saturation 1,0). ACES est plus contrasté qu'AgX et sature les hautes lumières : option pour revenir à AgX.
- Brume volumétrique en `High` : `FogVolume` qui suit la caméra, 48 pas, densité 0,02. `DistanceFog` reste pour le lointain.
- Ombres : terrain proche projeteur en `High`, pour le soleil rasant.
- Pas de sonde de réflexion locale : l'IBL du ciel suffit à ce stade.

Contrôle : même vue avant et après. Attendu : pieds de murs et dessous de voiture assombris, ombres lisibles, aucune traînée derrière les arbres.

## Étape 2 : route et sol (fort impact, coût faible à moyen)

Fichiers : nouveaux `road.rs` et `road.wesl` dans `game_engine`, `ground.wesl`, `world_gen/src/road.rs`, `textures.rs`.

- `RoadMaterial` (`ExtendedMaterial<StandardMaterial, _>`), piloté par la position en travers de la route :
  - bandes de gomme polies (rugosité 0,6 contre 0,9 autour) ;
  - gravillons et poussière sur les bords et la corde ;
  - flaques et humidité par bruit monde dans les creux (rugosité 0,08, albédo × 0,55) ;
  - normale de détail répétée tous les 0,4 m, effacée au-delà de 25 m.
- Pistes en gravier et terre : ornières creusées par la normale, pierres contrastées.
- Orthophoto : albédo ramené vers 0,75, saturation relevée, pour corriger le blanc délavé.
- La projection sur les pentes existe déjà ; elle n'est pas refaite.

Contrôle : contre-jour rasant, où les bandes polies et l'humidité doivent accrocher la lumière.

## Étape 3 : voiture et particules (impact moyen à fort, coût faible à moyen)

Fichiers : `car.rs`, nouveaux `car_paint.wesl`, `particles.wesl`, `debris.rs`, `dust.rs`.

- Peinture : la couche de boue devient un masque calculé dans le shader (repère de la caisse) : bas de caisse, arrière des roues, hayon.
- Quatre niveaux d'encrassement séparés (avant, arrière, flancs, hayon), nourris par la surface, la vitesse et le patinage. La boue mate le clearcoat (rugosité 0,85).
- Occlusion par sommet dans les passages de roue et sous le châssis.
- Nappe de poussière : éclairée, fondue sur la profondeur (douceur 0,6 m), 600 particules en `High`.
- Projectiles : gravillons et mottes instanciés (un maillage partagé, modelable avec Sculta), gravité, un rebond sur `World::ground`, durée 1,5 s, 300 au maximum.

Contrôle : démarrage sur gravier, puis passage gravier vers asphalte. La boue reste, la poussière s'arrête.

## Étape 4 : caméra, post-effets, optimisation

Fichiers : `camera.rs`, nouveau `grade.wesl`, `settings.rs`, `menu/mod.rs`.

- Décentrage vers l'intérieur du virage : 0,6 m au maximum, amorti 4 s⁻¹.
- Roulis : 2° au maximum, selon l'accélération latérale.
- Secousses selon la surface et la vitesse : 1 cm au maximum.
- FOV : la plage actuelle, plus 3° pendant le boost.
- `MotionBlur` : `shutter_angle` 0,3, 4 échantillons, désactivable.
- Vignette 0,2, grain 0,015.
- Options séparées : AO, brume volumétrique, flou, particules, ombres.

| Effet | Low | Medium | High |
|---|---|---|---|
| TAA | non | oui | oui |
| SSAO | non | moyen | élevé |
| Brume volumétrique, ombres de contact | non | non | oui |
| Flou de mouvement | non | oui | oui |
| Gravillons | 0 | 120 | 300 |

LOD et instanciation de la végétation existent déjà ; on les ajuste seulement si le budget n'est pas tenu.

## Méthode

Chaque étape est un lot de commits, sans compilation ni test de mon côté : les essais sont les tiens.
Les API sont vérifiées dans les sources de Bevy 0.20.1. `Cargo.lock` ne change pas.
Les erreurs de shader n'apparaissent qu'au lancement, dans la console.

```powershell
cargo run --release -p game_engine --locked -- --project examples\alpes.rallyproj --quality high
```

## Après le plan

- **Vue pilote** (`cockpit.rs`, `cockpit.sculta`, `cockpit_wheel.sculta`) : après toute retouche des
  modèles ou de la caisse, relancer `cargo test -p game_engine bake_light -- --ignored`, qui regrave
  la lumière dans `cockpit_light.bin`.
- **Rétroviseur** : seconde caméra, en vue pilote seulement, une image sur deux, absente en qualité basse.
- **Rebonds de lumière** (`bounce.rs`) : volume d'irradiance calculé au chargement (environ 2 s),
  absent en qualité basse et sur les cartes graphiques sans listes de textures.
- **Nuages** (`clouds.rs`) : masque projeté par le soleil, qui dérive ; rien par temps couvert.
- **Bosses** (`dents.rs`) : usure de départ, puis un enfoncement par choc au-dessus de 2 m/s.
- **Bocage** (`parcels.rs`) : murets et haies de frênes en limite de parcelle. À partir de 25 haies
  ou murs relevés par OpenStreetMap, ou avec une photo aérienne, rien n'est inventé.
- **Lecture de la photo aérienne** (`survey.rs`) : arbres, haies et chaumes repérés sur l'orthophoto
  du projet. Elle prime sur les bois supposés ; les bottes, elles, sont semées dans les chaumes. La
  photo est importée jusqu'à 3072 px : un projet plus ancien gagne à être réimporté.
- **Haies de l'IGN** (`geo_osm/src/hedges.rs`) : BD TOPO, en France, ajoutées à celles
  d'OpenStreetMap à l'import.
- **Murets de pré** (`barriers.rs`) : vrais murs couronnés ou petits murets de pierre sèche, moussus
  et enherbés, tirés au sort par tronçon.
- **Reflets** (`gloss.rs`, `gloss.wesl`) : une caméra au-dessus du toit filme cinq directions, une par
  image, que la peinture et les vitres reflètent (qualités moyenne et haute).
- **Habitacle** (`cabin.wesl`) : lumière gravée dans l'alpha des sommets, réduite sous les arbres. La
  brume volumétrique n'a plus d'ambiance : Bevy en voilait tout ce qui est proche de l'objectif.
- **Feux** (`car.rs::lights`) : jour, projecteurs automatiques (heure, sous-bois), stop, recul.
- **Feuilles** (`foliage_light.wesl`) : inclinaison et teinte propres à chaque feuille, contre-jour ;
  rameaux plus fins et plus nombreux de près (`trees.rs::FINE`).
- **Affichage** (`display.rs`, page « Affichage ») : plein écran (F11), synchro, luminosité, champ de
  vision, qualité Ultra (ombres 4096 jusqu'à 420 m, détails 1,6 fois plus loin). Pas de sortie HDR
  vers l'écran : Bevy 0.20 ne crée que des surfaces sRGB.
- **Jardins** (`gardens.rs`) : parcelle autour de chaque maison (haie taillée, muret ou grillage,
  portail côté route), arbres, massifs, fleurs.
- **Densité** : `flora.rs::thinning` raréfie prés et sous-bois jusqu'à 115 m sans coupure ;
  `loading.rs::GRASS` efface l'herbe par paliers (42, 75, 130 m).
- **Essences** (`flora.rs`) : feuillus ou conifères selon `leaf_type` d'OpenStreetMap ; la photo ne
  tranche que pour les bois sans précision.
- **Forêts** (`flora.rs`) : lisières basses et fournies, fûts élancés au cœur, étage bas d'aubépines,
  de noisetiers, de perches, de blocs et de bois mort à moins de 48 m de la route.
- **Variété** (`flora::quirks`) : inclinaison et étirement propres à chaque objet posé.
- **Exposition** (`exposure.rs`) : l'image s'éclaircit sous les arbres, en une à deux secondes.
- **Affichage** (`HudLevel`) : complet, léger, minimal, masqué ; `H` ou croix haut en jeu.
- **Ciel visible** (`openness.rs`) : carte calculée au chargement, qui assombrit l'ambiance au sol.
- **Vernis** (`clearcoat`) : à ne pas remettre sans contrôle, il délavait la livrée et le carbone.
- **À mesurer sur une vraie carte graphique** : coût du rétroviseur, de la poussière et des cailloux.
