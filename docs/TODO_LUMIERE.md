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

## C. Lumière indirecte

- [ ] `bounce.rs` : plusieurs volumes fins le long de la route au lieu d'un seul. La maille atteint
      15 m sur la démo et 20 m dans les Alpes, pour 2,5 m visés. Bevy mêle 8 volumes au plus par vue.
- [ ] Ensoleillement des cases de sol : tenir compte du relief au-delà de 70 m.

## D. Ombres douces

- [ ] `experimental_pbr_pcss` avec `ShadowFilteringMethod::Temporal` : nettes au pied, floues au loin.
      Coût GPU à mesurer avant de choisir le niveau de qualité.

## E. Heure réelle

- [ ] Position du soleil d'après la date, l'heure et `TrackProject::origin`.
- [ ] Crépuscule, puis nuit.

## F. Finitions

- [ ] Nuages du ciel et ombres au sol tirés du même motif.
- [ ] Poussière (`soft.wesl`) et feuilles à contre-jour (`leaf_light.wesl`) : tenir compte de l'ombre
      des nuages, et des arbres pour la poussière.
- [ ] Forêt lointaine à contre-jour derrière une crête : encore trop claire au-delà de la portée des
      ombres. Piste : `PbrInput.directional_shadow_factor` et une carte d'ensoleillement précalculée.
- [ ] Phares : ombres et vraie forme de faisceau (`SpotLightTexture`).
- [ ] Reflets du décor sur route mouillée et eau.
- [ ] Trame de points visible sur un arbre en plein fondu entre deux niveaux de détail, à contre-jour.
      Elle existait déjà, la brume la masquait. Voir si elle se remarque en roulant, TAA actif.
