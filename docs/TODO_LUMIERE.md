# Lumière : liste à suivre

Issue de l'audit de la lumière. Un lot se coche quand il est codé **et** vu sur capture.

## A. Bloquer la lumière — fait

- [x] Le relief projette son ombre dès `High` : maillage simplifié réservé aux ombres (`umbra.rs`),
      montagnes lointaines comprises. La brume volumétrique en profite.
- [x] Ombre des houppiers jusqu'à environ 95 m au lieu de 38 m, en `High` et `Ultra` (`scene.rs`).
- [x] Exposition qui suit l'ombre du relief et des nuages, et se ferme un peu face au soleil
      (`exposure.rs`).
- [ ] Mesurer les i/s sur la RTX 5070, en forêt et en village, avant et après.

## B. Atmosphère — fait

- [x] Éblouissement du soleil, masqué par ce qui passe devant (`film.wesl`), et auréole dans le ciel.
- [x] Brume et balance des blancs chaudes quand le soleil est bas.
- [x] Brume volumétrique liée à l'heure et au brouillard du projet, et soumise à l'ombre des nuages.
- [x] Pas de la brume décalés d'une image à l'autre (`jitter`).

## C. Lumière indirecte — fait

- [x] `bounce.rs` : tronçons fins le long de la route (2,5 m en `High`, 2 m en `Ultra`, 4 m en
      `Medium`, au lieu de 15 à 20 m), fondus dans le volume large. Six actifs au plus.
- [x] Sol et murs à l'ombre d'une colline ne renvoient plus de soleil ; les crêtes au-delà de 70 m
      cachent le bas du ciel.
- [x] Points de calcul noyés dans un mur ou un rocher : déplacés vers la case libre voisine.
- [ ] Rebonds suivants : la lumière moyenne vient de toute la spéciale, la prendre aux alentours.

## D. Ombres douces — fait

- [x] `shadow.rs` + `shadow.wesl` : nettes au pied, floues au loin, dès `High`. Remplace la formule
      de Bevy (`experimental_pbr_pcss`), fausse pour un soleil : sa pénombre change à chaque cascade.
- [ ] Mesurer le coût sur la RTX 5070 ; `SEEKERS` et `TAPS` se réduisent s'il le faut.

## E. Heure réelle — fait

- [x] Soleil d'après la date, l'heure légale et le lieu (`track_core/src/sun.rs`,
      `SunPreset::Clock`), réglé dans l'éditeur ou par `--clock "21/06 22:30"`.
- [x] Crépuscule, nuit de pleine lune, étoiles, phares longue portée.
- [x] Choisir l'heure dans le menu de pause (« Heure et lumière ») : celle de la spéciale, l'heure
      réelle ou une heure et une date au choix. La course en cours est conservée.
- [x] Fenêtres et lampadaires allumés dès la tombée du jour (`village.rs`) ; le village s'endort
      entre 22 h et 1 h.
- [ ] Ce changement d'heure regénère tout le monde : ne refaire que le ciel et les rebonds.
- [ ] Les lampadaires n'ont pas d'ombres, et ni eux ni les fenêtres n'entrent dans `bounce.rs`.
- [ ] Faire avancer l'heure pendant la spéciale.

## Feuillages — fait

- [x] Couleur des feuilles ramenée à celle d'une vraie feuille, fichier par fichier (`crown.rs`).
- [x] Cœur des houppiers plus sombre que leur lisière, à tous les niveaux de détail.
- [x] Au-delà des ombres portées, ombre propre selon la place du soleil (`leaf_light.wesl`).

## F. Finitions

- [ ] Nuages du ciel et ombres au sol tirés du même motif.
- [ ] Poussière (`soft.wesl`) et feuilles à contre-jour (`leaf_light.wesl`) : tenir compte de l'ombre
      des nuages, et des arbres pour la poussière.
- [ ] Phares : ombres et vraie forme de faisceau (`SpotLightTexture`).
- [ ] Reflets du décor sur route mouillée et eau.
- [ ] Trame de points visible sur un arbre en plein fondu entre deux niveaux de détail, à contre-jour.
      Elle existait déjà, la brume la masquait. Voir si elle se remarque en roulant, TAA actif.
