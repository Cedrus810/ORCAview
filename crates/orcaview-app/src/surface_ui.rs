use eframe::egui;
use orcaview_core::{extract_isosurface, CubeData};
use orcaview_render::{build_isosurface_vertices, IsoVertex};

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
            opacity: 0.62,
            pos_color: [0.16, 0.52, 0.96], // classic orbital blue
            neg_color: [0.92, 0.24, 0.24], // classic orbital crimson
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

        egui::Window::new("轨道与等值面 (Cube / Orbitals)")
            .open(&mut open)
            .resizable(true)
            .default_width(340.0)
            .show(ctx, |ui| {
                let Some(surf) = self.surface_state.as_mut() else {
                    ui.label("尚未载入 .cube 网格文件。");
                    ui.small("可拖入 ORCA (orca_plot) 或 Gaussian 导出的 .cube 文件，或从 File 菜单打开内置样例 h2o_homo.cube。");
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
                        .add(egui::Slider::new(&mut surf.opacity, 0.15..=0.95).step_by(0.05))
                        .changed()
                    {
                        surf.mesh_dirty = true;
                    }
                });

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

                if surf.mesh_dirty {
                    surf.rebuild_mesh();
                    need_upload = true;
                }

                ui.separator();
                ui.small(format!(
                    "当前网格: {} 顶点, {} 三角形（导出 PNG 时自动包含等值面）",
                    surf.cached_verts.len(),
                    surf.cached_indices.len() / 3
                ));
            });

        self.show_surface_panel = open;
        if need_upload {
            self.instances_dirty = true;
        }
    }
}
