# État d'avancement

Branche `claude/busy-dirac-uh2vli`. Ne pas fusionner vers `main` ni créer de tag sans accord explicite.
Historique détaillé et installation Windows : [docs/REPRISE.md](docs/REPRISE.md).

## Lots intégrés et vérifiés

- **Arbres et végétation** : essences ramifiées, planches de feuillage, imposteurs cuits multi-angles, sous-bois et matériau animé par le vent.
- **Sol, lumière et horizon** : fusion procédurale par pixel (`ground.wesl`), prairies verdies, orthophoto corrigée en albédo, rebond lumineux dans les ombres et atténuation de la brume de vallée en altitude pour dégager les sommets enneigés (La Meije, Mont Blanc).
- **Décors et voiture** : spectateurs derrière rubalise, parc d'assistance, mobilier urbain/vallée, affleurements rocheux, façades typées, voiture élargie avec projections de boue.
- **HUD et menu pause** : affichage vectoriel complet conforme aux maquettes (chrono/intermédiaires, barre de progression, cartes de copilote simples ou doubles centrées, mini-carte topographique orientée, températures pneus et jauges, compte-tours avec zone rouge et hybride/carburant) et menu pause multipage (reprendre, recommencer, options et audio, commandes et calibration, mode photo, télémétrie et classement, quitter).

## Commandes utiles

```powershell
cargo test --workspace --locked
cargo build --release -p game_engine -p editor_app
.\target\release\game_engine.exe --project examples\alpes.rallyproj
```

> Attention : `editor_app` lance `game_engine.exe` situé dans le **même dossier** (`target\debug\` ou `target\release\`). Compiler les deux binaires dans le même profil pour éviter de lancer un ancien exécutable.
