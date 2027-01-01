#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod config_store;
mod focus;
mod gesture;
mod install;
mod keymap;
mod launcher;
mod layer;
mod mcp;
mod model;
mod notice;
mod platform;
mod render;
mod search;
mod settings;
mod sync;

fn main() {
    // stdio belongs exclusively to the MCP client. Do not start the overlay,
    // the settings server or the normal on-disk logger in this mode.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
        mcp::run();
        return;
    }
    if let Err(e) = start() {
        sync::log(&e);
        eprintln!("{e}");
    }
}
fn start() -> Result<(), String> {
    match std::env::args().nth(1).as_deref() {
        Some("--settings") => settings::run(true, false),
        Some("--effects") => settings::run(true, true),
        Some("--settings-test") => settings::run(false, false),
        Some("--check") => {
            let c = model::Config::read()?;
            let (b, source) = sync::read_bindings();
            let m = model::catalog(&b, true);
            println!(
                "{} | {} commands | {} bindings | {} scripts | {} layouts",
                source,
                b.len(),
                b.values().map(Vec::len).sum::<usize>(),
                m.values().filter(|a| a.source == "脚本").count(),
                c.layouts.len()
            );
            Ok(())
        }
        #[cfg(debug_assertions)]
        Some("--snapshot") => render::snapshot(),
        None => platform::run(),
        _ => Err("未知参数".into()),
    }
}
