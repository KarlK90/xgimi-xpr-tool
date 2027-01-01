// SPDX-FileCopyrightText: 2026 Stefan Kerkmann <karlk90@pm.me>
// SPDX-License-Identifier: GPL-2.0-only

use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{env, fs};

use anyhow::{Context, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};

use crate::device::{ActuatorParams, Device, XprMode};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SnapshotFile {
    pub created: String,
    pub device_serial: String,
    pub dlp_xpr_mode: bool,
    #[serde(flatten)]
    pub actuator_params: ActuatorParams,
}

pub fn executable_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn default_snapshot_path() -> PathBuf {
    let ts = Local::now().format("%Y%m%d-%H%M%S");
    executable_dir().join(format!("xpr-snapshot-{ts}.json"))
}

fn snapshot_sort_key(p: &Path) -> SystemTime {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Snapshot files next to the CLI executable (newest first).
pub fn list_snapshot_files() -> Vec<PathBuf> {
    let base = executable_dir();
    let Ok(read_dir) = fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut entries: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .map(|e| e.eq_ignore_ascii_case("json"))
                    .unwrap_or(false)
        })
        .collect();
    entries.sort_by_key(|a| std::cmp::Reverse(snapshot_sort_key(a)));
    entries
}

pub fn build_snapshot(dev: &Device) -> Result<SnapshotFile> {
    Ok(SnapshotFile {
        created: Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
        device_serial: dev.serial().to_string(),
        dlp_xpr_mode: dev.xpr_mode().0,
        // Live registers omit the stored inversion flags.
        actuator_params: dev.get_actuator_params(false)?,
    })
}

pub fn save_snapshot(dev: &Device, path: Option<&Path>) -> Result<PathBuf> {
    let p = path
        .map(PathBuf::from)
        .unwrap_or_else(default_snapshot_path);
    if let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create snapshot directory {}", parent.display()))?;
    }
    let data = build_snapshot(dev)?;
    let text = serde_json::to_string_pretty(&data).context("failed to serialize snapshot")?;
    fs::write(&p, text).with_context(|| format!("failed to write {}", p.display()))?;
    Ok(p)
}

pub fn load_snapshot(path: &Path) -> Result<SnapshotFile> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("failed to read snapshot {}", path.display()))?;
    serde_json::from_str(&text)
        .with_context(|| format!("failed to parse snapshot {}", path.display()))
}

pub fn restore_snapshot(dev: &mut Device, path: &Path) -> Result<()> {
    let data = load_snapshot(path)?;
    dev.update_actuator_params(|params| {
        *params = data.actuator_params.clone();
        Ok(())
    })?;
    dev.set_xpr_mode(XprMode(data.dlp_xpr_mode))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_snapshot_json_shape() {
        let text = r#"{
  "created": "2026-01-02T03:04:05",
  "device_serial": "abc",
  "dlp_xpr_mode": true,
  "Aact_fix_out_invert": 0,
  "Again": 64,
  "Alength": 230,
  "Bact_fix_out_invert": 1,
  "Bgain": 64,
  "Blength": 230,
  "Cact_fix_out_invert": 0,
  "Cgain": 78,
  "Clength": 220,
  "Dact_fix_out_invert": 1,
  "Dgain": 78,
  "Dlength": 220,
  "bSetImmediately": 1,
  "version": 1,
  "CRC32": 12345
}"#;
        let snap: SnapshotFile = serde_json::from_str(text).unwrap();
        assert_eq!(snap.created, "2026-01-02T03:04:05");
        assert_eq!(snap.device_serial, "abc");
        assert!(snap.dlp_xpr_mode);
        assert_eq!(snap.actuator_params.a_gain, 64);
        assert_eq!(snap.actuator_params.a_length, 230);
        assert_eq!(snap.actuator_params.c_gain, 78);
        assert_eq!(snap.actuator_params.c_length, 220);
        assert_eq!(snap.actuator_params.b_set_immediately, 1);
        assert_eq!(snap.actuator_params.version, 1);
        assert_eq!(snap.actuator_params.crc32, 12345);
    }

    #[test]
    fn missing_fields_are_rejected() {
        assert!(serde_json::from_str::<SnapshotFile>("{\"created\":\"x\"}").is_err());
    }
}
