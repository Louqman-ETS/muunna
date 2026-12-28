<p align="center"><img src="packaging/icon/kimia.svg" width="120" alt=""></p>

# Kimia

A fast, native file converter for macOS and Windows. Right-click a file, choose **Convert**, pick a format:
the result appears next to the original, which is never modified.

*[Français plus bas](#français)*

- **Offline.** Files never leave the computer. No account, no tracking.
- **Native.** AppKit on macOS, WinUI 3 on Windows. No web page in disguise.
- **Fast.** Written in Rust, uses every core, converts whole batches at once.
- **Free and open source**, under the [MIT licence](LICENSE).

> Early version. Not signed by Apple or Microsoft yet, so both systems show a warning at the first start.

## What it converts

| From | To |
|---|---|
| Markdown, Word (docx), OpenDocument (odt), HTML, EPUB, RTF, text | each other, PDF, PNG, JPEG, WebP |
| PDF | PNG, JPEG, WebP; Word and the other documents, *approximate* |
| PowerPoint (pptx) | PDF; text and pictures to the other documents, *approximate* |
| Excel (xlsx, xls, xlsb), ods, csv, tsv | each other (xls and xlsb are read only), PDF, JSON, YAML, Word, HTML, Markdown |
| JSON, YAML, TOML | each other, spreadsheets |
| PNG, JPEG, WebP, GIF, TIFF, BMP, ICO, TGA, QOI, PPM, SVG, HEIC, AVIF | each other (SVG and HEIC are read only), PDF, Word |
| zip, 7z, tar, tar.gz | each other |
| mp3, m4a, wav, flac, ogg, opus, aiff, mp4, mov, mkv, webm, avi | each other, with [FFmpeg](https://ffmpeg.org) installed |
| doc, ppt, odp | PDF and documents, with [LibreOffice](https://www.libreoffice.org) installed |

*Approximate*: a PDF holds letters placed on a page, not paragraphs. Kimia rebuilds the text, headings, lists,
tables and pictures, but not the exact layout. Text inside a scan is not recognised.

## The right-click menu

- **Windows 10**: *Convert* is in the menu.
- **Windows 11**: it is under *Show more options*, and in the short menu if you tick the box at the end of the
  installation. Windows then asks for an administrator, because the package is not signed.
- **macOS**: *Convert with Kimia…* is there at once and opens the window. For the *Convert* submenu, allow the
  Kimia extension in *System Settings › General › Login Items & Extensions*; the app has a button that opens this page.

## Command line

`cargo build --release -p kimia-cli` makes a separate program, for scripts:

```
kimia report.docx --to pdf
kimia *.png --to webp -o converted/
kimia formats pdf
```

## Build

Needs [Rust](https://rustup.rs) 1.95 or later.

| System | Command | Also needed |
|---|---|---|
| macOS 11+ | `./packaging/macos/build.sh` | Xcode command line tools |
| Windows 10 2004+ | `./packaging/windows/build.ps1` | Visual Studio Build Tools; Inno Setup 6 for the installer |
| Linux (command line only) | `cargo build --release -p kimia-cli` | |

## How it is made

| Crate | Role |
|---|---|
| `kimia-core` | the engine: each reader builds one document model, each writer reads it |
| `kimia-cli` | the `kimia` command |
| `kimia-app` | the window, for macOS (AppKit) and Windows (WinUI 3) |
| `kimia-finder` | the Finder extension |
| `kimia-shell` | the short menu of Windows 11 |

The libraries used are listed in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

---

## Français

Un convertisseur de fichiers rapide et natif pour macOS et Windows. Clic droit sur un fichier, **Convertir**, on
choisit le format : le résultat arrive à côté de l'original, qui n'est jamais modifié.

- **Hors ligne.** Les fichiers ne quittent pas l'ordinateur. Ni compte, ni suivi.
- **Natif.** AppKit sur macOS, WinUI 3 sur Windows.
- **Rapide.** Écrit en Rust, utilise tous les cœurs, traite des lots entiers.
- **Libre et gratuit**, sous [licence MIT](LICENSE).

> Version de départ, pas encore signée auprès d'Apple ni de Microsoft : les deux systèmes affichent un
> avertissement au premier lancement.

**Le clic droit.** Windows 10 : *Convertir* est dans le menu. Windows 11 : il est sous *Afficher plus d'options*,
et dans le menu court si la case est cochée à la fin de l'installation. macOS : *Convertir avec Kimia…* est là tout
de suite ; pour le sous-menu *Convertir*, autoriser l'extension Kimia dans *Réglages
Système › Général › Ouverture et extensions* ; l'app a un bouton qui ouvre cette page.

**PDF vers Word** donne un résultat approximatif : le texte, les titres, les listes, les tableaux et les images sont
reconstruits, pas la mise en page exacte. Le texte d'un scan n'est pas reconnu.
