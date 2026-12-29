# Security Policy

> [!WARNING]
> Muunna is an early version (0.x) and is not signed by Apple or Microsoft yet. It reads files with your normal user
> permissions, without a sandbox. Take care with files from people you do not trust, and download Muunna only from the
> [releases of this repository](https://github.com/Louqman-ETS/muunna/releases).

## Report a vulnerability

Report it privately with
[the GitHub form](https://github.com/Louqman-ETS/muunna/security/advisories/new). Please do not open a public issue.
Include:

- the version of Muunna, or the commit;
- your operating system and its version;
- the smallest file or steps that show the problem, and what an attacker could do with it.

Remove anything private from the files you send.

We will answer your report, work on a fix with you and agree on when to make it public. Only the latest release and
`main` get fixes. Muunna installs the latest release by itself when it is closed, unless automatic updates are off.

## What is in scope

- **Reading files** (`crates/muunna-core`): memory-safety bugs, files that run code, and files that make Muunna read or
  write somewhere it should not, or use the network.
- **Archives** (`crates/muunna-core/src/archive.rs`): entries that escape their folder, and ways around the size limits.
- **The original file**: any way to make a conversion change it or replace an existing file.
- **Updates** (`crates/muunna-app/src/update`): flaws in the download, the SHA-256 check or the installation.
- **Installation of FFmpeg** (`crates/muunna-app/src/ffmpeg.rs`): anything that runs another program than winget or
  Homebrew, asks them for something else than FFmpeg, or starts without the user agreeing.
- **System integration** (`crates/muunna-finder`, `crates/muunna-shell`, `crates/muunna-app`): the right-click menus and
  the way files are handed to an open window.
- **Build and release** (`.github/workflows`, `packaging`): anything that exposes a secret or alters a published file.

A crash or a slow conversion without a security impact is a normal bug: open an issue.

## Trust boundaries

- **FFmpeg and LibreOffice are separate programs.** Muunna runs the copy already installed on the computer. Keep them up
  to date, and report their own flaws to their projects.
- **winget and Homebrew install FFmpeg, not Muunna.** After a click and a confirmation, Muunna runs the one that is
  already on the computer, without administrator rights: `Gyan.FFmpeg.Essentials` from the `winget` source, or the
  `ffmpeg` formula. They choose the file and check its SHA-256. Muunna accepts no terms for you. Report a flaw in one
  of these packages to its project.
- **Some formats are read by the system.** HEIC and AVIF pictures and some videos go through macOS or Windows. Their fixes
  come with system updates and, on Windows, the Microsoft Store.
- **Updates trust GitHub.** Muunna compares each download with the SHA-256 that GitHub gives. This finds a damaged file,
  but it is not a signature: it does not protect against a compromised GitHub account.
- **Results can carry content from the original**, such as links. Treat a converted file like its source.
