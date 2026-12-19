use std::path::PathBuf;

use eframe::egui;
use orcaview_core::{
    AtomId, CoordMode, DispersionModel, ElementBasisOverride, GeomConstraint, IssueSeverity,
    Measurement, OrcaGrid, OrcaJobSpec, OrcaSolvation, OrcaTaskType, RiApprox, ScanCoordinate,
    ScanTarget, ScfConvergence, SpinTreatment,
};

use crate::app::OrcaViewApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobSetupTab {
    Method,
    Resources,
    Constraints,
    Advanced,
}

impl OrcaViewApp {
    /// Add a freeze constraint for a single atom (typically from right-click menu).
    pub fn add_freeze_atom(&mut self, id: AtomId) {
        let c = GeomConstraint::FreezeAtom(id);
        if !self.orca_job.constraints.contains(&c) {
            self.orca_job.constraints.push(c);
            let idx = self.structure.orca_index(id).unwrap_or(0);
            self.status_hint = format!("已添加冻结原子约束 #{} (0-based)", idx);
        }
    }

    /// Add a freeze constraint from the current ordered selection (1..=4 atoms).
    pub fn add_constraint_from_selection(&mut self) {
        let constraint = match self.selection.ordered() {
            &[a] => Some(GeomConstraint::FreezeAtom(a)),
            &[a, b] => Some(GeomConstraint::FreezeBond(a, b)),
            &[a, b, c] => Some(GeomConstraint::FreezeAngle(a, b, c)),
            &[a, b, c, d] => Some(GeomConstraint::FreezeDihedral(a, b, c, d)),
            _ => None,
        };
        if let Some(c) = constraint {
            let label = c.kind_label();
            if !self.orca_job.constraints.contains(&c) {
                self.orca_job.constraints.push(c);
                self.status_hint = format!("已添加 {label}（可在 Job Setup 中查看）");
            } else {
                self.status_hint = format!("该 {label} 约束已存在");
            }
        }
    }

    /// Create an ORCA `%geom Scan` coordinate from the current ordered selection (2..=4 atoms)
    /// and open Job Setup directly on the Constraints & Scan tab.
    pub fn add_scan_from_selection(&mut self) {
        let meas = self.selection.measure(&self.structure);
        let scan = match (self.selection.ordered(), meas) {
            (&[a, b], Some(Measurement::DistanceAngstrom(d))) => Some(ScanCoordinate {
                target: ScanTarget::Bond(a, b),
                start: d,
                end: (d + 1.0).min(10.0),
                num_points: 11,
            }),
            (&[a, b, c], Some(Measurement::AngleDegrees(ang))) => Some(ScanCoordinate {
                target: ScanTarget::Angle(a, b, c),
                start: ang,
                end: (ang + 30.0).min(179.0),
                num_points: 13,
            }),
            (&[a, b, c, d], Some(Measurement::DihedralDegrees(Some(dih)))) => {
                Some(ScanCoordinate {
                    target: ScanTarget::Dihedral(a, b, c, d),
                    start: dih,
                    end: dih + 180.0,
                    num_points: 19,
                })
            }
            _ => None,
        };

        if let Some(s) = scan {
            self.orca_job.scans.push(s);
            if self.orca_job.task == OrcaTaskType::SinglePoint
                || self.orca_job.task == OrcaTaskType::Opt
                || self.orca_job.task == OrcaTaskType::OptFreq
            {
                self.orca_job.task = OrcaTaskType::RelaxedScan;
            }
            self.show_job_setup = true;
            self.job_setup_tab = JobSetupTab::Constraints;
            self.status_hint = "已从画布添加 ORCA 扫描坐标".into();
        } else {
            self.status_hint = "请先按顺序选择 2/3/4 个非共线原子以定义扫描坐标".into();
        }
    }

    pub fn draw_job_setup_panel(&mut self, ctx: &egui::Context) {
        if !self.show_job_setup {
            return;
        }

        let mut open = self.show_job_setup;
        egui::Window::new("ORCA Job Setup")
            .open(&mut open)
            .resizable(true)
            .default_width(820.0)
            .default_height(560.0)
            .show(ctx, |ui| {
                // Top job identity bar
                ui.horizontal(|ui| {
                    ui.label("任务名");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.orca_job.job_name)
                            .desired_width(170.0)
                            .hint_text("orca_job"),
                    );
                    ui.separator();
                    ui.label("任务类型");
                    egui::ComboBox::from_id_salt("orca_task_type")
                        .selected_text(self.orca_job.task.label())
                        .width(190.0)
                        .show_ui(ui, |ui| {
                            for &t in OrcaTaskType::ALL {
                                if ui
                                    .selectable_value(&mut self.orca_job.task, t, t.label())
                                    .changed()
                                {
                                    if t.is_qmmm() && self.orca_job.coord_mode == CoordMode::InlineXyz
                                    {
                                        self.orca_job.coord_mode = CoordMode::ExternalPdbFile;
                                    }
                                }
                            }
                        });
                    ui.separator();
                    if self.orca_job.task.is_qmmm() {
                        ui.label("QM Charge");
                        ui.add(
                            egui::DragValue::new(&mut self.qmmm.qm_charge)
                                .range(-10..=10)
                                .speed(0.1),
                        );
                        ui.label("Mult");
                        ui.add(
                            egui::DragValue::new(&mut self.qmmm.qm_multiplicity)
                                .range(1..=11)
                                .speed(0.1),
                        );
                    } else {
                        ui.label("Charge");
                        ui.add(
                            egui::DragValue::new(&mut self.structure.charge)
                                .range(-10..=10)
                                .speed(0.1),
                        );
                        ui.label("Mult");
                        ui.add(
                            egui::DragValue::new(&mut self.structure.multiplicity)
                                .range(1..=11)
                                .speed(0.1),
                        );
                    }
                });

                ui.separator();

                // Split layout: left configuration tabs, right live `.inp` preview + export
                ui.columns(2, |cols| {
                    // Left column: ORCA parameters
                    cols[0].horizontal(|ui| {
                        ui.selectable_value(
                            &mut self.job_setup_tab,
                            JobSetupTab::Method,
                            "方法与理论",
                        );
                        ui.selectable_value(
                            &mut self.job_setup_tab,
                            JobSetupTab::Resources,
                            "资源与溶剂",
                        );
                        ui.selectable_value(
                            &mut self.job_setup_tab,
                            JobSetupTab::Constraints,
                            format!(
                                "约束/扫描 ({}/{})",
                                self.orca_job.constraints.len(),
                                self.orca_job.scans.len()
                            ),
                        );
                        ui.selectable_value(
                            &mut self.job_setup_tab,
                            JobSetupTab::Advanced,
                            "坐标与高级",
                        );
                    });
                    cols[0].separator();

                    egui::ScrollArea::vertical()
                        .id_salt("orca_job_left_scroll")
                        .max_height(430.0)
                        .show(&mut cols[0], |ui| match self.job_setup_tab {
                            JobSetupTab::Method => self.draw_job_tab_method(ui),
                            JobSetupTab::Resources => self.draw_job_tab_resources(ui),
                            JobSetupTab::Constraints => self.draw_job_tab_constraints(ui),
                            JobSetupTab::Advanced => self.draw_job_tab_advanced(ui),
                        });

                    // Right column: validation + live preview + export directory
                    let issues = self.orca_job.validate(&self.structure, &self.qmmm);
                    let preview_text = self
                        .orca_job
                        .render_orca_input(&self.structure, &self.qmmm);

                    cols[1].horizontal(|ui| {
                        ui.label(egui::RichText::new("实时 .inp 预览").strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("复制 .inp").clicked() {
                                ctx.copy_text(preview_text.clone());
                                self.status_hint = "已复制 ORCA 输入到剪贴板".into();
                            }
                        });
                    });

                    if issues.is_empty() {
                        cols[1].colored_label(
                            egui::Color32::from_rgb(100, 220, 130),
                            "✓ 预检通过（无电荷/奇偶/索引冲突）",
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("orca_job_issues_scroll")
                            .max_height(95.0)
                            .show(&mut cols[1], |ui| {
                                for issue in &issues {
                                    let (color, prefix) = match issue.severity {
                                        IssueSeverity::Error => {
                                            (egui::Color32::from_rgb(255, 100, 100), "✖")
                                        }
                                        IssueSeverity::Warning => {
                                            (egui::Color32::from_rgb(245, 200, 70), "⚠")
                                        }
                                    };
                                    ui.colored_label(color, format!("{prefix} {}", issue.message));
                                }
                            });
                    }

                    let mut readonly_buf = preview_text;
                    egui::ScrollArea::vertical()
                        .id_salt("orca_job_preview_scroll")
                        .max_height(280.0)
                        .show(&mut cols[1], |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut readonly_buf)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(16),
                            );
                        });

                    cols[1].separator();
                    cols[1].horizontal(|ui| {
                        ui.label("导出父目录");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.job_export_dir)
                                .desired_width(180.0)
                                .hint_text("./orca_jobs"),
                        );
                        let has_err = issues
                            .iter()
                            .any(|i| i.severity == IssueSeverity::Error);
                        let export_btn = ui.add_enabled(
                            !has_err,
                            egui::Button::new("导出任务目录"),
                        );
                        if export_btn.clicked() {
                            let parent = PathBuf::from(self.job_export_dir.trim());
                            match self.orca_job.export_job_directory(
                                &parent,
                                &self.structure,
                                &self.qmmm,
                            ) {
                                Ok(files) => {
                                    let stem = self.orca_job.sanitized_job_name();
                                    self.status_hint = format!(
                                        "已导出 ORCA 任务目录 {}/{} ({} 个文件)",
                                        parent.display(),
                                        stem,
                                        files.len()
                                    );
                                }
                                Err(err) => {
                                    self.status_hint = format!("导出失败: {err}");
                                }
                            }
                        }
                    });
                    cols[1].small(format!(
                        "将创建独立子目录: {}/{}/",
                        self.job_export_dir.trim(),
                        self.orca_job.sanitized_job_name()
                    ));
                });
            });

        self.show_job_setup = open;
    }

    fn draw_job_tab_method(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("常用 3c 复合 / 半经验方法（自带基组与色散）").strong());
        ui.horizontal_wrapped(|ui| {
            for &m in OrcaJobSpec::COMPOSITE_METHODS {
                if ui
                    .selectable_label(self.orca_job.method == m, m)
                    .clicked()
                {
                    self.orca_job.method = m.to_string();
                    self.orca_job.dispersion = DispersionModel::None;
                }
            }
        });

        ui.add_space(4.0);
        ui.label(egui::RichText::new("常规 DFT / 波函数方法").strong());
        ui.horizontal_wrapped(|ui| {
            for &m in OrcaJobSpec::STANDARD_METHODS {
                if ui
                    .selectable_label(self.orca_job.method == m, m)
                    .clicked()
                {
                    self.orca_job.method = m.to_string();
                    if self.orca_job.method_bundles_dispersion() {
                        self.orca_job.dispersion = DispersionModel::None;
                    }
                }
            }
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("方法关键字");
            ui.add(
                egui::TextEdit::singleline(&mut self.orca_job.method)
                    .desired_width(180.0),
            );
        });

        let bundles_basis = self.orca_job.method_bundles_basis();
        ui.add_enabled_ui(!bundles_basis, |ui| {
            ui.horizontal(|ui| {
                ui.label("基组");
                egui::ComboBox::from_id_salt("orca_basis_combo")
                    .selected_text(&self.orca_job.basis)
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for &b in OrcaJobSpec::COMMON_BASIS_SETS {
                            ui.selectable_value(&mut self.orca_job.basis, b.to_string(), b);
                        }
                    });
                ui.add(
                    egui::TextEdit::singleline(&mut self.orca_job.basis)
                        .desired_width(120.0),
                );
            });

            ui.horizontal(|ui| {
                ui.label("RI 加速");
                egui::ComboBox::from_id_salt("orca_ri_combo")
                    .selected_text(self.orca_job.ri_approx.label())
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for &ri in RiApprox::ALL {
                            ui.selectable_value(&mut self.orca_job.ri_approx, ri, ri.label());
                        }
                    });
            });
        });

        if bundles_basis {
            ui.small("ℹ 当前为复合/半经验方法，ORCA 已内置基组与 RI 参数，无需单独指定基组。");
        }

        let bundles_disp = self.orca_job.method_bundles_dispersion();
        ui.add_enabled_ui(!bundles_disp, |ui| {
            ui.horizontal(|ui| {
                ui.label("色散校正");
                egui::ComboBox::from_id_salt("orca_disp_combo")
                    .selected_text(self.orca_job.dispersion.label())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for &d in DispersionModel::ALL {
                            ui.selectable_value(&mut self.orca_job.dispersion, d, d.label());
                        }
                    });
            });
        });

        ui.horizontal(|ui| {
            ui.label("积分格点");
            egui::ComboBox::from_id_salt("orca_grid_combo")
                .selected_text(self.orca_job.grid.label())
                .width(150.0)
                .show_ui(ui, |ui| {
                    for &g in OrcaGrid::ALL {
                        ui.selectable_value(&mut self.orca_job.grid, g, g.label());
                    }
                });
        });

        ui.horizontal(|ui| {
            ui.label("自旋处理");
            egui::ComboBox::from_id_salt("orca_spin_combo")
                .selected_text(self.orca_job.spin_treatment.label())
                .width(150.0)
                .show_ui(ui, |ui| {
                    for &sp in SpinTreatment::ALL {
                        ui.selectable_value(&mut self.orca_job.spin_treatment, sp, sp.label());
                    }
                });
        });

        ui.horizontal(|ui| {
            ui.label("SCF 收敛");
            egui::ComboBox::from_id_salt("orca_scf_conv_combo")
                .selected_text(self.orca_job.scf_convergence.label())
                .width(175.0)
                .show_ui(ui, |ui| {
                    for &sc in ScfConvergence::ALL {
                        if ui
                            .selectable_value(&mut self.orca_job.scf_convergence, sc, sc.label())
                            .changed()
                        {
                            self.orca_job.tight_scf = sc != ScfConvergence::Normal;
                        }
                    }
                });
        });

        ui.horizontal(|ui| {
            ui.label("SCF MaxIter (0=默认)");
            ui.add(egui::DragValue::new(&mut self.orca_job.scf_max_iter).range(0..=1000));
        });

        ui.horizontal(|ui| {
            ui.label("GBW 续算 (%moinp)");
            ui.add(
                egui::TextEdit::singleline(&mut self.orca_job.mo_read_gbw)
                    .desired_width(160.0)
                    .hint_text("留空关闭，如 prev.gbw"),
            );
        });

        // Task-specific options
        match self.orca_job.task {
            OrcaTaskType::Freq | OrcaTaskType::OptFreq => {
                ui.checkbox(
                    &mut self.orca_job.numerical_freq,
                    "使用数值频率 (NumFreq)",
                );
            }
            OrcaTaskType::OptTs => {
                ui.separator();
                ui.label(egui::RichText::new("过渡态 (OptTS) 选项").strong());
                ui.checkbox(
                    &mut self.orca_job.ts_calc_hess,
                    "初始计算精确 Hessian (Calc_Hess true)",
                );
                ui.horizontal(|ui| {
                    ui.label("每隔 N 步重算 Hessian (0=关闭)");
                    ui.add(
                        egui::DragValue::new(&mut self.orca_job.ts_recalc_hess)
                            .range(0..=50),
                    );
                });
            }
            OrcaTaskType::Irc => {
                ui.separator();
                ui.label(egui::RichText::new("IRC 反应路径选项").strong());
                ui.horizontal(|ui| {
                    ui.label("最大步数 (MaxIter)");
                    ui.add(
                        egui::DragValue::new(&mut self.orca_job.irc_max_iter).range(5..=200),
                    );
                });
            }
            OrcaTaskType::Tddft => {
                ui.separator();
                ui.label(egui::RichText::new("TDDFT 激发态 / UV-Vis 选项").strong());
                ui.horizontal(|ui| {
                    ui.label("激发态数 (NRoots)");
                    ui.add(
                        egui::DragValue::new(&mut self.orca_job.tddft_nroots).range(1..=200),
                    );
                    ui.label("优化态 (IRoot, 0=不优化)");
                    ui.add(
                        egui::DragValue::new(&mut self.orca_job.tddft_iroot).range(0..=50),
                    );
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.orca_job.tddft_tda, "TDA 近似 (推荐)");
                    ui.checkbox(&mut self.orca_job.tddft_triplets, "包含三重态 (Triplets)");
                });
            }
            OrcaTaskType::NebTs => {
                ui.separator();
                ui.label(egui::RichText::new("NEB-TS 选项（当前画布为反应物）").strong());
                ui.checkbox(&mut self.orca_job.neb_zoom, "使用 ZOOM-NEB-TS（ORCA 6 推荐）");
                ui.horizontal(|ui| {
                    ui.label("产物构型 (NEB_End_XYZFile)");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.orca_job.neb_end_xyz)
                            .desired_width(150.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("中间图像数 (NImages)");
                    ui.add(
                        egui::DragValue::new(&mut self.orca_job.neb_nimages)
                            .range(3..=40),
                    );
                });
            }
            OrcaTaskType::CompoundOptFreqSp => {
                ui.separator();
                ui.label(egui::RichText::new("%compound 第二步高精度单点").strong());
                ui.horizontal(|ui| {
                    ui.label("SP 方法");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.orca_job.compound_sp_method)
                            .desired_width(130.0),
                    );
                    ui.label("基组");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.orca_job.compound_sp_basis)
                            .desired_width(100.0),
                    );
                });
                ui.small("ℹ Step 1 自动使用上方优化+频率方法，Step 2 直接继承优化后构型做高精度单点。");
                if ui.button("打开完整 %compound 循环/分支编辑器 →").clicked() {
                    self.show_compound_panel = true;
                }
            }
            OrcaTaskType::Goat => {
                ui.separator();
                ui.checkbox(
                    &mut self.orca_job.goat_explore,
                    "GOAT-EXPLORE 模式（探索更多异构体/过渡态）",
                );
            }
            OrcaTaskType::QmmmSp | OrcaTaskType::QmmmOpt => {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "当前 QM/MM 分区: QM {} 原子 / 活动 {} 原子",
                        self.qmmm.qm_atoms.len(),
                        self.qmmm.active_atoms.len()
                    ));
                    if ui.button("打开 QM/MM 面板").clicked() {
                        self.show_qmmm_panel = true;
                    }
                });
            }
            _ => {}
        }
    }

    fn draw_job_tab_resources(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("并行与内存（ORCA 语义）").strong());
        ui.horizontal(|ui| {
            ui.label("CPU 核数 (%pal nprocs)");
            ui.add(egui::DragValue::new(&mut self.orca_job.nprocs).range(1..=256));
        });
        ui.horizontal(|ui| {
            ui.label("单核内存 (%maxcore, MB/core)");
            ui.add(
                egui::DragValue::new(&mut self.orca_job.maxcore_mb)
                    .range(256..=32768)
                    .speed(64.0),
            );
        });
        ui.colored_label(
            egui::Color32::from_rgb(160, 200, 255),
            format!(
                "ℹ ORCA %maxcore 为单核内存：当前预计总内存 {:.2} GB（实际峰值常约 {:.2} GB）",
                self.orca_job.total_memory_gb(),
                self.orca_job.total_memory_gb() * 1.25
            ),
        );
        if self.orca_job.nprocs > 1 {
            ui.small("ℹ 多核运行时，ORCA 要求使用可执行文件的完整绝对路径启动以配合 MPI。");
        }

        ui.separator();
        ui.label(egui::RichText::new("隐式溶剂模型").strong());
        let solv_mode = match &self.orca_job.solvation {
            OrcaSolvation::None => 0,
            OrcaSolvation::Cpcm { .. } => 1,
            OrcaSolvation::Smd { .. } => 2,
        };
        let mut new_mode = solv_mode;
        ui.horizontal(|ui| {
            ui.radio_value(&mut new_mode, 0, "气相 (无溶剂)");
            ui.radio_value(&mut new_mode, 1, "CPCM");
            ui.radio_value(&mut new_mode, 2, "SMD (%cpcm smd true)");
        });
        if new_mode != solv_mode {
            let prev_solvent = match &self.orca_job.solvation {
                OrcaSolvation::Cpcm { solvent } | OrcaSolvation::Smd { solvent } => {
                    solvent.clone()
                }
                OrcaSolvation::None => "Water".into(),
            };
            self.orca_job.solvation = match new_mode {
                1 => OrcaSolvation::Cpcm {
                    solvent: prev_solvent,
                },
                2 => OrcaSolvation::Smd {
                    solvent: prev_solvent,
                },
                _ => OrcaSolvation::None,
            };
        }

        match &mut self.orca_job.solvation {
            OrcaSolvation::Cpcm { solvent } | OrcaSolvation::Smd { solvent } => {
                ui.horizontal(|ui| {
                    ui.label("溶剂");
                    egui::ComboBox::from_id_salt("orca_solvent_combo")
                        .selected_text(solvent.as_str())
                        .width(140.0)
                        .show_ui(ui, |ui| {
                            for &s in OrcaSolvation::COMMON_SOLVENTS {
                                ui.selectable_value(solvent, s.to_string(), s);
                            }
                        });
                    ui.add(egui::TextEdit::singleline(solvent).desired_width(120.0));
                });
            }
            OrcaSolvation::None => {}
        }
    }

    fn draw_job_tab_constraints(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("从当前画布选择添加（自动转 0-based）").strong());
        });
        let sel_len = self.selection.len();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    (1..=4).contains(&sel_len),
                    egui::Button::new(format!("冻结当前选择 ({sel_len} 原子)")),
                )
                .clicked()
            {
                self.add_constraint_from_selection();
            }
            if ui
                .add_enabled(
                    (2..=4).contains(&sel_len),
                    egui::Button::new(format!("添加为扫描坐标 ({sel_len} 原子)")),
                )
                .clicked()
            {
                self.add_scan_from_selection();
            }
        });

        ui.separator();
        ui.label(egui::RichText::new("几何约束 (%geom Constraints)").strong());
        if self.orca_job.constraints.is_empty() {
            ui.small("暂无约束。可在 3D 画布选中 1–4 个原子后右键或点击上方按钮添加。");
        } else {
            let mut remove_idx: Option<usize> = None;
            for (i, c) in self.orca_job.constraints.iter().enumerate() {
                ui.horizontal(|ui| {
                    match c.render_orca_line(&self.structure) {
                        Some(line) => {
                            ui.monospace(line);
                            ui.small(c.kind_label());
                        }
                        None => {
                            ui.colored_label(
                                egui::Color32::from_rgb(255, 100, 100),
                                format!("✖ 失效引用 ({})", c.kind_label()),
                            );
                        }
                    }
                    if ui.small_button("删除").clicked() {
                        remove_idx = Some(i);
                    }
                });
            }
            if let Some(i) = remove_idx {
                self.orca_job.constraints.remove(i);
            }
        }

        ui.separator();
        ui.label(egui::RichText::new("柔性扫描 (%geom Scan)").strong());
        if self.orca_job.scans.is_empty() {
            ui.small("暂无扫描坐标。选中 2/3/4 个原子右键「设为 ORCA 扫描坐标…」即可带入当前角度/距离。");
        } else {
            let mut remove_scan: Option<usize> = None;
            for (i, scan) in self.orca_job.scans.iter_mut().enumerate() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(scan.target.kind_label()).strong());
                        let indices_desc: Vec<String> = scan
                            .target
                            .atom_ids()
                            .into_iter()
                            .map(|id| {
                                self.structure
                                    .orca_index(id)
                                    .map(|idx| format!("#{idx}"))
                                    .unwrap_or_else(|| "失效".into())
                            })
                            .collect();
                        ui.monospace(indices_desc.join(" - "));
                        if ui.small_button("删除").clicked() {
                            remove_scan = Some(i);
                        }
                    });
                    let unit = scan.target.unit();
                    ui.horizontal(|ui| {
                        ui.label(format!("起点 ({unit})"));
                        ui.add(egui::DragValue::new(&mut scan.start).speed(0.5));
                        ui.label(format!("终点 ({unit})"));
                        ui.add(egui::DragValue::new(&mut scan.end).speed(0.5));
                        ui.label("点数");
                        ui.add(egui::DragValue::new(&mut scan.num_points).range(2..=200));
                    });
                    let samples = scan.sample_values();
                    if let (Some(&first), Some(&last), Some(step)) =
                        (samples.first(), samples.last(), scan.step_size())
                    {
                        ui.small(format!(
                            "采样序列: {:.2}{unit} → {:.2}{unit}，共 {} 点，步长 {:+.2}{unit}",
                            first,
                            last,
                            samples.len(),
                            step
                        ));
                    }
                });
            }
            if let Some(i) = remove_scan {
                self.orca_job.scans.remove(i);
            }
        }
    }

    fn draw_job_tab_advanced(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("坐标写入方式").strong());
        for mode in [
            CoordMode::InlineXyz,
            CoordMode::ExternalXyzFile,
            CoordMode::ExternalPdbFile,
        ] {
            ui.radio_value(&mut self.orca_job.coord_mode, mode, mode.label());
        }
        if self.orca_job.coord_mode == CoordMode::ExternalPdbFile {
            ui.horizontal(|ui| {
                ui.label("PDB 文件名");
                ui.add(
                    egui::TextEdit::singleline(&mut self.orca_job.external_pdb_name)
                        .desired_width(180.0),
                );
            });
        }

        ui.separator();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("分元素基组与赝势 (%basis NewGTO / NewECP)").strong());
            if ui.small_button("自动检测金属").clicked() {
                let mut existing: std::collections::HashSet<String> = self
                    .orca_job
                    .element_basis_overrides
                    .iter()
                    .map(|o| o.element.to_ascii_uppercase())
                    .collect();
                let mut added = 0usize;
                for atom in self.structure.atoms() {
                    if atom.element.is_metal() {
                        let sym = atom.element.symbol().to_string();
                        if existing.insert(sym.to_ascii_uppercase()) {
                            let ecp = if atom.element.0 >= 37 {
                                "def2-ECP".to_string()
                            } else {
                                String::new()
                            };
                            self.orca_job.element_basis_overrides.push(ElementBasisOverride {
                                element: sym,
                                gto: "def2-TZVP".into(),
                                ecp,
                            });
                            added += 1;
                        }
                    }
                }
                if added == 0 {
                    self.status_hint = "当前分子中未检测到需要新增的金属元素".into();
                }
            }
            if ui.small_button("+ 手动添加").clicked() {
                self.orca_job.element_basis_overrides.push(ElementBasisOverride {
                    element: "Fe".into(),
                    gto: "def2-TZVP".into(),
                    ecp: String::new(),
                });
            }
        });
        let mut remove_ov: Option<usize> = None;
        for (idx, ov) in self.orca_job.element_basis_overrides.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.label("元素");
                ui.add(egui::TextEdit::singleline(&mut ov.element).desired_width(36.0));
                ui.label("GTO");
                ui.add(egui::TextEdit::singleline(&mut ov.gto).desired_width(88.0));
                ui.label("ECP");
                ui.add(
                    egui::TextEdit::singleline(&mut ov.ecp)
                        .desired_width(82.0)
                        .hint_text("可选"),
                );
                if ui.small_button("×").clicked() {
                    remove_ov = Some(idx);
                }
            });
        }
        if let Some(i) = remove_ov {
            self.orca_job.element_basis_overrides.remove(i);
        }

        ui.separator();
        ui.label(egui::RichText::new("追加 Simple Input 关键字（附加到 ! 行末尾）").strong());
        ui.add(
            egui::TextEdit::singleline(&mut self.orca_job.extra_keywords)
                .desired_width(f32::INFINITY)
                .hint_text("例如: VeryTightOpt PrintBasis SlowConv"),
        );

        ui.add_space(6.0);
        ui.label(egui::RichText::new("自定义 %block（原样插入 .inp）").strong());
        ui.add(
            egui::TextEdit::multiline(&mut self.orca_job.extra_blocks)
                .font(egui::TextStyle::Monospace)
                .desired_rows(5)
                .desired_width(f32::INFINITY)
                .hint_text("%scf\n  MaxIter 250\nend"),
        );

        ui.separator();
        ui.horizontal(|ui| {
            ui.label("QM 模板预设 (.json)");
            if ui.small_button("保存模板").clicked() {
                let path = PathBuf::from(format!(
                    "./orca_jobs/{}_preset.json",
                    self.orca_job.sanitized_job_name()
                ));
                match self.orca_job.save_json(&path) {
                    Ok(()) => {
                        self.status_hint = format!("已保存 QM 模板: {}", path.display());
                    }
                    Err(err) => {
                        self.status_hint = format!("保存模板失败: {err}");
                    }
                }
            }
            if ui.small_button("载入模板").clicked() {
                let path = PathBuf::from(format!(
                    "./orca_jobs/{}_preset.json",
                    self.orca_job.sanitized_job_name()
                ));
                match OrcaJobSpec::load_json(&path) {
                    Ok(loaded) => {
                        self.orca_job = loaded;
                        self.status_hint = format!("已载入 QM 模板: {}", path.display());
                    }
                    Err(err) => {
                        self.status_hint = format!("载入模板失败: {err}");
                    }
                }
            }
        });
    }
}
