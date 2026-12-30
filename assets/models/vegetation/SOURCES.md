# Végétation `.glb`

Tout `.glb` déposé dans `trees/`, `bushes/` ou `ferns/` est chargé au lancement. Une catégorie
vide ou illisible garde ses plantes procédurales. Android n'embarque pas ce dossier.

## Ajouter un modèle

- Unité : le mètre, Y vers le haut, pied à l'origine. La taille est recalée sur la plante remplacée.
- `trees/` : `conifer_…` pour un conifère (`pine` dans le nom : pin ; `young` : jeune sujet),
  tout autre nom pour un feuillu.
- Niveaux de détail : nœuds `nom_LOD0`, `nom_LOD1`, `nom_LOD2`. Plusieurs sujets par fichier
  possibles. Sans ces suffixes le fichier vaut un seul sujet, limité à 130 m s'il est lourd.
- Feuillage reconnu à sa découpe alpha ou au nom de la matière ou du maillage (`leaf`, `leaves`,
  `foliage`, `needle`, `frond`, `fern`, `grass`, `twig`, `feuill`).
- Textures carrées, côté puissance de deux : les autres n'ont pas de mipmaps et scintillent.

## Origine

Modèles de [Poly Haven](https://polyhaven.com/models), licence CC0, réduits par
`crates/world_gen/examples/bake_vegetation.rs`.

| Fichier | Modèle d'origine |
| --- | --- |
| `trees/conifer_fir` | `fir_tree_01` |
| `trees/conifer_pine` | `pine_tree_01` |
| `trees/conifer_young` | `fir_sapling_medium` |
| `trees/broadleaf_ash` | `jacaranda_tree` |
| `trees/broadleaf_a` | `island_tree_01` |
| `trees/broadleaf_b` | `island_tree_02` |
| `trees/broadleaf_c` | `tree_small_02` |
| `bushes/bush_round` | `searsia_lucida` |
| `bushes/bush_wide` | `searsia_burchellii` |
| `bushes/bush_low` | `shrub_02` |
| `ferns/fern` | `fern_02` |

## Régénérer

Sources sous `https://dl.polyhaven.org/file/ph-assets/Models/` : `gltf/1k/<nom>/<nom>_1k.gltf`
enregistré en `<sources>/<nom>/m.gltf`, le `.bin` de `gltf/4k/<nom>/`, et les textures 1K de
`png/1k/<nom>/` aux chemins cités par le glTF (couleur en `.png`, avec alpha).

```bash
cargo run --release -p world_gen --example bake_vegetation -- <sources> assets/models/vegetation
```

L'outil dépose aussi des aperçus dans `assets/models/preview/`, à ne pas committer.
