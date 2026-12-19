use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::io::xyz::write_xyz;
use crate::{IssueSeverity, OrcaValidationIssue, Structure};

/// Recursive AST node for ORCA's `%compound` / `.cmp` scripting language.
/// Supports `New_Step`, `Read`, `Variable`, `For ... Do ... EndFor`, `If ... Then ... Else ... EndIf`,
/// arithmetic expressions, `Print`, and raw user snippets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CompoundNode {
    VariableDecl {
        names: String,
    },
    Step {
        alias: String,
        keywords: String,
        geom_file: String,
        read_mos_step: String,
        extra_blocks: String,
    },
    ReadProperty {
        var_name: String,
        property: String,
        step_ref: String,
    },
    Assign {
        lhs: String,
        expr: String,
    },
    Print {
        format_str: String,
        args: String,
    },
    ForLoop {
        var: String,
        start: String,
        end: String,
        body: Vec<CompoundNode>,
    },
    IfBranch {
        condition: String,
        then_body: Vec<CompoundNode>,
        else_body: Vec<CompoundNode>,
    },
    RawSnippet {
        code: String,
    },
}

impl CompoundNode {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::VariableDecl { .. } => "变量声明 (Variable)",
            Self::Step { .. } => "计算步骤 (New_Step)",
            Self::ReadProperty { .. } => "读取属性 (Read)",
            Self::Assign { .. } => "公式计算 (Assign)",
            Self::Print { .. } => "打印输出 (Print)",
            Self::ForLoop { .. } => "循环体 (For ... EndFor)",
            Self::IfBranch { .. } => "条件分支 (If ... EndIf)",
            Self::RawSnippet { .. } => "自定义脚本 (Raw)",
        }
    }

    fn render_into(&self, indent: usize, out: &mut Vec<String>) {
        let pad = "  ".repeat(indent);
        match self {
            Self::VariableDecl { names } => {
                let n = names.trim();
                if !n.is_empty() {
                    out.push(format!("{pad}Variable {n};"));
                }
            }
            Self::Step {
                alias,
                keywords,
                geom_file,
                read_mos_step,
                extra_blocks,
            } => {
                out.push(format!("{pad}New_Step"));
                if !keywords.trim().is_empty() {
                    out.push(format!("{pad}  ! {}", keywords.trim()));
                }
                if !geom_file.trim().is_empty() {
                    out.push(format!("{pad}  * xyzfile 0 1 {}", geom_file.trim()));
                }
                if !read_mos_step.trim().is_empty() {
                    out.push(format!("{pad}  ReadMOs({});", read_mos_step.trim()));
                }
                for line in extra_blocks.lines() {
                    if !line.trim().is_empty() {
                        out.push(format!("{pad}  {}", line.trim()));
                    }
                }
                out.push(format!("{pad}Step_End"));
                if !alias.trim().is_empty() {
                    out.push(format!("{pad}Alias_Step {}", alias.trim()));
                }
            }
            Self::ReadProperty {
                var_name,
                property,
                step_ref,
            } => {
                out.push(format!(
                    "{pad}Read {} = {}[{}];",
                    var_name.trim(),
                    property.trim(),
                    step_ref.trim()
                ));
            }
            Self::Assign { lhs, expr } => {
                out.push(format!("{pad}{} = {};", lhs.trim(), expr.trim()));
            }
            Self::Print { format_str, args } => {
                if args.trim().is_empty() {
                    out.push(format!("{pad}Print(\"{}\");", format_str));
                } else {
                    out.push(format!("{pad}Print(\"{}\", {});", format_str, args.trim()));
                }
            }
            Self::ForLoop {
                var,
                start,
                end,
                body,
            } => {
                out.push(format!(
                    "{pad}For {} From {} To {} Do",
                    var.trim(),
                    start.trim(),
                    end.trim()
                ));
                for child in body {
                    child.render_into(indent + 1, out);
                }
                out.push(format!("{pad}EndFor"));
            }
            Self::IfBranch {
                condition,
                then_body,
                else_body,
            } => {
                out.push(format!("{pad}If ({}) Then", condition.trim()));
                for child in then_body {
                    child.render_into(indent + 1, out);
                }
                if !else_body.is_empty() {
                    out.push(format!("{pad}Else"));
                    for child in else_body {
                        child.render_into(indent + 1, out);
                    }
                }
                out.push(format!("{pad}EndIf"));
            }
            Self::RawSnippet { code } => {
                for line in code.lines() {
                    out.push(format!("{pad}{line}"));
                }
            }
        }
    }

    fn collect_issues(&self, aliases: &mut HashSet<String>, out: &mut Vec<OrcaValidationIssue>) {
        match self {
            Self::Step {
                alias, keywords, ..
            } => {
                if keywords.trim().is_empty() {
                    out.push(OrcaValidationIssue {
                        severity: IssueSeverity::Warning,
                        message: format!("步骤 '{}' 的 `!` 关键字为空。", alias.trim()),
                    });
                }
                let a = alias.trim();
                if !a.is_empty() && !aliases.insert(a.to_string()) {
                    out.push(OrcaValidationIssue {
                        severity: IssueSeverity::Error,
                        message: format!("步骤别名 Alias_Step '{a}' 重复，ORCA 要求别名唯一。"),
                    });
                }
            }
            Self::ForLoop {
                var,
                start,
                end,
                body,
            } => {
                if var.trim().is_empty() || start.trim().is_empty() || end.trim().is_empty() {
                    out.push(OrcaValidationIssue {
                        severity: IssueSeverity::Error,
                        message: "For 循环的变量名、起点或终点不能为空。".into(),
                    });
                }
                if body.is_empty() {
                    out.push(OrcaValidationIssue {
                        severity: IssueSeverity::Warning,
                        message: format!("For {} 循环体为空。", var.trim()),
                    });
                }
                for child in body {
                    child.collect_issues(aliases, out);
                }
            }
            Self::IfBranch {
                condition,
                then_body,
                else_body,
            } => {
                if condition.trim().is_empty() {
                    out.push(OrcaValidationIssue {
                        severity: IssueSeverity::Error,
                        message: "If 条件分支的条件表达式不能为空。".into(),
                    });
                }
                for child in then_body {
                    child.collect_issues(aliases, out);
                }
                for child in else_body {
                    child.collect_issues(aliases, out);
                }
            }
            Self::ReadProperty {
                var_name,
                property,
                step_ref,
            } => {
                if var_name.trim().is_empty()
                    || property.trim().is_empty()
                    || step_ref.trim().is_empty()
                {
                    out.push(OrcaValidationIssue {
                        severity: IssueSeverity::Error,
                        message: "Read 语句的变量名、属性名和步骤引用均不能为空。".into(),
                    });
                }
            }
            _ => {}
        }
    }
}

/// Complete ORCA `%compound` / `.cmp` workflow specification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompoundWorkflow {
    pub name: String,
    pub nprocs: u32,
    pub maxcore_mb: u32,
    /// If true, exports an external `<name>.cmp` script and references `%compound "<name>.cmp"` in `.inp`.
    pub export_separate_cmp: bool,
    pub nodes: Vec<CompoundNode>,
}

impl Default for CompoundWorkflow {
    fn default() -> Self {
        Self::preset_opt_freq_dlpno_gibbs()
    }
}

impl CompoundWorkflow {
    /// Template 1: Opt+Freq (r2SCAN-3c) -> DLPNO-CCSD(T) SP -> Automatic Gibbs free energy.
    pub fn preset_opt_freq_dlpno_gibbs() -> Self {
        Self {
            name: "opt_freq_dlpno_gibbs".into(),
            nprocs: 8,
            maxcore_mb: 2500,
            export_separate_cmp: false,
            nodes: vec![
                CompoundNode::VariableDecl {
                    names: "E_low, G_low, G_corr, E_high, G_final".into(),
                },
                CompoundNode::Step {
                    alias: "OPT_FREQ".into(),
                    keywords: "Opt Freq r2SCAN-3c TightSCF".into(),
                    geom_file: String::new(),
                    read_mos_step: String::new(),
                    extra_blocks: String::new(),
                },
                CompoundNode::ReadProperty {
                    var_name: "E_low".into(),
                    property: "DFT_TOTAL_EN".into(),
                    step_ref: "OPT_FREQ".into(),
                },
                CompoundNode::ReadProperty {
                    var_name: "G_low".into(),
                    property: "THERMO_FREE_ENERGY_G".into(),
                    step_ref: "OPT_FREQ".into(),
                },
                CompoundNode::Assign {
                    lhs: "G_corr".into(),
                    expr: "G_low - E_low".into(),
                },
                CompoundNode::Step {
                    alias: "SP_CCSDT".into(),
                    keywords: "DLPNO-CCSD(T) def2-TZVPP AutoAux TightSCF".into(),
                    geom_file: String::new(),
                    read_mos_step: String::new(),
                    extra_blocks: String::new(),
                },
                CompoundNode::ReadProperty {
                    var_name: "E_high".into(),
                    property: "MDCI_TOTAL_EN".into(),
                    step_ref: "SP_CCSDT".into(),
                },
                CompoundNode::Assign {
                    lhs: "G_final".into(),
                    expr: "E_high + G_corr".into(),
                },
                CompoundNode::Print {
                    format_str: "Final Gibbs Free Energy = %.6f Eh (G_corr = %.6f Eh)\\n".into(),
                    args: "G_final, G_corr".into(),
                },
            ],
        }
    }

    /// Template 2: Conformer screening loop (`For` + `If` energy cutoff -> high-level SP).
    pub fn preset_conformer_loop_screen() -> Self {
        Self {
            name: "conformer_screen_loop".into(),
            nprocs: 8,
            maxcore_mb: 2000,
            export_separate_cmp: true,
            nodes: vec![
                CompoundNode::VariableDecl {
                    names: "i, E_ref, E_cur, dE_kcal, E_sp".into(),
                },
                CompoundNode::Assign {
                    lhs: "E_ref".into(),
                    expr: "0.0".into(),
                },
                CompoundNode::ForLoop {
                    var: "i".into(),
                    start: "0".into(),
                    end: "4".into(),
                    body: vec![
                        CompoundNode::Step {
                            alias: String::new(),
                            keywords: "Opt r2SCAN-3c TightSCF".into(),
                            geom_file: "conf_&{i}.xyz".into(),
                            read_mos_step: String::new(),
                            extra_blocks: String::new(),
                        },
                        CompoundNode::ReadProperty {
                            var_name: "E_cur".into(),
                            property: "DFT_TOTAL_EN".into(),
                            step_ref: "1".into(),
                        },
                        CompoundNode::IfBranch {
                            condition: "i == 0".into(),
                            then_body: vec![CompoundNode::Assign {
                                lhs: "E_ref".into(),
                                expr: "E_cur".into(),
                            }],
                            else_body: Vec::new(),
                        },
                        CompoundNode::Assign {
                            lhs: "dE_kcal".into(),
                            expr: "(E_cur - E_ref) * 627.5095".into(),
                        },
                        CompoundNode::IfBranch {
                            condition: "dE_kcal < 5.0".into(),
                            then_body: vec![
                                CompoundNode::Step {
                                    alias: String::new(),
                                    keywords: "wB97M-V def2-TZVPP RIJCOSX def2/J TightSCF".into(),
                                    geom_file: String::new(),
                                    read_mos_step: String::new(),
                                    extra_blocks: String::new(),
                                },
                                CompoundNode::ReadProperty {
                                    var_name: "E_sp".into(),
                                    property: "DFT_TOTAL_EN".into(),
                                    step_ref: "2".into(),
                                },
                                CompoundNode::Print {
                                    format_str: "Conf %d passed (dE=%.2f kcal/mol) -> E_sp=%.6f Eh\\n"
                                        .into(),
                                    args: "i, dE_kcal, E_sp".into(),
                                },
                            ],
                            else_body: vec![CompoundNode::Print {
                                format_str: "Conf %d skipped (dE=%.2f kcal/mol)\\n".into(),
                                args: "i, dE_kcal".into(),
                            }],
                        },
                    ],
                },
            ],
        }
    }

    /// Template 3: Imaginary frequency self-check retry loop (`For` + `If nImag > 0`).
    pub fn preset_imag_freq_retry_loop() -> Self {
        Self {
            name: "imag_freq_auto_retry".into(),
            nprocs: 8,
            maxcore_mb: 2000,
            export_separate_cmp: false,
            nodes: vec![
                CompoundNode::VariableDecl {
                    names: "iter, nImag".into(),
                },
                CompoundNode::Step {
                    alias: "INIT_OPT".into(),
                    keywords: "Opt Freq r2SCAN-3c TightSCF".into(),
                    geom_file: String::new(),
                    read_mos_step: String::new(),
                    extra_blocks: String::new(),
                },
                CompoundNode::ReadProperty {
                    var_name: "nImag".into(),
                    property: "THERMO_NUM_IMAG_FREQS".into(),
                    step_ref: "INIT_OPT".into(),
                },
                CompoundNode::ForLoop {
                    var: "iter".into(),
                    start: "1".into(),
                    end: "3".into(),
                    body: vec![CompoundNode::IfBranch {
                        condition: "nImag > 0".into(),
                        then_body: vec![
                            CompoundNode::Print {
                                format_str: "Iter %d: found %d imaginary modes, tightening Opt...\\n"
                                    .into(),
                                args: "iter, nImag".into(),
                            },
                            CompoundNode::Step {
                                alias: String::new(),
                                keywords: "VeryTightOpt Freq r2SCAN-3c DEFGRID3 TightSCF".into(),
                                geom_file: String::new(),
                                read_mos_step: String::new(),
                                extra_blocks: String::new(),
                            },
                        ],
                        else_body: Vec::new(),
                    }],
                },
            ],
        }
    }

    /// Template 4: Reactant vs TS activation barrier (`dE‡` and `dG‡` in kcal/mol).
    pub fn preset_barrier_two_state() -> Self {
        Self {
            name: "activation_barrier".into(),
            nprocs: 8,
            maxcore_mb: 2500,
            export_separate_cmp: true,
            nodes: vec![
                CompoundNode::VariableDecl {
                    names: "E_r, G_r, E_ts, G_ts, dE_barrier, dG_barrier".into(),
                },
                CompoundNode::Step {
                    alias: "REACTANT".into(),
                    keywords: "Opt Freq r2SCAN-3c TightSCF".into(),
                    geom_file: "reactant.xyz".into(),
                    read_mos_step: String::new(),
                    extra_blocks: String::new(),
                },
                CompoundNode::ReadProperty {
                    var_name: "E_r".into(),
                    property: "DFT_TOTAL_EN".into(),
                    step_ref: "REACTANT".into(),
                },
                CompoundNode::ReadProperty {
                    var_name: "G_r".into(),
                    property: "THERMO_FREE_ENERGY_G".into(),
                    step_ref: "REACTANT".into(),
                },
                CompoundNode::Step {
                    alias: "TS_STATE".into(),
                    keywords: "OptTS Freq r2SCAN-3c TightSCF".into(),
                    geom_file: "ts.xyz".into(),
                    read_mos_step: String::new(),
                    extra_blocks: "%geom\n  Calc_Hess true\nend".into(),
                },
                CompoundNode::ReadProperty {
                    var_name: "E_ts".into(),
                    property: "DFT_TOTAL_EN".into(),
                    step_ref: "TS_STATE".into(),
                },
                CompoundNode::ReadProperty {
                    var_name: "G_ts".into(),
                    property: "THERMO_FREE_ENERGY_G".into(),
                    step_ref: "TS_STATE".into(),
                },
                CompoundNode::Assign {
                    lhs: "dE_barrier".into(),
                    expr: "(E_ts - E_r) * 627.5095".into(),
                },
                CompoundNode::Assign {
                    lhs: "dG_barrier".into(),
                    expr: "(G_ts - G_r) * 627.5095".into(),
                },
                CompoundNode::Print {
                    format_str: "Barrier: dE# = %.2f kcal/mol, dG# = %.2f kcal/mol\\n".into(),
                    args: "dE_barrier, dG_barrier".into(),
                },
            ],
        }
    }

    pub fn sanitized_name(&self) -> String {
        let stem: String = self
            .name
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if stem.is_empty() {
            "compound_job".into()
        } else {
            stem
        }
    }

    pub fn validate(&self) -> Vec<OrcaValidationIssue> {
        let mut issues = Vec::new();
        if self.nodes.is_empty() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "工作流为空，请至少添加一个步骤或载入预设模板。".into(),
            });
            return issues;
        }
        let mut aliases = HashSet::new();
        for node in &self.nodes {
            node.collect_issues(&mut aliases, &mut issues);
        }
        issues
    }

    /// Render the `.cmp` body lines (without outer `%compound ... end`).
    pub fn render_cmp_script(&self) -> String {
        let mut lines = vec![format!(
            "# ORCA Compound script generated by ORCAview ({})",
            self.sanitized_name()
        )];
        for node in &self.nodes {
            node.render_into(0, &mut lines);
        }
        lines.push("End".into());
        lines.push(String::new());
        lines.join("\n")
    }

    /// Render the main `.inp` file (either embedding `%compound ... end` or referencing `<name>.cmp`).
    pub fn render_main_inp(&self, structure: &Structure) -> String {
        let stem = self.sanitized_name();
        let mut lines = vec![format!(
            "# ORCA Compound workflow generated by ORCAview ({stem})"
        )];
        if self.nprocs > 1 {
            lines.push(format!("%pal nprocs {} end", self.nprocs));
        }
        lines.push(format!("%maxcore {}", self.maxcore_mb.max(256)));
        lines.push(String::new());

        if structure.atom_count() > 0 {
            lines.push(format!(
                "* xyzfile {} {} {stem}.xyz",
                structure.charge,
                structure.multiplicity.max(1)
            ));
            lines.push(String::new());
        }

        if self.export_separate_cmp {
            lines.push(format!("%compound \"{stem}.cmp\""));
        } else {
            lines.push("%compound".into());
            for node in &self.nodes {
                node.render_into(1, &mut lines);
            }
            lines.push("end".into());
        }
        lines.push(String::new());
        lines.join("\n")
    }

    /// Export complete job directory `<parent_dir>/<name>/`.
    pub fn export_bundle(
        &self,
        parent_dir: &Path,
        structure: &Structure,
    ) -> std::io::Result<Vec<PathBuf>> {
        let stem = self.sanitized_name();
        let dir = parent_dir.join(&stem);
        std::fs::create_dir_all(&dir)?;

        let mut written = Vec::new();
        let inp_path = dir.join(format!("{stem}.inp"));
        std::fs::write(&inp_path, self.render_main_inp(structure))?;
        written.push(inp_path);

        if self.export_separate_cmp {
            let cmp_path = dir.join(format!("{stem}.cmp"));
            std::fs::write(&cmp_path, self.render_cmp_script())?;
            written.push(cmp_path);
        }
        if structure.atom_count() > 0 {
            let xyz_path = dir.join(format!("{stem}.xyz"));
            std::fs::write(&xyz_path, write_xyz(structure))?;
            written.push(xyz_path);
        }
        let sh_path = dir.join("run_orca.sh");
        let sh = format!(
            "#!/usr/bin/env bash\nORCA_BIN=\"${{ORCA_BIN:-$(which orca)}}\"\n\"$ORCA_BIN\" \"{stem}.inp\" > \"{stem}.out\" 2>&1\n"
        );
        std::fs::write(&sh_path, sh)?;
        written.push(sh_path);
        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_conformer_loop_renders_for_and_if_blocks() {
        let wf = CompoundWorkflow::preset_conformer_loop_screen();
        assert!(wf.validate().is_empty());
        let cmp = wf.render_cmp_script();
        assert!(cmp.contains("For i From 0 To 4 Do"));
        assert!(cmp.contains("If (dE_kcal < 5.0) Then"));
        assert!(cmp.contains("Else"));
        assert!(cmp.contains("EndIf"));
        assert!(cmp.contains("EndFor"));
    }

    #[test]
    fn test_duplicate_alias_detected() {
        let wf = CompoundWorkflow {
            name: "dup".into(),
            nprocs: 4,
            maxcore_mb: 2000,
            export_separate_cmp: false,
            nodes: vec![
                CompoundNode::Step {
                    alias: "S1".into(),
                    keywords: "SP r2SCAN-3c".into(),
                    geom_file: String::new(),
                    read_mos_step: String::new(),
                    extra_blocks: String::new(),
                },
                CompoundNode::Step {
                    alias: "S1".into(),
                    keywords: "Opt r2SCAN-3c".into(),
                    geom_file: String::new(),
                    read_mos_step: String::new(),
                    extra_blocks: String::new(),
                },
            ],
        };
        assert!(wf
            .validate()
            .iter()
            .any(|i| i.severity == IssueSeverity::Error && i.message.contains("重复")));
    }
}
