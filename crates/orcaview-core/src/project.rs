use std::path::Path;

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    AtomId, NamedSelection, OrcaJobSpec, PinnedMeasurement, QmmmPartition, Selection, Structure, TrackballCamera,
};

pub const PROJECT_SCHEMA_VERSION: u32 = 1;

fn default_true() -> bool {
    true
}

/// Serializable camera snapshot so reopening a project restores the exact viewpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraSnapshot {
    pub target: [f32; 3],
    pub distance: f32,
    pub orientation: [f32; 4],
    pub fov_y_radians: f32,
    #[serde(default)]
    pub orthographic: bool,
}

impl From<&TrackballCamera> for CameraSnapshot {
    fn from(c: &TrackballCamera) -> Self {
        Self {
            target: c.target.to_array(),
            distance: c.distance,
            orientation: c.orientation.to_array(),
            fov_y_radians: c.fov_y_radians,
            orthographic: c.orthographic,
        }
    }
}

impl CameraSnapshot {
    pub fn into_camera(self) -> TrackballCamera {
        let mut cam = TrackballCamera::default();
        cam.target = Vec3::from_array(self.target);
        cam.distance = self.distance.max(0.5);
        cam.orientation = Quat::from_array(self.orientation).normalize();
        cam.fov_y_radians = self.fov_y_radians.clamp(0.1, 2.5);
        cam.orthographic = self.orthographic;
        cam
    }
}

/// Complete ORCAview workspace project (`.orcaview.json`), preserving structure, stable `AtomId`s,
/// camera viewpoint, selection, QM/MM partition, pinned measurements, display state, and ORCA job
/// settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectFile {
    pub schema_version: u32,
    pub structure: Structure,
    pub camera: CameraSnapshot,
    pub selection: Selection,
    pub qmmm: QmmmPartition,
    pub orca_job: OrcaJobSpec,
    pub pinned_measurements: Vec<PinnedMeasurement>,
    pub display_preset: String,
    pub display_scope: String,
    pub show_solvent: bool,
    pub show_cartoon: bool,
    /// `ColorMode` name; anything unknown falls back to element colours.
    #[serde(default)]
    pub color_mode: String,
    #[serde(default = "default_true")]
    pub show_hydrogen: bool,
    #[serde(default = "default_true")]
    pub show_ions: bool,
    /// Atoms hidden through "hide selected" / "show only selected".
    #[serde(default)]
    pub hidden_atoms: Vec<AtomId>,
    #[serde(default)]
    pub named_selections: Vec<NamedSelection>,
}

impl ProjectFile {
    pub fn save_to_path(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(path, json)
    }

    pub fn load_from_path(path: &Path) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        serde_json::from_str(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }
}

/// Human-readable lossy-export warning for target file formats (TODO.md P0).
pub fn format_export_loss_warning(ext_lower: &str) -> Option<&'static str> {
    match ext_lower {
        "xyz" => Some("注意：XYZ 格式仅保存元素与坐标，会丢失化学键级、残基信息、QM/MM 分区与计算设置。"),
        "pdb" => Some("注意：PDB 格式会丢失显式多重键级、QM/MM 分区与 ORCA 计算设置。"),
        "mol2" => Some("注意：MOL2 格式会保留键级，但会丢失 QM/MM 分区与 ORCA 计算设置。"),
        "inp" => Some("提示：导出为 ORCA .inp 输入文件（保留计算参数、约束/扫描与坐标）。"),
        "json" => None,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::xyz::parse_xyz;

    #[test]
    fn test_project_file_json_roundtrip() {
        let s = parse_xyz("2\nH2\nH 0 0 0\nH 0 0 0.74\n").unwrap();
        let cam = TrackballCamera::default();
        let proj = ProjectFile {
            schema_version: PROJECT_SCHEMA_VERSION,
            structure: s,
            camera: CameraSnapshot::from(&cam),
            selection: Selection::default(),
            qmmm: QmmmPartition::new(),
            orca_job: OrcaJobSpec::default(),
            pinned_measurements: Vec::new(),
            display_preset: "BallAndStick".into(),
            display_scope: "AllEnvironment".into(),
            show_solvent: true,
            show_cartoon: true,
            color_mode: "Residue".into(),
            show_hydrogen: false,
            show_ions: true,
            hidden_atoms: vec![AtomId(7)],
            named_selections: vec![NamedSelection {
                name: "口袋".into(),
                atoms: vec![AtomId(2), AtomId(1)],
            }],
        };
        let txt = serde_json::to_string(&proj).unwrap();
        let back: ProjectFile = serde_json::from_str(&txt).unwrap();
        assert_eq!(back.schema_version, PROJECT_SCHEMA_VERSION);
        assert_eq!(back.structure.atom_count(), 2);
        assert_eq!(back.color_mode, "Residue");
        assert_eq!(back.hidden_atoms, vec![AtomId(7)]);
        assert_eq!(back.named_selections, proj.named_selections);

        // Projects saved before the display fields existed keep hydrogens and ions visible.
        let legacy = txt.replace(r#""color_mode":"Residue","#, "").replace(r#""show_hydrogen":false,"#, "");
        let back: ProjectFile = serde_json::from_str(&legacy).unwrap();
        assert!(back.show_hydrogen && back.show_ions);
        assert_eq!(back.color_mode, "");
    }
}
