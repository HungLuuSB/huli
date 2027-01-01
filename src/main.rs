use eframe::egui;
use huli::{app::App, store, theme};

fn main() -> eframe::Result {
    let folder = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    if folder.as_ref().is_some_and(|f| f.as_os_str() == "--version") {
        println!("huli {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let folder = match folder.as_ref().map(std::fs::canonicalize) {
        Some(Ok(f)) if f.is_dir() => Some(f),
        Some(_) => {
            eprintln!("usage: huli [project folder | --version]");
            std::process::exit(2);
        }
        None => None,
    };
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
            let new = paths.is_new();
            let mut app = App::new(&cc.egui_ctx, paths, config, config_problem.or(theme_problem));
            // The settings name the font.
            theme::apply(&cc.egui_ctx);
            if new {
                app.set_up();
            }
            if let Some(f) = folder {
                app.open_folder(f);
            }
            Ok(Box::new(app))
        }),
    )
}
