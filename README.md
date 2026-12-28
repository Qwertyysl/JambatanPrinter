# Jambatan

Kongsi printer yang disambung ke satu komputer dengan komputer lain dan telefon Android. Peranti lain tidak perlu memasang pemacu printer. Perkongsian kekal walaupun komputer itu bertukar Wi-Fi, kabel, router atau internet.

*Share the printer of one computer with other computers and Android phones, without installing printer drivers on them. English: see [docs/SPEC.md](docs/SPEC.md).*

## Pasang

| Peranti | Fail |
|---|---|
| Windows 10/11 64-bit | [`dist/Jambatan-Setup.exe`](dist/Jambatan-Setup.exe) |
| Android 8 ke atas | [`dist/Jambatan.apk`](dist/Jambatan.apk) |

Kedua-dua fail ialah versi 0.1.4: dibina daripada commit `152d003`; `dist/SHA256SUMS` ada checksumnya. Kedua-duanya belum ditandatangani oleh pihak yang dikenali Microsoft atau Google. Windows akan memaparkan "Windows protected your PC": tekan **More info**, kemudian **Run anyway**. Android akan minta kebenaran memasang aplikasi dari pelayar atau pengurus fail anda.

### Komputer yang ada printer

1. Pasang `Jambatan-Setup.exe`. Biarkan pilihan *Sentiasa hidup* bertanda.
2. Buka Jambatan dan pilih kotak **Server**. Buka **Kongsi printer**. Printer yang sudah berfungsi di komputer itu tersenarai dan dikongsi.
3. Tekan **Tunjuk kod QR**.

### Telefon

1. Pasang `Jambatan.apk`, buka, tekan **Imbas kod QR**.
2. Untuk mencetak, kongsi PDF atau gambar kepada **Jambatan**, atau guna **Cetak** dalam mana-mana aplikasi dan pilih printer itu.

### Komputer lain

1. Pasang `Jambatan-Setup.exe`, buka Jambatan dan pilih kotak **Client**. Komputer Client tidak berkongsi apa-apa.
2. Di Wi-Fi yang sama, komputer Server muncul sendiri: tekan **Sambung**, kemudian benarkan di komputer Server. Kalau komputer Server di rangkaian lain (contohnya LAN dan Wi-Fi yang berasingan), ia tidak muncul sendiri: tampal pautan yang ditunjukkan bersama kod QR. Sekali sahaja untuk setiap Server.
3. Printer Server ditambah sendiri dan muncul dalam semua program. Tiada pemacu dimuat turun; Windows menggunakan pemacu IPP yang sudah ada di dalamnya.
4. Satu Client boleh disambungkan kepada beberapa Server serentak. Ulang langkah 2 untuk setiap satu.

Pilihan Server atau Client boleh ditukar dalam **Tetapan**.

## Bermula sendiri dan ikon di sebelah jam

Jambatan bermula bersama Windows, sebelum sesiapa log masuk. **Tetapan** menunjukkan sama ada servisnya hidup, dan boleh menghidupkannya semula.

Minimize atau tutup tetingkap: tetingkap itu tamat dan memorinya dibebaskan, tetapi perkongsian terus berjalan. Klik ikon Jambatan di sebelah jam untuk membukanya semula. Windows 11 mungkin menyembunyikan ikon itu di bawah anak panah **^**; seret keluar supaya sentiasa nampak.

## Kemas kini

Jambatan menyemak [release di GitHub](https://github.com/Qwertyysl/JambatanPrinter/releases) sekali sehari. Kalau ada versi baharu, tekan **Kemas kini**: fail dimuat turun, tandatangannya disahkan, dan Windows atau Android meminta kebenaran anda sebelum memasang. Tetapan, peranti dan printer kekal. Semakan harian boleh dimatikan dalam **Tetapan**.

Versi sebelum 0.1.2 belum ada ciri ini, jadi versi 0.1.2 atau lebih baharu perlu dipasang sendiri sekali.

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

Reka bentuk, had dan keputusan ujian: [docs/SPEC.md](docs/SPEC.md).
