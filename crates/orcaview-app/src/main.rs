mod app;
mod builder_ui;
mod compound_ui;
mod file_io;
mod file_picker;
mod geometry_ui;
mod input;
mod job_setup;
mod orbital_ui;
mod protein_ui;
mod qmmm_job_ui;
mod render_export;
mod results;
mod selection_ui;
mod settings;
mod surface_ui;
mod worker_ui;

use app::{GpuDiagnosticsInfo, OrcaViewApp};
use orcaview_render::SceneGpuResources;

fn install_cjk_fallback_font(ctx: &eframe::egui::Context) {
    let candidates = [
        "/mnt/c/Windows/Fonts/msyh.ttc",
        "/mnt/c/Windows/Fonts/simhei.ttf",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = eframe::egui::FontDefinitions::default();
            fonts.font_data.insert(
                "cjk_fallback".to_owned(),
                eframe::egui::FontData::from_owned(bytes).into(),
            );
            fonts
                .families
                .entry(eframe::egui::FontFamily::Proportional)
                .or_default()
                .push("cjk_fallback".to_owned());
            fonts
                .families
                .entry(eframe::egui::FontFamily::Monospace)
                .or_default()
                .push("cjk_fallback".to_owned());
            ctx.set_fonts(fonts);
            log::info!("Loaded CJK fallback font: {path}");
            return;
        }
    }
}

fn main() -> eframe::Result<()> {
    env_logger::init();
    let initial_path = std::env::args().nth(1);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("ORCAview")
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };

    eframe::run_native(
        "ORCAview",
        options,
        Box::new(move |cc| {
            install_cjk_fallback_font(&cc.egui_ctx);
            let mut gpu_info = GpuDiagnosticsInfo::default();
            if let Some(render_state) = &cc.wgpu_render_state {
                let info = render_state.adapter.get_info();
                gpu_info = GpuDiagnosticsInfo {
                    adapter_name: info.name.clone(),
                    backend: format!("{:?}", info.backend),
                    device_type: format!("{:?}", info.device_type),
                    driver: info.driver.clone(),
                };
                log::info!(
                    "ORCAview GPU: {} ({:?}, backend: {:?})",
                    info.name,
                    info.device_type,
                    info.backend
                );
                let gpu = SceneGpuResources::new(&render_state.device, render_state.target_format);
                render_state
                    .renderer
                    .write()
                    .callback_resources
                    .insert(gpu);
            }
            // Same route as File > Open, so projects and .inp files work here as well.
            let mut app = OrcaViewApp::new(None);
            if let Some(path) = initial_path {
                app.open_path_in_place(&path, Vec::new());
            }
            app.gpu_info = gpu_info;
            Ok(Box::new(app))
        }),
    )
}
