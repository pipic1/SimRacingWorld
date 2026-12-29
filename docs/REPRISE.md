# Reprise du travail — SimRacingWorld

Note de passage pour un autre modèle ou développeur. À supprimer une fois les points ci-dessous traités.

## Contexte

- Dépôt : `C:\Users\ppier\Code\SimRacingWorld` (Rust, édition 2024, workspace de 6 crates).
- Branche de travail : `claude/busy-dirac-uh2vli` (`origin/claude/busy-dirac-uh2vli`). **Ne pas fusionner dans `main` ni créer de tag sans l'accord de l'utilisateur.**
- Langue : français partout (réponses à l'utilisateur, commentaires, libellés d'interface, README, messages de commit).
- Contrainte forte : `Cargo.lock` ne doit pas changer (`--locked`). Pas de nouvelle crate non déjà en cache. CI sur Rust `1.100.1` (Linux, Windows, Android) ; en local `1.101.0`.
- README à jour : [README.md](../README.md). Architecture : [ARCHITECTURE.md](ARCHITECTURE.md).

## Ce qui est livré

Poussé sur `origin` (CI verte sur le commit `387c067`, run `52569824131`) :

- Lots 1 à 4 : audio procédural, copilote, splits, fantôme, minimap, traces de pneus, phares, menu pause, vibrations manette, import GPX, caméras et lumière Assetto Corsa, ponts/murs de pierre, 12 accessoires Sculta, workflow de release automatique, correctif émulateur Android.

Réalisme (commits **locaux, non poussés**, en tête de branche) :

| Commit | Contenu |
|---|---|
| `57650b6` | `track_core` : schéma v2 (lecture `.rallyproj` binaire v1 conservée), `AerialImagery`, `BuildingKind`, couleurs de bâtiments, 10 nouvelles variantes `FeatureKind` |
| `2db515f` | `geo_osm` : relief IGN RGE ALTI (WMS-R, pas de 2 m), orthophoto IGN BD ORTHO avec repli Esri, Overpass urbain, attribution |
| `88672d7` | `world_gen` : orthophoto drapée sur le terrain, bâtiments typés/colorés, parkings, voies ferrées, passages piétons, clôtures, mobilier urbain OSM |
| `0f69672` | `game_engine`, `exporters`, `editor_app` : rendu orthophoto, fond **Satellite**, téléchargement automatique avant `F5`, préréglage « Village / Plaine », README |

## Vérifié

Dans le sandbox Windows (voir « Environnement ») :

- `cargo fmt --all --check` : OK.
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` : OK, 0 avertissement.
- `cargo test --workspace --locked --offline` : tous verts.
- `git diff Cargo.lock` : vide.
- Test réseau réel `live_ign_and_imagery_france` (Le Monêtier-les-Bains) : relief IGN à 2 m, orthophoto 2048 × 1992, 1 696 éléments OSM.
- Captures 3D (`scratch/v4_ortho_chase.png`, `v4_ortho_aerial.png`) : alignement correct des maisons, routes, rivière et montagnes.

## À faire en priorité

1. **Pousser** : `git push origin claude/busy-dirac-uh2vli` (nécessite `BypassSandbox: true`), puis suivre la CI (`gh run list --branch claude/busy-dirac-uh2vli -L 3`). Le job `windows` met environ 45 min ; `linux` environ 30 min.
2. **Corriger le rendu du sol orthophoto**. Sur la capture aérienne, le sol photographié paraît très blanc, délavé, presque enneigé, avec des taches violettes. Pistes à vérifier :
   - la photo est utilisée avec `base_color` en sRGB mais le matériau `StandardMaterial` l'éclaire fortement : essayer de baisser l'albédo (teinte `base_color` ~0,7) ou la luminosité ;
   - fondu de bordure prévu mais non implémenté (couture visible entre le sol photographié et l'herbe procédurale) ;
   - aucune normale ni rugosité fine : le sol est lisse de près ;
   - l'orthophoto contient des ombres portées et la neige de la date de prise de vue, ce qui n'est pas cohérent avec la lumière du moteur.
   L'herbe procédurale de la bordure de route (`Band::Shoulder`) reste verte : vérifier la jonction.
3. **Tester l'éditeur** : lancer `editor_app`, tracer près d'un village français, faire `F5` sans télécharger (le téléchargement doit démarrer seul puis lancer le moteur), basculer le fond sur **Satellite**. Non testé à l'écran : seulement compilé et couvert par tests unitaires.
4. **Tuiles satellite** : `Layer::Satellite` plafonne à zoom 18. Vérifier le repli Esri hors France et le comportement hors ligne.
5. **Tester hors France** : l'orthophoto Esri et Terrarium n'ont été testés qu'en simulation (serveur HTTP local).

## Pistes de réalisme restantes

- Hauteurs de bâtiments réelles (IGN BD TOPO) ; aujourd'hui 6 m par défaut sans tag OSM.
- Ronds-points : l'anneau est conservé, mais l'îlot central n'est pas modélisé.
- Trottoirs, bordures, marquage urbain (ligne médiane des routes secondaires).
- Sol sous les polygones `Residential` et `Parking` : le sol procédural reste de l'herbe hors orthophoto.
- Couleurs `building:colour` : le toit coloré utilise `RoofTile` avec un facteur 1,45 empirique, à ajuster à l'œil.
- Hors France : relief limité à Terrarium (~25 m).

## Environnement Windows

- Shell : Windows PowerShell 5.1 (pas de `&&`, `||`, `grep`, `rm -rf`).
- `cargo` : `$env:USERPROFILE\.cargo\bin\cargo.exe`. `gh` : `C:\Program Files\GitHub CLI\gh.exe`.
- Compilation dans le sandbox : il faut définir `PATH`, `LIB` et `INCLUDE` pour MSVC `14.44.35207` et le SDK `10.0.26100.0` (voir l'historique de commandes), avec `--locked --offline`.
- `git add`, `git commit`, `git push` et `gh` demandent `BypassSandbox: true`.
- `editor_app.exe` ouvert verrouille le binaire : fermer l'éditeur avant `cargo build`.
- Tests réseau (`#[ignore]`) : `cargo test -p geo_osm --test network -- --ignored --nocapture` (avec `BypassSandbox: true`). `SRW_DUMP_PROJECT=<chemin>` enregistre le projet téléchargé.
- Lancer : `.\target\debug\game_engine.exe --project examples\alpes.rallyproj` ; `.\target\debug\editor_app.exe examples\alpes.rallyproj`.
- Capture : `--screenshot sortie.png --camera chase|aerial --at <mètres>`.

## Pièges connus

- Bevy 0.20 : `MessageWriter` remplace `EventWriter` ; `Button`/`Interaction` sont dépréciés (menus testés par `ComputedNode::contains_point`) ; un maillage à 0 sommet logue un avertissement.
- `FetchTile` prend désormais `(Layer, z, x, y)` ; le décodage des tuiles accepte PNG et JPEG.
- Les anciens `.rallyproj` v1 se chargent via les structures `TrackProjectV1` de `crates/track_core/src/io.rs`. Ne pas réordonner les variantes de `FeatureKind` : `postcard` les encode par rang.
- Le `.rallyproj` embarque l'orthophoto en JPEG (~860 Ko) : surveiller la taille de la démo (`demo.rs` limite à 1,5 Mo).
