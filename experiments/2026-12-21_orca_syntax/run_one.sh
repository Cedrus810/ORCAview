#!/usr/bin/env bash
# Run one exported job directory through real ORCA with a time limit (syntax check, not a full calculation).
# usage: run_one.sh <job_dir> [orca_binary] [seconds]
set -o pipefail
dir=$1; orca=${2:-/home/ruigengji/ORCA611/orca}; limit=${3:-90}
name=$(basename "$dir")
cd "$dir" || exit 1
export OMP_NUM_THREADS=1 MKL_NUM_THREADS=1
timeout -s INT "$limit" "$orca" "$name.inp" > "$name.out" 2> "$name.err"
echo "$name exit=$?"
