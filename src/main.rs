use eframe::egui;
use huli::{app::App, store, theme};

fn main() -> eframe::Result {
    let paths = store::Paths::from_env();
    let (config, config_problem) = store::load_config(&paths);
    let theme_problem = theme::init(std::fs::read_to_string(paths.theme()).ok().as_deref());
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_title("huli")
            .with_app_id("huli")
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "huli",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(App::new(&cc.egui_ctx, paths, config, config_problem.or(theme_problem))))
        }),
    )
}
