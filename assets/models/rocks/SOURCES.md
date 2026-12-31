# Roches modelées

Scans Poly Haven (https://polyhaven.com), licence CC0, allégés par
`crates/world_gen/examples/bake_vegetation.rs`. `rocks/` : gros et moyens blocs (2200, 600 puis
150 triangles) ; `stones/` : les mêmes en pierres vues de près (180 puis 60).

| Fichiers | Modèle d'origine |
| --- | --- |
| `rock_warm`, `stone_warm` | `rock_moss_set_01` |
| `rock_grey`, `stone_grey` | `rock_moss_set_02` |

Chaque bloc a un rayon d'un mètre, la base à zéro et sa face la plus franche vers +Z. La couleur
est ramenée à une clarté et une teinte communes pour que des voisins semblent du même talus.

```bash
cargo run --release -p world_gen --example bake_vegetation -- <sources> assets/models rock_warm
```
