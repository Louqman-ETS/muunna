//! Texts of the interface, in French and English.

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
    drop_hint = "Tout se passe sur cet ordinateur, sans Internet.", "Everything stays on this computer, offline.";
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
