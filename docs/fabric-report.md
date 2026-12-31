# Fabric test report

Made by `cargo run --release -p gsp-sim --example fabric_lab`. All fabrics get the same geometry, mesh,
gravity, start, duration and collisions. Fabric values are approximate typical values, not laboratory
measurements; see `crates/gsp-core/src/fabric.rs`.

## 1 to 4: samples against theory

Normal quality: 14 mm, 20 substeps. "Expected" follows from the material values alone. Pull tests hang 10 N/m on the sample.

| fabric | hanging strain % | expected | bending length mm | expected | warp pull % | expected | weft pull % | expected | bias pull: shear deg | lengthening % |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Cotton | 0.012 | 0.003 | 21 | 19 | 0.20 | 0.06 | 0.26 | 0.11 | 7.4 | 6.28 |
| Polyester | 0.012 | 0.003 | 21 | 18 | 0.23 | 0.07 | 0.25 | 0.09 | 8.4 | 7.11 |
| Jersey knit | 0.077 | 0.069 | 18 | 13 | 1.30 | 1.14 | 2.66 | 2.44 | 11.5 | 10.79 |
| Mesh | 0.038 | 0.029 | 20 | 15 | 1.00 | 0.78 | 1.84 | 1.56 | 14.7 | 12.85 |
| Spandex | 0.299 | 0.291 | 17 | 11 | 4.21 | 3.97 | 4.71 | 4.49 | 12.0 | 12.37 |
| Denim | 0.013 | 0.004 | 32 | 32 | 0.09 | 0.03 | 0.12 | 0.06 | 3.3 | 2.85 |
| Silk | 0.011 | 0.002 | 21 | 17 | 0.42 | 0.09 | 0.45 | 0.13 | 22.0 | 17.72 |
| Wool | 0.023 | 0.015 | 22 | 22 | 0.22 | 0.15 | 0.27 | 0.19 | 6.7 | 5.89 |
| Satin | 0.012 | 0.003 | 21 | 20 | 0.24 | 0.08 | 0.29 | 0.13 | 12.0 | 9.89 |
| Leather | 0.018 | 0.009 | 34 | 36 | 0.08 | 0.04 | 0.08 | 0.05 | 1.5 | 1.34 |

The same warp pull with 60 substeps, to show that the remaining difference is solver error and shrinks:

| fabric | warp pull % | expected |
| --- | --- | --- |
| Cotton | 0.072 | 0.064 |
| Polyester | 0.088 | 0.073 |
| Jersey knit | 1.160 | 1.141 |
| Mesh | 0.840 | 0.782 |
| Spandex | 3.608 | 3.971 |
| Denim | 0.040 | 0.033 |
| Silk | 0.134 | 0.092 |
| Wool | 0.152 | 0.149 |
| Satin | 0.107 | 0.078 |
| Leather | 0.048 | 0.042 |

### Bending in the full solver

The column above tests the bending model alone. The solver also has coarse levels that carry load across a piece;
close to a clamp they make folds too stiff. Bending length in mm, 100 mm overhang:

| fabric | expected | 60 mm strip, model alone | 60 mm strip, full solver | 400 mm panel, full solver | the same, 9 mm mesh |
| --- | --- | --- | --- | --- | --- |
| Cotton | 19 | 21 | 21 | 22 | 31 |
| Polyester | 18 | 21 | 20 | 19 | 32 |
| Jersey knit | 13 | 18 | 18 | 17 | 26 |
| Mesh | 15 | 20 | 19 | 18 | 29 |
| Spandex | 11 | 17 | 17 | 16 | 25 |
| Denim | 32 | 32 | 32 | 31 | 37 |
| Silk | 17 | 21 | 20 | 30 | 30 |
| Wool | 22 | 22 | 22 | 21 | 32 |
| Satin | 20 | 21 | 21 | 21 | 31 |
| Leather | 36 | 34 | 34 | 34 | 40 |

## 5 and 7: cylinder and recovery

Cylinder: distance between the two hanging halves, 60 mm below the axis of a 60 mm cylinder. Recovery: 10 N/m on, then off.

| fabric | over cylinder mm | strain under load % | left after release % |
| --- | --- | --- | --- |
| Cotton | 66 | 0.20 | 0.00 |
| Polyester | 66 | 0.23 | 0.00 |
| Jersey knit | 66 | 1.30 | 0.03 |
| Mesh | 66 | 1.00 | 0.01 |
| Spandex | 65 | 4.21 | 0.13 |
| Denim | 72 | 0.09 | 0.00 |
| Silk | 66 | 0.42 | 0.00 |
| Wool | 68 | 0.22 | 0.01 |
| Satin | 66 | 0.24 | 0.00 |
| Leather | 75 | 0.08 | 0.01 |

## 6: T-shirt on the mannequin, Normal quality, 6 s

Strain is that of the front piece only. The rib neckband is a separate fabric and is listed separately.

| fabric | limit % | front warp mean / p95 % | front weft mean / p95 % | area over limit % | solver error p95 % | crease deg | flare mm | seam gap max / mean mm | rib p95 % |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Cotton | 6 | 0.34 / 1.61 | 0.19 / 1.26 | 1.1 | 2.3 | 4.6 | 16 | 1.00 / 0.05 | 42 |
| Polyester | 8 | 0.34 / 1.67 | 0.23 / 1.36 | 0.9 | 2.4 | 4.6 | 17 | 1.00 / 0.05 | 42 |
| Jersey knit | 35 | 0.49 / 1.90 | 0.21 / 1.34 | 0.0 | 2.3 | 5.9 | 16 | 1.02 / 0.05 | 42 |
| Mesh | 30 | 0.41 / 1.71 | 0.21 / 1.30 | 0.0 | 2.3 | 5.6 | 15 | 0.94 / 0.04 | 40 |
| Spandex | 90 | 0.76 / 2.49 | 0.19 / 1.47 | 0.0 | 2.2 | 5.1 | 17 | 0.99 / 0.05 | 42 |
| Denim | 3 | 0.23 / 1.66 | 0.13 / 1.26 | 3.2 | 2.9 | 2.7 | 19 | 1.07 / 0.05 | 52 |
| Silk | 8 | 0.34 / 1.71 | 0.22 / 1.27 | 0.8 | 2.1 | 5.7 | 16 | 0.83 / 0.04 | 35 |
| Wool | 10 | 0.32 / 1.78 | 0.16 / 1.28 | 0.4 | 2.5 | 3.4 | 19 | 1.05 / 0.05 | 52 |
| Satin | 6 | 0.34 / 1.55 | 0.21 / 1.21 | 1.3 | 2.1 | 5.0 | 16 | 1.02 / 0.05 | 43 |
| Leather | 10 | 0.21 / 1.94 | 0.11 / 1.34 | 0.5 | 3.3 | 2.4 | 20 | 1.05 / 0.04 | 51 |

### What the coarse levels change on the shirt

| fabric | levels | front warp p95 % | crease deg | flare mm |
| --- | --- | --- | --- | --- |
| Denim | on | 1.66 | 2.7 | 19 |
| Denim | off | 5.61 | 2.3 | 20 |
| Cotton | on | 1.61 | 4.6 | 16 |
| Cotton | off | 5.08 | 3.6 | 16 |
| Silk | on | 1.71 | 5.7 | 16 |
| Silk | off | 4.60 | 4.2 | 15 |
| Jersey knit | on | 1.90 | 5.9 | 16 |
| Jersey knit | off | 5.36 | 4.3 | 14 |

## Quality levels: seams and speed

Denim T-shirt. Milliseconds are for this machine (2 threads).

| quality | particles | ms per frame | seam gap max mm | mean mm | front warp p95 % |
| --- | --- | --- | --- | --- | --- |
| Draft, 22 mm, 14 substeps | 2258 | 4.1 | 1.31 | 0.06 | 3.07 |
| Normal, 14 mm, 20 substeps | 5222 | 12.2 | 1.07 | 0.05 | 1.66 |
| Fine, 9 mm, 20 substeps | 12013 | 23.9 | 0.51 | 0.03 | 1.82 |
| Very fine, 5 mm, 20 substeps | 38333 | 89.4 | 2.03 | 0.02 | 1.50 |
