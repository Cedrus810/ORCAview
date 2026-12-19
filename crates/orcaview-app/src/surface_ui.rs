use eframe::egui;
use orcaview_core::{extract_isosurface, io, CubeData};
use orcaview_render::{
    build_isosurface_vertices, build_mapped_isosurface_vertices, IsoVertex, SurfaceColorMap,
};

use crate::app::OrcaViewApp;

#[derive(Debug, Clone)]
pub struct SurfaceViewState {
    pub cube: CubeData,
    pub visible: bool,
    pub isovalue: f32,
    pub show_positive: bool,
    pub show_negative: bool,
    pub opacity: f32,
    pub pos_color: [f32; 3],
    pub neg_color: [f32; 3],
    // Optional second Cube for dual-Cube property mapping (ESP-on-Density / NCI-on-RDG from openMTF)
    pub color_cube_path_input: String,
    pub color_cube: Option<CubeData>,
    pub colormap: SurfaceColorMap,
    pub color_vmin: f32,
    pub color_vmax: f32,
    pub mesh_dirty: bool,
    pub cached_verts: Vec<IsoVertex>,
    pub cached_indices: Vec<u32>,
}

impl SurfaceViewState {
    pub fn from_cube(cube: CubeData) -> Self {
        let max_abs = cube.max_value.abs().max(cube.min_value.abs()).max(0.01);
        let default_iso = (max_abs * 0.25).clamp(0.005, 0.2);
        let bipolar = cube.is_bipolar();
        let mut s = Self {
            cube,
            visible: true,
            isovalue: default_iso,
            show_positive: true,
            show_negative: bipolar,
            opacity: 0.68,
            pos_color: [0.16, 0.52, 0.96],
            neg_color: [0.92, 0.24, 0.24],
            color_cube_path_input: String::new(),
            color_cube: None,
            colormap: SurfaceColorMap::RedWhiteBlue,
            color_vmin: -0.05,
            color_vmax: 0.05,
            mesh_dirty: true,
            cached_verts: Vec::new(),
            cached_indices: Vec::new(),
        };
        s.rebuild_mesh();
        s
    }

    pub fn rebuild_mesh(&mut self) {
        if !self.visible {
            self.cached_verts.clear();
            self.cached_indices.clear();
            self.mesh_dirty = false;
            return;
        }

        if let Some(color_cube) = &self.color_cube {
            // Dual-Cube mapped surface (e.g. ESP on density, or sign(lambda2)*rho on RDG)
            let mesh = extract_isosurface(&self.cube, self.isovalue.abs());
            let (v, i) = build_mapped_isosurface_vertices(
                &mesh,
                color_cube,
                self.color_vmin,
                self.color_vmax,
                self.colormap,
                self.opacity,
            );
            self.cached_verts = v;
            self.cached_indices = i;
            self.mesh_dirty = false;
            return;
        }

        let pos_mesh = if self.show_positive {
            Some(extract_isosurface(&self.cube, self.isovalue.abs()))
        } else {
            None
        };
        let neg_mesh = if self.show_negative {
            Some(extract_isosurface(&self.cube, -self.isovalue.abs()))
        } else {
            None
        };
        let pos_rgba = [
            self.pos_color[0],
            self.pos_color[1],
            self.pos_color[2],
            self.opacity,
        ];
        let neg_rgba = [
            self.neg_color[0],
            self.neg_color[1],
            self.neg_color[2],
            self.opacity,
        ];
        let (v, i) = build_isosurface_vertices(
            pos_mesh.as_ref(),
            neg_mesh.as_ref(),
            pos_rgba,
            neg_rgba,
        );
        self.cached_verts = v;
        self.cached_indices = i;
        self.mesh_dirty = false;
    }
}

impl OrcaViewApp {
    pub fn load_cube_data(&mut self, cube: CubeData) {
        let title = cube.title.clone();
        let dims = cube.dims;
        self.structure = cube.structure.clone();
        self.selection.clear();
        self.geom_edit = None;
        self.camera.frame_structure(&self.structure);
        self.surface_state = Some(SurfaceViewState::from_cube(cube));
        self.show_surface_panel = true;
        self.instances_dirty = true;
        self.status_hint = format!(
            "已载入 Cube 轨道/密度: {title} ({}×{}×{} 网格)",
            dims[0], dims[1], dims[2]
        );
    }

    pub fn draw_surface_panel(&mut self, ctx: &egui::Context) {
        if !self.show_surface_panel {
            return;
        }

        let mut open = self.show_surface_panel;
        let mut need_upload = false;
        let mut status_msg: Option<String> = None;

        egui::Window::new("轨道与等值面 (Cube / ESP / NCI)")
            .open(&mut open)
            .resizable(true)
            .default_width(370.0)
            .show(ctx, |ui| {
                let Some(surf) = self.surface_state.as_mut() else {
                    ui.label("尚未载入 .cube 网格文件。");
                    ui.small("可拖入 ORCA (orca_plot) 或 openMTF 导出的 .cube 文件，或从 File 菜单打开内置样例 h2o_homo.cube。");
                    return;
                };

                ui.label(egui::RichText::new(&surf.cube.title).strong());
                ui.small(format!(
                    "网格: {}×{}×{}   数值范围: [{:.4}, {:.4}]",
                    surf.cube.dims[0],
                    surf.cube.dims[1],
                    surf.cube.dims[2],
                    surf.cube.min_value,
                    surf.cube.max_value
                ));
                ui.separator();

                if ui.checkbox(&mut surf.visible, "显示 3D 等值面").changed() {
                    surf.mesh_dirty = true;
                }

                let max_iso = surf
                    .cube
                    .max_value
                    .abs()
                    .max(surf.cube.min_value.abs())
                    .clamp(0.01, 2.0);
                ui.horizontal(|ui| {
                    ui.label("等值面阈值");
                    if ui
                        .add(
                            egui::Slider::new(&mut surf.isovalue, 0.002..=max_iso)
                                .logarithmic(true)
                                .fixed_decimals(4),
                        )
                        .changed()
                    {
                        surf.mesh_dirty = true;
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("透明度");
                    if ui
                        .add(egui::Slider::new(&mut surf.opacity, 0.15..=0.98).step_by(0.05))
                        .changed()
                    {
                        surf.mesh_dirty = true;
                    }
                });

                if surf.color_cube.is_none() {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut surf.show_positive, "正相位 (+)").changed() {
                            surf.mesh_dirty = true;
                        }
                        if ui.color_edit_button_rgb(&mut surf.pos_color).changed() {
                            surf.mesh_dirty = true;
                        }
                        ui.separator();
                        if ui.checkbox(&mut surf.show_negative, "负相位 (-)").changed() {
                            surf.mesh_dirty = true;
                        }
                        if ui.color_edit_button_rgb(&mut surf.neg_color).changed() {
                            surf.mesh_dirty = true;
                        }
                    });
                }

                ui.separator();
                ui.label(egui::RichText::new("双 Cube 表面映射着色 (ESP / NCI / IGM)").strong());
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut surf.color_cube_path_input)
                            .desired_width(205.0)
                            .hint_text("第二个 .cube 路径 (如 esp.cube)"),
                    );
                    if ui.small_button("载入映射").clicked() {
                        let p = surf.color_cube_path_input.trim().to_string();
                        match std::fs::read_to_string(&p)
                            .map_err(|e| e.to_string())
                            .and_then(|txt| io::cube::parse_cube(&txt, &p).map_err(|e| e.to_string()))
                        {
                            Ok(cc) => {
                                let bound = cc.max_value.abs().max(cc.min_value.abs()).min(0.1).max(0.01);
                                surf.color_vmin = -bound;
                                surf.color_vmax = bound;
                                surf.color_cube = Some(cc);
                                surf.mesh_dirty = true;
                                status_msg = Some(format!("已载入表面着色 Cube: {p}"));
                            }
                            Err(err) => {
                                status_msg = Some(format!("映射 Cube 读取失败: {err}"));
                            }
                        }
                    }
                    if surf.color_cube.is_some() && ui.small_button("清除").clicked() {
                        surf.color_cube = None;
                        surf.mesh_dirty = true;
                    }
                });

                if let Some(cc) = &surf.color_cube {
                    ui.small(format!(
                        "着色场: {}  [{:.4}, {:.4}]",
                        cc.title, cc.min_value, cc.max_value
                    ));
                    egui::ComboBox::from_id_salt("surface_colormap_combo")
                        .selected_text(surf.colormap.label())
                        .width(260.0)
                        .show_ui(ui, |ui| {
                            for &cm in SurfaceColorMap::ALL {
                                if ui.selectable_value(&mut surf.colormap, cm, cm.label()).changed()
                                {
                                    surf.mesh_dirty = true;
                                }
                            }
                        });
                    ui.horizontal(|ui| {
                        ui.label("范围 Min");
                        if ui
                            .add(egui::DragValue::new(&mut surf.color_vmin).speed(0.002))
                            .changed()
                        {
                            surf.mesh_dirty = true;
                        }
                        ui.label("Max");
                        if ui
                            .add(egui::DragValue::new(&mut surf.color_vmax).speed(0.002))
                            .changed()
                        {
                            surf.mesh_dirty = true;
                        }
                    });
                    draw_colorbar(ui, surf.colormap, surf.color_vmin, surf.color_vmax);
                }

                if surf.mesh_dirty {
                    surf.rebuild_mesh();
                    need_upload = true;
                }

                ui.separator();
                ui.small(format!(
                    "当前网格: {} 顶点, {} 三角形（GPU 与 BVH 光追导出均自动同步）",
                    surf.cached_verts.len(),
                    surf.cached_indices.len() / 3
                ));
            });

        self.show_surface_panel = open;
        if need_upload {
            self.instances_dirty = true;
        }
        if let Some(msg) = status_msg {
            self.status_hint = msg;
        }
    }
}

fn draw_colorbar(ui: &mut egui::Ui, colormap: SurfaceColorMap, vmin: f32, vmax: f32) {
    let desired = egui::vec2(ui.available_width().max(200.0), 16.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let steps = 48usize;
    let seg_w = rect.width() / steps as f32;
    for i in 0..steps {
        let t = (i as f32 + 0.5) / steps as f32;
        let rgb = colormap.sample(t);
        let c = egui::Color32::from_rgb(
            (rgb[0] * 255.0) as u8,
            (rgb[1] * 255.0) as u8,
            (rgb[2] * 255.0) as u8,
        );
        let r = egui::Rect::from_min_max(
            egui::pos2(rect.left() + i as f32 * seg_w, rect.top()),
            egui::pos2(rect.left() + (i + 1) as f32 * seg_w + 0.5, rect.bottom()),
        );
        painter.rect_filled(r, 0.0, c);
    }
    painter.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, egui::Color32::GRAY));
    ui.horizontal(|ui| {
        ui.small(format!("{vmin:+.3}"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.small(format!("{vmax:+.3}"));
        });
    });
}
