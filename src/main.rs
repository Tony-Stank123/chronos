//! Chronos: a tiny launcher, file finder and command bar for Windows.
#![windows_subsystem = "windows"]

mod cli;
mod commands;
mod config;
mod engine;
mod platform;
mod search;
mod store;
mod ui;
mod util;

fn main() {
    util::install_panic_hook();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--index") => search::indexer::run(),
        Some("--search") => cli::search(&args[1..]),
        Some("--parse") => cli::parse(&args[1..]),
        Some("--run") => cli::run(&args[1..]),
        Some("--windows") => cli::windows(),
        Some("--render") => cli::render(&args[1..]),
        Some("--toggle") => {
            if !ui::window::signal(ui::window::WM_TOGGLE) {
                ui::window::run(false);
            }
        }
        Some("--quit") => {
            ui::window::signal(ui::window::WM_QUITAPP);
        }
        Some("--background") => ui::window::run(true),
        Some("--relaunch") => ui::window::relaunch(),
        Some("--install") => cli::install(&args[1..]),
        Some("--uninstall") => cli::uninstall(&args[1..]),
        Some("--help") | Some("-h") | Some("/?") => println!("{}", cli::HELP),
        _ => ui::window::run(false),
    }
}
