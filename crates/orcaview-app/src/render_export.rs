use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui;
use orcaview_core::{Selection, TrackballCamera};
use orcaview_render::{
    build_cartoon_mesh, build_export_overlays, build_styled_scene, raytrace_to_png,
    BackgroundPreset, CameraUniform, ExportOverlay, RaytraceConfig, RaytraceScene,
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
    pub raw_camera: TrackballCamera,
    pub clear_color: [f64; 4],
    pub overlays: Vec<ExportOverlay>,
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
    pub include_measurement_overlays: bool,
    // Publication Raytracer knobs (PyMOL `ray` / Patinae style)
    pub rt_ssaa_grid: u32,
    pub rt_shadows: bool,
    pub rt_shadow_strength: f32,
    pub rt_ao_samples: u32,
    pub rt_ao_strength: f32,
    pub rt_outline_strength: f32,
    pub rt_light_azimuth: f32,
    pub rt_light_elevation: f32,
    pub rt_specular_strength: f32,
    pub rt_shininess: f32,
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
            include_measurement_overlays: true,
            rt_ssaa_grid: 2,
            rt_shadows: true,
            rt_shadow_strength: 0.65,
            rt_ao_samples: 12,
            rt_ao_strength: 0.60,
            rt_outline_strength: 0.55,
            rt_light_azimuth: 28.0,
            rt_light_elevation: 36.0,
            rt_specular_strength: 0.36,
            rt_shininess: 48.0,
        }
    }
}

impl OrcaViewApp {
    pub fn draw_render_export_panel(&mut self, ctx: &egui::Context) {
        if !self.show_render_export {
            return;
        }

        let mut open = self.show_render_export;
        egui::Window::new("渲染器与论文出图")
            .open(&mut open)
            .resizable(true)
            .default_width(410.0)
            .show(ctx, |ui| {
                // One-click publication presets
                ui.label(egui::RichText::new("一键论文出图预设").strong());
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("JACS 白底出版").clicked() {
                        self.render_export.engine = ExportEngine::PublicationRaytrace;
                        self.render_export.export_bg = BackgroundPreset::PublicationWhite;
                        self.render_export.resolution = ExportResolution::Qhd1440;
                        self.render_export.rt_ssaa_grid = 2;
                        self.render_export.rt_shadows = true;
                        self.render_export.rt_shadow_strength = 0.55;
                        self.render_export.rt_ao_samples = 12;
                        self.render_export.rt_ao_strength = 0.55;
                        self.render_export.rt_outline_strength = 0.60;
                        self.render_export.rt_specular_strength = 0.28;
                        self.render_export.rt_shininess = 42.0;
                    }
                    if ui.small_button("Nature 透明底高清").clicked() {
                        self.render_export.engine = ExportEngine::PublicationRaytrace;
                        self.render_export.export_bg = BackgroundPreset::Transparent;
                        self.render_export.resolution = ExportResolution::Uhd4K;
                        self.render_export.rt_ssaa_grid = 2;
                        self.render_export.rt_shadows = true;
                        self.render_export.rt_shadow_strength = 0.60;
                        self.render_export.rt_ao_samples = 12;
                        self.render_export.rt_ao_strength = 0.65;
                        self.render_export.rt_outline_strength = 0.35;
                        self.render_export.rt_specular_strength = 0.42;
                        self.render_export.rt_shininess = 64.0;
                    }
                    if ui.small_button("哑光极简 (Matte)").clicked() {
                        self.render_export.engine = ExportEngine::PublicationRaytrace;
                        self.render_export.rt_specular_strength = 0.06;
                        self.render_export.rt_shininess = 18.0;
                        self.render_export.rt_ao_samples = 24;
                        self.render_export.rt_ao_strength = 0.72;
                        self.render_export.rt_outline_strength = 0.65;
                    }
                    if ui.small_button("高光烤漆 (Glossy)").clicked() {
                        self.render_export.engine = ExportEngine::PublicationRaytrace;
                        self.render_export.rt_specular_strength = 0.68;
                        self.render_export.rt_shininess = 96.0;
                        self.render_export.rt_outline_strength = 0.25;
                    }
                });

                ui.separator();
                ui.label(egui::RichText::new("实时画布与几何比例").strong());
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
                ui.horizontal(|ui| {
                    ui.label("原子半径");
                    if ui
                        .add(egui::Slider::new(&mut self.display.atom_scale, 0.5..=1.8).step_by(0.05))
                        .changed()
                    {
                        self.instances_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("键粗细");
                    if ui
                        .add(egui::Slider::new(&mut self.display.bond_scale, 0.5..=1.8).step_by(0.05))
                        .changed()
                    {
                        self.instances_dirty = true;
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
                            ui.label("超采样");
                            for (g, lbl) in [(1, "1×"), (2, "2×2"), (3, "3×3"), (4, "4×4")] {
                                ui.selectable_value(&mut self.render_export.rt_ssaa_grid, g, lbl);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.render_export.rt_shadows, "阴影");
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
                            ui.label("AO 采样");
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
                            ui.label("轮廓描边");
                            ui.add(
                                egui::Slider::new(
                                    &mut self.render_export.rt_outline_strength,
                                    0.0..=1.0,
                                )
                                .step_by(0.05),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("光源方位");
                            ui.add(
                                egui::Slider::new(
                                    &mut self.render_export.rt_light_azimuth,
                                    -90.0..=90.0,
                                )
                                .suffix("°"),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("光源仰角");
                            ui.add(
                                egui::Slider::new(
                                    &mut self.render_export.rt_light_elevation,
                                    -60.0..=80.0,
                                )
                                .suffix("°"),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("高光强度");
                            ui.add(
                                egui::Slider::new(
                                    &mut self.render_export.rt_specular_strength,
                                    0.0..=0.9,
                                )
                                .step_by(0.05),
                            );
                        });
                    });
                }

                ui.separator();
                ui.checkbox(
                    &mut self.render_export.hide_selection_in_export,
                    "导出时隐藏原子选中高亮",
                );
                ui.checkbox(
                    &mut self.render_export.include_measurement_overlays,
                    format!(
                        "随图导出测量标注 ({} 条固定标注)",
                        self.geometry_inspector.pinned.len()
                    ),
                );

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
                    let overlays = if self.render_export.include_measurement_overlays {
                        build_export_overlays(&self.structure, &self.geometry_inspector.pinned)
                    } else {
                        Vec::new()
                    };

                    match self.render_export.engine {
                        ExportEngine::FastGpuMsaa => {
                            let aspect = (w as f32) / (h as f32).max(1.0);
                            let camera = CameraUniform::from_camera(&self.camera, aspect);
                            self.pending_png_export = Some(PendingPngExport {
                                width: w,
                                height: h,
                                camera,
                                raw_camera: self.camera.clone(),
                                clear_color: self.render_export.export_bg.clear_color(),
                                overlays,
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
                                light_azimuth_deg: self.render_export.rt_light_azimuth,
                                light_elevation_deg: self.render_export.rt_light_elevation,
                                specular_strength: self.render_export.rt_specular_strength,
                                shininess: self.render_export.rt_shininess,
                            };
                            let slot = Arc::clone(&self.export_result_slot);
                            let repaint_ctx = ctx.clone();

                            self.status_hint = format!(
                                "后台光线追踪渲染中 ({w}×{h}, {}×{} SSAA, {} AO)...",
                                cfg.ssaa_grid, cfg.ssaa_grid, cfg.ao_samples
                            );
                            std::thread::spawn(move || {
                                let t0 = Instant::now();
                                let res =
                                    raytrace_to_png(&scene, &camera, &cfg, &overlays, &path).map(
                                        |()| {
                                            format!(
                                                "光追 PNG 导出完成 ({w}×{h}, {:.2}s): {}",
                                                t0.elapsed().as_secs_f32(),
                                                path.display()
                                            )
                                        },
                                    );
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
