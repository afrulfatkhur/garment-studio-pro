# Solver before and after the fabric physics milestone

Both versions ran alternately on the same machine (2 threads), twice; the second run is shown. The same
measuring code read the final positions of both. T-shirt on the default mannequin, after 5 s.
"Before" is commit e17e734. Fine and Very fine used 30 substeps before and use 20 now.

| quality | fabric | ms per frame | front warp strain, mean / p95 % | seam gap, mean / p99 / max mm |
| --- | --- | --- | --- | --- |
| Draft, 22 mm | Denim | 3.1 -> 4.1 | 1.13 / 4.24 -> 0.55 / 3.07 | 0.172 / 1.44 / 1.92 -> 0.058 / 1.20 / 1.31 |
| Normal, 14 mm | Denim | 9.9 -> 12.2 | 1.17 / 4.22 -> 0.23 / 1.66 | 0.090 / 0.85 / 0.94 -> 0.047 / 0.84 / 1.07 |
| Normal, 14 mm | Silk | 9.5 -> 12.4 | 1.75 / 7.76 -> 0.33 / 1.71 | 0.104 / 1.08 / 1.45 -> 0.042 / 0.77 / 0.83 |
| Normal, 14 mm | Jersey knit | 9.2 -> 11.8 | 1.89 / 7.30 -> 0.49 / 1.90 | 0.109 / 0.85 / 0.94 -> 0.046 / 0.88 / 1.02 |
| Fine, 9 mm | Denim | 31.1 -> 23.1 | 1.20 / 4.28 -> 0.40 / 1.82 | 0.045 / 0.52 / 0.60 -> 0.030 / 0.36 / 0.51 |
| Very fine, 5 mm | Denim | 98.2 -> 85.6 | 2.70 / 8.23 -> 0.71 / 1.50 | 0.032 / 0.53 / 0.81 -> 0.024 / 0.51 / 2.03 |

Draft and Normal are slower per frame. The worst single seam gap is larger at Normal in two fabrics and at
Very fine; the mean is smaller everywhere.

## Known limitations

- Woven cloth under a shirt's weight should stretch by hundredths of a percent. What remains above that
  (about 1.7 % at the 95th percentile) is solver error, most of it near the shoulders and seams.
  The Constraints view marks triangles where it exceeds 3 %.
- Folds close to a clamp come out too stiff on meshes finer than Normal; see "Bending in the full solver" in
  [fabric-report.md](fabric-report.md).
- A fold cannot be sharper than the mesh, so limp cloth (jersey, spandex) bends less than it should at 14 mm.
- Fabric presets are approximate typical values. No cloth was measured.
