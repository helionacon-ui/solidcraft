//! SolidCraft for Android phones and tablets (Galaxy A54, Galaxy Tab S9 FE and others, Android 8+).
//!
//! The desktop app itself, [`SolveApp`] with sketching, features, assemblies, drawings and
//! rendering, in a NativeActivity drawn with wgpu (Vulkan on both target devices, OpenGL ES
//! where a device has no Vulkan). What differs on Android:
//!
//! * Files: every Open, Save and Folder pick goes through an in-app chooser ([`chooser`]) over
//!   the device's shared storage; the first start asks once for "All files access".
//! * Clipboard: text pastes through egui's own clipboard; pictures and files from other apps
//!   don't reach the agent chat yet (no system clipboard without Java).
//! * The S Pen on the Tab S9 FE arrives as touch and pen pointer events, which SolidCraft's
//!   pointer handling already reads for pens.
//! * The layout adapts to the phone or tablet ([`adaptive`]), and [`shell`] maps Back, the
//!   on-screen keyboard and the system bars.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod activity;
pub mod adaptive;
pub mod chooser;
pub mod crash;
pub mod gestures;
pub mod jvm;
pub mod shell;
pub mod storage;
pub mod system_picker;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::task::{Context, Poll};

use solidcraft_engine::Session;
use solidcraft_ui_egui::{FilePickerFuture, FilesPickerFuture, OpenFilter};
use solidcraft_ui_egui::{Services, SolveApp};

/// The 3D view's depth buffer, as the desktop's (`apps/solidcraft`), without a stencil: eframe's
/// Android surface is set up like the web's.
const DEPTH_BITS: u8 = 24;

/// The answer to one chooser request, as the future SolidCraft's pickers return. The app polls
/// it each frame; the chooser asks for a repaint when it answers.
struct Answer(Receiver<Vec<PathBuf>>);

impl Future for Answer {
    type Output = Vec<String>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Vec<String>> {
        match self.0.try_recv() {
            Ok(paths) => Poll::Ready(paths.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()),
            Err(TryRecvError::Disconnected) => Poll::Ready(Vec::new()),
            Err(TryRecvError::Empty) => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }
}

fn ask(chooser: &chooser::Chooser, kind: chooser::Kind, title: &str, extensions: Vec<String>, file_name: Option<String>) -> Answer {
    let mut request = chooser::Request::new(kind);
    if !title.is_empty() {
        request.title = Some(title.to_owned());
    }
    request.extensions = extensions;
    request.file_name = file_name;
    let (tx, rx) = std::sync::mpsc::channel();
    chooser.ask(request, tx);
    Answer(rx)
}

fn one(answer: Answer) -> FilePickerFuture {
    Box::pin(async move { answer.await.into_iter().next() })
}

fn many(answer: Answer) -> FilesPickerFuture {
    Box::pin(answer)
}

fn lower(extensions: &[&str]) -> Vec<String> {
    extensions.iter().map(|e| e.trim_start_matches('.').to_ascii_lowercase()).collect()
}

fn of_filters(filters: &[OpenFilter]) -> Vec<String> {
    filters.iter().flat_map(|f| f.extensions.iter().map(|e| e.trim_start_matches('.').to_ascii_lowercase())).collect()
}

/// The pickers the desktop's `services` gives with rfd, answered by the in-app chooser.
fn services(chooser: &chooser::Chooser) -> Services {
    let c = chooser.clone();
    let pick_file = move |title: &str, exts: &[&str]| one(ask(&c, chooser::Kind::File, title, lower(exts), None));
    let c = chooser.clone();
    let pick_files = move |title: &str, exts: &[&str]| many(ask(&c, chooser::Kind::Files, title, lower(exts), None));
    let c = chooser.clone();
    let pick_files_or_folders = move || many(ask(&c, chooser::Kind::Files, "", Vec::new(), None));
    let c = chooser.clone();
    let pick_folder = move |title: &str| one(ask(&c, chooser::Kind::Folder, title, Vec::new(), None));
    let c = chooser.clone();
    let pick_folders = move || many(ask(&c, chooser::Kind::Folder, "", Vec::new(), None));
    let c = chooser.clone();
    let pick_open = move |filters: &[OpenFilter]| one(ask(&c, chooser::Kind::File, "", of_filters(filters), None));
    let c = chooser.clone();
    let pick_open_many = move |filters: &[OpenFilter]| many(ask(&c, chooser::Kind::Files, "", of_filters(filters), None));
    let c = chooser.clone();
    let pick_save = move |name: &str, exts: &[&str]| one(ask(&c, chooser::Kind::Save, "", lower(exts), Some(name.to_owned())));
    Services {
        pick_file: Some(Box::new(pick_file)),
        pick_files: Some(Box::new(pick_files)),
        pick_files_or_folders: Some(Box::new(pick_files_or_folders)),
        pick_folder: Some(Box::new(pick_folder)),
        pick_folders: Some(Box::new(pick_folders)),
        pick_open: Some(Box::new(pick_open)),
        pick_open_many: Some(Box::new(pick_open_many)),
        pick_save: Some(Box::new(pick_save)),
        window_system: Some("android"),
        ..Default::default()
    }
}

/// The 3D view on the window's device, set up as the web build sets it up: the scene drawn
/// offscreen with its own depth buffer and anti-aliasing, then copied into egui's pass.
fn install_viewport(app: &mut SolveApp, rs: &eframe::egui_wgpu::RenderState) {
    solidcraft_ui_egui::gpu::watch_window(rs, 1);
    let info = rs.adapter.get_info();
    app.services.graphics_backend = match info.backend {
        eframe::wgpu::Backend::Vulkan => Some("vulkan"),
        eframe::wgpu::Backend::Gl => Some("gl"),
        _ => None,
    };
    let depth = eframe::egui_wgpu::depth_format_from_bits(DEPTH_BITS, 0);
    let supported = solidcraft_ui_egui::gpu::supported_msaa_samples(&rs.adapter, &rs.device, rs.target_format, depth);
    let requested = solidcraft_ui_egui::gpu::scene_samples(info.backend, app.preferences.msaa, &supported);
    let drawn = app.set_wgpu_split(rs, DEPTH_BITS, 0, requested);
    app.msaa_supported = solidcraft_ui_egui::gpu::scene_sample_choices(info.backend, supported);
    solidcraft_ui_egui::gpu::install_picture_renderer(rs);
    log::info!("SolidCraft graphics: {:?} on {}, MSAA {drawn}x", info.backend, info.name);
}

/// SolidCraft with what quitting does on the desktop, done also whenever Android may stop the app.
pub struct SolidCraft {
    pub app: SolveApp,
}

impl SolidCraft {
    pub fn create(cc: &eframe::CreationContext<'_>, chooser: &chooser::Chooser) -> Result<Self, String> {
        solidcraft_ui_egui::install_logic_input_guard(&cc.egui_ctx);
        solidcraft_ui_egui::fonts::setup_bundled_fonts(&cc.egui_ctx);
        solidcraft_ui_egui::fonts::load_system_fonts_in_background(&cc.egui_ctx);
        solidcraft_ui_egui::fonts::add_system_font_fallback(&cc.egui_ctx);
        let mut app = SolveApp::new(Session::default(), services(chooser));
        let stored = cc.storage.and_then(|s| solidcraft_ui_egui::prefs::stored(|k| s.get_string(k)));
        match stored {
            Some(prefs) => app.load_prefs(&prefs),
            None => solidcraft_ui_egui::prefs::apply_new_design(&mut app),
        }
        if let Some(rs) = &cc.wgpu_render_state {
            install_viewport(&mut app, rs);
        } else {
            log::warn!("SolidCraft: no wgpu device; the 3D view can't draw");
        }
        if app.preferences.home_on_launch(false, false, false) {
            let rev = app.session.revision;
            app.home.show(rev);
        }
        Ok(Self { app })
    }
}

impl eframe::App for SolidCraft {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.app.logic(ctx);
    }
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(raw);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui);
        self.app.retain_view_pictures(frame.wgpu_render_state());
    }
    /// Android stops a backgrounded app without warning: eframe calls this when it is paused and
    /// every half minute, so settings are kept then too.
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        match self.app.try_prefs() {
            Ok(prefs) => storage.set_string(solidcraft_ui_egui::prefs::STORAGE_KEY, prefs),
            Err(reason) => log::warn!("Settings were not written: {reason}"),
        }
    }
    fn auto_save_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(30)
    }
    /// As the desktop closes: a save still being written ends, recovery keeps what is unsaved,
    /// renders and pictures stop before the GPU goes.
    fn on_exit(&mut self) {
        solidcraft_ui_egui::save_job::tick(&mut self.app, true);
        for design in solidcraft_ui_egui::recovery_ui::close(&mut self.app) {
            log::error!("recovery: unsaved changes not kept: {design}");
        }
        solidcraft_ui_egui::render_workspace::close(&mut self.app);
        if !solidcraft_engine::capture::close(std::time::Duration::from_secs(5)) {
            log::warn!("a picture was still being drawn as the app closed");
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use winit::platform::android::activity::AndroidApp;

    struct Activity(AndroidApp);

    impl super::shell::Platform for Activity {
        fn content_rect(&self) -> Option<[i32; 4]> {
            let r = self.0.content_rect();
            Some([r.left, r.top, r.right, r.bottom])
        }
        fn soft_keyboard(&self, show: bool) {
            if show { self.0.show_soft_input(true) } else { self.0.hide_soft_input(true) }
        }
    }

    /// The entry point NativeActivity calls (`android.app.lib_name` in the manifest).
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    fn android_main(app: AndroidApp) {
        // The activity itself (ndk_context only has the application): every Java call needs it.
        crate::jvm::set(app.vm_as_ptr(), app.activity_as_ptr());
        android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("SolidCraft"));
        // A crash leaves a line in the log and in Android/data/<app id>/files/crash.txt.
        crate::crash::install(app.external_data_path());
        set_folders(app.internal_data_path().as_deref());
        let mut options = eframe::NativeOptions {
            android_app: Some(app.clone()),
            renderer: eframe::Renderer::Wgpu,
            // The scene has its own depth buffer (`install_viewport`); egui's pass needs none.
            depth_buffer: 0,
            persistence_path: app.internal_data_path().map(|d| d.join("solidcraft.ron")),
            ..Default::default()
        };
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup {
            // Vulkan first (both target devices), OpenGL ES where a device has none.
            create.instance_descriptor.backends = eframe::wgpu::Backends::VULKAN | eframe::wgpu::Backends::GL;
            let base = create.device_descriptor.clone();
            create.device_descriptor = std::sync::Arc::new(move |adapter| {
                let mut d = solidcraft_viewport_gpu::window_device_request(adapter, base(adapter));
                d.required_features |= adapter.features() & eframe::wgpu::Features::INDIRECT_FIRST_INSTANCE;
                d
            });
        }
        let result = eframe::run_native(
            "SolidCraft",
            options,
            Box::new(move |cc| {
                let chooser = crate::chooser::Chooser::default();
                let solid = super::SolidCraft::create(cc, &chooser)?;
                let mut shell = super::shell::AndroidShell::new(solid, Box::new(Activity(app)));
                shell.chooser = Some(chooser);
                Ok(Box::new(shell))
            }),
        );
        if let Err(e) = result {
            log::error!("SolidCraft stopped: {e}");
        }
        // Android may start the activity again in this same process, and winit's event loop can
        // be made only once: leave, so the next start is a fresh process. Settings and
        // documents were saved by on_exit above.
        std::process::exit(0);
    }

    /// Android sets neither HOME nor the XDG folders the settings, plugins and caches are found
    /// from: HOME is the shared storage, the XDG folders the app's private storage.
    fn set_folders(private: Option<&std::path::Path>) {
        // HOME too is private: recovery, autosave and whatever else the app keeps under it must be
        // writable with no permission. Files are reached through Android's picker, not by path.
        let mut vars = Vec::new();
        if let Some(private) = private {
            vars.extend([("HOME", private.to_path_buf()),
                ("XDG_DATA_HOME", private.join("data")), ("XDG_CONFIG_HOME", private.join("config")), ("XDG_CACHE_HOME", private.join("cache"))]);
        }
        for (key, path) in vars {
            let _ = std::fs::create_dir_all(&path);
            #[allow(unsafe_code)]
            // SAFETY: android_main runs this before eframe or SolidCraft start any thread.
            unsafe {
                std::env::set_var(key, path);
            }
        }
    }
}
