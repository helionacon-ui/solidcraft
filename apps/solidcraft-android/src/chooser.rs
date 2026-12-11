//! An in-app file chooser for Android, where no system file panel can be shown and waited on
//! without Java code: Open (one or several files), Folder and Save, over the device's shared
//! storage (Download, Documents, DCIM, Pictures, …), drawn with egui and sized for touch.
//!
//! The app asks with [`Chooser::ask`] and gets the answer on a channel; the shell draws the
//! chooser over the app with [`Chooser::show`] each frame. One request shows at a time; later ones
//! wait in order. Paths are plain `std::fs` paths, which "All files access" makes readable.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

/// What a request asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One existing file.
    File,
    /// One or more existing files.
    Files,
    /// A folder.
    Folder,
    /// A file to write: a folder and a name.
    Save,
}

/// One request: what to pick, a title, a filter (lower-case extensions, no dot) and, for Save, the
/// name to start with.
#[derive(Clone, Debug)]
pub struct Request {
    pub kind: Kind,
    pub title: Option<String>,
    pub extensions: Vec<String>,
    pub file_name: Option<String>,
    pub start: Option<PathBuf>,
}

impl Request {
    pub fn new(kind: Kind) -> Self {
        Self { kind, title: None, extensions: Vec::new(), file_name: None, start: None }
    }
}

/// Where the chooser starts and the places listed at its top.
pub const SHARED_STORAGE: &str = "/storage/emulated/0";
const PLACES: [&str; 6] = ["Download", "Documents", "Pictures", "DCIM", "Movies", "Music"];

/// The chooser's own words, in Spanish on a Spanish device, else English.
fn t(key: &'static str) -> &'static str {
    use std::sync::OnceLock;
    static SPANISH: OnceLock<bool> = OnceLock::new();
    let es = *SPANISH.get_or_init(|| crate::storage::language() == "es");
    if !es {
        return key;
    }
    match key {
        "Open" => "Abrir",
        "Open files" => "Abrir archivos",
        "Choose a folder" => "Elegir carpeta",
        "Save as" => "Guardar como",
        "Up" => "Subir",
        "Name" => "Nombre",
        "Cancel" => "Cancelar",
        "Choose this folder" => "Elegir esta carpeta",
        "Save" => "Guardar",
        "Allow access" => "Dar acceso",
        "This app can't open your files yet. Allow \"All files access\" so it can read and save them anywhere." => {
            "Esta app aún no puede abrir tus archivos. Activa \"Acceso a todos los archivos\" para que pueda leerlos y guardarlos en cualquier carpeta."
        }
        "This folder can't be read" => "No se puede leer esta carpeta",
        "Nothing here this app can open." => "Aquí no hay nada que esta app pueda abrir.",
        other => other,
    }
}

struct Open {
    request: Request,
    /// Whether every file can be read and written (checked when a folder is listed).
    granted: bool,
    /// When the folder was last listed: it is listed again every few seconds while access is
    /// missing, so a grant made in Settings shows at once on return.
    listed: std::time::Instant,
    answer: Sender<Vec<PathBuf>>,
    folder: PathBuf,
    entries: Vec<(String, bool)>,
    error: Option<String>,
    selected: Vec<String>,
    name: String,
}

/// A request waiting its turn, with where its answer goes.
type Waiting = (Request, Sender<Vec<PathBuf>>);

/// The queue of requests and the one on screen. Clone it to ask from anywhere.
#[derive(Clone, Default)]
pub struct Chooser {
    queue: Arc<Mutex<VecDeque<Waiting>>>,
    open: Arc<Mutex<Option<Open>>>,
    last: Arc<Mutex<Option<PathBuf>>>,
    /// Why the system picker didn't open, when it didn't.
    why_in_app: Arc<Mutex<Option<String>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The folder's entries, folders first, then files the filter admits, each sorted by name;
/// hidden entries left out.
pub fn list(folder: &Path, extensions: &[String], files_too: bool) -> Result<Vec<(String, bool)>, String> {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir()) || entry.path().is_dir();
        if is_dir {
            folders.push((name, true));
        } else if files_too && admits(&name, extensions) {
            files.push((name, false));
        }
    }
    let by_name = |a: &(String, bool), b: &(String, bool)| a.0.to_lowercase().cmp(&b.0.to_lowercase());
    folders.sort_by(by_name);
    files.sort_by(by_name);
    folders.extend(files);
    Ok(folders)
}

/// Whether `name` has one of `extensions` (any, when there are none).
pub fn admits(name: &str, extensions: &[String]) -> bool {
    extensions.is_empty()
        || Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// A save name with the filter's first extension when it has none of them.
pub fn with_extension(name: &str, extensions: &[String]) -> String {
    match extensions.first() {
        Some(first) if !admits(name, extensions) => format!("{name}.{first}"),
        _ => name.to_owned(),
    }
}

impl Chooser {
    /// Asks with Android's own file picker (the one other apps show), or, where it can't be
    /// shown, queues `request` for the in-app chooser. The chosen paths (empty when cancelled)
    /// arrive on `answer`.
    pub fn ask(&self, request: Request, answer: Sender<Vec<PathBuf>>) {
        use crate::system_picker::Kind as System;
        let kind = match request.kind {
            Kind::File => System::File,
            Kind::Files => System::Files,
            Kind::Folder => System::Folder,
            Kind::Save => System::Save,
        };
        let name = request.file_name.as_deref().map(|n| with_extension(n, &request.extensions));
        match crate::system_picker::pick(kind, &request.extensions, name.as_deref()) {
            Ok(picked) => {
                let forward = answer.clone();
                let spawned = std::thread::Builder::new().name("file-picker-answer".into()).spawn(move || {
                    let _ = forward.send(picked.recv().unwrap_or_default());
                });
                if spawned.is_ok() {
                    return;
                }
            }
            // Shown in the in-app chooser, so a report of it says what went wrong.
            Err(why) => *lock(&self.why_in_app) = Some(why),
        }
        lock(&self.queue).push_back((request, answer));
    }

    /// Whether a chooser is on screen or waiting.
    pub fn busy(&self) -> bool {
        lock(&self.open).is_some() || !lock(&self.queue).is_empty()
    }

    fn start_next(&self) {
        let mut open = lock(&self.open);
        if open.is_some() {
            return;
        }
        let Some((request, answer)) = lock(&self.queue).pop_front() else { return };
        let folder = request
            .start
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| lock(&self.last).clone())
            .unwrap_or_else(|| PathBuf::from(SHARED_STORAGE));
        let name = request.file_name.clone().unwrap_or_default();
        let mut next = Open { request, granted: true, listed: std::time::Instant::now(), answer, folder, entries: Vec::new(), error: None, selected: Vec::new(), name };
        refresh(&mut next);
        *open = Some(next);
    }

    /// Draws the request on screen, if any, over the whole window. Call once per frame after the
    /// app's own UI.
    pub fn show(&self, ctx: &egui::Context) {
        self.start_next();
        let mut open = lock(&self.open);
        let Some(state) = open.as_mut() else { return };
        if !state.granted && state.listed.elapsed() > std::time::Duration::from_secs(2) {
            refresh(state);
        }
        if !state.granted {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
        let mut done: Option<Vec<PathBuf>> = None;
        let screen = ctx.content_rect();
        let title = state.request.title.clone().unwrap_or_else(|| {
            match state.request.kind {
                Kind::File => t("Open"),
                Kind::Files => t("Open files"),
                Kind::Folder => t("Choose a folder"),
                Kind::Save => t("Save as"),
            }
            .to_owned()
        });
        egui::Modal::new(egui::Id::unique("android-file-chooser")).show(ctx, |ui| {
            ui.set_width((screen.width() - 32.0).clamp(280.0, 720.0));
            ui.heading(&title);
            ui.horizontal_wrapped(|ui| {
                for place in PLACES {
                    let path = Path::new(SHARED_STORAGE).join(place);
                    if path.is_dir() && ui.button(place).clicked() {
                        state.folder = path;
                        refresh(state);
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let up = state.folder.parent().map(Path::to_path_buf).filter(|p| p.starts_with(SHARED_STORAGE));
                if ui.add_enabled(up.is_some(), egui::Button::new("⬆")).on_hover_text(t("Up")).clicked()
                    && let Some(up) = up
                {
                    state.folder = up;
                    refresh(state);
                }
                ui.label(state.folder.strip_prefix(SHARED_STORAGE).map_or_else(|_| state.folder.display().to_string(), |p| format!("/{}", p.display())));
            });
            if let Some(why) = lock(&self.why_in_app).as_deref() {
                ui.weak(why);
            }
            if !state.granted {
                ui.colored_label(ui.visuals().warn_fg_color, t("This app can't open your files yet. Allow \"All files access\" so it can read and save them anywhere."));
                if ui.add(egui::Button::new(t("Allow access")).min_size(egui::vec2(160.0, 44.0))).clicked() {
                    crate::storage::ask_for_all_files_access();
                }
            }
            if let Some(error) = &state.error {
                ui.colored_label(ui.visuals().error_fg_color, format!("{}: {error}", t("This folder can't be read")));
            } else if state.entries.is_empty() {
                ui.label(t("Nothing here this app can open."));
            }
            let list_height = (screen.height() * 0.55).max(200.0);
            let mut go_into = None;
            egui::ScrollArea::vertical().max_height(list_height).auto_shrink([false, false]).show(ui, |ui| {
                for (name, is_dir) in &state.entries {
                    let chosen = state.selected.contains(name);
                    let label = if *is_dir { format!("📁  {name}") } else { format!("📄  {name}") };
                    let row = ui.add_sized([ui.available_width(), 40.0], egui::Button::selectable(chosen, label));
                    if row.clicked() {
                        if *is_dir {
                            go_into = Some(name.clone());
                        } else {
                            match state.request.kind {
                                Kind::Files if chosen => state.selected.retain(|s| s != name),
                                Kind::Files => state.selected.push(name.clone()),
                                Kind::Save => state.name = name.clone(),
                                _ => state.selected = vec![name.clone()],
                            }
                        }
                    }
                }
            });
            if let Some(name) = go_into {
                state.folder = state.folder.join(name);
                state.selected.clear();
                refresh(state);
            }
            if state.request.kind == Kind::Save {
                ui.horizontal(|ui| {
                    ui.label(t("Name"));
                    ui.add(egui::TextEdit::singleline(&mut state.name).desired_width(f32::INFINITY));
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_sized([110.0, 44.0], egui::Button::new(t("Cancel"))).clicked() {
                    done = Some(Vec::new());
                }
                let (label, ready, paths) = match state.request.kind {
                    Kind::Folder => (t("Choose this folder"), true, vec![state.folder.clone()]),
                    Kind::Save => {
                        let name = with_extension(state.name.trim(), &state.request.extensions);
                        (t("Save"), !state.name.trim().is_empty(), vec![state.folder.join(name)])
                    }
                    _ => (t("Open"), !state.selected.is_empty(), state.selected.iter().map(|n| state.folder.join(n)).collect()),
                };
                if ui.add_enabled(ready, egui::Button::new(label).min_size(egui::vec2(140.0, 44.0))).clicked() {
                    done = Some(paths);
                }
            });
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                done = Some(Vec::new());
            }
        });
        if let Some(paths) = done
            && let Some(state) = open.take()
        {
            if !paths.is_empty() {
                *lock(&self.last) = Some(state.folder.clone());
            }
            let _ = state.answer.send(paths);
            ctx.request_repaint();
        }
    }
}

fn refresh(state: &mut Open) {
    state.granted = crate::storage::has_all_files_access();
    state.listed = std::time::Instant::now();
    let files_too = state.request.kind != Kind::Folder;
    match list(&state.folder, &state.request.extensions, files_too) {
        Ok(entries) => {
            state.entries = entries;
            state.error = None;
        }
        Err(e) => {
            state.entries.clear();
            state.error = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_admits_its_extensions_in_any_case_and_a_save_gets_one() {
        let pdf = vec!["pdf".to_owned()];
        assert!(admits("Scan.PDF", &pdf));
        assert!(!admits("photo.jpg", &pdf));
        assert!(admits("anything", &[]));
        assert_eq!(with_extension("report", &pdf), "report.pdf");
        assert_eq!(with_extension("report.pdf", &pdf), "report.pdf");
    }

    #[test]
    fn folders_come_first_and_hidden_entries_stay_out() {
        let dir = std::env::temp_dir().join(format!("chooser-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("b-folder")).ok();
        std::fs::write(dir.join("a.pdf"), b"x").ok();
        std::fs::write(dir.join(".hidden"), b"x").ok();
        std::fs::write(dir.join("c.txt"), b"x").ok();
        let entries = list(&dir, &["pdf".to_owned()], true).unwrap_or_default();
        assert_eq!(entries.first().map(|e| e.1), Some(true), "a folder first");
        assert!(entries.iter().any(|e| e.0 == "a.pdf"));
        assert!(!entries.iter().any(|e| e.0 == ".hidden" || e.0 == "c.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
