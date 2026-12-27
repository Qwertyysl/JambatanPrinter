# Jambatan

Kongsi printer yang disambung ke satu komputer dengan komputer lain dan telefon Android. Peranti lain tidak perlu memasang pemacu printer. Perkongsian kekal walaupun komputer itu bertukar Wi-Fi, kabel, router atau internet.

*Share the printer of one computer with other computers and Android phones, without installing printer drivers on them. English: see [docs/SPEC.md](docs/SPEC.md).*

## Pasang

| Peranti | Fail |
|---|---|
| Windows 10/11 64-bit | [`dist/Jambatan-Setup.exe`](dist/Jambatan-Setup.exe) |
| Android 8 ke atas | [`dist/Jambatan.apk`](dist/Jambatan.apk) |

Kedua-dua fail dibina daripada commit `390b635` (versi 0.1.1); `dist/SHA256SUMS` ada checksumnya. Kedua-duanya belum ditandatangani oleh pihak yang dikenali Microsoft atau Google. Windows akan memaparkan "Windows protected your PC": tekan **More info**, kemudian **Run anyway**. Android akan minta kebenaran memasang aplikasi dari pelayar atau pengurus fail anda.

### Komputer yang ada printer

1. Pasang `Jambatan-Setup.exe`. Biarkan pilihan *Sentiasa hidup* bertanda.
2. Buka Jambatan, **Kongsi printer**. Printer yang sudah berfungsi di komputer itu tersenarai dan dikongsi.
3. Tekan **Tunjuk kod QR**.

### Telefon

1. Pasang `Jambatan.apk`, buka, tekan **Imbas kod QR**.
2. Untuk mencetak, kongsi PDF atau gambar kepada **Jambatan**, atau guna **Cetak** dalam mana-mana aplikasi dan pilih printer itu.

### Komputer lain

1. Pasang `Jambatan-Setup.exe`, buka **Guna printer**.
2. Di Wi-Fi yang sama, komputer yang ada printer muncul sendiri. Dari rangkaian lain, tampal pautan yang ditunjukkan bersama kod QR.
3. Tekan **Tambah ke komputer ini** supaya printer muncul dalam semua program. Tiada pemacu dimuat turun; Windows menggunakan pemacu IPP yang sudah ada di dalamnya.

## Tetapan cetakan

Semua pilihan datang daripada pemacu printer di komputer yang berkongsi. Kalau tidak diubah, tetapan komputer itu yang digunakan.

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

**Tetapan > Salin laporan masalah** menyalin keadaan rangkaian, nama printer dan log. Tiada dokumen atau kata laluan di dalamnya, dan ia tidak dihantar ke mana-mana sendiri.

## Bina sendiri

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

Reka bentuk, had dan keputusan ujian: [docs/SPEC.md](docs/SPEC.md).
