#!/usr/bin/env bash
# Installs Recorder on Omarchy from source.
#
#   curl -fsSL https://raw.githubusercontent.com/psadowski0/recorder/main/install.sh | bash
#
# Environment:
#   PREFIX        install prefix (default: ~/.local)
#   RECORDER_SRC  where the checkout is kept (default: ~/.local/share/recorder/src)
set -euo pipefail

repo=https://github.com/psadowski0/recorder
src=${RECORDER_SRC:-${XDG_DATA_HOME:-$HOME/.local/share}/recorder/src}
prefix=${PREFIX:-$HOME/.local}
bin=$prefix/bin/recorder

say() { printf 'recorder: %s\n' "$*"; }
die() { printf 'recorder: %s\n' "$*" >&2; exit 1; }

# --- prerequisites -----------------------------------------------------

# A rustup install lives in ~/.cargo/bin, which a plain `curl | bash`
# shell may not have on PATH.
if ! command -v cargo >/dev/null && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH=$HOME/.cargo/bin:$PATH
fi

command -v git >/dev/null || die "git is required"
if ! command -v cargo >/dev/null; then
    die "Rust is required. On Omarchy: omarchy-pkg-install rust"
fi
command -v pkg-config >/dev/null || die "pkg-config is required"

missing=()
pkg-config --exists gtk4 || missing+=(gtk4)
pkg-config --exists alsa || missing+=(alsa-lib)
if [ ${#missing[@]} -gt 0 ]; then
    die "missing build dependencies. On Omarchy: omarchy-pkg-install ${missing[*]}"
fi

# --- source ------------------------------------------------------------

if [ -d "$src/.git" ]; then
    say "updating $src"
    git -C "$src" fetch --quiet --depth 1 origin main
    git -C "$src" checkout --quiet --force FETCH_HEAD
else
    say "fetching into $src"
    mkdir -p "$(dirname "$src")"
    git clone --quiet --depth 1 "$repo" "$src"
fi

# --- build and install -------------------------------------------------

say "building, a few minutes the first time"
cargo build --release --locked --manifest-path "$src/Cargo.toml"

install -Dm755 "$src/target/release/recorder" "$bin"
install -Dm644 "$src/share/recorder.desktop" "$prefix/share/applications/recorder.desktop"
install -Dm644 "$src/share/recorder.svg" "$prefix/share/icons/hicolor/scalable/apps/recorder.svg"
gtk-update-icon-cache -f -t "$prefix/share/icons/hicolor" >/dev/null 2>&1 || true
update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true

say "installed $("$bin" --version) as $bin"
case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) say "note: $prefix/bin is not on PATH; add it to launch from a terminal" ;;
esac
say "start it from the app launcher (Super + Space), or run: recorder"
