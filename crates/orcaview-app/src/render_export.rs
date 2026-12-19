use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui;
use orcaview_core::Selection;
use orcaview_render::{
    build_cartoon_mesh, build_styled_scene, raytrace_to_png, BackgroundPreset, CameraUniform,
    RaytraceConfig, RaytraceScene,
};

use crate::app::OrcaViewApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportEngine {
    FastGpuMsaa,
    PublicationRaytrace,
}

impl ExportEngine {
    pub fn label(self) -> &'static str {
        match self {
            Self::FastGpuMsaa => "快速 GPU (4x MSAA)",
            Self::PublicationRaytrace => "出版级光线追踪 (BVH + 阴影 + AO + 描边)",
        }
    }
}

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
    pub engine: ExportEngine,
    pub viewport_bg: BackgroundPreset,
    pub export_bg: BackgroundPreset,
    pub resolution: ExportResolution,
    pub custom_width: u32,
    pub custom_height: u32,
    pub output_path: String,
    pub hide_selection_in_export: bool,
    // Publication Raytracer knobs (PyMOL `ray` / Patinae style)
    pub rt_ssaa_grid: u32,
    pub rt_shadows: bool,
    pub rt_shadow_strength: f32,
    pub rt_ao_samples: u32,
    pub rt_ao_strength: f32,
    pub rt_outline_strength: f32,
}

impl Default for RenderExportSettings {
    fn default() -> Self {
        Self {
            engine: ExportEngine::PublicationRaytrace,
            viewport_bg: BackgroundPreset::DarkWorkbench,
            export_bg: BackgroundPreset::Transparent,
            resolution: ExportResolution::Qhd1440,
            custom_width: 2400,
            custom_height: 1800,
            output_path: "./exports/molecule.png".into(),
            hide_selection_in_export: true,
            rt_ssaa_grid: 2,
            rt_shadows: true,
            rt_shadow_strength: 0.65,
            rt_ao_samples: 12,
            rt_ao_strength: 0.60,
            rt_outline_strength: 0.55,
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
            .default_width(390.0)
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
                ui.label(egui::RichText::new("导出渲染引擎").strong());
                ui.radio_value(
                    &mut self.render_export.engine,
                    ExportEngine::FastGpuMsaa,
                    ExportEngine::FastGpuMsaa.label(),
                );
                ui.radio_value(
                    &mut self.render_export.engine,
                    ExportEngine::PublicationRaytrace,
                    ExportEngine::PublicationRaytrace.label(),
                );

                if self.render_export.engine == ExportEngine::PublicationRaytrace {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("超采样抗锯齿");
                            for (g, lbl) in [(1, "1×"), (2, "2×2"), (3, "3×3"), (4, "4×4")] {
                                ui.selectable_value(&mut self.render_export.rt_ssaa_grid, g, lbl);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.render_export.rt_shadows, "光线阴影");
                            if self.render_export.rt_shadows {
                                ui.add(
                                    egui::Slider::new(
                                        &mut self.render_export.rt_shadow_strength,
                                        0.1..=0.95,
                                    )
                                    .step_by(0.05),
                                );
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("环境光遮蔽 (AO 采样)");
                            for (n, lbl) in [(0, "关"), (8, "8"), (12, "12"), (24, "24")] {
                                ui.selectable_value(&mut self.render_export.rt_ao_samples, n, lbl);
                            }
                        });
                        if self.render_export.rt_ao_samples > 0 {
                            ui.horizontal(|ui| {
                                ui.label("AO 强度");
                                ui.add(
                                    egui::Slider::new(
                                        &mut self.render_export.rt_ao_strength,
                                        0.1..=0.95,
                                    )
                                    .step_by(0.05),
                                );
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label("出版轮廓描边");
                            ui.add(
                                egui::Slider::new(
                                    &mut self.render_export.rt_outline_strength,
                                    0.0..=1.0,
                                )
                                .step_by(0.05),
                            );
                        });
                        ui.checkbox(
                            &mut self.render_export.hide_selection_in_export,
                            "导出时隐藏原子选中高亮（推荐用于论文配图）",
                        );
                    });
                }

                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("分辨率");
                    egui::ComboBox::from_id_salt("export_res_combo")
                        .selected_text(self.render_export.resolution.label())
                        .width(210.0)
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
                        .width(210.0)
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
                            .desired_width(230.0)
                            .hint_text("./exports/molecule.png"),
                    );
                });

                let (w, h) = self.render_export.resolution.dimensions(
                    self.render_export.custom_width,
                    self.render_export.custom_height,
                );

                ui.add_space(6.0);
                if ui.button("📷 立即渲染并导出 PNG").clicked() {
                    let path = PathBuf::from(self.render_export.output_path.trim());
                    match self.render_export.engine {
                        ExportEngine::FastGpuMsaa => {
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
                            self.status_hint = format!("正在 GPU 离屏渲染 {w}×{h} PNG...");
                            ctx.request_repaint();
                        }
                        ExportEngine::PublicationRaytrace => {
                            let empty_sel = Selection::default();
                            let sel_ref = if self.render_export.hide_selection_in_export {
                                &empty_sel
                            } else {
                                &self.selection
                            };
                            let (atoms, bonds) = build_styled_scene(
                                &self.structure,
                                sel_ref,
                                &self.qmmm,
                                None,
                                None,
                                &self.display,
                            );
                            let ribbon = build_cartoon_mesh(&self.structure, &self.display);
                            let isosurface = match &self.surface_state {
                                Some(surf) if surf.visible => {
                                    (surf.cached_verts.clone(), surf.cached_indices.clone())
                                }
                                _ => (Vec::new(), Vec::new()),
                            };
                            let scene = RaytraceScene {
                                atoms,
                                bonds,
                                ribbon,
                                isosurface,
                            };
                            let camera = self.camera.clone();
                            let cfg = RaytraceConfig {
                                width: w,
                                height: h,
                                clear_color: self.render_export.export_bg.clear_color(),
                                ssaa_grid: self.render_export.rt_ssaa_grid,
                                enable_shadows: self.render_export.rt_shadows,
                                shadow_strength: self.render_export.rt_shadow_strength,
                                ao_samples: self.render_export.rt_ao_samples,
                                ao_radius: 4.5,
                                ao_strength: self.render_export.rt_ao_strength,
                                outline_strength: self.render_export.rt_outline_strength,
                            };
                            let slot = Arc::clone(&self.export_result_slot);
                            let repaint_ctx = ctx.clone();

                            self.status_hint = format!(
                                "后台光线追踪渲染中 ({w}×{h}, {}×{} SSAA, {} AO)...",
                                cfg.ssaa_grid, cfg.ssaa_grid, cfg.ao_samples
                            );
                            std::thread::spawn(move || {
                                let t0 = Instant::now();
                                let res = raytrace_to_png(&scene, &camera, &cfg, &path).map(|()| {
                                    format!(
                                        "光追 PNG 导出完成 ({w}×{h}, {:.2}s): {}",
                                        t0.elapsed().as_secs_f32(),
                                        path.display()
                                    )
                                });
                                if let Ok(mut guard) = slot.lock() {
                                    *guard = Some(res);
                                }
                                repaint_ctx.request_repaint();
                            });
                        }
                    }
                }
            });

        self.show_render_export = open;
    }
}
