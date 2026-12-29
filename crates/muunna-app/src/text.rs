//! Texts of the interface, in French and English.

use crate::ffmpeg::{self, Action, Setup, Way};
use crate::update::{State, Trouble};
use muunna_core::{Error, Format};
use std::sync::OnceLock;

static FRENCH: OnceLock<bool> = OnceLock::new();

/// Chosen once from the language of the system, for example `fr-CA`.
pub fn set_language(tag: &str) {
    let _ = FRENCH.set(tag.to_ascii_lowercase().starts_with("fr"));
}

fn fr() -> bool {
    *FRENCH.get_or_init(|| {
        ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty())).is_some_and(|l| l.starts_with("fr"))
    })
}

macro_rules! texts {
    ($($name:ident = $fr:literal, $en:literal;)+) => {
        $(pub fn $name() -> &'static str { if fr() { $fr } else { $en } })+
    };
}

texts! {
    convert = "Convertir", "Convert";
    convert_to = "Convertir en", "Convert to";
    compress = "Compresser", "Compress";
    merge = "Fusionner…", "Merge…";
    merge_in = "Fusionner en", "Merge into";
    merged_name = "Fusion", "Merged";
    merge_hint = "Glisser les fichiers pour choisir leur ordre.", "Drag the files to choose their order.";
    no_merge = "Rien en commun à fusionner", "Nothing in common to merge";
    move_up = "Monter", "Move up";
    move_down = "Descendre", "Move down";
    read = "Lu", "Read";
    lighter_suffix = " - compressé", " - compressed";
    already = "Déjà bien compressé : rien à gagner sans perte visible", "Already well compressed: nothing to gain without a visible loss";
    already_title = "Rien à compresser de plus", "Nothing more to compress";
    not_lighter = "Ce type de fichier ne se compresse pas ici", "This type of file cannot be compressed here";
    lighter_failed_title = "La compression a échoué", "The compression failed";
    drop_here = "Déposer des fichiers ici", "Drop files here";
    drop_hint = "Convertir, compresser ou fusionner : tout se fait sur cet ordinateur, sans Internet.", "Convert, compress or merge: everything happens on this computer, offline.";
    choose_files = "Choisir des fichiers…", "Choose files…";
    add_files = "Ajouter…", "Add…";
    clear = "Tout retirer", "Remove all";
    remove = "Retirer", "Remove";
    cancel = "Annuler", "Cancel";
    beside = "À côté de l’original", "Next to the original";
    choose_folder = "Choisir un dossier…", "Choose a folder…";
    save_in = "Enregistrer dans", "Save in";
    show_result = "Afficher", "Show";
    more = "Autres formats ou dossier…", "More formats or folder…";
    waiting = "En attente", "Waiting";
    running = "En cours…", "Working…";
    done = "Terminé", "Done";
    skipped = "Déjà dans ce format", "Already in this format";
    unknown = "Format non reconnu", "Unknown format";
    no_common = "Aucun format commun", "No common format";
    approximate = "Mise en page approximative : vérifier le résultat.", "Approximate layout: check the result.";
    failed_title = "La conversion a échoué", "The conversion failed";
    menu_file = "Fichier", "File";
    menu_window = "Fenêtre", "Window";
    menu_about = "À propos de Muunna", "About Muunna";
    menu_hide = "Masquer Muunna", "Hide Muunna";
    menu_quit = "Quitter Muunna", "Quit Muunna";
    menu_close = "Fermer la fenêtre", "Close window";
    menu_minimize = "Placer dans le Dock", "Minimize";
    allow_right_click = "Ajouter « Convertir » au clic droit du Finder…", "Add “Convert” to the Finder right-click menu…";
    short_menu_failed = "« Convertir » n’a pas pu être ajouté au menu court", "“Convert” could not be added to the short menu";
    updates = "Mises à jour automatiques", "Automatic updates";
    updates_menu = "Mises à jour automatiques…", "Automatic updates…";
    updates_what = "Muunna regarde sur GitHub s’il existe une version plus récente, la télécharge et l’installe à la fermeture. Rien n’est envoyé sur vous ni sur vos fichiers.", "Muunna looks on GitHub for a newer version, downloads it and installs it when you quit. Nothing about you or your files is sent.";
    needs_ffmpeg = "demande FFmpeg", "needs FFmpeg";
    ffmpeg_what = "FFmpeg est un programme gratuit qui permet à Muunna de convertir le son et la vidéo, comme MP4 vers MP3. Les images, les PDF et les documents marchent sans lui.", "FFmpeg is a free program that lets Muunna convert audio and video, such as MP4 to MP3. Images, PDF and documents work without it.";
    ffmpeg_install = "Installer FFmpeg…", "Install FFmpeg…";
    ffmpeg_title = "Installer FFmpeg ?", "Install FFmpeg?";
    ffmpeg_page = "Ouvrir la page de FFmpeg", "Open the FFmpeg page";
    ffmpeg_installing = "Installation de FFmpeg… Cela peut prendre quelques minutes.", "Installing FFmpeg… This can take a few minutes.";
    ffmpeg_by_hand = "Une fois FFmpeg installé, cliquer sur « Vérifier à nouveau ».", "Once FFmpeg is installed, click “Check again”.";
    install = "Installer", "Install";
    check_again = "Vérifier à nouveau", "Check again";
    turned_on = "Activées", "On";
    turned_off = "Désactivées", "Off";
    turn_on = "Activer", "Turn on";
    turn_off = "Désactiver", "Turn off";
    check_now = "Vérifier maintenant", "Check now";
    checking = "Vérification…", "Checking…";
    back = "Retour", "Back";
    restart = "Redémarrer", "Restart";
    open_file = "Ouvrir", "Open";
    right_click = "« Convertir » au clic droit", "“Convert” in the right-click menu";
}

/// Name of a format in the menus; most are the same in every language.
pub fn format(f: Format) -> &'static str {
    match f {
        Format::Text if fr() => "Texte",
        Format::Xlsb if fr() => "Excel binaire",
        Format::Ods if fr() => "Classeur OpenDocument",
        Format::Odp if fr() => "Présentation OpenDocument",
        _ => f.label(),
    }
}

pub fn count(n: usize) -> String {
    match (fr(), n) {
        (true, 0 | 1) => format!("{n} fichier"),
        (true, _) => format!("{n} fichiers"),
        (false, 1) => "1 file".into(),
        (false, _) => format!("{n} files"),
    }
}

pub fn summary(done: usize, failed: usize) -> String {
    let base = if fr() {
        format!("{} converti{}", count(done), if done > 1 { "s" } else { "" })
    } else {
        format!("{} converted", count(done))
    };
    match (failed, fr()) {
        (0, _) => base,
        (n, true) => format!("{base}, {n} en échec"),
        (n, false) => format!("{base}, {n} failed"),
    }
}

pub fn summary_merged(files: usize, name: &str) -> String {
    if fr() { format!("{} fusionnés dans {name}", count(files)) } else { format!("{} merged into {name}", count(files)) }
}

/// `4.2 MB`, with the decimal comma in French.
pub fn size(bytes: u64) -> String {
    let (mut v, mut u) = (bytes as f64 / 1000.0, 0);
    while v >= 999.5 && u < 2 {
        v /= 1000.0;
        u += 1;
    }
    let n = if v < 9.95 { format!("{v:.1}") } else { format!("{v:.0}") };
    if fr() { format!("{} {}", n.replace('.', ","), ["ko", "Mo", "Go"][u]) } else { format!("{n} {}", ["kB", "MB", "GB"][u]) }
}

/// `4.2 MB → 1.9 MB (−55 %)`
pub fn gain(before: u64, after: u64) -> String {
    let less = 100 - (after * 100).div_ceil(before.max(1)).min(100);
    format!("{} → {} (−{less}{}%)", size(before), size(after), if fr() { "\u{a0}" } else { "" })
}

pub fn summary_lighter(done: usize, gained: u64, failed: usize) -> String {
    let base = match (fr(), done) {
        (true, 0) => "Rien à compresser de plus".to_string(),
        (true, _) => format!("{} compressé{}, {} de moins", count(done), if done > 1 { "s" } else { "" }, size(gained)),
        (false, 0) => "Nothing more to compress".to_string(),
        (false, _) => format!("{} compressed, {} less", count(done), size(gained)),
    };
    match (failed, fr()) {
        (0, _) => base,
        (n, true) => format!("{base}, {n} en échec"),
        (n, false) => format!("{base}, {n} failed"),
    }
}

/// Explains an error in words that say what to do.
pub fn explain(e: &Error) -> String {
    if !fr() {
        let s = e.to_string();
        let mut c = s.chars();
        return c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(s);
    }
    match e {
        Error::Io(e) => match e.kind() {
            std::io::ErrorKind::NotFound => "Fichier introuvable".into(),
            std::io::ErrorKind::PermissionDenied => "Accès refusé au fichier ou au dossier".into(),
            std::io::ErrorKind::StorageFull => "Disque plein".into(),
            _ => format!("Erreur de lecture ou d’écriture : {e}"),
        },
        Error::Unsupported { from, to } => format!("Impossible de passer de {from} à {to}"),
        Error::UnknownFormat => "Format non reconnu".into(),
        Error::Invalid(_) => "Fichier abîmé ou illisible".into(),
        Error::Encrypted => "Fichier protégé par un mot de passe".into(),
        Error::Signed => "Fichier signé : le modifier annulerait la signature".into(),
        Error::NoText => "Aucun texte trouvé : ce PDF est sûrement un scan".into(),
        Error::NoTable => "Aucun tableau trouvé dans ce fichier".into(),
        Error::MissingTool(t) => format!("Il faut installer {t} pour cette conversion"),
        Error::InFile { name, source, .. } => format!("{name} : {}", explain(source)),
        Error::Cancelled => "Annulé".into(),
        Error::Other(s) => s.clone(),
    }
}

/// What the user agrees to before FFmpeg is installed.
pub fn ffmpeg_ask(way: Way) -> String {
    let how = match (way, fr()) {
        (Way::Winget, true) => "winget, l’outil d’installation de Windows, téléchargera FFmpeg sur Internet (plus de 100\u{a0}Mo).",
        (Way::Winget, false) => "winget, the package manager of Windows, will download FFmpeg from the Internet (over 100 MB).",
        (Way::Homebrew, true) => "Homebrew téléchargera FFmpeg sur Internet, avec les bibliothèques dont il a besoin.",
        (Way::Homebrew, false) => "Homebrew will download FFmpeg from the Internet, with the libraries it needs.",
        (Way::Page, true) => "La page de téléchargement de FFmpeg s’ouvrira dans le navigateur : Muunna ne peut pas l’installer seule sur cet ordinateur.",
        (Way::Page, false) => "The download page of FFmpeg will open in the browser: Muunna cannot install it by itself on this computer.",
    };
    let whose = if fr() {
        "FFmpeg ne fait pas partie de Muunna : il vient d’un autre projet, avec sa propre licence. Les fichiers de la liste ne quittent pas cet ordinateur."
    } else {
        "FFmpeg is not part of Muunna: it comes from a third party, with its own licence. The files of the list do not leave this computer."
    };
    format!("{how}\n\n{whose}")
}

pub fn ffmpeg_action(a: Action) -> &'static str {
    match a {
        Action::Install => ffmpeg_install(),
        Action::Stop => cancel(),
        Action::LookAgain => check_again(),
        Action::OpenPage => ffmpeg_page(),
    }
}

/// Where the installation stands, once there is something to say.
pub fn ffmpeg_setup(s: &Setup) -> Option<String> {
    match s {
        Setup::Offered => None,
        Setup::Installing => Some(ffmpeg_installing().into()),
        Setup::Page => Some(ffmpeg_by_hand().into()),
        Setup::Failed(t) => Some(ffmpeg_trouble(t)),
    }
}

fn ffmpeg_trouble(t: &ffmpeg::Trouble) -> String {
    use ffmpeg::Trouble::*;
    match (t, fr()) {
        (Cancelled, true) => "Installation annulée.".into(),
        (Cancelled, false) => "Installation cancelled.".into(),
        (NotReady, true) => "Homebrew n’a pas de FFmpeg prêt pour ce Mac. La page de FFmpeg en propose d’autres.".into(),
        (NotReady, false) => "Homebrew has no ready-made FFmpeg for this Mac. The FFmpeg page offers others.".into(),
        (Network, true) => "Internet ne répond pas : FFmpeg n’a pas pu être téléchargé.".into(),
        (Network, false) => "The Internet does not answer: FFmpeg could not be downloaded.".into(),
        (Failed(e), true) => format!("FFmpeg n’a pas pu être installé : {e}"),
        (Failed(e), false) => format!("FFmpeg could not be installed: {e}"),
        (NotFound, true) => "FFmpeg reste introuvable. Muunna le cherche dans les dossiers du PATH.".into(),
        (NotFound, false) => "FFmpeg is still not found. Muunna looks for it in the folders of the PATH.".into(),
    }
}

/// One line on the updates.
pub fn update_state(s: &State) -> String {
    let v = crate::update::VERSION;
    match (s, fr()) {
        (State::Off, true) => format!("Désactivées. Version {v}."),
        (State::Off, false) => format!("Off. Version {v}."),
        (State::UpToDate, true) => format!("Activées. La version {v} est à jour."),
        (State::UpToDate, false) => format!("On. Version {v} is up to date."),
        (State::Ready(n), true) => format!("Muunna {n} est prête : elle s’installera à la fermeture."),
        (State::Ready(n), false) => format!("Muunna {n} is ready: it will be installed when you quit."),
        (State::ByHand(n, _), true) => format!("Muunna {n} est là, mais ne peut pas s’installer seule."),
        (State::ByHand(n, _), false) => format!("Muunna {n} is here, but cannot install itself."),
    }
}

pub fn update_trouble(t: &Trouble) -> String {
    match (t, fr()) {
        (Trouble::Network(e), true) => format!("GitHub ne répond pas : {e}"),
        (Trouble::Network(e), false) => format!("GitHub does not answer: {e}"),
        (Trouble::Damaged, true) => "Le fichier reçu est abîmé. Muunna réessaiera plus tard.".into(),
        (Trouble::Damaged, false) => "The file received is damaged. Muunna will try again later.".into(),
        (Trouble::Install(e), true) => format!("La mise à jour n’a pas pu être préparée : {e}"),
        (Trouble::Install(e), false) => format!("The update could not be prepared: {e}"),
    }
}
