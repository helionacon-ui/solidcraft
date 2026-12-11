//! The Android shell around any Craft app's `eframe::App`: the same app the desktop runs, fitted
//! to a phone or tablet (see [`crate::adaptive`]).
//!
//! * Layout: zoom and touch-sized targets for the screen, re-fitted when it turns or resizes.
//! * Touch: one finger is the mouse, two fingers scroll and pinch ([`crate::gestures`]), so the
//!   app's sliders and canvases work as they do with a mouse.
//! * Insets: the app is drawn inside the part the status and navigation bars leave free.
//! * Back: Android's Back (and the back gesture) is Escape, which closes what the desktop closes.
//! * Keyboard: the on-screen keyboard rises while a text field has focus, and the text it commits
//!   (ñ, á, emoji: characters no key event carries) is typed into the app ([`crate::activity`]).
//! * Open with: files another app hands over go to [`AndroidShell::on_open`].
//! * Files: while the app can't read the device's files, a bar offers the button that asks.

use crate::adaptive;

/// What the shell asks of Android (the activity) or, in tests, of a fake.
pub trait Platform {
    /// The window's content rect in pixels: what system bars leave.
    fn content_rect(&self) -> Option<[i32; 4]> {
        None
    }
    /// Shows (`true`) or hides the on-screen keyboard.
    fn soft_keyboard(&self, _show: bool) {}
}

pub struct AndroidShell<A> {
    pub app: A,
    /// The in-app file chooser the app's pickers ask, drawn over the app.
    pub chooser: Option<crate::chooser::Chooser>,
    platform: Box<dyn Platform>,
    layout: Option<adaptive::Layout>,
    keyboard_shown: bool,
    /// A text field had focus in the last frame drawn.
    text_focused: bool,
    gestures: crate::gestures::Gestures,
    /// Whether the device's files can be read, and when that was last asked.
    files: (bool, Option<std::time::Instant>),
    /// The permissions were asked for once, with the app on screen.
    asked: bool,
    /// Where files another app opens with this one go ("Open with"); dropped when unset.
    pub on_open: Option<Box<dyn FnMut(Vec<std::path::PathBuf>)>>,
    /// What the emulator test's request does: the app's own Open command where the app sets it,
    /// else the picker is opened directly.
    pub on_test: Option<Box<dyn FnMut(&mut A, &egui::Context)>>,
    /// A document whose saved copy couldn't be written back, and when that was heard.
    notice: Option<(String, std::time::Instant)>,
    /// How the app ended last time, when it crashed or hung: shown once, to copy or share.
    last_exit: Option<String>,
}

impl<A: eframe::App> AndroidShell<A> {
    pub fn new(app: A, platform: Box<dyn Platform>) -> Self {
        Self {
            app,
            chooser: None,
            platform,
            layout: None,
            keyboard_shown: false,
            text_focused: false,
            gestures: crate::gestures::Gestures::default(),
            files: (true, None),
            asked: false,
            on_open: None,
            on_test: None,
            notice: None,
            last_exit: None,
        }
    }

    fn fit(&mut self, ctx: &egui::Context) {
        let zoom = ctx.zoom_factor().max(0.1);
        let size = ctx.content_rect().size() * zoom;
        let layout = adaptive::layout(size.x, size.y);
        if self.layout != Some(layout) {
            log::info!("layout {:?} for {:.0}×{:.0} dp", layout.form, size.x, size.y);
            ctx.set_zoom_factor(layout.zoom);
            self.layout = Some(layout);
        }
        if ctx.global_style().spacing.interact_size.y < layout.touch_target {
            ctx.all_styles_mut(|style| adaptive::touch_style(style, &layout));
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        // Only for a text field (egui asks for text input then), not for any focused widget: a
        // tapped button has focus too, and the keyboard would rise over half the screen.
        let wants = self.text_focused;
        if wants != self.keyboard_shown {
            // The activity's own keyboard call (it also hears committed text); NativeActivity's
            // where that isn't there.
            if !crate::activity::show_keyboard(wants) {
                self.platform.soft_keyboard(wants);
            }
            self.keyboard_shown = wants;
        }
        if wants {
            // Committed text arrives without an input event to wake the frame loop.
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    /// Typed text and opened files from the activity, as this frame's input.
    fn activity_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        use crate::activity::FromActivity;
        let key =
            |key| [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
        let mut opened = Vec::new();
        for event in crate::activity::poll() {
            match event {
                FromActivity::Text(text) => raw.events.push(egui::Event::Text(text)),
                FromActivity::Backspace => raw.events.extend(key(egui::Key::Backspace)),
                FromActivity::Enter => raw.events.extend(key(egui::Key::Enter)),
                FromActivity::Open(path) => opened.push(path),
                FromActivity::TestPick => match &mut self.on_test {
                    Some(test) => test(&mut self.app, ctx),
                    None => test_pick(),
                },
                FromActivity::NotWrittenBack(name) => self.notice = Some((name, std::time::Instant::now())),
                FromActivity::LastExit(path) => self.last_exit = last_exit_report(&path),
            }
        }
        if !opened.is_empty() {
            match &mut self.on_open {
                Some(open) => open(opened),
                None => log::info!("no handler for files opened from another app: {opened:?}"),
            }
        }
    }

    /// A bar along the bottom while the device's files can't be read, with the button that asks.
    /// Not with `CraftActivity`: files then open and save through Android's own picker, which
    /// needs no permission; only photos and videos are asked for, once, so they are read in place.
    fn files_bar(&mut self, ctx: &egui::Context) {
        if crate::activity::present() {
            if !self.asked {
                self.asked = true;
                crate::storage::ask_for_media();
            }
            return;
        }
        let due = self.files.1.is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(3));
        if due {
            self.files = (crate::storage::has_all_files_access(), Some(std::time::Instant::now()));
        }
        if self.files.0 {
            return;
        }
        // Asked once the app is on screen: Android shows no permission dialog before that.
        if !self.asked {
            self.asked = true;
            crate::storage::ask_for_all_files_access();
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(3));
        egui::Area::new(egui::Id::unique("android-files-access"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -16.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let es = crate::storage::language() == "es";
                        ui.label(if es { "Esta app aún no puede abrir tus archivos." } else { "This app can't open your files yet." });
                        let label = if es { "Dar acceso" } else { "Allow access" };
                        if ui.add(egui::Button::new(label).min_size(egui::vec2(140.0, 44.0))).clicked() {
                            crate::storage::ask_for_all_files_access();
                            self.files.1 = None;
                        }
                    });
                });
            });
    }
}

impl<A> AndroidShell<A> {
    /// Says, for a while, that a saved document didn't reach where it was opened from.
    fn write_back_notice(&mut self, ctx: &egui::Context) {
        let Some((name, at)) = &self.notice else { return };
        if at.elapsed() > std::time::Duration::from_secs(12) {
            self.notice = None;
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        let es = crate::storage::language() == "es";
        let text = if es {
            format!("No se pudo guardar «{name}» en su ubicación original. Usa «Guardar como».")
        } else {
            format!("\"{name}\" couldn't be saved back where it was opened from. Use Save As.")
        };
        egui::Area::new(egui::Id::unique("android-write-back"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 48.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| ui.colored_label(ui.visuals().warn_fg_color, text));
            });
    }
}

/// Android's report of the last exit in `path`, with the last panic Rust wrote beside it.
fn last_exit_report(path: &std::path::Path) -> Option<String> {
    let mut text = std::fs::read_to_string(path).ok()?;
    if let Some(panic) = path.parent().and_then(|folder| crate::crash::last_report(folder, 32 * 1024)) {
        text = format!("{panic}\n----\n{text}");
    }
    log::error!("last exit: {text}");
    Some(text)
}

impl<A> AndroidShell<A> {
    /// The last crash or hang, shown once: what to send so it can be fixed.
    fn last_exit_window(&mut self, ctx: &egui::Context) {
        let Some(text) = &self.last_exit else { return };
        let es = crate::storage::language() == "es";
        let (title, intro, copy, share, close) = if es {
            (
                "SolidCraft se cerró la última vez",
                "Este informe dice dónde falló. Compártelo o cópialo y envíalo para que se pueda arreglar.",
                "Copiar",
                "Compartir",
                "Cerrar",
            )
        } else {
            (
                "SolidCraft closed unexpectedly last time",
                "This report says where it failed. Share or copy it and send it so it can be fixed.",
                "Copy",
                "Share",
                "Close",
            )
        };
        let mut keep = true;
        let size = ctx.content_rect().size();
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .fixed_size(egui::vec2((size.x - 32.0).min(640.0), (size.y * 0.6).max(160.0)))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label(intro);
                ui.horizontal(|ui| {
                    if ui.button(share).clicked() {
                        crate::activity::share_text(title, text);
                    }
                    if ui.button(copy).clicked() {
                        crate::activity::copy_text(text);
                    }
                    if ui.button(close).clicked() {
                        keep = false;
                    }
                });
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(text.as_str()).monospace().small()).wrap());
                });
            });
        if !keep {
            self.last_exit = None;
        }
    }
}

/// The emulator test's pick: the system picker is opened as the app's Open opens it, and what
/// comes back is logged with each file's size, which shows the app can read it.
fn test_pick() {
    match crate::system_picker::pick(crate::system_picker::Kind::Files, &[], None) {
        Err(why) => log::error!("TEST pick failed: {why}"),
        Ok(answer) => {
            log::info!("TEST pick: the system picker was asked to open");
            let _ = std::thread::Builder::new().name("test-pick".into()).spawn(move || {
                let paths = answer.recv().unwrap_or_default();
                log::info!("TEST picked {} file(s)", paths.len());
                for path in paths {
                    match std::fs::read(&path) {
                        Ok(bytes) => log::info!("TEST read {} bytes from {}", bytes.len(), path.display()),
                        Err(e) => log::error!("TEST can't read {}: {e}", path.display()),
                    }
                }
            });
        }
    }
}

/// Android's Back closes what Escape closes on the desktop.
pub fn back_is_escape(raw: &mut egui::RawInput) {
    for event in &mut raw.events {
        if let egui::Event::Key { key, .. } = event
            && *key == egui::Key::BrowserBack
        {
            *key = egui::Key::Escape;
        }
    }
}

impl<A: eframe::App> eframe::App for AndroidShell<A> {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.fit(ctx);
        self.app.logic(ctx, frame);
        self.keyboard(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        let ppp = ctx.pixels_per_point();
        let [left, top, right, bottom] =
            self.platform.content_rect().map(|r| adaptive::insets(r, [screen.width() * ppp, screen.height() * ppp], ppp)).unwrap_or([0.0; 4]);
        let inner = egui::Rect::from_min_max(screen.min + egui::vec2(left, top), screen.max - egui::vec2(right, bottom));
        ui.painter().rect_filled(screen, 0.0, ui.visuals().panel_fill);
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            ui.set_clip_rect(inner);
            self.app.ui(ui, frame);
        });
        self.text_focused = ctx.output(|o| o.ime.is_some());
        if let Some(chooser) = &self.chooser {
            chooser.show(&ctx);
        }
        self.files_bar(&ctx);
        self.write_back_notice(&ctx);
        self.last_exit_window(&ctx);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.gestures.translate(raw_input);
        back_is_escape(raw_input);
        self.activity_input(ctx, raw_input);
        self.app.raw_input_hook(ctx, raw_input);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.app.save(storage);
    }

    // SolidCraft draws with wgpu only (no glow feature), so on_exit takes no GL context.
    fn on_exit(&mut self) {
        self.app.on_exit();
    }

    fn auto_save_interval(&self) -> std::time::Duration {
        self.app.auto_save_interval()
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.app.clear_color(visuals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_closes_like_escape() {
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Key {
            key: egui::Key::BrowserBack,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        back_is_escape(&mut raw);
        assert!(matches!(raw.events[0], egui::Event::Key { key: egui::Key::Escape, .. }));
    }
}
