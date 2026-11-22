#!/bin/sh
# Build release binaries for every supported triple into dist/.
#
# macOS builds with cargo directly. Linux cross-builds with cargo-zigbuild (zig as
# the linker, glibc 2.17 floor for portability). Anything we cannot build is
# skipped with a warning — never a fake success. dist/ is gitignored.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here"
mkdir -p dist

# Keep the build machine's paths out of the shipped binaries (panic messages
# embed source paths otherwise).
RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup --remap-path-prefix=$here=/src"
export RUSTFLAGS

host_triple() {
  case "$(uname -s)" in
    Darwin) OS=darwin ;;
    Linux) OS=linux ;;
    *) echo "unsupported OS: $(uname -s)" >&2; exit 1 ;;
  esac
  case "$(uname -m)" in
    arm64 | aarch64) ARCH=arm64 ;;
    x86_64 | amd64) ARCH=x64 ;;
    *) echo "unsupported architecture: $(uname -m)" >&2; exit 1 ;;
  esac
  echo "$OS-$ARCH"
}

# Native
cargo build --release
cp target/release/aft "dist/aft-$(host_triple)"

# macOS x64 — Apple clang links x86_64 on an Apple Silicon host.
if [ "$(uname -s)" = "Darwin" ] && rustup target list --installed | grep -q x86_64-apple-darwin; then
  cargo build --release --target x86_64-apple-darwin
  cp target/x86_64-apple-darwin/release/aft dist/aft-darwin-x64
fi

# Linux x64 + arm64 via zig's linker (no cross toolchain to install).
if command -v cargo-zigbuild >/dev/null 2>&1 && command -v zig >/dev/null 2>&1; then
  for pair in "x86_64-unknown-linux-gnu.2.17 linux-x64" "aarch64-unknown-linux-gnu.2.17 linux-arm64"; do
    target="${pair%% *}"
    name="${pair##* }"
    echo "building $name ($target)…"
    rustup target add "${target%%.*}" >/dev/null 2>&1 || true
    cargo zigbuild --release --target "$target"
    cp "target/${target%%.*}/release/aft" "dist/aft-$name"
  done
else
  echo "cargo-zigbuild + zig not found — skipped linux triples" >&2
  echo "  brew install zig && cargo install cargo-zigbuild" >&2
fi

echo ""
ls -l dist
