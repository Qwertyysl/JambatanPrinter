# Jambatan

<img src="docs/gambar/utama.png" alt="Satu PC ada printer. PC lain dan telefon Android mencetak melaluinya, di rangkaian yang sama atau dari internet lain." width="100%">

Kongsi printer yang disambung ke satu komputer dengan komputer lain dan telefon Android. Peranti lain tidak perlu memasang pemacu printer. Perkongsian kekal walaupun komputer itu bertukar Wi-Fi, kabel, router atau internet.

*Share the printer of one computer with other computers and Android phones, without installing printer drivers on them. English: see [docs/SPEC.md](docs/SPEC.md).*

## Muat turun

| Peranti | Fail |
|---|---|
| Windows 10/11 64-bit | [**Jambatan-Setup.exe**](https://github.com/Qwertyysl/JambatanPrinter/releases/latest/download/Jambatan-Setup.exe) |
| Android 8 ke atas | [**Jambatan.apk**](https://github.com/Qwertyysl/JambatanPrinter/releases/latest/download/Jambatan.apk) |

Kedua-duanya belum ditandatangani oleh pihak yang dikenali Microsoft atau Google. Windows akan memaparkan "Windows protected your PC": tekan **More info**, kemudian **Run anyway**. Android akan minta kebenaran memasang aplikasi dari pelayar atau pengurus fail anda.

**Tutorial:** [1. Komputer yang ada printer](#1-komputer-yang-ada-printer) · [2. Telefon Android](#2-telefon-android) · [3. Komputer lain](#3-komputer-lain)

Gambar di bawah ialah skrin app yang sebenar, dengan nama komputer dan printer contoh. Skrin komputer diambil pada binaan Linux, jadi di Windows fonnya berbeza sedikit dan jenis peranti tertulis *Windows*. Bingkai tetingkap, bingkai telefon dan tanda jingga ditambah kemudian.

## 1. Komputer yang ada printer

**Langkah 1.** Pasang `Jambatan-Setup.exe`. Biarkan pilihan *Sentiasa hidup* bertanda. Buka Jambatan dan pilih kotak **Server**.

<img src="docs/gambar/server-1-pilih.png" alt="Dua kotak besar, Server dan Client. Server ditanda." width="760">

**Langkah 2.** Printer yang sudah berfungsi di komputer itu tersenarai dan dikongsi. Buang tanda **Dikongsi** pada printer yang tidak mahu dikongsi. Kemudian tekan **Tunjuk kod QR**.

<img src="docs/gambar/server-2-kongsi.png" alt="Halaman Kongsi printer dengan senarai printer dan butang Tunjuk kod QR" width="760">

**Langkah 3.** Telefon mengimbas kod ini. Untuk komputer di rangkaian lain, tekan **Salin pautan** dan hantar pautan itu kepadanya. Setiap kod untuk satu peranti sahaja dan sah 10 minit.

<img src="docs/gambar/server-3-kod-qr.png" alt="Kod QR dan butang Salin pautan" width="760">

## 2. Telefon Android

Pasang `Jambatan.apk` dan buka.

<table>
<tr>
<td width="33%" valign="top"><img src="docs/gambar/telefon-1-mula.png" alt="Skrin pertama dengan butang Imbas kod QR" width="240"><br><b>1.</b> Tekan <b>Imbas kod QR</b> dan halakan kamera pada kod di komputer Server.</td>
<td width="33%" valign="top"><img src="docs/gambar/telefon-2-sambung.png" alt="Soalan Sambung ke komputer ini" width="240"><br><b>2.</b> Semak soalannya, kemudian tekan <b>Sambung</b>.</td>
<td width="33%" valign="top"><img src="docs/gambar/telefon-3-printer.png" alt="Senarai printer di telefon" width="240"><br><b>3.</b> Printer komputer itu kini ada di telefon.</td>
</tr>
</table>

Ada dua cara untuk mencetak:

<table>
<tr>
<td width="33%" valign="top"><img src="docs/gambar/telefon-4-cetak.png" alt="Skrin cetak dengan tetapan printer" width="240"><br><b>4.</b> Kongsi PDF atau gambar kepada <b>Jambatan</b>, pilih tetapan, tekan <b>Cetak</b>.</td>
<td width="33%" valign="top"><img src="docs/gambar/telefon-5-dari-app.png" alt="Skrin cetak Android" width="240"><br><b>5.</b> Atau guna <b>Cetak</b> dalam mana-mana aplikasi dan pilih printer itu.</td>
<td width="33%" valign="top"><img src="docs/gambar/telefon-6-kerja.png" alt="Senarai kerja cetak" width="240"><br><b>6.</b> <b>Kerja cetak</b> menunjukkan apa yang sudah siap dan apa yang masih menunggu.</td>
</tr>
</table>

## 3. Komputer lain

**Langkah 1.** Pasang `Jambatan-Setup.exe`, buka Jambatan dan pilih kotak **Client**. Komputer Client tidak berkongsi apa-apa.

**Langkah 2.** Komputer Server di rangkaian yang sama muncul sendiri. Tekan **Sambung**. Satu Client boleh disambungkan kepada beberapa Server serentak.

<img src="docs/gambar/client-1-jumpa.png" alt="Halaman Guna printer menunjukkan dua komputer Server, masing-masing dengan butang Sambung" width="760">

Kalau komputer Server di rangkaian lain (contohnya LAN dan Wi-Fi yang berasingan), ia tidak muncul sendiri: tampal pautan daripada **Salin pautan** di kotak **Sambung dengan pautan**. Sekali sahaja untuk setiap Server.

**Langkah 3.** Di komputer Server, tekan **Benarkan**. Kalau anda guna pautan, langkah ini tidak perlu.

<img src="docs/gambar/server-4-benarkan.png" alt="Komputer Server bertanya sama ada PC Akaun dibenarkan" width="760">

**Langkah 4.** Printer ditambah sendiri dan muncul dalam semua program, contohnya Word, Excel dan pelayar. Tiada pemacu dimuat turun; Windows menggunakan pemacu IPP yang sudah ada di dalamnya.

<img src="docs/gambar/client-2-sedia.png" alt="Client bersambung ke dua komputer Server, printer kedua-duanya sedia" width="760">

Pilihan Server atau Client boleh ditukar dalam **Tetapan**.

## Bermula sendiri dan ikon di sebelah jam

Jambatan bermula bersama Windows, sebelum sesiapa log masuk. **Tetapan** menunjukkan sama ada servisnya hidup, dan boleh menghidupkannya semula.

Minimize atau tutup tetingkap: tetingkap itu tamat dan memorinya dibebaskan, tetapi perkongsian terus berjalan. Klik ikon Jambatan di sebelah jam untuk membukanya semula. Windows 11 mungkin menyembunyikan ikon itu di bawah anak panah **^**; seret keluar supaya sentiasa nampak.

## Apa yang sudah dicetak

**Kerja cetak** di komputer Server menunjukkan dokumen, siapa yang mencetak, dari peranti mana, dan sama ada ia sudah siap.

<img src="docs/gambar/kerja.png" alt="Halaman Kerja cetak di komputer Server" width="760">

## Kemas kini

Jambatan menyemak [release di GitHub](https://github.com/Qwertyysl/JambatanPrinter/releases) sekali sehari. Kalau ada versi baharu, tekan **Kemas kini**: fail dimuat turun, tandatangannya disahkan, dan Windows atau Android meminta kebenaran anda sebelum memasang. Tetapan, peranti dan printer kekal. Semakan harian boleh dimatikan dalam **Tetapan**.

Versi sebelum 0.1.2 belum ada ciri ini, jadi versi 0.1.2 atau lebih baharu perlu dipasang sendiri sekali.

## Tetapan cetakan

Semua pilihan datang daripada pemacu printer di komputer yang berkongsi. Kalau tidak diubah, tetapan komputer itu yang digunakan (**Ikut server**).

<img src="docs/gambar/client-3-tetapan.png" alt="Tetingkap Tetapan cetak dengan kertas, warna, dua belah, dulang dan jenis kertas" width="760">

- Saiz kertas sendiri ditawarkan jika pemacu printer menerimanya.
- Pilihan yang bercanggah (contohnya sampul surat dengan dua belah) ditanda sebelum mencetak.
- Tetapan yang hanya ada dalam tetingkap pemacu sendiri boleh disimpan di komputer itu sebagai *tetapan siap*, kemudian dipilih dari peranti lain.

## Yang perlu diketahui

- Komputer yang ada printer mesti hidup. Kalau ia mati, kerja menunggu di telefon atau komputer penghantar dan dihantar apabila ia kembali.
- Cetak antara dua internet yang berbeza melalui pelayan perantara awam projek [iroh](https://docs.iroh.computer/concepts/relays) jika sambungan terus tidak dapat dibuat. Kandungan disulitkan dari hujung ke hujung. Pelayan itu percuma, tiada jaminan sentiasa hidup, dan mengehadkan kelajuan: dalam ujian kami dokumen kecil sampai serta-merta, 1 MB ambil 22 saat, 5 MB lebih kurang 2½ minit. Anda boleh guna pelayan sendiri dalam **Tetapan**.
- Peranti baru mesti mengimbas kod QR atau dibenarkan di komputer itu.

## Kalau ada masalah

| Yang dipaparkan | Maksudnya |
|---|---|
| **Pemacu printer ini tidak menjawab** | Pemacu tersangkut atau ranap. Printer lain tetap boleh digunakan. Jambatan cuba semula sendiri; hidupkan semula komputer atau pasang semula pemacu printer kalau berterusan. |
| **Tiada rangkaian** | Sebabnya tertulis di bawahnya. |
| **Tidak dapat dihubungi** | Komputer yang ada printer mati, atau Jambatan di situ belum menunjukkan **Sedia**. |
| Tetingkap tidak bergerak selepas menekan **Tutup** pada kod QR | Pepijat dalam versi 0.1.5 dan sebelumnya; perkongsian tetap berjalan. Hentikan tetingkap Jambatan itu dalam Task Manager atau hidupkan semula komputer, kemudian kemas kini ke 0.1.6. |

**Tetapan > Salin laporan masalah** menyalin keadaan rangkaian, nama printer dan log. Tiada dokumen atau kata laluan di dalamnya, dan ia tidak dihantar ke mana-mana sendiri.

## Bina sendiri

Folder [`dist`](dist) menyimpan kedua-dua fail yang siap dibina. Kedua-dua fail ialah versi 0.1.6: dibina daripada commit `edea053`; `dist/SHA256SUMS` ada checksumnya.

```bash
cargo test --workspace
```

Pemasang Windows (perlu [NSIS](https://nsis.sourceforge.io)):

```bash
pwsh installer/build.ps1
```

APK (perlu Android SDK 36, NDK 28.2.13676358 dan `cargo-ndk`):

```bash
cd apps/android && ./gradlew :app:assembleRelease
```

### Keluarkan versi baharu

1. Naikkan `version` dalam `Cargo.toml`. App hanya menerima nombor yang lebih tinggi.
2. Bina kedua-dua fail di atas. APK mesti ditandatangani dengan kunci yang sama seperti dahulu (`JAMBATAN_KEYSTORE`, `JAMBATAN_KEYSTORE_PASSWORD`).
3. Letak kedua-duanya dalam satu folder dan tandatangani release dengan kunci itu juga. Hasilnya ditulis di hujung `Jambatan-Setup.exe`:

   ```bash
   python3 installer/sign.py <folder> <versi> <kunci.pem>
   ```

   `kunci.pem` diambil daripada keystore:

   ```bash
   keytool -importkeystore -srckeystore jambatan.jks -destkeystore kunci.p12 -deststoretype PKCS12
   ```

   ```bash
   openssl pkcs12 -in kunci.p12 -nocerts -nodes -out kunci.pem
   ```

4. Buat release di GitHub dan muat naik kedua-dua fail dengan nama asal: `Jambatan-Setup.exe` dan `Jambatan.apk`. Nama tag tidak penting. Jangan tanda sebagai *pre-release*; app hanya melihat release yang GitHub tunjukkan sebagai *Latest*.

Kalau kunci itu hilang, app yang sudah dipasang tidak akan menerima versi baharu lagi. Jangan masukkannya ke dalam repo.

## Maintainer

**Muhammad Nazmi bin Badrul Hisham** ([@Qwertyysl](https://github.com/Qwertyysl))

Soalan atau masalah: buka [issue](https://github.com/Qwertyysl/JambatanPrinter/issues). Reka bentuk, had dan keputusan ujian: [docs/SPEC.md](docs/SPEC.md).
