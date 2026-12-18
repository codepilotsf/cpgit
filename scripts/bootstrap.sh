#!/bin/sh
# Keep the entry point at EOF so a partial download cannot begin installation.
set -eu

fail() {
    printf 'cpgit: %s\n' "$*" >&2
    exit 1
}

confirm() {
    printf '%s [y/N] ' "$1" >&2
    IFS= read -r reply <&3 || return 1
    case "$reply" in y|Y|yes|YES|Yes) return 0 ;; esac
    return 1
}

as_root() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@" <&3
    else
        sudo -- "$@" <&3
    fi
}

system_python() {
    for python in /usr/local/bin/python3 /usr/bin/python3; do
        if "$python" -I -c 'import sys; assert sys.version_info >= (3, 11); import tomllib' 2>/dev/null; then
            printf '%s\n' "$python"
            return 0
        fi
    done
    return 1
}

find_dependencies() {
    set --
    command -v git >/dev/null 2>&1 || set -- "$@" git
    if ! command -v sshd >/dev/null 2>&1 && [ ! -x /usr/sbin/sshd ]; then
        set -- "$@" openssh-server
    fi
    command -v ssh-keygen >/dev/null 2>&1 || set -- "$@" openssh-client
    system_python >/dev/null || set -- "$@" python3
    if ! command -v cc >/dev/null 2>&1 || ! command -v ar >/dev/null 2>&1 ||
        ! printf '#include <stdlib.h>\n' | cc -E -x c - >/dev/null 2>&1; then
        set -- "$@" build-essential
    fi
    if ! command -v mkfs.ext4 >/dev/null 2>&1 && [ ! -x /usr/sbin/mkfs.ext4 ]; then
        set -- "$@" e2fsprogs
    fi
    printf '%s' "$*"
}

build() {
    version=$(sed -n 's/^channel = "\([0-9][0-9.]*\)"$/\1/p' rust-toolchain.toml)
    [ -n "$version" ] || fail 'Could not read the required Rust version.'
    rust_bin="${CARGO_HOME:-${HOME}/.cargo}/bin"
    if [ -x "$rust_bin/rustup" ]; then
        PATH="$rust_bin:$PATH"
        export PATH
    fi
    if command -v rustup >/dev/null 2>&1; then
        if ! rustup run "$version" rustc --version >/dev/null 2>&1; then
            confirm "Install Rust $version using rustup for the current user?" || fail "Rust $version is required for this source build."
            rustup toolchain install "$version" --profile minimal
        fi
        rustup run "$version" cargo build --release --locked
    elif command -v cargo >/dev/null 2>&1 &&
        [ "$(rustc --version 2>/dev/null | cut -d ' ' -f 2)" = "$version" ]; then
        cargo build --release --locked
    else
        confirm "Install rustup and Rust $version for the current user?" || fail "Rust $version is required for this source build."
        curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs -o "$workspace/rustup-init.sh"
        sh "$workspace/rustup-init.sh" -y --profile minimal --default-toolchain "$version" --no-modify-path
        "$rust_bin/rustup" run "$version" cargo build --release --locked
    fi
}

main() {
    [ "$(uname -s)" = Linux ] && [ -d /run/systemd/system ] ||
        fail 'Install on a Linux host running systemd.'
    if ! ( : </dev/tty ) 2>/dev/null; then
        fail 'Run this installer from an interactive terminal.'
    fi
    exec 3</dev/tty
    if [ "$(id -u)" -ne 0 ]; then
        command -v sudo >/dev/null 2>&1 || fail 'Install sudo or use a root shell.'
    fi
    if [ -e /etc/gitsvc ] || [ -L /etc/gitsvc ]; then
        fail 'Found /etc/gitsvc. Use the existing-installation upgrade guide.'
    fi
    if [ "$(id -u)" -eq 0 ]; then
        confirm 'Build cpgit from source as root? A regular user with sudo can build without root.' ||
            fail 'Installation cancelled.'
    fi

    missing=$(find_dependencies)
    if [ -n "$missing" ]; then
        distro=$(sed -n 's/^ID=//p' /etc/os-release | tr -d '"')
        case "$distro" in
            debian|ubuntu) ;;
            *) fail "Install the equivalents of these Debian/Ubuntu packages and rerun: $missing" ;;
        esac
        printf 'Missing dependencies (apt packages): %s\n' "$missing"
        confirm 'Install these packages with apt?' || fail 'Installation cancelled.'
        as_root apt-get update
        # The list contains only fixed package names from find_dependencies.
        # shellcheck disable=SC2086
        as_root apt-get install -y --no-remove -- $missing
        missing=$(find_dependencies)
        [ -z "$missing" ] || fail "Requirements still missing: $missing (Python 3.11 or newer is required)."
    fi

    umask 077
    workspace=$(mktemp -d)
    trap 'rm -rf -- "$workspace"' EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    export CARGO_TARGET_DIR="$workspace/target"
    export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
    printf 'Downloading cpgit source from GitHub…\n'
    git clone --quiet --depth 1 --branch main https://github.com/codepilotsf/cpgit.git "$workspace/source"
    cd "$workspace/source"
    printf 'Building cpgit from commit %s. This may take several minutes.\n' "$(git rev-parse --short HEAD)"
    build
    printf '\nStarting guided setup…\n'
    as_root "$(system_python)" -I scripts/install.py --interactive --binary "$CARGO_TARGET_DIR/release/gitsvc"
}

main
