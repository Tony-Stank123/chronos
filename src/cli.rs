//! Command-line entry points, handy for scripts and for checking behaviour.

use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use crate::engine::{Bus, Engine, Msg};
use crate::search::{self, Scope};
use crate::{commands::actions, commands::nlp, platform::wm, ui, util};
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, MessageBoxW};

pub const HELP: &str = "\
Chronos
  chronos                      start (or show) the launcher
  chronos --background         start hidden in the tray
  chronos --toggle             show / hide the running launcher
  chronos --quit               stop the running launcher
  chronos --run \"<command>\"    run a command, e.g. \"open settings on right and notepad on left\"
  chronos --parse \"<command>\"  show what a command would do
  chronos --search \"<text>\" [scope]
  chronos --index              rebuild the index now
  chronos --install            install for the current user (no administrator rights)
  chronos --uninstall          remove it again (--data also deletes settings and indexes)
  chronos --windows            list open windows";

fn engine() -> Arc<Engine> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let engine = Engine::new();
    if engine.apps().is_empty() {
        let list = crate::platform::apps::enumerate();
        crate::platform::apps::save_cache(&list);
        *engine.apps.write().unwrap() = Arc::new(list);
    }
    engine
}

pub fn parse(args: &[String]) {
    let text = args.join(" ");
    match engine().parse(&text) {
        Some(plan) => {
            for step in &plan.steps {
                println!("{}", nlp::describe(step));
            }
            if plan.needs_confirm() {
                println!("(needs confirmation)");
            }
        }
        None => println!("(not a command)"),
    }
}

pub fn run(args: &[String]) {
    let yes = args.iter().any(|a| a == "--yes");
    let text = args.iter().filter(|a| *a != "--yes").cloned().collect::<Vec<_>>().join(" ");
    let engine = engine();
    let Some(plan) = engine.parse(&text) else {
        println!("(not a command)");
        return;
    };
    println!("{}", plan.title());
    if plan.needs_confirm() && !yes {
        println!("This needs confirmation; add --yes to run it.");
        return;
    }
    let bus: Bus = Arc::new(|m| match m {
        Msg::Notify { title, body } => println!("{title}: {body}"),
        Msg::Copy { text, note } => {
            // the console has no window of its own to own the clipboard
            println!("{note}: {text}");
        }
        _ => {}
    });
    let foreground = wm::list().first().map(|w| w.hwnd).unwrap_or(0);
    let context = actions::Run { engine, bus, previous: foreground, monitor: wm::cursor_monitor() };
    actions::execute(&context, &plan);
    // timers run on their own threads
    for step in &plan.steps {
        if let nlp::Step::Timer { secs, .. } | nlp::Step::Later { secs, .. } = step {
            std::thread::sleep(Duration::from_secs(*secs + 1));
        }
    }
}

pub fn search(args: &[String]) {
    let text = args.first().cloned().unwrap_or_default();
    let scope = args.get(1).map(|s| ui::render::scope_from(s)).unwrap_or(Scope::All);
    let engine = engine();
    println!("index: {}", engine.status_text());
    let started = Instant::now();
    search::run(&engine, &text, scope, 0, &|items, done| {
        println!(
            "--- stage at {:.1} ms ({} results{})",
            started.elapsed().as_secs_f64() * 1000.0,
            items.len(),
            if done { ", final" } else { "" }
        );
        if done {
            for i in items.iter().take(30) {
                println!("[{}] {}  |  {}  |  {}", i.section, i.title, i.subtitle, i.tag);
            }
        }
    });
}

pub fn windows() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    for (i, m) in wm::monitors().iter().enumerate() {
        println!("monitor {i}: work {},{} {}x{}", m.work.left, m.work.top, m.work.right - m.work.left, m.work.bottom - m.work.top);
    }
    for w in wm::list() {
        let r = wm::rect_of(w.hwnd);
        println!(
            "{} | {} | {},{} {}x{}{} | {}",
            w.exe,
            w.class,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            if w.minimized { " (minimised)" } else { "" },
            w.title
        );
    }
}

fn ask(question: &str, title: &str) -> bool {
    let (q, t) = (util::wide(question), util::wide(title));
    unsafe { MessageBoxW(None, util::pcw(&q), util::pcw(&t), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES }
}

pub fn install(args: &[String]) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let quiet = args.iter().any(|a| a == "--quiet");
    ui::window::stop_running();
    match crate::platform::install::install() {
        Ok(()) => {
            println!("installed to {}", crate::platform::install::dir().display());
            if !args.iter().any(|a| a == "--no-start") {
                let _ = std::process::Command::new(crate::platform::install::exe()).spawn();
            }
        }
        Err(e) => {
            println!("install failed: {e}");
            if !quiet {
                ask(&e, "Chronos couldn't be installed");
            }
            std::process::exit(1);
        }
    }
}

pub fn uninstall(args: &[String]) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let quiet = args.iter().any(|a| a == "--quiet");
    if !quiet && !ask("Remove Chronos from this PC?", "Uninstall Chronos") {
        return;
    }
    let data = args.iter().any(|a| a == "--data")
        || (!quiet
            && ask(
                "Also delete your Chronos settings, saved layouts and search index?\n\nChoose No to keep them for a future install.",
                "Uninstall Chronos",
            ));
    ui::window::stop_running();
    crate::platform::install::uninstall(data);
    println!("uninstalled");
}

/// `--render out.png [query] [--scope name] [--select n] [--menu] [--capture] [--scale k] [--demo] [--no-caret] [--side]`
/// `--demo` leaves out the windows you have open; use it for pictures you will share.
pub fn render(args: &[String]) {
    let mut o = ui::render::Options {
        out: String::new(),
        query: String::new(),
        scope: Scope::All,
        selected: 0,
        menu: false,
        capture: false,
        caret: true,
        scale: 1.25,
        side: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--scope" => o.scope = it.next().map(|s| ui::render::scope_from(s)).unwrap_or(Scope::All),
            "--select" => o.selected = it.next().and_then(|s| s.parse().ok()).unwrap_or(0),
            "--scale" => o.scale = it.next().and_then(|s| s.parse().ok()).unwrap_or(1.25),
            "--menu" => o.menu = true,
            "--capture" => o.capture = true,
            "--side" => o.side = true,
            "--no-caret" => o.caret = false,
            "--demo" => crate::platform::wm::HIDE_WINDOWS.store(true, std::sync::atomic::Ordering::Relaxed),
            _ if o.out.is_empty() => o.out = a.clone(),
            _ => o.query = a.clone(),
        }
    }
    match ui::render::render(&o) {
        Ok(()) => println!("rendered {}", o.out),
        Err(e) => println!("render failed: {e}"),
    }
}
