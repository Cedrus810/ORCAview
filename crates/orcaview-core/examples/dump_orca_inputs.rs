//! Write one ORCA input per Job Setup / QM/MM generator variant, for checking against a real ORCA.
//!
//! cargo run -p orcaview-core --example dump_orca_inputs -- <out_dir> <small.xyz> <protein.pdb> <protein.ORCAFF.prms>
//!
//! Each variant gets its own directory `<out_dir>/<variant>/` holding the exported files,
//! exactly as the app's export buttons write them.

use std::path::{Path, PathBuf};

use orcaview_core::io::pdb::parse_pdb;
use orcaview_core::io::xyz::{parse_xyz, write_xyz};
use orcaview_core::{
    CoordMode, DispersionModel, ElementBasisOverride, GeomConstraint, OrcaGrid, OrcaJobSpec,
    OrcaQmmmJobSpec, OrcaSolvation, OrcaTaskType, QmmmIndexStyle, QmmmPartition, QmmmScheme,
    QmmmTaskKind, RiApprox, ScanCoordinate, ScanTarget, SpinTreatment, Structure,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 5 {
        eprintln!("usage: {} <out_dir> <small.xyz> <protein.pdb> <protein.ORCAFF.prms>", args[0]);
        std::process::exit(2);
    }
    let out = PathBuf::from(&args[1]);
    let small = parse_xyz(&std::fs::read_to_string(&args[2]).expect("read xyz")).expect("parse xyz");
    let protein = parse_pdb(&std::fs::read_to_string(&args[3]).expect("read pdb"), "protein")
        .expect("parse pdb");
    let orcaff = PathBuf::from(&args[4]);
    std::fs::create_dir_all(&out).expect("create out dir");

    let mut written = 0usize;

    // ---- Job Setup (OrcaJobSpec) on the small molecule ----
    let ids: Vec<_> = small.atoms().iter().map(|a| a.id).collect();
    let empty = QmmmPartition::new();
    let base = OrcaJobSpec {
        nprocs: 1,
        maxcore_mb: 1000,
        ..OrcaJobSpec::default()
    };
    let mut jobs: Vec<(&str, OrcaJobSpec)> = Vec::new();
    for (name, task) in [
        ("sp", OrcaTaskType::SinglePoint),
        ("opt", OrcaTaskType::Opt),
        ("freq", OrcaTaskType::Freq),
        ("optfreq", OrcaTaskType::OptFreq),
        ("optts", OrcaTaskType::OptTs),
        ("irc", OrcaTaskType::Irc),
        ("nebts", OrcaTaskType::NebTs),
        ("tddft", OrcaTaskType::Tddft),
        ("goat", OrcaTaskType::Goat),
        ("compound", OrcaTaskType::CompoundOptFreqSp),
    ] {
        jobs.push((name, OrcaJobSpec { task, ..base.clone() }));
    }
    jobs.push(("neb_plain", OrcaJobSpec { task: OrcaTaskType::NebTs, neb_zoom: false, ..base.clone() }));
    jobs.push(("goat_explore", OrcaJobSpec { task: OrcaTaskType::Goat, goat_explore: true, ..base.clone() }));
    jobs.push(("numfreq", OrcaJobSpec { task: OrcaTaskType::OptFreq, numerical_freq: true, ..base.clone() }));
    jobs.push((
        "scan_dihedral",
        OrcaJobSpec {
            task: OrcaTaskType::RelaxedScan,
            scans: vec![ScanCoordinate {
                target: ScanTarget::Dihedral(ids[0], ids[1], ids[2], ids[3]),
                start: 180.0,
                end: 60.0,
                num_points: 5,
            }],
            ..base.clone()
        },
    ));
    jobs.push((
        "opt_constraints",
        OrcaJobSpec {
            task: OrcaTaskType::Opt,
            constraints: vec![
                GeomConstraint::FreezeAtom(ids[0]),
                GeomConstraint::FreezeBond(ids[1], ids[2]),
                GeomConstraint::FreezeAngle(ids[0], ids[1], ids[2]),
                GeomConstraint::FreezeDihedral(ids[0], ids[1], ids[2], ids[3]),
            ],
            ..base.clone()
        },
    ));
    // Non-composite method: exercises basis, dispersion, RI, grid, spin, SCF and solvation keywords.
    let b3lyp = OrcaJobSpec {
        task: OrcaTaskType::SinglePoint,
        method: "B3LYP".into(),
        basis: "def2-SVP".into(),
        dispersion: DispersionModel::D3BJ,
        ..base.clone()
    };
    jobs.push(("b3lyp_auto_ri", b3lyp.clone()));
    jobs.push(("b3lyp_nori", OrcaJobSpec { ri_approx: RiApprox::None, ..b3lyp.clone() }));
    jobs.push(("b3lyp_rijcosx", OrcaJobSpec { ri_approx: RiApprox::RiJCosx, ..b3lyp.clone() }));
    jobs.push(("b3lyp_rijk", OrcaJobSpec { ri_approx: RiApprox::RiOnx, ..b3lyp.clone() }));
    jobs.push(("b3lyp_ri", OrcaJobSpec { ri_approx: RiApprox::Ri, ..b3lyp.clone() }));
    jobs.push(("b3lyp_d4_grid3_uks", OrcaJobSpec {
        dispersion: DispersionModel::D4,
        grid: OrcaGrid::DefGrid3,
        spin_treatment: SpinTreatment::Uks,
        scf_max_iter: 200,
        ..b3lyp.clone()
    }));
    jobs.push(("b3lyp_cpcm", OrcaJobSpec { solvation: OrcaSolvation::Cpcm { solvent: "Water".into() }, ..b3lyp.clone() }));
    jobs.push(("b3lyp_smd", OrcaJobSpec { solvation: OrcaSolvation::Smd { solvent: "Water".into() }, ..b3lyp.clone() }));
    jobs.push(("b3lyp_basis_override", OrcaJobSpec {
        element_basis_overrides: vec![ElementBasisOverride {
            element: "C".into(),
            gto: "def2-TZVP".into(),
            ecp: String::new(),
        }],
        ..b3lyp.clone()
    }));
    jobs.push(("pbe_auto_ri", OrcaJobSpec { method: "PBE".into(), ..b3lyp.clone() }));
    jobs.push(("dlpno", OrcaJobSpec {
        method: "DLPNO-CCSD(T)".into(),
        basis: "def2-SVP".into(),
        dispersion: DispersionModel::None,
        ..b3lyp.clone()
    }));
    jobs.push(("xtb2_opt", OrcaJobSpec { task: OrcaTaskType::Opt, method: "XTB2".into(), ..base.clone() }));
    jobs.push(("xyzfile", OrcaJobSpec { coord_mode: CoordMode::ExternalXyzFile, ..base.clone() }));

    for (name, mut spec) in jobs {
        spec.job_name = name.into();
        let files = spec.export_job_directory(&out, &small, &empty).expect("export job");
        if spec.task == OrcaTaskType::NebTs {
            // The NEB end point named in the input; the start geometry is enough for a syntax check.
            std::fs::write(out.join(name).join(spec.neb_end_xyz.trim()), write_xyz(&small)).unwrap();
        }
        written += files.len();
    }

    // ---- QM/MM on the parametrised peptide ----
    let partition = peptide_partition(&protein, &orcaff);

    // Job Setup's QM/MM tasks (OrcaJobSpec + QmmmPartition::render_orca_block), inline xyz.
    for (name, task) in [("jobsetup_qmmm_sp", OrcaTaskType::QmmmSp), ("jobsetup_qmmm_opt", OrcaTaskType::QmmmOpt)] {
        let spec = OrcaJobSpec { job_name: name.into(), task, ..base.clone() };
        let files = spec.export_job_directory(&out, &protein, &partition).expect("export qmmm job");
        copy_ff(&orcaff, &out.join(name));
        written += files.len();
    }

    // Dedicated QM/MM generator (OrcaQmmmJobSpec::export_qmmm_bundle).
    let qbase = OrcaQmmmJobSpec { nprocs: 1, maxcore_mb: 1000, ..OrcaQmmmJobSpec::default() };
    let mut qjobs: Vec<(&str, OrcaQmmmJobSpec)> = Vec::new();
    for (name, scheme) in [
        ("qmmm_bundle", QmmmScheme::Qmmm),
        ("qmxtb_bundle", QmmmScheme::QmXtb),
        ("qmqm2_bundle", QmmmScheme::QmQm2),
        ("cluster_bundle", QmmmScheme::QmCluster),
    ] {
        qjobs.push((name, OrcaQmmmJobSpec { scheme, ..qbase.clone() }));
    }
    qjobs.push(("qmmm_bundle_pdbcols", OrcaQmmmJobSpec { index_style: QmmmIndexStyle::PdbColumns, ..qbase.clone() }));
    qjobs.push(("qmmm_bundle_sp_b3lyp", OrcaQmmmJobSpec {
        task: QmmmTaskKind::SinglePoint,
        qm_method: "B3LYP".into(),
        qm_basis: "def2-SVP".into(),
        ..qbase.clone()
    }));
    for (name, mut spec) in qjobs {
        spec.job_name = name.into();
        let files = spec.export_qmmm_bundle(&out, &protein, &partition).expect("export bundle");
        copy_ff(&orcaff, &out.join(name));
        written += files.len();
    }

    println!("wrote {written} files under {}", out.display());
}

/// QM = the ALA residue (cut at both peptide bonds), active = QM plus the ACE/NME carbonyl/amide groups.
fn peptide_partition(protein: &Structure, orcaff: &Path) -> QmmmPartition {
    let mut part = QmmmPartition::new();
    for atom in protein.atoms() {
        let res = atom.residue.as_ref().map(|r| r.res_name.as_str()).unwrap_or("");
        if res == "ALA" {
            part.add_qm(atom.id);
            part.set_active(atom.id, true);
        } else if matches!(atom.name.trim(), "C" | "O" | "N" | "H") {
            part.set_active(atom.id, true);
        }
    }
    part.qm_charge = 0;
    part.qm_multiplicity = 1;
    part.orcaff_path = Some(orcaff.file_name().unwrap().to_string_lossy().into_owned());
    part
}

fn copy_ff(orcaff: &Path, job_dir: &Path) {
    std::fs::copy(orcaff, job_dir.join(orcaff.file_name().unwrap())).expect("copy ORCAFF");
}
