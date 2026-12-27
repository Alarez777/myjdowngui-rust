mod app;
mod format;
mod i18n;
mod scroll;
mod settings;
mod table;
mod theme;

/// Reverse-DNS application ID shared by the window (Wayland app_id / X11
/// WM_CLASS) and the installed .desktop file so the dock can match them.
const APP_ID: &str = "io.github.alarez.myjdownguirust";

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([980.0, 620.0])
            .with_app_id(APP_ID),
        ..Default::default()
    };
    eframe::run_native("myjdowngui-rust", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
