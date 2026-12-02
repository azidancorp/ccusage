#!/usr/bin/env bash
# Build the release binary from the checked-out branch and atomically install
# it as a real file at CCUSAGE_INSTALL_BIN (default ~/.local/bin/ccusage).
#
# Installing a copy - not a symlink into rust/target - means `cargo clean`,
# cargo-sweep, and rebuilds can never break the system ccusage command. The
# rename-based swap is atomic: there is never a moment when the binary is
# missing or half-written, and an already-running ccusage keeps its inode.
#
# Inside the Nix dev shell this reuses the CCUSAGE_PRICING_JSON_PATH it sets,
# so the env value - which build.rs tracks - matches in-shell cargo builds and
# does not force a ccusage-core rebuild. Outside the shell it works with plain
# rustup cargo: the pinned toolchain comes from rust-toolchain.toml, and the
# LiteLLM pricing snapshot Nix builds embed from the litellm flake input is
# fetched once per pinned rev into the user cache. This avoids building with
# --features fetch-litellm-pricing, whose rustls stack is the costliest
# build-dependency. Bash (not Nushell) so it runs without the dev shell.
#
# Usage:
#   scripts/install-release.sh          build + install
#   scripts/install-release.sh --pull   fast-forward from the branch's
#                                       upstream first (not upstream ccusage)
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bin="${CCUSAGE_INSTALL_BIN:-$HOME/.local/bin/ccusage}"

if [[ "${1:-}" == "--pull" ]]; then
    git -C "$repo_root" pull --ff-only
elif [[ -n "${1:-}" ]]; then
    echo "usage: $0 [--pull]" >&2
    exit 2
fi

if [[ -n "${CCUSAGE_PRICING_JSON_PATH:-}" ]]; then
    snapshot="$CCUSAGE_PRICING_JSON_PATH"
else
    # Rev of the litellm input the Nix build pins; keeps the snapshot in lockstep
    # with flake.lock instead of downloading whatever is currently on master.
    rev="$(python3 -c 'import json, re, sys; locked = json.load(open(sys.argv[1]))["nodes"]["litellm"]["locked"]; match = re.search(r"/litellm/([0-9a-f]{40})/", locked.get("url", "")); print(locked.get("rev") or (match.group(1) if match else sys.exit("flake litellm input does not pin a revision")))' "$repo_root/flake.lock")"
    cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/ccusage-dev"
    snapshot="$cache_dir/model_prices_and_context_window-$rev.json"
    if [[ ! -f "$snapshot" ]]; then
        mkdir -p "$cache_dir"
        url="https://raw.githubusercontent.com/BerriAI/litellm/$rev/model_prices_and_context_window.json"
        echo "Fetching LiteLLM pricing snapshot pinned at $rev"
        curl -fsSL "$url" -o "$snapshot.part"
        mv "$snapshot.part" "$snapshot"
    fi
    # Drop snapshots from older pins; they are only needed while current.
    find "$cache_dir" -name 'model_prices_and_context_window-*.json' \
        ! -name "$(basename "$snapshot")" -delete
fi

(cd "$repo_root/rust" && CCUSAGE_PRICING_JSON_PATH="$snapshot" cargo build --release -p ccusage --bin ccusage)

mkdir -p "$(dirname "$bin")"
trap 'rm -f "$bin.new"' EXIT
cp "$repo_root/rust/target/release/ccusage" "$bin.new"
# Smoke-test before the swap so a broken build never replaces a working install.
version="$("$bin.new" --version)"
mv "$bin.new" "$bin"
echo "Installed $bin ($version)"
