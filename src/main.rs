#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod tray;
mod ui;

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::Context;
use eframe::egui;
use single_instance::SingleInstance;
use tortray::app::{AppCore, RealApp};
use tortray::bridges::MoatFetcher;
use tortray::control::RealControlClient;
use tortray::process::RealLauncher;
use tortray::settings::{self, AppPaths, Settings};
use tortray::startup::WindowsAutostart;

const SINGLE_INSTANCE_KEY: &str = "TorTray-single-instance";
const SHOW_PORT: u16 = 39151;
const POLL_INTERVAL: Duration = Duration::from_secs(5);

fn main() -> anyhow::Result<()> {
    let minimized = std::env::args().any(|arg| arg == "--minimized");

    let instance = SingleInstance::new(SINGLE_INSTANCE_KEY)
        .map_err(|err| anyhow::anyhow!("could not create the single-instance guard: {err}"))?;
    if !instance.is_single() {
        request_show_existing();
        return Ok(());
    }

    let paths = AppPaths::new(AppPaths::default_dir());
    std::fs::create_dir_all(paths.dir()).context("could not create the TorTray data folder")?;
    let bundle_dir = settings::default_bundle_dir();
    let mut load_error = None;
    let settings_value = match settings::load(paths.dir(), bundle_dir.clone()) {
        Ok(settings_value) => settings_value,
        Err(err) => {
            load_error = Some(format!("{err}. Using default settings."));
            Settings::for_app_dir(paths.dir(), bundle_dir)
        }
    };

    let autostart =
        WindowsAutostart::new().context("could not find the TorTray executable path")?;
    let core: Arc<Mutex<RealApp>> = Arc::new(Mutex::new(AppCore::new(
        paths.clone(),
        settings_value,
        RealLauncher,
        RealControlClient,
        autostart,
        Arc::new(MoatFetcher),
    )));
    if let Some(message) = load_error {
        lock(&core).set_message(message);
    }
    {
        let mut app = lock(&core);
        if app.settings().auto_start_tor {
            app.start();
        }
    }

    let show_flag = Arc::new(AtomicBool::new(false));
    let ctx_slot: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    spawn_show_listener(Arc::clone(&show_flag), Arc::clone(&ctx_slot));
    spawn_poll_thread(Arc::clone(&core), Arc::clone(&ctx_slot));

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TorTray")
            .with_inner_size([620.0, 740.0])
            .with_min_inner_size([480.0, 520.0])
            .with_visible(!minimized),
        ..Default::default()
    };

    eframe::run_native(
        "TorTray",
        options,
        Box::new(move |cc| {
            *lock(&ctx_slot) = Some(cc.egui_ctx.clone());
            let tray = match tray::Tray::new() {
                Ok(tray) => Some(tray),
                Err(err) => {
                    lock(&core).set_message(format!("Could not create the tray icon: {err}"));
                    None
                }
            };
            {
                let ctx = cc.egui_ctx.clone();
                tray_icon::TrayIconEvent::set_event_handler(Some(
                    move |_event: tray_icon::TrayIconEvent| ctx.request_repaint(),
                ));
            }
            {
                let ctx = cc.egui_ctx.clone();
                tray_icon::menu::MenuEvent::set_event_handler(Some(Arc::new(
                    move |_event: tray_icon::menu::MenuEvent| ctx.request_repaint(),
                )));
            }
            let initial = lock(&core).snapshot();
            let app = ui::TorTrayApp::new(
                Arc::clone(&core),
                paths.clone(),
                tray,
                Arc::clone(&show_flag),
                initial,
            );
            Ok(Box::new(app))
        }),
    )
    .map_err(|err| anyhow::anyhow!("could not start the window: {err}"))?;
    Ok(())
}

/// Lock a mutex, recovering the guard if another thread panicked while holding it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Tell the already-running TorTray to show its window.
fn request_show_existing() {
    if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", SHOW_PORT)) {
        let _ = stream.write_all(b"show");
        let _ = stream.flush();
    }
}

/// Listen on loopback for show requests from a second TorTray launch.
fn spawn_show_listener(show_flag: Arc<AtomicBool>, ctx_slot: Arc<Mutex<Option<egui::Context>>>) {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", SHOW_PORT)) else {
        return;
    };
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stream.is_err() {
                continue;
            }
            show_flag.store(true, Ordering::SeqCst);
            if let Some(ctx) = lock(&ctx_slot).clone() {
                ctx.request_repaint();
            }
        }
    });
}

/// Poll tor process and control port every [`POLL_INTERVAL`] and wake the UI.
fn spawn_poll_thread(core: Arc<Mutex<RealApp>>, ctx_slot: Arc<Mutex<Option<egui::Context>>>) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(POLL_INTERVAL);
            {
                let mut app = lock(&core);
                app.poll_status_at(Instant::now());
            }
            if let Some(ctx) = lock(&ctx_slot).clone() {
                ctx.request_repaint();
            }
        }
    });
}
