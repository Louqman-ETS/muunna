//! Texts of the interface, in French and English.

use crate::update::{State, Trouble};
use kimia_core::{Error, Format};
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
    drop_here = "Déposer des fichiers ici", "Drop files here";
    drop_hint = "Les conversions se font sur cet ordinateur, sans Internet.", "Files are converted on this computer, offline.";
    choose_files = "Choisir des fichiers…", "Choose files…";
    add_files = "Ajouter…", "Add…";
    clear = "Tout retirer", "Remove all";
    cancel = "Annuler", "Cancel";
    beside = "À côté de l’original", "Next to the original";
    choose_folder = "Choisir un dossier…", "Choose a folder…";
    save_in = "Enregistrer dans", "Save in";
    show_result = "Afficher", "Show";
    more = "Autres formats ou dossier…", "More formats or folder…";
    waiting = "En attente", "Waiting";
    running = "Conversion…", "Converting…";
    done = "Terminé", "Done";
    skipped = "Déjà dans ce format", "Already in this format";
    unknown = "Format non reconnu", "Unknown format";
    no_common = "Aucun format commun", "No common format";
    approximate = "Mise en page approximative : vérifier le résultat.", "Approximate layout: check the result.";
    failed_title = "La conversion a échoué", "The conversion failed";
    menu_file = "Fichier", "File";
    menu_edit = "Édition", "Edit";
    menu_window = "Fenêtre", "Window";
    menu_about = "À propos de Kimia", "About Kimia";
    menu_hide = "Masquer Kimia", "Hide Kimia";
    menu_quit = "Quitter Kimia", "Quit Kimia";
    menu_close = "Fermer la fenêtre", "Close window";
    menu_minimize = "Placer dans le Dock", "Minimize";
    allow_right_click = "Ajouter « Convertir » au clic droit du Finder…", "Add “Convert” to the Finder right-click menu…";
    short_menu_failed = "« Convertir » n’a pas pu être ajouté au menu court", "“Convert” could not be added to the short menu";
    menu_undo = "Annuler", "Undo";
    menu_cut = "Couper", "Cut";
    menu_copy = "Copier", "Copy";
    menu_paste = "Coller", "Paste";
    menu_select_all = "Tout sélectionner", "Select all";
    updates = "Mises à jour automatiques", "Automatic updates";
    updates_menu = "Mises à jour automatiques…", "Automatic updates…";
    updates_why = "Kimia vient d’un dépôt GitHub privé : il lui faut une clé pour y lire les nouvelles versions.", "Kimia comes from a private GitHub repository: it needs a key to read the new versions there.";
    updates_step1 = "1. Créer la clé sur GitHub : choisir « Only select repositories », cocher « kimia », puis valider en bas de la page.", "1. Create the key on GitHub: choose “Only select repositories”, tick “kimia”, then confirm at the bottom of the page.";
    updates_step2 = "2. Copier la clé et la coller ici. Elle reste dans le coffre de l’ordinateur et ne peut que lire ce dépôt.", "2. Copy the key and paste it here. It stays in the vault of this computer and can only read this repository.";
    make_key = "Créer la clé…", "Create the key…";
    key = "Clé", "Key";
    turn_on = "Activer", "Turn on";
    turn_off = "Désactiver", "Turn off";
    check_now = "Vérifier maintenant", "Check now";
    checking = "Vérification…", "Checking…";
    back = "Retour", "Back";
    restart = "Redémarrer", "Restart";
    open_file = "Ouvrir", "Open";
    updates_refused = "GitHub n’accepte plus la clé : il en faut une nouvelle.", "GitHub no longer accepts the key: a new one is needed.";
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
        Error::Encrypted => "PDF protégé par un mot de passe".into(),
        Error::NoText => "Aucun texte trouvé : ce PDF est sûrement un scan".into(),
        Error::NoTable => "Aucun tableau trouvé dans ce fichier".into(),
        Error::MissingTool(t) => format!("Il faut installer {t} pour cette conversion"),
        Error::Cancelled => "Annulé".into(),
        Error::Other(s) => s.clone(),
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
        (State::Ready(n), true) => format!("Kimia {n} est prête : elle s’installera à la fermeture."),
        (State::Ready(n), false) => format!("Kimia {n} is ready: it will be installed when you quit."),
        (State::ByHand(n, _), true) => format!("Kimia {n} est là, mais ne peut pas s’installer seule."),
        (State::ByHand(n, _), false) => format!("Kimia {n} is here, but cannot install itself."),
        (State::Refused, _) => updates_refused().into(),
    }
}

pub fn update_trouble(t: &Trouble) -> String {
    match (t, fr()) {
        (Trouble::Key, true) => "GitHub ne reconnaît pas cette clé.".into(),
        (Trouble::Key, false) => "GitHub does not know this key.".into(),
        (Trouble::Repository, true) => "Cette clé n’ouvre pas le dépôt « kimia » : le cocher en créant la clé.".into(),
        (Trouble::Repository, false) => "This key does not open the “kimia” repository: tick it when creating the key.".into(),
        (Trouble::Network(e), true) => format!("GitHub ne répond pas : {e}"),
        (Trouble::Network(e), false) => format!("GitHub does not answer: {e}"),
        (Trouble::Damaged, true) => "Le fichier reçu est abîmé. Kimia réessaiera plus tard.".into(),
        (Trouble::Damaged, false) => "The file received is damaged. Kimia will try again later.".into(),
        (Trouble::Install(e), true) => format!("La mise à jour n’a pas pu être préparée : {e}"),
        (Trouble::Install(e), false) => format!("The update could not be prepared: {e}"),
    }
}
