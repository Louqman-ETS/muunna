<p align="center"><img src="packaging/icon/muunna.svg" width="120" alt=""></p>

# Muunna

A fast, native file converter for macOS and Windows. Right-click a file, choose **Convert**, pick a format:
the result appears next to the original, which is never modified.

*[Français plus bas](#français)*

- **Private.** Files never leave the computer. No account, no tracking.
- **Native.** AppKit on macOS, WinUI 3 on Windows. No web page in disguise.
- **Fast.** Written in Rust, uses every core, converts whole batches at once.
- **Free and open source**, under the [MIT licence](LICENSE).

> Early version. Not signed by Apple or Microsoft yet, so both systems show a warning at the first start.

## What it converts

| From | To |
|---|---|
| Markdown, Word (docx), OpenDocument (odt), HTML, EPUB, RTF, text | each other, PDF, PNG, JPEG, WebP |
| PDF | Word, with the same look; PNG, JPEG, WebP; the other documents, *approximate* |
| PowerPoint (pptx) | PDF; text and pictures to the other documents, *approximate* |
| Excel (xlsx, xls, xlsb), ods, csv, tsv | each other (xls and xlsb are read only), PDF, JSON, YAML, Word, HTML, Markdown |
| JSON, YAML, TOML | each other, spreadsheets |
| PNG, JPEG, WebP, GIF, TIFF, BMP, ICO, TGA, QOI, PPM, SVG, HEIC, AVIF | each other (SVG and HEIC are read only), PDF, Word |
| zip, 7z, tar, tar.gz | each other |
| mp3, m4a, wav, flac, ogg, opus, aiff, mp4, mov, mkv, webm, avi | each other, with [FFmpeg](https://ffmpeg.org) installed |
| doc, ppt, odp | PDF and documents, with [LibreOffice](https://www.libreoffice.org) installed |

**Word to PDF** keeps the pages, fonts, tables, headers and pictures, without Word on the computer.
**PDF to Word** places every line where it was, in text that can be edited: paragraphs, lists, tables, columns,
headers with page numbers, links. What Word cannot hold (drawings, turned text) becomes a picture at the same
place. *Approximate* results keep the text, headings, lists, tables and pictures, not the exact layout.
Not there yet: equations and charts of Word files, and reading the text of a scan.

## The right-click menu

- **Windows 10**: *Convert* is in the menu.
- **Windows 11**: it is under *Show more options*, and in the short menu if you tick the box at the end of the
  installation. Windows then asks for an administrator, because the package is not signed.
- **macOS**: *Convert with Muunna…* is there at once and opens the window. For the *Convert* submenu, allow the
  Muunna extension in *System Settings › General › Login Items & Extensions*; the app has a button that opens this page.

## Updates

Muunna looks on GitHub for a newer version a few times a day at most, downloads it in the background, compares it with
the fingerprint GitHub gives and installs it when it is closed. Nothing about you or your files is sent. *Automatic
updates* in the window (Windows) or in the Muunna menu (macOS) turns this off: Muunna then never uses the network.

## Command line

`cargo build --release -p muunna-cli` makes a separate program, for scripts:

```
muunna report.docx --to pdf
muunna *.png --to webp -o converted/
muunna formats pdf
```

## Build

Needs [Rust](https://rustup.rs) 1.95 or later.

| System | Command | Also needed |
|---|---|---|
| macOS 11+ | `./packaging/macos/build.sh` | Xcode command line tools |
| Windows 10 2004+ | `./packaging/windows/build.ps1` | Visual Studio Build Tools; Inno Setup 6 for the installer |
| Linux (command line only) | `cargo build --release -p muunna-cli` | |

## How it is made

| Crate | Role |
|---|---|
| `muunna-core` | the engine: each reader builds one document model, each writer reads it; Word and PDF have a layout engine of their own |
| `muunna-cli` | the `muunna` command |
| `muunna-app` | the window, for macOS (AppKit) and Windows (WinUI 3) |
| `muunna-finder` | the Finder extension |
| `muunna-shell` | the short menu of Windows 11 |

The libraries used are listed in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt). The fonts in
`crates/muunna-core/fonts` have [their own licences](crates/muunna-core/fonts/LICENSE.txt). `vendor/` holds two libraries,
hayro and hayro-font, each with one small addition named at the top of its `Cargo.toml`.

---

## Français

Un convertisseur de fichiers rapide et natif pour macOS et Windows. Clic droit sur un fichier, **Convertir**, on
choisit le format : le résultat arrive à côté de l'original, qui n'est jamais modifié.

- **Confidentiel.** Les fichiers ne quittent pas l'ordinateur. Ni compte, ni suivi.
- **Natif.** AppKit sur macOS, WinUI 3 sur Windows.
- **Rapide.** Écrit en Rust, utilise tous les cœurs, traite des lots entiers.
- **Libre et gratuit**, sous [licence MIT](LICENSE).

> Version de départ, pas encore signée auprès d'Apple ni de Microsoft : les deux systèmes affichent un
> avertissement au premier lancement.

**Le clic droit.** Windows 10 : *Convertir* est dans le menu. Windows 11 : il est sous *Afficher plus d'options*,
et dans le menu court si la case est cochée à la fin de l'installation. macOS : *Convertir avec Muunna…* est là tout
de suite ; pour le sous-menu *Convertir*, autoriser l'extension Muunna dans *Réglages
Système › Général › Ouverture et extensions* ; l'app a un bouton qui ouvre cette page.

**Word et PDF.** Word vers PDF garde les pages, les polices, les tableaux, les en-têtes et les images, sans avoir Word.
PDF vers Word remet chaque ligne à sa place, dans un texte modifiable : paragraphes, listes, tableaux, colonnes,
en-têtes avec numéro de page, liens. Ce que Word ne sait pas contenir (dessins, texte tourné) devient une image au
même endroit. Pas encore : les équations et les graphiques des fichiers Word, et la lecture du texte d'un scan.

**Les mises à jour.** Muunna regarde sur GitHub, quelques fois par jour au plus, s'il existe une version plus récente. Elle
la télécharge, la compare à l'empreinte donnée par GitHub et l'installe à la fermeture. Rien n'est envoyé sur vous ni
sur vos fichiers. *Mises à jour automatiques*, dans la fenêtre (Windows) ou le menu Muunna (macOS), permet de les couper :
Muunna n'utilise alors jamais Internet.
