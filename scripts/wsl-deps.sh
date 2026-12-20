#!/usr/bin/env bash
# Installs the system packages ORCAview needs to build and run inside WSL.
# Only Arch Linux is automated; other distributions are listed in README.md.
#
# Usage: bash scripts/wsl-deps.sh [--dry-run]
set -euo pipefail

# Toolchain and windowing libraries (winit/eframe use Wayland, X11 as fallback), then the
# graphics stack: mesa is the GL fallback and vulkan-dzn the hardware Vulkan driver on
# D3D12. WSL has no /dev/dri, so without an ICD wgpu silently falls back to the llvmpipe
# software rasterizer.
PACKAGES=(
  base-devel rust pkgconf
  wayland libxkbcommon libx11 libxcb libxcursor libxi libxrandr
  mesa vulkan-icd-loader vulkan-dzn vulkan-tools
)

if [[ "${1:-}" == "--dry-run" ]]; then
  printf 'sudo pacman -S --needed %s\n' "${PACKAGES[*]}"
  exit 0
fi

if [[ ! -r /etc/arch-release ]]; then
  echo "Only Arch Linux is automated; see README.md for other distributions." >&2
  exit 1
fi

missing=()
for pkg in "${PACKAGES[@]}"; do
  pacman -Qi "$pkg" >/dev/null 2>&1 || missing+=("$pkg")
done

if (( ${#missing[@]} == 0 )); then
  echo "All ORCAview dependencies are already installed."
  exit 0
fi

echo "Installing: ${missing[*]}"
sudo pacman -S --needed "${missing[@]}"
