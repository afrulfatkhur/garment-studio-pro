# Garment Studio Pro

Aplikasi desktop Windows untuk menggambar pola 2D, menjahitnya, lalu melihat kainnya jatuh di manekin 3D. Seluruhnya Rust.

## Menjalankan

Klik dua kali `garment-studio-pro.exe`. Tidak perlu instalasi. File ini belum ditandatangani, jadi Windows SmartScreen bisa memberi peringatan.

Dari kode sumber, di Windows dengan Rust stable:

    cargo run --release -p gsp-app
    cargo test --workspace

## Alur dasar

1. **Start with a T-shirt**, isi ukuran, **Create**.
2. **Simulate** (Spasi). Tarik kain langsung di jendela 3D.
3. Geser titik, garis, atau kurva di jendela 2D; baju di 3D ikut berubah.
4. **File > Export** untuk pola 1:1 (SVG, PDF, DXF) atau baju 3D (OBJ, GLB, PNG).

## Pola dari CLO3D

File `.zprj` dan `.zpac` adalah format tertutup milik CLO dan tidak dibaca langsung. Di CLO pilih **File > Export > DXF** (AAMA atau ASTM), lalu di sini **File > Import pattern > DXF from CLO3D or another CAD**. Yang terbawa: piece, garis jahit, notch, grainline, garis dalam. Jahitan, kain, dan avatar tidak ada di dalam DXF, jadi piece perlu dijahit lagi.

## Memeriksa kain

Tombol di atas jendela 3D: **Material**, **Wireframe**, **Strain** (warp, weft, shear, maksimum), **Constraints** (batas kain, celah jahitan, error solver). Arahkan kursor ke kain untuk angka persisnya.

Hasil uji: [laporan kain](docs/fabric-report.md), [sebelum dan sesudah](docs/before-after.md). Nilai preset adalah perkiraan umum, bukan hasil laboratorium.

| tombol | alat | tombol | alat |
| --- | --- | --- | --- |
| V | pilih dan geser | S | jahit dua garis |
| P | gambar piece | F | jahit sebagian garis |
| A | tambah titik | G | jahit banyak garis (M:N), Enter untuk lanjut |
| N | notch | M | ukur |
| L | garis dalam | Spasi | simulasi / jeda |

Saat menjahit, klik di dekat ujung yang harus bertemu. Titik bulat pada jahitan menandai awal arah.

## Isi

| folder | isi |
| --- | --- |
| `crates/gsp-core` | pola, jahitan, kain, mesh, manekin, template |
| `crates/gsp-sim` | simulasi kain XPBD |
| `crates/gsp-io` | file proyek, impor, ekspor |
| `crates/gsp-app` | jendela aplikasi dan renderer |
