# Oh-My-Term

This is a project just 4fun.

## Install

On macOS or Ubuntu (WSL2 included):

```bash
curl -fsSL https://raw.githubusercontent.com/mbenencase/oh-my-term/main/install.sh | sh
```

Or, from a clone, run `./install.sh` to build that checkout.

The script builds `omt` from source and puts it in `~/.cargo/bin`. If they are missing, it first
installs a C compiler (Xcode Command Line Tools on macOS, `build-essential` through `sudo apt-get`
on Ubuntu) and Rust (through [rustup](https://rustup.rs)). Run it again to upgrade.

Then run `omt` inside your terminal; `ctrl+b ?` lists the keys.

To uninstall: `cargo uninstall oh-my-term`.
