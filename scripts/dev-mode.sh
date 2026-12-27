#!/usr/bin/env bash
# Explicit local-dev mode toggle for sibling dmesh / ssh-mesh / fval checkouts.
#
#   scripts/dev-mode.sh on        write [patch] overrides into .cargo/config.toml
#                                 and install the check-only pre-commit hook
#   scripts/dev-mode.sh off       remove both (git-pinned standalone mode)
#   scripts/dev-mode.sh status    show override, hook, sibling, and lockfile status
#   scripts/dev-mode.sh nix-args  emit --override-input flags when dev-mode is ON
#
# Activate the standalone devenv(s) (. ~/opt/rust-dev/bin/activate, etc.) before running cargo.
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"

cfg="$REPO/.cargo/config.toml"
hook_src="$REPO/scripts/pre-commit.sh"
UPSTREAM_CRATES='^(ssh-mesh|mesh|mesh-api|mesh-cel|fval|frpc|fval-schema|fval-convert|fval-gen|micro-cel|quic-base|quic-link|quic-mux|quic-relay|quic-tools|dmesh-discovery|dmesh-rawnan|uart-codec|mesh-uart|lmesh)$'

resolve_dmesh() {
    local dir="${DMESH_DIR:-}"
    if [ -z "$dir" ] && [ -f "$REPO/../dmesh/crates/dmesh-discovery/Cargo.toml" ]; then
        dir="$REPO/../dmesh"
    fi
    if [ -n "$dir" ] && [ -f "$dir/crates/dmesh-discovery/Cargo.toml" ]; then
        (cd "$dir" && pwd -P)
        return 0
    fi
    return 1
}

resolve_ssh_mesh() {
    local dir="${SSH_MESH_DIR:-}"
    if [ -z "$dir" ]; then
        local candidate
        for candidate in "$REPO/../rust/ssh-mesh" "$REPO/../ssh-mesh"; do
            if [ -f "$candidate/crates/mesh/Cargo.toml" ]; then
                dir="$candidate"
                break
            fi
        done
    fi
    if [ -n "$dir" ] && [ -f "$dir/crates/mesh/Cargo.toml" ]; then
        (cd "$dir" && pwd -P)
        return 0
    fi
    return 1
}

resolve_fval() {
    local dir="${FVAL_DIR:-}"
    if [ -z "$dir" ] && [ -f "$REPO/../fval/crates/fval/Cargo.toml" ]; then
        dir="$REPO/../fval"
    fi
    if [ -n "$dir" ] && [ -f "$dir/crates/fval/Cargo.toml" ]; then
        (cd "$dir" && pwd -P)
        return 0
    fi
    return 1
}

hooks_dir() {
    command -v git >/dev/null 2>&1 || return 1
    local d
    d="$(git -C "$REPO" rev-parse --git-path hooks 2>/dev/null)" || return 1
    [ -n "$d" ] || return 1
    case "$d" in
        /*) printf '%s\n' "$d" ;;
        *) printf '%s\n' "$REPO/$d" ;;
    esac
}

hook_is_ours() {
    local hd h target expected
    hd="$(hooks_dir)" || return 1
    h="$hd/pre-commit"
    [ -L "$h" ] || return 1
    target="$(readlink -f "$h" 2>/dev/null || true)"
    expected="$(readlink -f "$hook_src" 2>/dev/null || printf '%s' "$hook_src")"
    [ "$target" = "$expected" ]
}

remove_block() {
    [ -f "$cfg" ] || return 0
    sed '/# BEGIN LOCAL DEV OVERRIDE/,/# END LOCAL DEV OVERRIDE/d' \
        "$cfg" > "$cfg.tmp"
    if grep -q '[^[:space:]]' "$cfg.tmp"; then
        cp "$cfg.tmp" "$cfg"
    else
        rm -f "$cfg"
        rmdir "$REPO/.cargo" 2>/dev/null || true
    fi
    rm -f "$cfg.tmp"
}

override_active() {
    [ -f "$cfg" ] && grep -q '^# BEGIN LOCAL DEV OVERRIDE$' "$cfg" 2>/dev/null
}

lock_has_dev_artifacts() {
    local lock="$1"
    awk -v pat="$UPSTREAM_CRATES" '
        function flush_pkg() {
            if (in_pkg && pkg_name ~ pat && !has_source) { err = 1 }
        }
        { gsub(/\r$/, "") }
        /^[[:space:]]*\[\[package\]\][[:space:]]*$/ {
            flush_pkg()
            in_pkg = 1
            pkg_name = ""
            has_source = 0
            next
        }
        /^[[:space:]]*\[\[patch\.unused\]\][[:space:]]*$/ {
            flush_pkg()
            in_pkg = 0
            err = 1
            next
        }
        /^[[:space:]]*\[\[/ {
            flush_pkg()
            in_pkg = 0
            next
        }
        in_pkg && /^name[[:space:]]*=[[:space:]]*"/ {
            split($0, parts, "\"")
            pkg_name = parts[2]
            next
        }
        in_pkg && /^source[[:space:]]*=/ {
            has_source = 1
            next
        }
        END {
            flush_pkg()
            exit err
        }
    ' "$lock"
}

case "${1:-status}" in
on)
    dmesh_dir="$(resolve_dmesh || true)"
    ssh_dir="$(resolve_ssh_mesh || true)"
    fval_dir="$(resolve_fval || true)"
    if [ -z "$dmesh_dir" ] && [ -z "$ssh_dir" ] && [ -z "$fval_dir" ]; then
        echo "dev-mode: no dmesh, ssh-mesh, or fval sibling checkout found; set DMESH_DIR, SSH_MESH_DIR, or FVAL_DIR" >&2
        exit 1
    fi
    remove_block
    mkdir -p "$REPO/.cargo"
    if [ -s "$cfg" ] && [ -n "$(tail -c1 "$cfg")" ]; then
        printf '\n' >> "$cfg"
    fi
    {
        printf '# BEGIN LOCAL DEV OVERRIDE\n'
        if [ -n "$dmesh_dir" ]; then
            dmesh_url="${DMESH_GIT_URL:-https://github.com/costinm/dmesh}"
            printf '[patch."%s"]\n' "$dmesh_url"
            for pair in \
                dmesh-discovery:dmesh-discovery \
                dmesh-rawnan:rawnan \
                uart-codec:uart-codec \
                mesh-uart:mesh-uart; do
                pkg="${pair%%:*}"
                sub="${pair#*:}"
                if [ -f "$dmesh_dir/crates/$sub/Cargo.toml" ]; then
                    printf '%s = { path = "%s/crates/%s" }\n' "$pkg" "$dmesh_dir" "$sub"
                fi
            done
        fi
        if [ -n "$ssh_dir" ]; then
            [ -n "$dmesh_dir" ] && printf '\n'
            ssh_url="${SSH_MESH_GIT_URL:-https://github.com/costinm/ssh-mesh}"
            printf '[patch."%s"]\n' "$ssh_url"
            for pair in \
                mesh:mesh \
                quic-base:quic-base \
                quic-link:quic-link \
                quic-mux:quic-mux \
                quic-relay:quic-relay \
                quic-tools:quic-tools; do
                pkg="${pair%%:*}"
                sub="${pair#*:}"
                if [ -f "$ssh_dir/crates/$sub/Cargo.toml" ]; then
                    printf '%s = { path = "%s/crates/%s" }\n' "$pkg" "$ssh_dir" "$sub"
                fi
            done
        fi
        if [ -n "$fval_dir" ]; then
            { [ -n "$dmesh_dir" ] || [ -n "$ssh_dir" ]; } && printf '\n'
            fval_url="${FVAL_GIT_URL:-https://github.com/costinm/fval}"
            printf '[patch."%s"]\n' "$fval_url"
            for pair in \
                fval:fval \
                frpc:frpc \
                fval-schema:fval-schema \
                fval-convert:fval-convert; do
                pkg="${pair%%:*}"
                sub="${pair#*:}"
                if [ -f "$fval_dir/crates/$sub/Cargo.toml" ]; then
                    printf '%s = { path = "%s/crates/%s" }\n' "$pkg" "$fval_dir" "$sub"
                fi
            done
        fi
        printf '# END LOCAL DEV OVERRIDE\n'
    } >> "$cfg"

    hd="$(hooks_dir || true)"
    if [ -n "$hd" ]; then
        mkdir -p "$hd"
        h="$hd/pre-commit"
        if [ ! -e "$h" ] && [ ! -L "$h" ]; then
            ln -s "$hook_src" "$h"
        elif hook_is_ours; then
            ln -sfn "$hook_src" "$h"
        else
            echo "dev-mode: note: leaving the existing hook at $h untouched" >&2
        fi
    fi
    echo "dev-mode: local dev ON (dmesh: ${dmesh_dir:-none}, ssh-mesh: ${ssh_dir:-none}, fval: ${fval_dir:-none})"
    ;;
off)
    remove_block
    if hook_is_ours; then
        rm -f "$(hooks_dir)/pre-commit"
    fi
    echo "dev-mode: local dev OFF (git-pinned)"
    ;;
status)
    if override_active; then
        echo "patch block: ON"
    else
        echo "patch block: off"
    fi
    if hook_is_ours 2>/dev/null; then
        echo "pre-commit hook: installed"
    else
        echo "pre-commit hook: not installed"
    fi
    if dmesh_dir="$(resolve_dmesh)"; then
        echo "dmesh sibling: $dmesh_dir"
    else
        echo "dmesh sibling: none"
    fi
    if ssh_dir="$(resolve_ssh_mesh)"; then
        echo "ssh-mesh sibling: $ssh_dir"
    else
        echo "ssh-mesh sibling: none"
    fi
    if fval_dir="$(resolve_fval)"; then
        echo "fval sibling: $fval_dir"
    else
        echo "fval sibling: none"
    fi
    dirty_locks=()
    for lock in crates/Cargo.lock main-rs/Cargo.lock modules/*/Cargo.lock; do
        [ -f "$lock" ] || continue
        if ! lock_has_dev_artifacts "$lock"; then
            dirty_locks+=("$lock")
        fi
    done
    if [ "${#dirty_locks[@]}" -eq 0 ]; then
        echo "lockfiles: clean"
    else
        echo "lockfiles: local-dev artifacts in ${#dirty_locks[@]} file(s) (${dirty_locks[*]})"
    fi
    ;;
nix-args)
    case "${CI:-}" in
        1|true|TRUE|yes|YES) exit 0 ;;
    esac
    override_active || exit 0
    if dmesh_dir="$(resolve_dmesh)"; then
        printf '%s\n%s\n%s\n' "--override-input" "dmesh" "git+file://$dmesh_dir"
    fi
    if ssh_dir="$(resolve_ssh_mesh)"; then
        printf '%s\n%s\n%s\n' "--override-input" "ssh-mesh" "git+file://$ssh_dir"
    fi
    ;;
*)
    echo "Usage: scripts/dev-mode.sh on|off|status|nix-args" >&2
    exit 2
    ;;
esac
