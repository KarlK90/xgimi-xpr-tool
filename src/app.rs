// SPDX-FileCopyrightText: 2026 Stefan Kerkmann <karlk90@pm.me>
// SPDX-License-Identifier: GPL-2.0-only

use std::fs::OpenOptions;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use adb_client::mdns::MDNSDevice;
use adb_client::tcp::ADBTcpDevice;
use anyhow::{Context, Result, bail};
use eframe::egui;
use rand::rngs::SysRng;
use rsa::PrivateKey;
use rsa::pkcs8::{EncodePrivateKey, LineEnding};

use crate::device::{Device, DiscoveredDevice, XprMode};
use crate::snapshot::{executable_dir, list_snapshot_files, restore_snapshot, save_snapshot};

/// Default ADB private key path, matching adb_client's `get_default_adb_key_path()`.
fn default_adb_key_path() -> Result<PathBuf> {
    let dir = std::env::var_os("ANDROID_USER_HOME")
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join("android"))
        .or_else(|| std::env::home_dir().map(|home| home.join(".android")))
        .context("could not determine default ADB key path (HOME is unset)")?;
    Ok(dir.join("adbkey"))
}

/// Fallback ADB private key path, stored next to the executable.
fn executable_adb_key_path() -> PathBuf {
    executable_dir().join("adbkey")
}

fn generate_adb_key(path: &Path) -> Result<()> {
    let pem = PrivateKey::new(&mut SysRng, 2048)
        .context("failed to generate RSA ADB key")?
        .to_pkcs8_pem(LineEnding::LF)
        .context("failed to encode ADB key as PKCS#8 PEM")?;

    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("failed to create ADB key {}", path.display()))?
        .write_all(pem.as_bytes())
        .with_context(|| format!("failed to write ADB key {}", path.display()))
}

/// Ensures an ADB private key exists, preferring the default path and falling
/// back to a key next to the executable (generating it there if necessary).
pub fn ensure_adb_key() -> Result<PathBuf> {
    if let Ok(default_path) = default_adb_key_path()
        && default_path.is_file()
    {
        return Ok(default_path);
    }

    let key_path = executable_adb_key_path();
    if key_path.is_file() {
        return Ok(key_path);
    }

    if key_path.exists() {
        bail!(
            "ADB private key path {} is not a regular file",
            key_path.display()
        );
    }

    generate_adb_key(&key_path)?;
    log::warn!(
        "No ADB key found. Generated a new key at {}. Accept the debugging prompt on the device.",
        key_path.display()
    );

    Ok(key_path)
}

fn connect_device(addr: SocketAddr) -> Result<Device> {
    let key_path = ensure_adb_key()?;

    let inner = ADBTcpDevice::new_with_custom_private_key(addr, &key_path).with_context(|| {
        format!(
            "failed to connect directly to {addr} using ADB key {} (device may need to authorize this key, or the address/key is wrong)",
            key_path.display()
        )
    })?;

    Ok(Device::new(inner, addr.to_string()))
}

pub struct XgimiXprApp {
    mdns: Receiver<MDNSDevice>,
    manual_address: Option<SocketAddr>,
    manual_address_text: String,
    mdns_devices: Vec<DiscoveredDevice>,
    device: Option<Device>,
    snapshot_picker: bool,
    snapshots: Vec<PathBuf>,
    selected_snapshot: Option<usize>,
}

impl XgimiXprApp {
    pub fn new(mdns: Receiver<MDNSDevice>) -> Self {
        Self {
            mdns,
            manual_address: None,
            manual_address_text: String::new(),
            mdns_devices: Vec::new(),
            device: None,
            snapshot_picker: false,
            snapshots: Vec::new(),
            selected_snapshot: None,
        }
    }

    fn poll_mdns(&mut self) {
        let mut changed = false;
        for raw_device in self.mdns.try_iter() {
            let Some(device) = DiscoveredDevice::from_mdns(raw_device) else {
                continue;
            };
            if let Some(existing) = self.mdns_devices.iter_mut().find(|d| **d == device) {
                if existing.address.is_ipv6() && device.address.is_ipv4() {
                    *existing = device;
                    changed = true;
                }
            } else {
                self.mdns_devices.push(device);
                changed = true;
            }
        }
        if changed {
            self.mdns_devices
                .sort_by(|a, b| a.fullname.cmp(&b.fullname));
        }
    }

    fn connect_to(&mut self, addr: SocketAddr) {
        self.snapshot_picker = false;
        match connect_device(addr) {
            Ok(mut dev) => {
                log::info!("Connected to {addr}");
                let refreshed = dev.refresh_state();
                self.device = Some(dev);
                if let Err(e) = refreshed {
                    log::error!("failed to read state: {e}");
                }
            }
            Err(e) => {
                self.device = None;
                log::error!("connect error: {e}");
            }
        }
    }

    fn reload_state(&mut self) -> bool {
        let Some(dev) = self.device.as_mut() else {
            log::warn!("not connected");
            return false;
        };
        match dev.refresh_state() {
            Ok(()) => true,
            Err(e) => {
                log::error!("error: {e}");
                false
            }
        }
    }

    fn open_snapshot_picker(&mut self) {
        let files = list_snapshot_files();
        self.selected_snapshot = if files.is_empty() { None } else { Some(0) };
        self.snapshots = files;
        self.snapshot_picker = true;
    }

    fn apply_enable(&mut self, enabled: bool) {
        let Some(dev) = self.device.as_mut() else {
            log::warn!("not connected");
            return;
        };
        match dev.set_xpr_mode(XprMode(enabled)) {
            Ok(()) => {
                let enabled = i64::from(dev.xpr_mode().0);
                log::info!("Enable -> {enabled}");
            }
            Err(e) => log::error!("error: {e}"),
        }
    }

    fn apply_rainbow_reduction_status(&mut self, status: i32) {
        let Some(dev) = self.device.as_mut() else {
            log::warn!("not connected");
            return;
        };
        match dev.set_rainbow_reduction_status(status) {
            Ok(()) => log::info!("Rainbow Reduction Status -> {status}"),
            Err(e) => log::error!("error: {e}"),
        }
    }

    fn apply_rainbow_reduction_level(&mut self, level: i32) {
        let Some(dev) = self.device.as_mut() else {
            log::warn!("not connected");
            return;
        };
        match dev.set_rainbow_reduction_level(level) {
            Ok(()) => log::info!("Rainbow Reduction Level -> {level}"),
            Err(e) => log::error!("error: {e}"),
        }
    }

    fn apply_gain(&mut self, ch: usize, value: i64) {
        let Some(dev) = self.device.as_mut() else {
            log::warn!("not connected");
            return;
        };
        match dev.set_gain(ch, value) {
            Ok(()) => {
                let params = dev.actuator_params();
                let value = if ch == 0 {
                    params.a_gain
                } else {
                    params.c_gain
                };
                log::info!("DAC Gain ch{ch} -> {value} (persisted)");
            }
            Err(e) => log::error!("error: {e}"),
        }
    }

    fn apply_length(&mut self, ch: usize, value: i64) {
        let Some(dev) = self.device.as_mut() else {
            log::warn!("not connected");
            return;
        };
        match dev.set_length(ch, value) {
            Ok(()) => {
                let params = dev.actuator_params();
                let value = if ch == 0 {
                    params.a_length
                } else {
                    params.c_length
                };
                log::info!("Segment Length ch{ch} -> {value} (persisted)");
            }
            Err(e) => log::error!("error: {e}"),
        }
    }

    fn apply_b_set_immediately(&mut self, value: bool) {
        let Some(dev) = self.device.as_mut() else {
            log::warn!("not connected");
            return;
        };
        match dev.set_b_set_immediately(value) {
            Ok(()) => log::info!("bSetImmediately -> {} (persisted)", i64::from(value)),
            Err(e) => log::error!("error: {e}"),
        }
    }

    fn save_snapshot(&mut self) {
        let result = match self.device.as_ref() {
            Some(dev) => save_snapshot(dev, None),
            None => Err(anyhow::anyhow!("not connected")),
        };
        match result {
            Ok(p) => log::info!("snapshot saved: {}", p.display()),
            Err(e) => log::error!("error: {e}"),
        }
    }

    fn restore_snapshot(&mut self, path: &Path) {
        let result = match self.device.as_mut() {
            Some(dev) => restore_snapshot(dev, path),
            None => Err(anyhow::anyhow!("not connected")),
        };
        match result {
            Ok(()) => {
                if self.reload_state() {
                    log::info!("snapshot restored: {}", path.display());
                }
            }
            Err(e) => log::error!("error: {e}"),
        }
        self.snapshot_picker = false;
    }

    fn reload(&mut self) {
        if self.reload_state() {
            log::info!("state reloaded");
        }
    }

    fn disconnect(&mut self) {
        self.device = None;
        self.snapshot_picker = false;
        log::info!("disconnected");
    }

    fn show_connection_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);

        ui.label("Discovered mDNS devices (Click to connect)");
        for dev in self.mdns_devices.clone() {
            let target = SocketAddr::new(dev.address.ip(), 5555);
            let label = format!("{} - {}", dev.fullname, target);
            if ui.selectable_label(false, label).clicked() {
                self.connect_to(target);
            }
        }

        ui.add_space(8.0);
        let mut changed = false;
        let mut connect_manual = false;
        ui.horizontal(|ui| {
            ui.label("Direct connection:");
            changed = ui
                .add(
                    egui::TextEdit::singleline(&mut self.manual_address_text)
                        .desired_width(240.0)
                        .hint_text("IP:PORT"),
                )
                .lost_focus();
            let can_connect = self.manual_address.is_some();
            connect_manual = ui
                .add_enabled(can_connect, egui::Button::new("Connect"))
                .clicked();
            if changed {
                let text = self.manual_address_text.trim();
                if text.is_empty() {
                    self.manual_address = None;
                } else {
                    match text.parse::<SocketAddr>() {
                        Ok(addr) => self.manual_address = Some(addr),
                        Err(e) => {
                            self.manual_address = None;
                            log::error!("connect error: invalid device address {text:?}: {e}");
                        }
                    }
                }
            }
            if connect_manual && let Some(addr) = self.manual_address {
                self.connect_to(addr);
            }
        });
    }

    fn show_device_ui(&mut self, ui: &mut egui::Ui) {
        let address = self
            .device
            .as_ref()
            .map(|dev| dev.serial().to_string())
            .unwrap_or_default();
        ui.label(format!("Connected to {address}"));
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            if ui.button("Save Snapshot").clicked() {
                self.save_snapshot();
            }
            if ui.button("Load Snapshot").clicked() {
                self.open_snapshot_picker();
            }
            if ui.button("Reload").clicked() {
                self.reload();
            }
            if ui.button("Disconnect").clicked() {
                self.disconnect();
            }
            if ui.button("Quit").clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
        ui.separator();

        self.show_device_parameters(ui);

        if self.snapshot_picker {
            self.show_snapshot_modal(ui.ctx());
        }
    }

    fn show_snapshot_modal(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("restore_snapshot_modal")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Restore snapshot");
            ui.label(format!("Snapshots in {}", executable_dir().display()));
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for (idx, path) in self.snapshots.iter().enumerate() {
                        let selected = self.selected_snapshot == Some(idx);
                        let label = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        if ui.selectable_label(selected, label).clicked() {
                            self.selected_snapshot = Some(idx);
                        }
                    }
                });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let can_restore = self.selected_snapshot.is_some();
                if ui
                    .add_enabled(can_restore, egui::Button::new("Restore"))
                    .clicked()
                    && let Some(path) = self
                        .selected_snapshot
                        .and_then(|idx| self.snapshots.get(idx))
                        .cloned()
                {
                    self.restore_snapshot(&path);
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if close
            || modal.backdrop_response.clicked()
            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.snapshot_picker = false;
        }
    }

    fn show_device_parameters(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut enabled = self.device.as_ref().is_some_and(|dev| dev.xpr_mode().0);
            ui.label("XPR Actuator");
            if ui.checkbox(&mut enabled, "Enable").changed() {
                self.apply_enable(enabled);
            }
        });

        let (
            mut gain,
            mut length,
            mut b_set_immediately,
            crc32,
            mut rainbow_enabled,
            mut rainbow_level,
        ) = {
            let Some(dev) = self.device.as_ref() else {
                return;
            };
            let params = dev.actuator_params();
            (
                [params.a_gain, params.c_gain],
                [params.a_length, params.c_length],
                params.b_set_immediately != 0,
                params.crc32,
                dev.rainbow_reduction_status() != 0,
                dev.rainbow_reduction_level(),
            )
        };
        let bit_range = 0..=1;
        let gain_range = 0..=255;
        let length_range = 0..=4000;

        ui.horizontal(|ui| {
            ui.label("Rainbow Reduction");
            if ui.checkbox(&mut rainbow_enabled, "Enable").changed() {
                self.apply_rainbow_reduction_status(i32::from(rainbow_enabled));
            }
            ui.separator();
            ui.label("Level");
            if ui
                .add(
                    egui::DragValue::new(&mut rainbow_level)
                        .range(1..=3)
                        .speed(1.0)
                        .update_while_editing(false),
                )
                .changed()
            {
                self.apply_rainbow_reduction_level(rainbow_level);
            }
        });
        ui.add_space(8.0);

        egui::Grid::new("xpr_parameter_grid")
            .num_columns(4)
            .striped(true)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                ui.strong("Setting");
                ui.strong("Channel 0");
                ui.strong("Channel 1");
                ui.strong("Range");
                ui.end_row();

                ui.label("DAC Gain");
                if ui
                    .add(
                        egui::DragValue::new(&mut gain[0])
                            .range(gain_range.clone())
                            .speed(1.0)
                            .update_while_editing(false),
                    )
                    .changed()
                {
                    self.apply_gain(0, gain[0]);
                }
                if ui
                    .add(
                        egui::DragValue::new(&mut gain[1])
                            .range(gain_range.clone())
                            .speed(1.0)
                            .update_while_editing(false),
                    )
                    .changed()
                {
                    self.apply_gain(1, gain[1]);
                }
                ui.label(format!("{}..{}", gain_range.start(), gain_range.end()));
                ui.end_row();

                ui.label("Subframe Delay (µs)");
                if ui
                    .add(
                        egui::DragValue::new(&mut length[0])
                            .range(length_range.clone())
                            .speed(1.0)
                            .update_while_editing(false),
                    )
                    .changed()
                {
                    self.apply_length(0, length[0]);
                }
                if ui
                    .add(
                        egui::DragValue::new(&mut length[1])
                            .range(length_range.clone())
                            .speed(1.0)
                            .update_while_editing(false),
                    )
                    .changed()
                {
                    self.apply_length(1, length[1]);
                }
                ui.label(format!("{}..{}", length_range.start(), length_range.end()));
                ui.end_row();

                ui.label("bSetImmediately");
                if ui.checkbox(&mut b_set_immediately, "").changed() {
                    self.apply_b_set_immediately(b_set_immediately);
                }
                ui.label("-");
                ui.label(format!("{}..{}", bit_range.start(), bit_range.end()));
                ui.end_row();

                ui.label("version");
                ui.label("1");
                ui.label("-");
                ui.label("-");
                ui.end_row();

                ui.label("CRC32");
                ui.label(crc32.to_string());
                ui.label("-");
                ui.label("-");
                ui.end_row();
            });
    }
}

impl eframe::App for XgimiXprApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_mdns();

        egui::Panel::bottom("Log").show(ui, |ui| {
            egui_logger::logger_ui()
                .enable_categories_button(false)
                .enable_autoscroll(true)
                .enable_levels_button(false)
                .enable_time_button(false)
                .enable_search(false)
                .show(ui);
        });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("XGIMI XPR Tool");
            ui.separator();
            if self.device.is_some() {
                self.show_device_ui(ui);
            } else {
                self.show_connection_ui(ui);
                ui.ctx().request_repaint_after(Duration::from_millis(250));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn generates_valid_pkcs8_adb_key() {
        let path = std::env::temp_dir().join(format!(
            "xpr-cli-test-key-{}-{}.pem",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_file(&path);
        generate_adb_key(&path).unwrap();
        let pem = fs::read_to_string(&path).unwrap();
        assert!(pem.starts_with("-----BEGIN PRIVATE KEY-----"));
        use rsa::pkcs8::DecodePrivateKey;
        PrivateKey::from_pkcs8_pem(&pem).unwrap();
        assert!(generate_adb_key(&path).is_err());
        let _ = fs::remove_file(&path);
    }
}
