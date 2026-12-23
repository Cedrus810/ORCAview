use std::path::PathBuf;

use eframe::egui;
use orcaview_core::{
    IssueSeverity, OrcaJobSpec, QmmmBundleOptions, QmmmChargeScheme, QmmmEmbedding, QmmmIndexStyle, QmmmScheme,
    QmmmTaskKind,
};

use crate::app::OrcaViewApp;
use crate::worker_ui::OpiInput;

impl OrcaViewApp {
    pub fn draw_qmmm_job_generator_panel(&mut self, ctx: &egui::Context) {
        if !self.show_qmmm_job_generator {
            return;
        }

        let mut open = self.show_qmmm_job_generator;
        egui::Window::new("ORCA QM/MM 任务生成器")
            .open(&mut open)
            .resizable(true)
            .default_width(860.0)
            .default_height(560.0)
            .show(ctx, |ui| {
                // Top summary bar
                let rc = self.qmmm.region_counts(&self.structure);
                let n_bound = self.qmmm.boundary_bonds(&self.structure).len();
                ui.horizontal_wrapped(|ui| {
                    ui.label("任务名");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.qmmm_job.job_name)
                            .desired_width(160.0)
                            .hint_text("protein_qmmm"),
                    );
                    ui.separator();
                    ui.small(format!(
                        "分区: 活动QM {} | 固定QM {} | 活动MM {} | 跨区键 {}",
                        rc.qm_active, rc.qm_fixed, rc.mm_active, n_bound
                    ));
                    if ui.small_button("编辑分区...").clicked() {
                        self.show_qmmm_panel = true;
                    }
                });

                ui.separator();

                ui.columns(2, |cols| {
                    // Left column: multiscale parameters
                    egui::ScrollArea::vertical()
                        .id_salt("qmmm_gen_left_scroll")
                        .max_height(455.0)
                        .show(&mut cols[0], |ui| {
                            ui.label(egui::RichText::new("1. 多尺度层级架构").strong());
                            for &scheme in QmmmScheme::ALL {
                                ui.radio_value(
                                    &mut self.qmmm_job.scheme,
                                    scheme,
                                    scheme.label(),
                                );
                            }

                            ui.separator();
                            ui.label(egui::RichText::new("2. 任务类型与理论水平").strong());
                            ui.horizontal(|ui| {
                                ui.label("任务");
                                egui::ComboBox::from_id_salt("qmmm_task_kind")
                                    .selected_text(self.qmmm_job.task.label())
                                    .width(180.0)
                                    .show_ui(ui, |ui| {
                                        for &t in QmmmTaskKind::ALL {
                                            ui.selectable_value(
                                                &mut self.qmmm_job.task,
                                                t,
                                                t.label(),
                                            );
                                        }
                                    });
                            });

                            ui.horizontal_wrapped(|ui| {
                                ui.label("高层 QM:");
                                for &m in ["r2SCAN-3c", "B97-3c", "B3LYP", "PBE0", "wB97X-D3BJ"]
                                    .iter()
                                {
                                    if ui
                                        .selectable_label(self.qmmm_job.qm_method == m, m)
                                        .clicked()
                                    {
                                        self.qmmm_job.qm_method = m.to_string();
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("QM 方法");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.qmmm_job.qm_method)
                                        .desired_width(130.0),
                                );
                                let bundles = self.qmmm_job.qm_method_bundles_basis();
                                ui.add_enabled_ui(!bundles, |ui| {
                                    ui.label("基组");
                                    egui::ComboBox::from_id_salt("qmmm_qm_basis")
                                        .selected_text(&self.qmmm_job.qm_basis)
                                        .width(110.0)
                                        .show_ui(ui, |ui| {
                                            for &b in OrcaJobSpec::COMMON_BASIS_SETS {
                                                ui.selectable_value(
                                                    &mut self.qmmm_job.qm_basis,
                                                    b.to_string(),
                                                    b,
                                                );
                                            }
                                        });
                                });
                            });

                            if self.qmmm_job.scheme == QmmmScheme::QmQm2 {
                                ui.horizontal(|ui| {
                                    ui.label("低层 QM2 方法");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.qmmm_job.qm2_method)
                                            .desired_width(140.0),
                                    );
                                });
                            }

                            ui.horizontal(|ui| {
                                ui.label("QM Charge");
                                ui.add(
                                    egui::DragValue::new(&mut self.qmmm.qm_charge).range(-20..=20),
                                );
                                ui.label("QM Mult");
                                ui.add(
                                    egui::DragValue::new(&mut self.qmmm.qm_multiplicity)
                                        .range(1..=11),
                                );
                            });
                            if !self.qmmm.qm_atoms.is_empty() {
                                let bd = self.qmmm.estimate_qm_charge(&self.structure);
                                ui.horizontal_wrapped(|ui| {
                                    ui.small(format!("残基核算: {}", bd.summary_line()));
                                    if self.qmmm.qm_charge != bd.total_charge
                                        && ui
                                            .small_button(format!("采用 {:+}", bd.total_charge))
                                            .clicked()
                                    {
                                        self.qmmm.qm_charge = bd.total_charge;
                                    }
                                });
                                if self.qmmm.qm_charge != bd.total_charge {
                                    ui.colored_label(
                                        egui::Color32::from_rgb(255, 110, 90),
                                        format!(
                                            "⚠ 手填 QM Charge ({:+}) 与残基核算 ({:+}) 不一致",
                                            self.qmmm.qm_charge, bd.total_charge
                                        ),
                                    );
                                }
                            }

                            if matches!(
                                self.qmmm_job.scheme,
                                QmmmScheme::QmXtb | QmmmScheme::QmQm2
                            ) {
                                ui.horizontal(|ui| {
                                    ui.label("体系总电荷 (Charge_Total)");
                                    ui.add(
                                        egui::DragValue::new(&mut self.qmmm_job.total_system_charge)
                                            .range(-50..=50),
                                    );
                                    ui.label("总多重度");
                                    ui.add(
                                        egui::DragValue::new(&mut self.qmmm_job.total_system_mult)
                                            .range(1..=11),
                                    );
                                });
                            }

                            ui.separator();
                            if self.qmmm_job.scheme == QmmmScheme::QmCluster {
                                ui.label(egui::RichText::new("3. QM Cluster 封端设置").strong());
                                ui.checkbox(
                                    &mut self.qmmm_job.freeze_cluster_link_h,
                                    "自动冻结所有封端氢 (%geom Constraints)",
                                );
                                ui.horizontal(|ui| {
                                    ui.label("封端 H 键长 (Å)");
                                    ui.add(
                                        egui::Slider::new(
                                            &mut self.qmmm_job.link_h_distance_angstrom,
                                            0.95..=1.20,
                                        )
                                        .step_by(0.01),
                                    );
                                });
                            } else {
                                ui.label(egui::RichText::new("3. 嵌入、边界与索引编码").strong());
                                if self.qmmm_job.scheme == QmmmScheme::Qmmm {
                                    ui.horizontal(|ui| {
                                        ui.radio_value(
                                            &mut self.qmmm_job.embedding,
                                            QmmmEmbedding::Electrostatic,
                                            QmmmEmbedding::Electrostatic.label(),
                                        );
                                        ui.radio_value(
                                            &mut self.qmmm_job.embedding,
                                            QmmmEmbedding::Mechanical,
                                            QmmmEmbedding::Mechanical.label(),
                                        );
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label("边界电荷处理 (ChargeAlteration)");
                                        egui::ComboBox::from_id_salt("qmmm_charge_scheme")
                                            .selected_text(self.qmmm_job.charge_scheme.keyword())
                                            .width(90.0)
                                            .show_ui(ui, |ui| {
                                                for &cs in QmmmChargeScheme::ALL {
                                                    ui.selectable_value(
                                                        &mut self.qmmm_job.charge_scheme,
                                                        cs,
                                                        cs.keyword(),
                                                    );
                                                }
                                            });
                                    });
                                }
                                ui.horizontal(|ui| {
                                    ui.radio_value(
                                        &mut self.qmmm_job.index_style,
                                        QmmmIndexStyle::CompactRanges,
                                        QmmmIndexStyle::CompactRanges.label(),
                                    );
                                });
                                ui.horizontal(|ui| {
                                    ui.radio_value(
                                        &mut self.qmmm_job.index_style,
                                        QmmmIndexStyle::PdbColumns,
                                        QmmmIndexStyle::PdbColumns.label(),
                                    );
                                });
                            }

                            ui.separator();
                            ui.label(egui::RichText::new("4. 并行资源").strong());
                            ui.horizontal(|ui| {
                                ui.label("核数");
                                ui.add(
                                    egui::DragValue::new(&mut self.qmmm_job.nprocs).range(1..=256),
                                );
                                ui.label("单核内存 (MB)");
                                ui.add(
                                    egui::DragValue::new(&mut self.qmmm_job.maxcore_mb)
                                        .range(256..=32768)
                                        .speed(64.0),
                                );
                            });
                            ui.small(format!(
                                "预计总内存: {:.2} GB（实际峰值常约 {:.2} GB）",
                                self.qmmm_job.total_memory_gb(),
                                self.qmmm_job.total_memory_gb() * 1.25
                            ));
                            ui.checkbox(&mut self.qmmm_job.tight_scf, "TightSCF");

                            ui.add_space(4.0);
                            ui.label("追加 %qmmm 自定义行");
                            ui.add(
                                egui::TextEdit::multiline(&mut self.qmmm_job.extra_qmmm_lines)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("例如: ExtendActiveRegion 5.0"),
                            );
                        });

                    // Right column: live validation + preview + bundle export
                    let issues = self.qmmm_job.validate(&self.structure, &self.qmmm);
                    self.worker.ensure_env(ctx);
                    let fields = self.qmmm_job.input_fields(&self.structure, &self.qmmm);
                    cols[1].horizontal(|ui| {
                        ui.label("输入由");
                        ui.radio_value(&mut self.worker.use_opi_input, false, "内置生成器");
                        ui.add_enabled_ui(fields.is_some(), |ui| {
                            ui.radio_value(&mut self.worker.use_opi_input, true, "OPI")
                                .on_disabled_hover_text("QM Cluster 没有 %qmmm 块，使用内置生成器");
                        });
                    });
                    // Preview, copy and export below all use this one text.
                    let opi = match fields {
                        Some(fields) if self.worker.use_opi_input => {
                            Some(self.worker.opi_input(ctx, fields))
                        }
                        _ => None,
                    };
                    let waiting = matches!(opi, Some(OpiInput::Waiting));
                    let preview_text = match opi {
                        Some(OpiInput::Ready(text)) => text,
                        Some(OpiInput::Waiting) => "# 正在通过 OPI 生成…".into(),
                        other => {
                            if let Some(OpiInput::Failed(err)) = other {
                                cols[1].colored_label(
                                    egui::Color32::from_rgb(245, 200, 70),
                                    format!("⚠ OPI 不可用，已改用内置生成器：{err}"),
                                );
                            }
                            self.qmmm_job.render_orca_input(&self.structure, &self.qmmm)
                        }
                    };
                    let export_text = preview_text.clone();

                    cols[1].horizontal(|ui| {
                        ui.label(egui::RichText::new("实时 ORCA QM/MM .inp 预览").strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("复制 .inp").clicked() {
                                ctx.copy_text(preview_text.clone());
                                self.status_hint = "已复制 QM/MM 输入到剪贴板".into();
                            }
                        });
                    });

                    if issues.is_empty() {
                        cols[1].colored_label(
                            egui::Color32::from_rgb(100, 220, 130),
                            "✓ QM/MM 预检通过（电荷/奇偶/方法配置有效）",
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("qmmm_gen_issues_scroll")
                            .max_height(90.0)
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

                    let mut preview_buf = preview_text;
                    egui::ScrollArea::vertical()
                        .id_salt("qmmm_gen_preview_scroll")
                        .max_height(280.0)
                        .show(&mut cols[1], |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut preview_buf)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(16),
                            );
                        });

                    cols[1].separator();
                    cols[1].horizontal(|ui| {
                        ui.label("导出目录");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.job_export_dir)
                                .desired_width(180.0)
                                .hint_text("./orca_jobs"),
                        );
                        let has_err = issues.iter().any(|i| i.severity == IssueSeverity::Error);
                        if ui
                            .add_enabled(
                                !has_err && !waiting,
                                egui::Button::new("📦 打包导出 QM/MM 目录"),
                            )
                            .clicked()
                        {
                            let parent = PathBuf::from(self.job_export_dir.trim());
                            let options = QmmmBundleOptions {
                                input_text: Some(&export_text),
                                orca_path: self.worker.orca_path(),
                            };
                            match self.qmmm_job.export_bundle_with(
                                &parent,
                                &self.structure,
                                &self.qmmm,
                                options,
                            ) {
                                Ok(files) => {
                                    let stem = self.qmmm_job.sanitized_job_name();
                                    self.status_hint = format!(
                                        "已打包导出 QM/MM 任务目录 {}/{} ({} 个文件)",
                                        parent.display(),
                                        stem,
                                        files.len()
                                    );
                                }
                                Err(err) => {
                                    self.status_hint = format!("QM/MM 打包导出失败: {err}");
                                }
                            }
                        }
                    });
                    let stem = self.qmmm_job.sanitized_job_name();
                    let coord_file = if self.qmmm_job.scheme == QmmmScheme::QmCluster {
                        format!("{stem}_cluster.xyz")
                    } else {
                        format!("{stem}.pdb")
                    };
                    cols[1].small(format!(
                        "打包内容: {stem}.inp + {coord_file} + {stem}_atom_map.json + run_orca.sh"
                    ));
                });
            });

        self.show_qmmm_job_generator = open;
    }
}
