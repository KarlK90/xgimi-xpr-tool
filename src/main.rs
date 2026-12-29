// SPDX-FileCopyrightText: 2026 Stefan Kerkmann <karlk90@pm.me>
// SPDX-License-Identifier: GPL-2.0-only

mod app;
mod device;
mod snapshot;

use std::sync::mpsc;

use adb_client::mdns::{MDNSDevice, MDNSDiscoveryService};
use anyhow::Result;
use eframe::egui;

use crate::app::XgimiXprApp;

fn main() -> Result<()> {
    egui_logger::builder().init()?;

    if let Err(e) = app::ensure_adb_key() {
        log::error!("ADB key error: {e}");
    }

    let (sender, receiver) = mpsc::channel::<MDNSDevice>();
    let mut discovery = MDNSDiscoveryService::new()?;
    discovery.start(sender)?;

    let app = XgimiXprApp::new(receiver);

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([700.0, 600.0])
            .with_min_inner_size([600.0, 500.0]),
        ..Default::default()
    };

    eframe::run_native(
        "XGIMI XPR Tool",
        native_options,
        Box::new(move |_cc| Ok(Box::new(app))),
    )
    .map_err(|e| anyhow::anyhow!("failed to run egui: {e}"))
}
