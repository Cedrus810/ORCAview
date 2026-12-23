"""Summarise ORCA runs under inputs/: normal end, real input/runtime error, or still running at the time limit."""
import pathlib, re, sys

ERR = re.compile(r"(Unknown identifier|UNRECOGNIZED|Error[: (]|ERROR|can not|cannot|not found|INPUT ERROR)", re.I)
NOISE = re.compile(r"(Startup error|DIIS|Error codes|error\s*\.\.\.|Gradient error|aborting the run|"
                   r"finished with an error in the energy|error termination in GUESS|Startup grad/error|error termination in LEANSCF)", re.I)
STAGES = ["ORCA TERMINATED NORMALLY", "GEOMETRY OPTIMIZATION CYCLE", "SCF CONVERGED", "SCF ITERATIONS",
          "Cartesian coordinates", "END OF INPUT"]
root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "inputs")
for d in sorted(p for p in root.iterdir() if p.is_dir()):
    out = d / f"{d.name}.out"; err = d / f"{d.name}.err"
    text = (out.read_text(errors="replace") if out.exists() else "") + "\n" + (err.read_text(errors="replace") if err.exists() else "")
    errors = [l.strip() for l in text.splitlines() if ERR.search(l) and not NOISE.search(l)]
    stage = next((s for s in STAGES if s in text), "no output")
    status = "ERROR" if errors else ("OK" if stage == STAGES[0] else "RUNNING@limit")
    print(f"{d.name:24s} {status:14s} {stage:30s} {' | '.join(dict.fromkeys(errors))[:160]}")
