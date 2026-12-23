#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use std::{
    env, fs,
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::OnceLock,
    thread,
    time::Duration,
};

use directories::ProjectDirs;
use eframe::egui::{Context, IconData, ViewportBuilder};
use lily_launcher::{
    VERSION,
    engine::{Config, Engine},
};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("lily-launcher {VERSION}");
        return ExitCode::SUCCESS;
    }
    match run(args.iter().any(|a| a == "--restarted")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("lily-launcher: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(restarted: bool) -> Result<(), String> {
    let data = match env::var_os("LILY_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => ProjectDirs::from("", "", "lily-launcher").ok_or("no home folder")?.data_local_dir().to_owned(),
    };
    fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    let show = data.join("show");
    // Held for as long as this runs: two launchers would get in each other's way.
    let Some(_lock) = lock(&data.join("launcher.lock"), restarted)? else {
        return fs::write(show, "").map_err(|e| e.to_string());
    };

    let mut config = Config::new(data);
    for (name, base) in [
        ("LILY_API_URL", &mut config.bases.api),
        ("LILY_RAW_URL", &mut config.bases.raw),
        ("LILY_DOWNLOAD_URL", &mut config.bases.download),
    ] {
        if let Ok(url) = env::var(name) {
            *base = url;
        }
    }
    let exe = config.exe.clone();

    // The window comes after the engine, which wants to wake it.
    static WINDOW: OnceLock<Context> = OnceLock::new();
    let engine = Engine::start(config, || {
        if let Some(ctx) = WINDOW.get() {
            ctx.request_repaint();
        }
    });
    let icon = image::load_from_memory(include_bytes!("../assets/icon.png")).expect("the icon").into_rgba8();
    let icon = IconData { width: icon.width(), height: icon.height(), rgba: icon.into_raw() };
    let viewport = ViewportBuilder::default()
        .with_app_id("lily-launcher")
        .with_title("Lily Launcher")
        .with_icon(icon)
        .with_inner_size([1200.0, 870.0])
        .with_min_inner_size([420.0, 480.0]);
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native(
        "Lily Launcher",
        options,
        Box::new(|cc| {
            let _ = WINDOW.set(cc.egui_ctx.clone());
            Ok(Box::new(ui::App::new(&cc.egui_ctx, engine, show, exe)))
        }),
    )
    .map_err(|e| e.to_string())
}

/// `None` if another launcher is running. After an update the old one may need a moment to go.
fn lock(path: &Path, patient: bool) -> Result<Option<File>, String> {
    let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    for _ in 0..if patient { 50 } else { 1 } {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if patient => thread::sleep(Duration::from_millis(100)),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(_)) => return Ok(Some(file)), // no locks on this disk; better than no games
        }
    }
    Ok(None)
}
