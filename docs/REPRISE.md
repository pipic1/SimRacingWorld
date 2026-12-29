# Reprise du travail

État à la pause. À supprimer une fois les points traités.

## À faire

1. **Moteur** (lot interrompu, compile) : sommets lisibles et bleutés par temps clair (extinction
   d'environ 1/45 000 par mètre pour le fond, plan lointain d'au moins 110 km), ombres moins
   noires, attribution courte à l'écran, bas de caisse et roues, `generate_with` avec une texture
   de fond de 2048 x 512 sur Android. Vérifier par capture sur `examples/alpes.rallyproj`, vers la
   Meije (azimut 230° depuis l'arrivée). Relancer les tests et clippy, essayer `--watch`.
2. **CI** : lire les jobs Windows et Android de l'exécution 52530380084, puis relancer. Le job Linux
   n'avait échoué que sur `cargo fmt`, corrigé depuis.
3. **Sculta** : l'utilisateur n'a pas encore répondu à la demande d'exécuter la copie locale de
   `bin/sculta.mjs`. Le lecteur `world_gen/src/glb.rs` attend ces modèles et ne sert pas encore.
4. **Éditeur et moteur ensemble** : essayer « Lancer dans le moteur 3D » avec le vrai binaire.
5. **Android** : `examples/` n'est pas inclus dans l'APK.
6. README : installation, commandes, contrôles.

## Jamais vérifié

- Vrais serveurs Overpass, OSRM et tuiles OSM (bloqués par le réseau de l'environnement).
- ksEditor et Assetto Corsa : import FBX, `AC_TIME_1` en A → B, distance d'affichage du panorama.
- Appareil Android réel, exécution sous Windows.
