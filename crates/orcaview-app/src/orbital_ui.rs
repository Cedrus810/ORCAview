//! Orbitals tab of the results window: level diagram, HOMO / LUMO and cube generation on demand.

use std::collections::HashMap;

use eframe::egui;
use orcaview_core::{CubeData, OrbitalLevel, OrbitalLevels};
use orcaview_worker::JobId;

use crate::app::OrcaViewApp;
use crate::results::ResultsViewState;
use crate::surface_ui::SurfaceViewState;

const OCCUPIED: egui::Color32 = egui::Color32::from_rgb(110, 185, 255);
const EMPTY: egui::Color32 = egui::Color32::from_rgb(170, 170, 170);
const SHOWN: egui::Color32 = egui::Color32::from_rgb(255, 190, 60);
/// Levels listed on either side of the gap unless all are requested.
const NEAR_GAP: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OrbitalKey {
    pub index: usize,
    pub beta: bool,
    /// Grid points per axis.
    pub resolution: u32,
}

#[derive(Debug, Clone)]
pub struct OrbitalView {
    pub beta: bool,
    pub resolution: u32,
    pub show_all: bool,
    /// Bring the frontier orbitals into view when the list is drawn next.
    pub scroll_to_gap: bool,
    pub shown: Option<OrbitalKey>,
    pub running: Option<(JobId, OrbitalKey)>,
    pub error: Option<String>,
    pub cubes: HashMap<OrbitalKey, CubeData>,
}

impl Default for OrbitalView {
    fn default() -> Self {
        Self {
            beta: false,
            resolution: 80, // 40 shows facets; a small molecule still takes well under a second
            scroll_to_gap: true,
            show_all: false,
            shown: None,
            running: None,
            error: None,
            cubes: HashMap::new(),
        }
    }
}

fn frontier_label(levels: &OrbitalLevels, beta: bool, position: usize) -> String {
    let relative = |name: &str, distance: usize, sign: char| match distance {
        0 => name.to_string(),
        n => format!("{name}{sign}{n}"),
    };
    match levels.frontier(beta) {
        (Some(homo), _) if position <= homo => relative("HOMO", homo - position, '-'),
        (_, Some(lumo)) if position >= lumo => relative("LUMO", position - lumo, '+'),
        _ => String::new(),
    }
}

/// Levels near the gap as horizontal lines, one column per spin. Returns the clicked level.
fn draw_level_diagram(
    ui: &mut egui::Ui,
    levels: &OrbitalLevels,
    shown: Option<OrbitalKey>,
) -> Option<(usize, bool)> {
    let window = |beta: bool| -> Vec<OrbitalLevel> {
        let channel = levels.channel(beta);
        let occupied = levels.frontier(beta).0.map_or(0, |homo| homo + 1);
        let from = occupied.saturating_sub(5);
        channel[from..(occupied + 5).min(channel.len())].to_vec()
    };
    let mut columns = vec![(false, window(false))];
    if levels.is_unrestricted() {
        columns.push((true, window(true)));
    }
    let energies = columns.iter().flat_map(|(_, c)| c.iter().map(|l| l.energy_ev));
    let (low, high) = energies.fold((f64::MAX, f64::MIN), |(a, b), e| (a.min(e), b.max(e)));
    if low > high {
        return None;
    }
    let size = egui::vec2(ui.available_width(), 150.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    let plot = rect.shrink2(egui::vec2(8.0, 12.0));
    let y_of = |ev: f64| {
        let t = (ev - low) / (high - low).max(1e-6);
        egui::lerp(plot.bottom()..=plot.top(), t as f32)
    };
    let width = plot.width() / columns.len() as f32;
    let pointer = response.interact_pointer_pos().filter(|_| response.clicked());
    let mut nearest: Option<(f32, usize, bool)> = None;
    for (column, (beta, levels_here)) in columns.iter().enumerate() {
        let left = plot.left() + width * column as f32;
        let (x0, x1) = (left + width * 0.25, left + width * 0.75);
        for level in levels_here {
            let y = y_of(level.energy_ev);
            let is_shown = shown.is_some_and(|k| k.index == level.index && k.beta == *beta);
            let color = match (is_shown, level.occupation > 0.0) {
                (true, _) => SHOWN,
                (_, true) => OCCUPIED,
                _ => EMPTY,
            };
            let stroke = egui::Stroke::new(if is_shown { 3.0_f32 } else { 1.8 }, color);
            painter.line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], stroke);
            if let Some(p) = pointer.filter(|p| p.x >= left && p.x < left + width) {
                let distance = (p.y - y).abs();
                if nearest.map_or(true, |(best, ..)| distance < best) {
                    nearest = Some((distance, level.index, *beta));
                }
            }
        }
        if let (Some(homo), Some(lumo)) = levels.frontier(*beta) {
            let channel = levels.channel(*beta);
            // Above and below their lines, so that a small gap leaves both readable.
            for (position, name, align) in [
                (homo, "HOMO", egui::Align2::LEFT_TOP),
                (lumo, "LUMO", egui::Align2::LEFT_BOTTOM),
            ] {
                let ev = channel[position].energy_ev;
                painter.text(
                    egui::pos2(x1 + 4.0, y_of(ev)),
                    align,
                    format!("{name} {ev:.2}"),
                    egui::FontId::proportional(10.0),
                    ui.visuals().text_color(),
                );
            }
        }
        if columns.len() > 1 {
            painter.text(
                egui::pos2(left + 2.0, plot.top()),
                egui::Align2::LEFT_CENTER,
                if *beta { "β" } else { "α" },
                egui::FontId::proportional(13.0),
                ui.visuals().text_color(),
            );
        }
    }
    nearest.map(|(_, index, beta)| (index, beta))
}

/// Returns the orbital the user asked for.
pub fn draw_orbital_tab(
    ui: &mut egui::Ui,
    state: &mut ResultsViewState,
    cannot_plot: Option<&str>,
    open_surface_panel: &mut bool,
) -> Option<OrbitalKey> {
    let levels = &state.result.orbitals;
    let view = &mut state.orbitals;
    if levels.alpha.is_empty() {
        ui.label("该输出文件没有打印轨道能级（ORBITAL ENERGIES）。");
        return None;
    }
    let mut wanted: Option<(usize, bool)> = None;
    if let Some((index, beta)) = draw_level_diagram(ui, levels, view.shown) {
        view.scroll_to_gap |= view.beta != beta;
        view.beta = beta;
        wanted = Some((index, beta));
    }

    ui.horizontal(|ui| {
        if levels.is_unrestricted() {
            for (beta, name) in [(false, "α 自旋"), (true, "β 自旋")] {
                if ui.selectable_value(&mut view.beta, beta, name).changed() {
                    view.scroll_to_gap = true;
                }
            }
            ui.separator();
        }
        let channel = levels.channel(view.beta);
        let (homo, lumo) = levels.frontier(view.beta);
        for (name, position) in [("HOMO", homo), ("LUMO", lumo)] {
            if let Some(position) = position {
                if ui
                    .add_enabled(cannot_plot.is_none(), egui::Button::new(name))
                    .clicked()
                {
                    wanted = Some((channel[position].index, view.beta));
                }
            }
        }
        if let (Some(h), Some(l)) = (homo, lumo) {
            let gap = channel[l].energy_ev - channel[h].energy_ev;
            ui.monospace(format!("能隙 {gap:.3} eV"));
        }
    });
    ui.horizontal(|ui| {
        ui.label("网格");
        for n in [40, 60, 80] {
            ui.selectable_value(&mut view.resolution, n, format!("{n}³"));
        }
        if ui.checkbox(&mut view.show_all, "列出全部能级").changed() {
            view.scroll_to_gap = true;
        }
        if view.shown.is_some() && ui.button("等值面设置…").clicked() {
            *open_surface_panel = true;
        }
        if view.running.is_some() {
            ui.spinner();
        }
    });
    if let Some(reason) = cannot_plot {
        ui.small(format!("暂不能画轨道：{reason}"));
    }
    if let Some(err) = &view.error {
        ui.colored_label(egui::Color32::from_rgb(255, 110, 90), err);
    }

    let channel = levels.channel(view.beta);
    let occupied = levels.frontier(view.beta).0.map_or(0, |homo| homo + 1);
    let range = if view.show_all {
        0..channel.len()
    } else {
        occupied.saturating_sub(NEAR_GAP)..(occupied + NEAR_GAP).min(channel.len())
    };
    egui::ScrollArea::vertical()
        .id_salt("orbital_list_scroll")
        .max_height(190.0)
        .show(ui, |ui| {
            for position in range.rev() {
                let level = channel[position];
                let selected = view
                    .shown
                    .is_some_and(|k| k.index == level.index && k.beta == view.beta);
                let text = egui::RichText::new(format!(
                    "{:>5}  {:<8} 占据 {:.2}  {:>11.4} eV",
                    level.index,
                    frontier_label(levels, view.beta, position),
                    level.occupation,
                    level.energy_ev
                ))
                .monospace()
                .color(if level.occupation > 0.0 { OCCUPIED } else { EMPTY });
                let row = ui.selectable_label(selected, text);
                if view.scroll_to_gap && position + 1 == occupied {
                    row.scroll_to_me(Some(egui::Align::Center));
                    view.scroll_to_gap = false;
                }
                if row.clicked() {
                    wanted = Some((level.index, view.beta));
                }
            }
        });
    let (index, beta) = wanted.filter(|_| cannot_plot.is_none())?;
    Some(OrbitalKey {
        index,
        beta,
        resolution: view.resolution,
    })
}

impl OrcaViewApp {
    /// Put a computed orbital on the canvas, together with the geometry it belongs to.
    pub fn show_orbital(&mut self, key: OrbitalKey) {
        let Some(state) = self.orca_results.as_ref() else {
            return;
        };
        let Some(cube) = state.orbitals.cubes.get(&key).cloned() else {
            return;
        };
        let last = state.result.frames.len().saturating_sub(1);
        self.stop_vibration_animation();
        self.select_result_frame(last);
        let mut surface = SurfaceViewState::from_cube(cube);
        if let Some(previous) = &self.surface_state {
            // Same settings for every orbital, so that they can be compared.
            surface.isovalue = previous.isovalue;
            surface.opacity = previous.opacity;
            surface.pos_color = previous.pos_color;
            surface.neg_color = previous.neg_color;
            surface.rebuild_mesh();
        }
        self.surface_state = Some(surface);
        if let Some(state) = self.orca_results.as_mut() {
            state.orbitals.shown = Some(key);
        }
        self.instances_dirty = true;
        self.status_hint = format!(
            "轨道 {}{}（正相位蓝色，负相位红色）",
            key.index,
            if key.beta { " β" } else { "" }
        );
    }

    /// Orbitals belong to the final geometry; take the surface away when another one is shown.
    pub fn hide_orbital(&mut self) {
        if let Some(state) = self.orca_results.as_mut() {
            if state.orbitals.shown.take().is_some() {
                self.surface_state = None;
                self.instances_dirty = true;
            }
        }
    }
}
