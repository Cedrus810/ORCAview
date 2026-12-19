use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui;
use orcaview_render::{BackgroundPreset, CameraUniform};

use crate::app::OrcaViewApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportResolution {
    Hd1080,
    Qhd1440,
    Uhd4K,
    SquarePub2048,
    Custom,
}

impl ExportResolution {
    pub const ALL: &'static [Self] = &[
        Self::Hd1080,
        Self::Qhd1440,
        Self::Uhd4K,
        Self::SquarePub2048,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hd1080 => "1080p (1920 × 1080)",
            Self::Qhd1440 => "2K QHD (2560 × 1440)",
            Self::Uhd4K => "4K UHD (3840 × 2160)",
            Self::SquarePub2048 => "论文方图 (2048 × 2048)",
            Self::Custom => "自定义分辨率",
        }
    }

    pub fn dimensions(self, custom_w: u32, custom_h: u32) -> (u32, u32) {
        match self {
            Self::Hd1080 => (1920, 1080),
            Self::Qhd1440 => (2560, 1440),
            Self::Uhd4K => (3840, 2160),
            Self::SquarePub2048 => (2048, 2048),
            Self::Custom => (custom_w.clamp(64, 8192), custom_h.clamp(64, 8192)),
        }
    }
}

/// GPU export job queued from UI and executed inside `egui_wgpu::CallbackTrait::prepare`.
pub struct PendingPngExport {
    pub width: u32,
    pub height: u32,
    pub camera: CameraUniform,
    pub clear_color: [f64; 4],
    pub output_path: PathBuf,
    pub result_slot: Arc<Mutex<Option<Result<String, String>>>>,
}

#[derive(Debug, Clone)]
pub struct RenderExportSettings {
    pub viewport_bg: BackgroundPreset,
    pub export_bg: BackgroundPreset,
    pub resolution: ExportResolution,
    pub custom_width: u32,
    pub custom_height: u32,
    pub output_path: String,
    pub hide_selection_in_export: bool,
}

impl Default for RenderExportSettings {
    fn default() -> Self {
        Self {
            viewport_bg: BackgroundPreset::DarkWorkbench,
            export_bg: BackgroundPreset::Transparent,
            resolution: ExportResolution::Qhd1440,
            custom_width: 2400,
            custom_height: 1800,
            output_path: "./exports/molecule.png".into(),
            hide_selection_in_export: true,
        }
    }
}

impl OrcaViewApp {
    pub fn draw_render_export_panel(&mut self, ctx: &egui::Context) {
        if !self.show_render_export {
            return;
        }

        let mut open = self.show_render_export;
        egui::Window::new("渲染器与图片导出")
            .open(&mut open)
            .resizable(true)
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("实时画布背景").strong());
                ui.horizontal_wrapped(|ui| {
                    for bg in [
                        BackgroundPreset::DarkWorkbench,
                        BackgroundPreset::PublicationWhite,
                        BackgroundPreset::LightGray,
                    ] {
                        ui.selectable_value(
                            &mut self.render_export.viewport_bg,
                            bg,
                            bg.label(),
                        );
                    }
                });

                ui.separator();
                ui.label(egui::RichText::new("高分辨率离屏 PNG 导出（4x MSAA）").strong());

                ui.horizontal(|ui| {
                    ui.label("分辨率");
                    egui::ComboBox::from_id_salt("export_res_combo")
                        .selected_text(self.render_export.resolution.label())
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            for &res in ExportResolution::ALL {
                                ui.selectable_value(
                                    &mut self.render_export.resolution,
                                    res,
                                    res.label(),
                                );
                            }
                        });
                });

                if self.render_export.resolution == ExportResolution::Custom {
                    ui.horizontal(|ui| {
                        ui.label("宽");
                        ui.add(
                            egui::DragValue::new(&mut self.render_export.custom_width)
                                .range(256..=8192),
                        );
                        ui.label("高");
                        ui.add(
                            egui::DragValue::new(&mut self.render_export.custom_height)
                                .range(256..=8192),
                        );
                    });
                }

                ui.horizontal(|ui| {
                    ui.label("导出背景");
                    egui::ComboBox::from_id_salt("export_bg_combo")
                        .selected_text(self.render_export.export_bg.label())
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            for &bg in BackgroundPreset::ALL {
                                ui.selectable_value(
                                    &mut self.render_export.export_bg,
                                    bg,
                                    bg.label(),
                                );
                            }
                        });
                });

                ui.horizontal(|ui| {
                    ui.label("保存路径");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.render_export.output_path)
                            .desired_width(220.0)
                            .hint_text("./exports/molecule.png"),
                    );
                });

                let (w, h) = self.render_export.resolution.dimensions(
                    self.render_export.custom_width,
                    self.render_export.custom_height,
                );
                ui.small(format!(
                    "将使用 GPU 解析球面着色 + 4x MSAA 离屏渲染 {w} × {h} 无损 32-bit RGBA PNG。"
                ));

                ui.add_space(6.0);
                if ui.button("📷 立即渲染并导出 PNG").clicked() {
                    let path = PathBuf::from(self.render_export.output_path.trim());
                    let aspect = (w as f32) / (h as f32).max(1.0);
                    let camera = CameraUniform::from_camera(&self.camera, aspect);
                    self.pending_png_export = Some(PendingPngExport {
                        width: w,
                        height: h,
                        camera,
                        clear_color: self.render_export.export_bg.clear_color(),
                        output_path: path,
                        result_slot: Arc::clone(&self.export_result_slot),
                    });
                    self.status_hint = format!("正在离屏渲染 {w}×{h} PNG...");
                    ctx.request_repaint();
                }
            });

        self.show_render_export = open;
    }
}
