#!/bin/sh
# Builds and installs `omt` on macOS and Ubuntu. Run it again to upgrade.
#
#   ./install.sh                  builds this checkout
#   curl -fsSL https://raw.githubusercontent.com/mbenencase/oh-my-term/main/install.sh | sh
#                                 builds the latest `main`
#
# It adds what the build needs only when it is missing: a C compiler and Rust.

set -eu

REPO=https://github.com/mbenencase/oh-my-term
# Keep in step with `rust-version` in Cargo.toml.
MIN_RUST_MINOR=89

say() { printf '==> %s\n' "$*"; }
die() {
    printf 'install.sh: %s\n' "$*" >&2
    exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }

macos_tools() {
    # /usr/bin/cc is always there; without the tools it only opens a dialog.
    if ! xcode-select -p >/dev/null 2>&1; then
        xcode-select --install || true
        die "finish installing the Command Line Tools in the dialog, then run this again"
    fi
}

linux_tools() {
    if have cc && have curl; then
        return
    fi
    have apt-get || die "install a C compiler and curl, then run this again"
    sudo=
    if [ "$(id -u)" -ne 0 ]; then
        have sudo || die "run as root: apt-get install build-essential curl ca-certificates"
        sudo=sudo
    fi
    say "Installing build-essential and curl with apt"
    $sudo apt-get update
    $sudo apt-get install -y build-essential curl ca-certificates
}

# True when the cargo on PATH runs and is new enough.
cargo_ok() {
    version=$(cargo --version 2>/dev/null) || return 1
    version=${version#cargo }
    major=${version%%.*}
    minor=${version#*.}
    minor=${minor%%.*}
    [ "$major" -gt 1 ] || [ "$minor" -ge "$MIN_RUST_MINOR" ]
}

# Runs a cargo that can build omt, installing Rust when needed.
setup_cargo() {
    if cargo_ok; then
        run_cargo() { cargo "$@"; }
        return
    fi
    if have rustup; then
        say "Updating Rust with rustup"
        rustup toolchain install stable --profile minimal
    else
        say "Installing Rust with rustup (https://rustup.rs)"
        # Without the variable, rustup prints an error about an older Rust from apt or Homebrew,
        # then goes on.
        curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs |
            RUSTUP_INIT_SKIP_PATH_CHECK=yes sh -s -- -y --profile minimal
        have rustup || die "rustup did not install"
    fi
    run_cargo() { rustup run stable cargo "$@"; }
}

main() {
    if [ "$(id -u)" -eq 0 ] && [ -n "${SUDO_USER:-}" ]; then
        die "run this without sudo; it asks for sudo when it needs it"
    fi

    case $(uname -s) in
        Darwin) macos_tools ;;
        Linux) linux_tools ;;
        *) die "only macOS and Linux are supported" ;;
    esac

    cargo_home=${CARGO_HOME:-$HOME/.cargo}
    user_path=$PATH
    PATH=$cargo_home/bin:$PATH
    setup_cargo

    # Piped into sh, $0 is the shell's name and not a file.
    dir=
    if [ -f "$0" ]; then
        dir=$(cd "$(dirname "$0")" && pwd)
    fi
    root=${CARGO_INSTALL_ROOT:-$cargo_home}
    if [ -n "$dir" ] && [ -f "$dir/Cargo.toml" ]; then
        say "Building omt from $dir"
        run_cargo install --locked --root "$root" --path "$dir"
    else
        say "Building omt from $REPO"
        run_cargo install --locked --root "$root" --git "$REPO" --branch main oh-my-term
    fi

    say "Installed $("$root/bin/omt" --version) in $root/bin"
    case :$user_path: in
        *":$root/bin:"*) say "Run it with: omt" ;;
        *)
            say "Open a new terminal and run: omt"
            say "If it is not found, add this line to your shell's profile:"
            # shellcheck disable=SC2016 # $PATH is for the user's shell to expand
            printf '    export PATH="%s:$PATH"\n' "$root/bin"
            ;;
    esac
}

main "$@"
