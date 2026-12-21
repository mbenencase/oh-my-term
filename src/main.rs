use std::io::IsTerminal;

const USAGE: &str = "usage: omt [--version | --help]

oh-my-term - a terminal for tabs, workspaces, Claude Code sessions and files.
Run it with no argument inside a terminal. ctrl+b ? lists the keys.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => {}
        ["--version"] | ["-V"] => {
            println!("omt {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        ["--help"] | ["-h"] => {
            print!("{USAGE}");
            return;
        }
        ["hook"] => oh_my_term::claude::run_hook(),
        _ => {
            eprint!("{USAGE}");
            std::process::exit(2);
        }
    }
    if std::env::var_os("OMT_SOCKET")
        .is_some_and(|s| oh_my_term::claude::socket_alive(std::path::Path::new(&s)))
    {
        eprintln!("omt: already inside oh-my-term");
        std::process::exit(1);
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        eprintln!("omt: not a terminal");
        std::process::exit(1);
    }
    if let Err(e) = oh_my_term::app::run() {
        eprintln!("omt: {e:#}");
        std::process::exit(1);
    }
}
