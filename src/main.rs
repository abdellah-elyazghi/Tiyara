#![windows_subsystem = "windows"]
#![allow(clippy::chunks_exact_to_as_chunks, clippy::large_enum_variant)]
//! Tiyara: memory, processes, services, startup, developer tools and a
//! security inspector for Windows 10 and 11.

mod apps;
mod automation;
mod catalog;
mod cleaner;
mod config;
mod crashes;
mod fileinfo;
mod health;
mod history;
#[macro_use]
mod i18n;
mod install;
mod leak;
mod memory;
mod metrics;
mod pchealth;
mod ports;
mod ps;
mod report;
mod security;
mod services;
mod startup;
mod tray;
mod ui;
mod win;
mod worker;
mod wsl;

use eframe::egui;

fn main() {
    config::migrate();
    let settings = config::load_settings();
    i18n::set_english(settings.english);
    let replace = std::env::args().any(|a| a == win::REPLACE);
    let hidden = std::env::args().any(|a| a == install::TRAY);
    let elevated = win::is_elevated();
    if !win::single_instance(replace) {
        tray::wake_other();
        return;
    }
    // Once installed, the scheduled task opens an elevated Tiyara without any
    // prompt. A newer copy than the installed one goes the usual way instead,
    // to update it.
    if settings.always_admin && !replace && !elevated && !install::outdated() && install::enabled() {
        win::release_instance();
        if install::run_task() && tray::wait_and_wake() {
            return;
        }
        if !win::single_instance(true) {
            return;
        }
    }
    // Refusing the Windows prompt is fine: Tiyara then runs with fewer powers.
    if settings.always_admin && !replace && !elevated && win::relaunch_as_admin().is_ok() {
        return;
    }

    let icon = egui::IconData { rgba: include_bytes!("../assets/icon_64.rgba").to_vec(), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(ui::TITLE)
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([1120.0, 640.0])
            .with_icon(icon),
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };
    let result = eframe::run_native(ui::TITLE, options, Box::new(|cc| Ok(Box::new(ui::App::new(cc, settings, hidden)))));
    if let Err(e) = result {
        win::error_box(&tf!(
            "La fenêtre n'a pas pu s'ouvrir : {e}\n\nMets à jour le pilote graphique (OpenGL 2.1 minimum).",
            "The window could not be opened: {e}\n\nUpdate the graphics driver (OpenGL 2.1 or later)."
        ));
    }
}
