use std::path::PathBuf;

use eframe::egui;
use orcaview_core::{CompoundNode, CompoundWorkflow, IssueSeverity};

use crate::app::OrcaViewApp;

impl OrcaViewApp {
    pub fn draw_compound_panel(&mut self, ctx: &egui::Context) {
        if !self.show_compound_panel {
            return;
        }

        let mut open = self.show_compound_panel;
        egui::Window::new("ORCA %compound 工作流编辑器 (循环 / 分支 / 多步脚本)")
            .open(&mut open)
            .resizable(true)
            .default_width(920.0)
            .default_height(600.0)
            .show(ctx, |ui| {
                // Top preset & identity bar
                ui.horizontal_wrapped(|ui| {
                    ui.label("脚本名");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.compound_workflow.name)
                            .desired_width(170.0),
                    );
                    ui.separator();
                    ui.label("实战模板:");
                    if ui.small_button("OptFreq→DLPNO-CCSD(T)").clicked() {
                        self.compound_workflow = CompoundWorkflow::preset_opt_freq_dlpno_gibbs();
                    }
                    if ui.small_button("For 构象循环筛选").clicked() {
                        self.compound_workflow = CompoundWorkflow::preset_conformer_loop_screen();
                    }
                    if ui.small_button("虚频自检重试循环").clicked() {
                        self.compound_workflow = CompoundWorkflow::preset_imag_freq_retry_loop();
                    }
                    if ui.small_button("反应物/TS 双态能垒").clicked() {
                        self.compound_workflow = CompoundWorkflow::preset_barrier_two_state();
                    }
                });

                ui.horizontal_wrapped(|ui| {
                    ui.label("核数");
                    ui.add(
                        egui::DragValue::new(&mut self.compound_workflow.nprocs).range(1..=256),
                    );
                    ui.label("单核内存 (MB)");
                    ui.add(
                        egui::DragValue::new(&mut self.compound_workflow.maxcore_mb)
                            .range(256..=32768)
                            .speed(64.0),
                    );
                    ui.separator();
                    ui.checkbox(
                        &mut self.compound_workflow.export_separate_cmp,
                        "导出独立 .cmp 脚本 (ORCA 6 推荐)",
                    );
                });

                ui.separator();

                ui.columns(2, |cols| {
                    // Left column: structured recursive block editor
                    cols[0].horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new("添加顶层块:").strong());
                        draw_add_node_buttons(ui, &mut self.compound_workflow.nodes);
                    });
                    cols[0].separator();

                    egui::ScrollArea::vertical()
                        .id_salt("compound_nodes_scroll")
                        .max_height(460.0)
                        .show(&mut cols[0], |ui| {
                            draw_node_list(ui, &mut self.compound_workflow.nodes, "root");
                        });

                    // Right column: validation + live preview + export
                    let issues = self.compound_workflow.validate();
                    let main_inp = self.compound_workflow.render_main_inp(&self.structure);
                    let cmp_script = if self.compound_workflow.export_separate_cmp {
                        Some(self.compound_workflow.render_cmp_script())
                    } else {
                        None
                    };

                    cols[1].horizontal(|ui| {
                        ui.label(egui::RichText::new("实时脚本预览").strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("复制 .inp").clicked() {
                                ctx.copy_text(main_inp.clone());
                                self.status_hint = "已复制 %compound 主 .inp 到剪贴板".into();
                            }
                            if let Some(cmp) = &cmp_script {
                                if ui.button("复制 .cmp").clicked() {
                                    ctx.copy_text(cmp.clone());
                                    self.status_hint = "已复制独立 .cmp 脚本到剪贴板".into();
                                }
                            }
                        });
                    });

                    if issues.is_empty() {
                        cols[1].colored_label(
                            egui::Color32::from_rgb(100, 220, 130),
                            "✓ Compound 语法与别名预检通过",
                        );
                    } else {
                        for issue in &issues {
                            let (col, pfx) = match issue.severity {
                                IssueSeverity::Error => (egui::Color32::from_rgb(255, 100, 100), "✖"),
                                IssueSeverity::Warning => (egui::Color32::from_rgb(245, 200, 70), "⚠"),
                            };
                            cols[1].colored_label(col, format!("{pfx} {}", issue.message));
                        }
                    }

                    if let Some(mut cmp_buf) = cmp_script {
                        let mut inp_buf = main_inp;
                        cols[1].small("主输入文件 (.inp):");
                        egui::ScrollArea::vertical()
                            .id_salt("compound_main_inp_scroll")
                            .max_height(110.0)
                            .show(&mut cols[1], |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut inp_buf)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(6),
                                );
                            });
                        cols[1].small("独立脚本文件 (.cmp):");
                        egui::ScrollArea::vertical()
                            .id_salt("compound_cmp_scroll")
                            .max_height(245.0)
                            .show(&mut cols[1], |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut cmp_buf)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(14),
                                );
                            });
                    } else {
                        let mut inp_buf = main_inp;
                        egui::ScrollArea::vertical()
                            .id_salt("compound_embedded_scroll")
                            .max_height(375.0)
                            .show(&mut cols[1], |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut inp_buf)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(20),
                                );
                            });
                    }

                    cols[1].separator();
                    cols[1].horizontal(|ui| {
                        ui.label("导出目录");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.job_export_dir)
                                .desired_width(180.0),
                        );
                        let has_err = issues.iter().any(|i| i.severity == IssueSeverity::Error);
                        if ui
                            .add_enabled(!has_err, egui::Button::new("📦 导出 Compound 任务目录"))
                            .clicked()
                        {
                            let parent = PathBuf::from(self.job_export_dir.trim());
                            match self
                                .compound_workflow
                                .export_bundle(&parent, &self.structure)
                            {
                                Ok(files) => {
                                    let stem = self.compound_workflow.sanitized_name();
                                    self.status_hint = format!(
                                        "已导出 %compound 目录 {}/{} ({} 个文件)",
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
                });
            });

        self.show_compound_panel = open;
    }
}

fn draw_add_node_buttons(ui: &mut egui::Ui, target: &mut Vec<CompoundNode>) {
    if ui.small_button("+ Step").clicked() {
        target.push(CompoundNode::Step {
            alias: format!("STEP_{}", target.len() + 1),
            keywords: "SP r2SCAN-3c TightSCF".into(),
            geom_file: String::new(),
            read_mos_step: String::new(),
            extra_blocks: String::new(),
        });
    }
    if ui.small_button("+ For").clicked() {
        target.push(CompoundNode::ForLoop {
            var: "i".into(),
            start: "0".into(),
            end: "3".into(),
            body: Vec::new(),
        });
    }
    if ui.small_button("+ If").clicked() {
        target.push(CompoundNode::IfBranch {
            condition: "dE < 5.0".into(),
            then_body: Vec::new(),
            else_body: Vec::new(),
        });
    }
    if ui.small_button("+ Read").clicked() {
        target.push(CompoundNode::ReadProperty {
            var_name: "E_val".into(),
            property: "DFT_TOTAL_EN".into(),
            step_ref: "1".into(),
        });
    }
    if ui.small_button("+ Var").clicked() {
        target.push(CompoundNode::VariableDecl {
            names: "x, y".into(),
        });
    }
    if ui.small_button("+ 公式").clicked() {
        target.push(CompoundNode::Assign {
            lhs: "dE".into(),
            expr: "(E2 - E1) * 627.5095".into(),
        });
    }
    if ui.small_button("+ Print").clicked() {
        target.push(CompoundNode::Print {
            format_str: "Result = %.4f\\n".into(),
            args: "dE".into(),
        });
    }
    if ui.small_button("+ Raw").clicked() {
        target.push(CompoundNode::RawSnippet {
            code: "# custom ORCA compound snippet".into(),
        });
    }
}

fn draw_node_list(ui: &mut egui::Ui, nodes: &mut Vec<CompoundNode>, id_prefix: &str) {
    let mut remove_idx: Option<usize> = None;
    let mut move_up: Option<usize> = None;
    let mut move_down: Option<usize> = None;
    let len = nodes.len();

    for (idx, node) in nodes.iter_mut().enumerate() {
        let node_id = format!("{id_prefix}_{idx}");
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("#{} {}", idx + 1, node.kind_label())).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").clicked() {
                        remove_idx = Some(idx);
                    }
                    if idx + 1 < len && ui.small_button("↓").clicked() {
                        move_down = Some(idx);
                    }
                    if idx > 0 && ui.small_button("↑").clicked() {
                        move_up = Some(idx);
                    }
                });
            });

            match node {
                CompoundNode::VariableDecl { names } => {
                    ui.horizontal(|ui| {
                        ui.label("Variable");
                        ui.add(egui::TextEdit::singleline(names).desired_width(f32::INFINITY));
                    });
                }
                CompoundNode::Step {
                    alias,
                    keywords,
                    geom_file,
                    read_mos_step,
                    extra_blocks,
                } => {
                    ui.horizontal(|ui| {
                        ui.label("别名");
                        ui.add(
                            egui::TextEdit::singleline(alias)
                                .desired_width(90.0)
                                .hint_text("可选"),
                        );
                        ui.label("!");
                        ui.add(egui::TextEdit::singleline(keywords).desired_width(f32::INFINITY));
                    });
                    ui.horizontal(|ui| {
                        ui.label("构型文件");
                        ui.add(
                            egui::TextEdit::singleline(geom_file)
                                .desired_width(120.0)
                                .hint_text("继承上步留空"),
                        );
                        ui.label("ReadMOs");
                        ui.add(
                            egui::TextEdit::singleline(read_mos_step)
                                .desired_width(70.0)
                                .hint_text("步号/别名"),
                        );
                    });
                    ui.add(
                        egui::TextEdit::multiline(extra_blocks)
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .hint_text("可选附加 %block（如 %geom ... end）"),
                    );
                }
                CompoundNode::ReadProperty {
                    var_name,
                    property,
                    step_ref,
                } => {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(var_name).desired_width(70.0));
                        ui.label("=");
                        ui.add(egui::TextEdit::singleline(property).desired_width(145.0));
                        ui.label("[");
                        ui.add(egui::TextEdit::singleline(step_ref).desired_width(70.0));
                        ui.label("]");
                    });
                }
                CompoundNode::Assign { lhs, expr } => {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(lhs).desired_width(80.0));
                        ui.label("=");
                        ui.add(egui::TextEdit::singleline(expr).desired_width(f32::INFINITY));
                    });
                }
                CompoundNode::Print { format_str, args } => {
                    ui.horizontal(|ui| {
                        ui.label("格式");
                        ui.add(egui::TextEdit::singleline(format_str).desired_width(190.0));
                        ui.label("参数");
                        ui.add(egui::TextEdit::singleline(args).desired_width(f32::INFINITY));
                    });
                }
                CompoundNode::ForLoop {
                    var,
                    start,
                    end,
                    body,
                } => {
                    ui.horizontal(|ui| {
                        ui.label("For");
                        ui.add(egui::TextEdit::singleline(var).desired_width(40.0));
                        ui.label("From");
                        ui.add(egui::TextEdit::singleline(start).desired_width(40.0));
                        ui.label("To");
                        ui.add(egui::TextEdit::singleline(end).desired_width(40.0));
                    });
                    ui.indent(format!("{node_id}_for_body"), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.small("循环体内添加:");
                            draw_add_node_buttons(ui, body);
                        });
                        draw_node_list(ui, body, &format!("{node_id}_for"));
                    });
                }
                CompoundNode::IfBranch {
                    condition,
                    then_body,
                    else_body,
                } => {
                    ui.horizontal(|ui| {
                        ui.label("If (");
                        ui.add(egui::TextEdit::singleline(condition).desired_width(200.0));
                        ui.label(") Then");
                    });
                    ui.indent(format!("{node_id}_then"), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.small("Then 分支:");
                            draw_add_node_buttons(ui, then_body);
                        });
                        draw_node_list(ui, then_body, &format!("{node_id}_then"));
                    });
                    ui.indent(format!("{node_id}_else"), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.small("Else 分支 (可选):");
                            draw_add_node_buttons(ui, else_body);
                        });
                        draw_node_list(ui, else_body, &format!("{node_id}_else"));
                    });
                }
                CompoundNode::RawSnippet { code } => {
                    ui.add(
                        egui::TextEdit::multiline(code)
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    );
                }
            }
        });
    }

    if let Some(i) = remove_idx {
        nodes.remove(i);
    } else if let Some(i) = move_up {
        nodes.swap(i - 1, i);
    } else if let Some(i) = move_down {
        nodes.swap(i, i + 1);
    }
}
