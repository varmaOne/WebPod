//! WebPod: one shell, many pods.
//!
//! One binary is both the Hub and the Pod runtime. Launched from a generated
//! Pod bundle (its Info.plist names the Pod) it runs that Pod; otherwise it
//! runs the Hub. A few headless commands exist for packaging and tests.

#![allow(unused_unsafe)] // objc2 marks some bindings safe and others not; one style is easier to read.

mod app;
mod auth;
mod hub;
mod icon;
mod ipc;
mod menu;
mod net;
mod notify;
mod pod_app;
mod pod_sheet;
mod settings;
mod site_icon;
mod state;
mod toolbar;
mod tools;
mod ui;
mod updates;
mod web;

/// Process start, for launch-time benchmarks.
pub static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn main() {
    START.get_or_init(std::time::Instant::now);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
    match arg(0).as_str() {
        "--probe" => tools::probe(&arg(1), &arg(2), &arg(3)),
        "--create-pod" => tools::create_pod(&arg(1), &arg(2)),
        "--render-icon" => tools::render_icon(&arg(1)),
        "--site-icon" => tools::site_icon(&arg(1), &arg(2), &arg(3)),
        "--pod" => pod_app::run(&arg(1)),
        _ => match state::info("WebPodID") {
            Some(pod_id) => pod_app::run(&pod_id),
            None => hub::run(),
        },
    }
}
