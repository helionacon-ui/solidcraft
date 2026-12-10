//! The Android shell around any Craft app's `eframe::App`: the same app the desktop runs, fitted
//! to a phone or tablet (see [`crate::adaptive`]).
//!
//! * Layout: zoom and touch-sized targets for the screen, re-fitted when it turns or resizes.
//! * Insets: the app is drawn inside the part the status and navigation bars leave free.
//! * Back: Android's Back (and the back gesture) is Escape, which closes what the desktop closes.
//! * Keyboard: the on-screen keyboard rises while a text field has focus.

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
}

impl<A: eframe::App> AndroidShell<A> {
    pub fn new(app: A, platform: Box<dyn Platform>) -> Self {
        Self { app, chooser: None, platform, layout: None, keyboard_shown: false }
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
        let wants = ctx.egui_wants_keyboard_input();
        if wants != self.keyboard_shown {
            self.platform.soft_keyboard(wants);
            self.keyboard_shown = wants;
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
        let [left, top, right, bottom] = self
            .platform
            .content_rect()
            .map(|r| adaptive::insets(r, [screen.width() * ppp, screen.height() * ppp], ppp))
            .unwrap_or([0.0; 4]);
        let inner = egui::Rect::from_min_max(screen.min + egui::vec2(left, top), screen.max - egui::vec2(right, bottom));
        ui.painter().rect_filled(screen, 0.0, ui.visuals().panel_fill);
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            ui.set_clip_rect(inner);
            self.app.ui(ui, frame);
        });
        if let Some(chooser) = &self.chooser {
            chooser.show(&ctx);
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        back_is_escape(raw_input);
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
