#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (c) 2026 Prathamers / CinderPDF Contributors
# CinderPDF (Open Core) Linux CLI Installer: https://github.com/Prathamers/CinderPDF

set -euo pipefail

REPO_URL="${CINDERPDF_REPO:-https://github.com/Prathamers/CinderPDF.git}"
INSTALL_HOME="${CINDERPDF_HOME:-$HOME/.local/share/cinderpdf}"
BIN_DIR="${CINDERPDF_BIN_DIR:-$HOME/.local/bin}"

if [ -t 1 ]; then
  ACC=$'\033[38;5;166m'
  OK=$'\033[38;5;71m'
  WARN=$'\033[38;5;179m'
  DIM=$'\033[2m'
  RST=$'\033[0m'
else
  ACC=""; OK=""; WARN=""; DIM=""; RST=""
fi

usage() {
  cat <<EOF
CinderPDF (Open Core) — Linux CLI Installer

Usage:
  curl -fsSL https://raw.githubusercontent.com/Prathamers/CinderPDF/main/install.sh | bash
  bash install.sh [--prefix <bin-dir>] [--uninstall] [--help]

Options:
  --prefix <dir>   Install symlinks into <dir> (default: \$HOME/.local/bin)
  --uninstall      Remove installed symlinks and source checkout
  --help           Show this message

Environment:
  CINDERPDF_HOME     Source/build directory (default: \$HOME/.local/share/cinderpdf)
  CINDERPDF_BIN_DIR  Binary symlink directory (default: \$HOME/.local/bin)
EOF
}

UNINSTALL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --prefix)
      shift
      [ $# -gt 0 ] || { echo "error: --prefix requires a directory" >&2; exit 1; }
      BIN_DIR="$1"
      ;;
    --uninstall)
      UNINSTALL=1
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown option '$1' (run with --help)" >&2
      exit 1
      ;;
  esac
  shift
done

if [ "$UNINSTALL" -eq 1 ]; then
  rm -f "$BIN_DIR/cinderpdf" "$BIN_DIR/rusty-pdf"
  rm -rf "$INSTALL_HOME"
  printf "%sremoved%s CinderPDF from %s and %s\n" "$ACC" "$RST" "$BIN_DIR" "$INSTALL_HOME"
  exit 0
fi

OS="$(uname -s)"
if [ "$OS" != "Linux" ]; then
  printf "%serror:%s this installer currently targets Linux (detected: %s).\n" "$WARN" "$RST" "$OS" >&2
  printf "       Desktop AppImage (.AppImage) and Windows (.exe) builds are coming soon.\n" >&2
  exit 1
fi

printf "%sCINDER·PDF%s  %sopen-core linux installer (AGPL-3.0)%s\n" "$ACC" "$RST" "$DIM" "$RST"

# 1. Check required tools (git, cargo, rustc)
need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    printf "%smissing%s  %s\n" "$WARN" "$RST" "$1"
    return 1
  fi
  return 0
}

MISSING_REQ=0
need_cmd git || MISSING_REQ=1
need_cmd cargo || MISSING_REQ=1
need_cmd rustc || MISSING_REQ=1

if [ "$MISSING_REQ" -ne 0 ]; then
  printf "\nInstall the missing build tools for your distro and re-run:\n" >&2
  printf "  Ubuntu/Debian : sudo apt update && sudo apt install -y git curl build-essential cargo rustc\n" >&2
  printf "  Fedora        : sudo dnf install -y git curl gcc cargo rust\n" >&2
  printf "  Arch          : sudo pacman -S --needed git curl base-devel rust\n" >&2
  printf "  Or via rustup : curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh\n" >&2
  exit 1
fi

printf "  %s✓%s rustc   %s\n" "$OK" "$RST" "$(rustc --version)"
printf "  %s✓%s cargo   %s\n" "$OK" "$RST" "$(cargo --version)"

# 2. Check optional PDF helper backends
printf "\n%soptional engines%s (for rendering, lossless qpdf, crop/imposition):\n" "$DIM" "$RST"
MISSING_OPT=""
for tool in qpdf gs pdftocairo pdftotext pdfimages pdfdetach; do
  if command -v "$tool" >/dev/null 2>&1; then
    printf "  %s✓%s %s\n" "$OK" "$RST" "$tool"
  else
    printf "  %s-%s %s (optional)\n" "$WARN" "$RST" "$tool"
    MISSING_OPT="$MISSING_OPT $tool"
  fi
done
if [ -n "$MISSING_OPT" ]; then
  printf "  %stip%s install optional backends:\n" "$DIM" "$RST"
  printf "      Ubuntu/Debian: sudo apt install -y qpdf ghostscript poppler-utils\n"
  printf "      Fedora       : sudo dnf install -y qpdf ghostscript poppler-utils\n"
  printf "      Arch         : sudo pacman -S --needed qpdf ghostscript poppler\n"
fi

# 3. Clone or update CinderPDF Open Core
printf "\n%sfetching%s %s → %s\n" "$ACC" "$RST" "$REPO_URL" "$INSTALL_HOME"
mkdir -p "$(dirname "$INSTALL_HOME")"
if [ -d "$INSTALL_HOME/.git" ]; then
  git -C "$INSTALL_HOME" pull --ff-only
else
  rm -rf "$INSTALL_HOME"
  git clone --depth 1 "$REPO_URL" "$INSTALL_HOME"
fi

# 4. Build release binary (zero external crates — compiles in seconds!)
printf "\n%sbuilding%s release binary (zero external crates)...\n" "$ACC" "$RST"
(cd "$INSTALL_HOME" && cargo build --release)

# 5. Install binaries/symlinks
BIN_SRC="$INSTALL_HOME/target/release/rusty-pdf"
[ -x "$BIN_SRC" ] || { echo "error: expected binary missing at $BIN_SRC" >&2; exit 1; }

mkdir -p "$BIN_DIR"
ln -sf "$BIN_SRC" "$BIN_DIR/rusty-pdf"
ln -sf "$BIN_SRC" "$BIN_DIR/cinderpdf"

printf "\n%sinstalled%s\n" "$OK" "$RST"
printf "  %s→%s %s/cinderpdf\n" "$DIM" "$RST" "$BIN_DIR"
printf "  %s→%s %s/rusty-pdf\n" "$DIM" "$RST" "$BIN_DIR"

case ":$PATH:" in
  *":$BIN_DIR:"*)
    printf "\nRun %scinderpdf --app%s or %scinderpdf help%s\n" "$ACC" "$RST" "$ACC" "$RST"
    ;;
  *)
    printf "\n%snote%s %s is not on your PATH yet. Add this to ~/.bashrc or ~/.zshrc:\n" "$WARN" "$RST" "$BIN_DIR"
    printf "  export PATH=\"%s:\$PATH\"\n" "$BIN_DIR"
    ;;
esac
