// SPDX-FileCopyrightText: 2026 Stefan Kerkmann <karlk90@pm.me>
// SPDX-License-Identifier: GPL-2.0-only

use std::net::IpAddr;
use std::{net::SocketAddr, sync::LazyLock};

use adb_client::tcp::ADBTcpDevice;
use adb_client::{ADBDeviceExt, mdns::MDNSDevice};
use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};

pub const SERVICE: &str = "xgimi.hardware.gmpf.IDisplayManager/default";
pub const TX_SET_DLP_XPR_MODE: u32 = 44;
pub const TX_GET_DLP_XPR_MODE: u32 = 45;
pub const TX_SET_ACTUATOR_PARAM: u32 = 170;
pub const TX_GET_ACTUATOR_PARAM: u32 = 171;
pub const TX_GET_RAINBOW_REDUCTION_STATUS: u32 = 203;
pub const TX_GET_RAINBOW_REDUCTION_LEVEL: u32 = 204;
pub const TX_SET_RAINBOW_REDUCTION_STATUS: u32 = 205;
pub const TX_SET_RAINBOW_REDUCTION_LEVEL: u32 = 206;

static RE_ML_WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"0x[0-9a-f]+:\s+((?:[0-9a-f]{8}\s+)+)").unwrap());
static RE_PARCEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Parcel\((.*)\)").unwrap());
static RE_8HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[0-9a-fA-F]{8}\b").unwrap());

#[derive(Clone, Debug)]
pub struct DiscoveredDevice {
    pub fullname: String,
    pub address: SocketAddr,
}

impl PartialEq for DiscoveredDevice {
    fn eq(&self, other: &Self) -> bool {
        self.fullname == other.fullname
    }
}

impl Eq for DiscoveredDevice {}

impl DiscoveredDevice {
    pub fn from_mdns(device: MDNSDevice) -> Option<Self> {
        let ip = {
            let mut ipv4: Vec<_> = device.ipv4_addresses().into_iter().collect();
            ipv4.sort();
            ipv4.into_iter().next().map(IpAddr::V4)
        }
        .or_else(|| {
            let mut ipv6: Vec<_> = device.ipv6_addresses().into_iter().collect();
            ipv6.sort();
            ipv6.into_iter().next().map(IpAddr::V6)
        })?;
        let port = device.port().get();
        Some(Self {
            fullname: device.fullname,
            address: SocketAddr::new(ip, port),
        })
    }
}

pub struct Device {
    inner: ADBTcpDevice,
    /// Direct device address (`host:port`) used for snapshot metadata.
    address: String,
    xpr_mode: XprMode,
    actuator_params: ActuatorParams,
    rainbow_reduction_status: i32,
    rainbow_reduction_level: i32,
}

impl Device {
    /// Construct a device wrapper around an already established TCP ADB connection.
    pub fn new(inner: ADBTcpDevice, address: String) -> Self {
        Self {
            inner,
            address,
            xpr_mode: XprMode::default(),
            actuator_params: ActuatorParams::default(),
            rainbow_reduction_status: 0,
            rainbow_reduction_level: 1,
        }
    }

    /// Direct address used for snapshot metadata.
    pub fn serial(&self) -> &str {
        &self.address
    }

    pub fn shell(&self, command: &str) -> Result<String> {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let exit = self
            .inner
            .shell_command(command, Some(&mut stdout), Some(&mut stderr))
            .with_context(|| format!("adb shell failed for command: {command}"))?;
        let mut combined = stdout;
        combined.extend_from_slice(&stderr);
        let out = String::from_utf8_lossy(&combined).into_owned();
        if let Some(code) = exit
            && code != 0
        {
            bail!("adb shell failed ({code}): {}", out.trim());
        }
        Ok(out)
    }

    // ---- parcel reply decoding ---------------------------------------------

    pub fn decode_service_words(out: &str) -> Vec<u32> {
        // multi-line hex dump form:  "0x00000000: 00000000 00000001 ..."
        let mut words = Vec::new();
        let mut found = false;
        for cap in RE_ML_WORDS.captures_iter(out) {
            found = true;
            for w in cap[1].split_whitespace() {
                if let Ok(v) = u32::from_str_radix(w, 16) {
                    words.push(v);
                }
            }
        }
        if found {
            return words;
        }
        // single-line form:  "Result: Parcel(\t00000000 00000001   '........')"
        if let Some(cap) = RE_PARCEL.captures(out) {
            for m in RE_8HEX.find_iter(&cap[1]) {
                if let Ok(v) = u32::from_str_radix(m.as_str(), 16) {
                    words.push(v);
                }
            }
        }
        words
    }

    fn decode_reply_words(words: &[u32]) -> Result<Option<String>> {
        if words.len() < 2 {
            return Ok(None);
        }
        if words[0] != 0 {
            bail!("binder exception code {}", words[0]);
        }
        let n = words[1];
        if n == 0xFFFF_FFFF {
            return Ok(None);
        }
        let n = n as usize;
        let mut units = Vec::with_capacity(n);
        for w in words.iter().skip(2).take(n.div_ceil(2)) {
            units.push((w & 0xFFFF) as u16);
            units.push((w >> 16) as u16);
        }
        units.truncate(n);
        Ok(Some(String::from_utf16_lossy(&units)))
    }

    fn call_service_words(&self, tx: u32, args: &[String]) -> Result<Vec<u32>> {
        let mut parts = vec![
            "service".to_string(),
            "call".to_string(),
            SERVICE.to_string(),
            tx.to_string(),
        ];
        parts.extend(args.iter().cloned());
        let out = self.shell(&parts.join(" "))?;
        let words = Self::decode_service_words(&out);
        if words.is_empty() {
            bail!("empty reply: {}", out.trim());
        }
        if words[0] != 0 {
            bail!("binder exception code {}", words[0]);
        }
        Ok(words)
    }

    pub fn xpr_mode(&self) -> XprMode {
        self.xpr_mode
    }

    pub fn actuator_params(&self) -> &ActuatorParams {
        &self.actuator_params
    }

    pub fn rainbow_reduction_status(&self) -> i32 {
        self.rainbow_reduction_status
    }

    pub fn rainbow_reduction_level(&self) -> i32 {
        self.rainbow_reduction_level
    }

    /// Read the XPR mode, actuator parameters, and rainbow reduction settings
    /// into the device state.
    pub fn refresh_state(&mut self) -> Result<()> {
        let xpr_mode = XprMode(self.get_dlp_xpr_mode()?);
        let actuator_params = self.get_actuator_params(true)?;
        let rainbow_reduction_status = self.get_rainbow_reduction_status()?;
        let rainbow_reduction_level = self.get_rainbow_reduction_level()?;
        self.xpr_mode = xpr_mode;
        self.actuator_params = actuator_params;
        self.rainbow_reduction_status = rainbow_reduction_status;
        self.rainbow_reduction_level = rainbow_reduction_level;
        Ok(())
    }

    pub fn set_xpr_mode(&mut self, mode: XprMode) -> Result<()> {
        self.set_dlp_xpr_mode(mode.0)?;
        self.xpr_mode = mode;
        Ok(())
    }

    pub fn get_actuator_params(&self, from_device: bool) -> Result<ActuatorParams> {
        let words = self.call_service_words(
            TX_GET_ACTUATOR_PARAM,
            &[format!("i32 {}", i32::from(from_device))],
        )?;
        let reply = Self::decode_reply_words(&words)?
            .ok_or_else(|| anyhow::anyhow!("getActuatorParam returned no reply"))?;
        ActuatorParams::from_service_reply(&reply)
    }

    pub fn set_actuator_param_json(&self, json: &str) -> Result<()> {
        let words = self.call_service_words(
            TX_SET_ACTUATOR_PARAM,
            &[format!("s16 {}", shell_quote(json))],
        )?;
        if words.get(1).copied().unwrap_or(0) == 0 {
            bail!("setActuatorParam returned 0");
        }
        Ok(())
    }

    /// Persist actuator parameter updates through
    /// `IDisplayManager.setActuatorParam` (TX 170).
    pub fn update_actuator_params(
        &mut self,
        apply: impl FnOnce(&mut ActuatorParams) -> Result<()>,
    ) -> Result<()> {
        let mut params = self.get_actuator_params(true)?;
        // Live reads do not populate the persisted fix flags; keep them from
        // the cached env copy when available.
        if let Ok(cached) = self.get_actuator_params(false) {
            params.preserve_fix_flags_from(&cached);
        }
        apply(&mut params)?;
        let json = params.build_persist_json();
        self.set_actuator_param_json(&json)?;
        self.actuator_params = params;
        Ok(())
    }

    pub fn set_gain(&mut self, channel: usize, gain: i64) -> Result<()> {
        self.update_actuator_params(|params| params.set_gain(channel, gain))
    }

    pub fn set_length(&mut self, channel: usize, length: i64) -> Result<()> {
        self.update_actuator_params(|params| params.set_length(channel, length))
    }

    pub fn set_b_set_immediately(&mut self, value: bool) -> Result<()> {
        self.update_actuator_params(|params| params.set_b_set_immediately(value))
    }

    pub fn get_rainbow_reduction_status(&self) -> Result<i32> {
        let words = self.call_service_words(TX_GET_RAINBOW_REDUCTION_STATUS, &[])?;
        Ok(words.get(1).copied().unwrap_or(0) as i32)
    }

    pub fn get_rainbow_reduction_level(&self) -> Result<i32> {
        let words = self.call_service_words(TX_GET_RAINBOW_REDUCTION_LEVEL, &[])?;
        Ok(words.get(1).copied().unwrap_or(0) as i32)
    }

    pub fn set_rainbow_reduction_status(&mut self, status: i32) -> Result<()> {
        validate_range("Rainbow Reduction Status", i64::from(status), 0, 1)?;
        let words = self.call_service_words(
            TX_SET_RAINBOW_REDUCTION_STATUS,
            &[format!("i32 {status}")],
        )?;
        if words.get(1).copied().unwrap_or(0) == 0 {
            bail!("setRainbowReductionStatus returned 0");
        }
        self.rainbow_reduction_status = status;
        Ok(())
    }

    pub fn set_rainbow_reduction_level(&mut self, level: i32) -> Result<()> {
        validate_range("Rainbow Reduction Level", i64::from(level), 1, 3)?;
        let words = self.call_service_words(
            TX_SET_RAINBOW_REDUCTION_LEVEL,
            &[format!("i32 {level}")],
        )?;
        if words.get(1).copied().unwrap_or(0) == 0 {
            bail!("setRainbowReductionLevel returned 0");
        }
        self.rainbow_reduction_level = level;
        Ok(())
    }

    fn get_dlp_xpr_mode(&self) -> Result<bool> {
        let words = self.call_service_words(TX_GET_DLP_XPR_MODE, &[])?;
        Ok(words.get(1).copied().unwrap_or(0) != 0)
    }

    fn set_dlp_xpr_mode(&self, enable: bool) -> Result<()> {
        self.call_service_words(TX_SET_DLP_XPR_MODE, &[format!("i32 {}", i32::from(enable))])?;
        Ok(())
    }
}

// ---- persistent actuator parameters ----------------------------------------
//
// The service accepts a JSON document with a CRC32 over the JSON text after the
// first comma up to the closing `}`, then stores the 15-field CSV form in the
// XGIMI env DB key `actutor_param`. For DLP8445, actuator coils A and C map to
// XPR channels 0 and 1; B/D mirror them in the API and are ignored on hardware
// apply. Only coil gain (type 1) and length/segLen (type 8) are applied by
// `Dlp8445Chip::applyActutorChipCoil`.

/// XPR enable/disable flag (TX 44/45).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct XprMode(pub bool);

impl TryFrom<i64> for XprMode {
    type Error = anyhow::Error;

    fn try_from(value: i64) -> Result<Self> {
        validate_range("Enable", value, 0, 1)?;
        Ok(Self(value != 0))
    }
}

fn validate_range(name: &str, value: i64, lo: i64, hi: i64) -> Result<()> {
    if value < lo {
        bail!("{name}: {value} < min {lo}");
    }
    if value > hi {
        bail!("{name}: {value} > max {hi}");
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActuatorParams {
    #[serde(rename = "Aact_fix_out_invert")]
    pub a_act_fix_out_invert: i64,
    #[serde(rename = "Again")]
    pub a_gain: i64,
    #[serde(rename = "Alength")]
    pub a_length: i64,
    #[serde(rename = "Bact_fix_out_invert")]
    pub b_act_fix_out_invert: i64,
    #[serde(rename = "Bgain")]
    pub b_gain: i64,
    #[serde(rename = "Blength")]
    pub b_length: i64,
    #[serde(rename = "Cact_fix_out_invert")]
    pub c_act_fix_out_invert: i64,
    #[serde(rename = "Cgain")]
    pub c_gain: i64,
    #[serde(rename = "Clength")]
    pub c_length: i64,
    #[serde(rename = "Dact_fix_out_invert")]
    pub d_act_fix_out_invert: i64,
    #[serde(rename = "Dgain")]
    pub d_gain: i64,
    #[serde(rename = "Dlength")]
    pub d_length: i64,
    #[serde(rename = "bSetImmediately")]
    pub b_set_immediately: i64,
    #[serde(rename = "version")]
    pub version: i64,
    #[serde(rename = "CRC32")]
    pub crc32: i64,
}

impl Default for ActuatorParams {
    fn default() -> Self {
        Self {
            a_act_fix_out_invert: 0,
            a_gain: 0,
            a_length: 0,
            b_act_fix_out_invert: 0,
            b_gain: 0,
            b_length: 0,
            c_act_fix_out_invert: 0,
            c_gain: 0,
            c_length: 0,
            d_act_fix_out_invert: 0,
            d_gain: 0,
            d_length: 0,
            b_set_immediately: 1,
            version: 1,
            crc32: 0,
        }
    }
}

impl ActuatorParams {
    pub fn from_service_reply(reply: &str) -> Result<Self> {
        let trimmed = reply.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        if trimmed.is_empty() {
            bail!("empty actuatorParam JSON");
        }
        serde_json::from_str(trimmed).context("failed to parse actuatorParam JSON")
    }

    /// Update the DLP8445 active coil gain for a channel. Coils A/C are the
    /// DLP8445 channels 0/1; B/D mirror them in the normal persisted data.
    pub fn set_gain(&mut self, channel: usize, gain: i64) -> Result<()> {
        validate_range("DAC Gain", gain, 0, 255)?;
        let (active, mirror) = match channel {
            0 => (&mut self.a_gain, &mut self.b_gain),
            1 => (&mut self.c_gain, &mut self.d_gain),
            _ => bail!("invalid actuator channel {channel}"),
        };
        *active = gain;
        *mirror = gain;
        Ok(())
    }

    /// Update the DLP8445 active coil segment length for a channel.
    pub fn set_length(&mut self, channel: usize, length: i64) -> Result<()> {
        validate_range("Segment Length", length, 0, 4000)?;
        let (active, mirror) = match channel {
            0 => (&mut self.a_length, &mut self.b_length),
            1 => (&mut self.c_length, &mut self.d_length),
            _ => bail!("invalid actuator channel {channel}"),
        };
        *active = length;
        *mirror = length;
        Ok(())
    }

    pub fn set_b_set_immediately(&mut self, value: bool) -> Result<()> {
        self.b_set_immediately = i64::from(value);
        Ok(())
    }

    pub fn preserve_fix_flags_from(&mut self, cached: &ActuatorParams) {
        self.a_act_fix_out_invert = cached.a_act_fix_out_invert;
        self.b_act_fix_out_invert = cached.b_act_fix_out_invert;
        self.c_act_fix_out_invert = cached.c_act_fix_out_invert;
        self.d_act_fix_out_invert = cached.d_act_fix_out_invert;
    }

    /// Build the JSON accepted by `IDisplayManager.setActuatorParam`.
    ///
    /// `CRC32` must be the first field: the native parser scans from the first
    /// comma to the first `}` and validates the CRC over those bytes.
    pub fn build_persist_json(&self) -> String {
        let fields = [
            ("Aact_fix_out_invert", self.a_act_fix_out_invert),
            ("Again", self.a_gain),
            ("Alength", self.a_length),
            ("Bact_fix_out_invert", self.b_act_fix_out_invert),
            ("Bgain", self.b_gain),
            ("Blength", self.b_length),
            ("Cact_fix_out_invert", self.c_act_fix_out_invert),
            ("Cgain", self.c_gain),
            ("Clength", self.c_length),
            ("Dact_fix_out_invert", self.d_act_fix_out_invert),
            ("Dgain", self.d_gain),
            ("Dlength", self.d_length),
            ("bSetImmediately", self.b_set_immediately),
            ("version", 1),
        ];
        let rest = fields
            .iter()
            .map(|(key, value)| format!("\"{key}\":{value}"))
            .collect::<Vec<_>>()
            .join(",");
        let crc = crc32_xgimi(rest.as_bytes());
        format!("{{\"CRC32\":{crc},{rest}}}")
    }
}

/// XGIMI's `Xgimi_Utility::crc_32` from libxgimi.so.
///
/// Standard CRC-32/IEEE update loop, with its non-standard finalization:
/// returns `crc + 1` when the sign bit is clear, otherwise `!crc`.
pub fn crc32_xgimi(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        let mut c = (crc ^ u32::from(byte)) & 0xff;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xedb8_8320
            } else {
                c >> 1
            };
        }
        crc = c ^ (crc >> 8);
    }
    if (crc as i32) >= 0 {
        crc.wrapping_add(1)
    } else {
        !crc
    }
}

/// POSIX shell single-quote escaping.
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    if s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b))
    {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_empty_and_special() {
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("abc_1"), "abc_1");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn decode_multiline_parcel_string() {
        let out = "Result: Parcel(\n\
            0x00000000: 00000000 00000003 00420041 00000043\n\
            0x00000010: 00000000 '........'\n";
        let words = Device::decode_service_words(out);
        assert_eq!(words[0], 0);
        assert_eq!(words[1], 3);
        let s = Device::decode_reply_words(&words).unwrap().unwrap();
        assert_eq!(s, "ABC");
    }

    #[test]
    fn decode_single_line_parcel() {
        let out = "Result: Parcel(00000000 00000001 00000041   'A.......')";
        let words = Device::decode_service_words(out);
        let s = Device::decode_reply_words(&words).unwrap().unwrap();
        assert_eq!(s, "A");
    }

    #[test]
    fn crc32_xgimi_matches_lib_algorithm() {
        assert_eq!(crc32_xgimi(b"123456789"), 0x340b_c6da);
    }

    #[test]
    fn parse_tx171_sample() {
        let text = "{\"Aact_fix_out_invert\":0,\"Again\":64,\"Alength\":215,\"Bact_fix_out_invert\":1,\"Bgain\":64,\"Blength\":215,\"CRC32\":1599372114,\"Cact_fix_out_invert\":0,\"Cgain\":78,\"Clength\":220,\"Dact_fix_out_invert\":1,\"Dgain\":78,\"Dlength\":220,\"bSetImmediately\":1,\"version\":1}\0";
        let p = ActuatorParams::from_service_reply(text).unwrap();
        assert_eq!(p.a_gain, 64);
        assert_eq!(p.a_length, 215);
        assert_eq!(p.b_act_fix_out_invert, 1);
        assert_eq!(p.c_gain, 78);
        assert_eq!(p.c_length, 220);
        assert_eq!(p.d_act_fix_out_invert, 1);
        assert_eq!(p.b_set_immediately, 1);
        assert_eq!(p.version, 1);
        assert_eq!(p.crc32, 1599372114);
    }

    #[test]
    fn set_gain_and_length_map_channels() {
        let mut p = ActuatorParams::default();
        p.set_length(0, 315).unwrap();
        assert_eq!((p.a_length, p.b_length), (315, 315));
        assert_eq!((p.c_length, p.d_length), (0, 0));
        p.set_gain(1, 90).unwrap();
        assert_eq!((p.c_gain, p.d_gain), (90, 90));
        assert_eq!((p.a_gain, p.b_gain), (0, 0));
        p.set_b_set_immediately(false).unwrap();
        assert_eq!(p.b_set_immediately, 0);
        assert!(p.set_length(0, 4001).is_err());
        assert!(p.set_gain(0, 256).is_err());
        assert!(p.set_gain(2, 1).is_err());
    }

    #[test]
    fn xpr_mode_accepts_only_zero_or_one() {
        assert_eq!(XprMode::try_from(0).unwrap(), XprMode(false));
        assert_eq!(XprMode::try_from(1).unwrap(), XprMode(true));
        assert!(XprMode::try_from(2).is_err());
        assert!(XprMode::try_from(-1).is_err());
    }

    #[test]
    fn persist_json_has_crc_first_and_verifies() {
        let mut p = ActuatorParams::default();
        p.set_gain(0, 64).unwrap();
        p.set_length(0, 900).unwrap();
        p.set_gain(1, 78).unwrap();
        p.set_length(1, 950).unwrap();
        let json = p.build_persist_json();
        assert!(json.starts_with("{\"CRC32\":"));
        let comma = json.find(',').unwrap();
        let brace = json.rfind('}').unwrap();
        let covered = &json[comma + 1..brace];
        let computed = crc32_xgimi(covered.as_bytes());
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["CRC32"].as_u64().unwrap(), u64::from(computed));
        assert!(computed <= 0x7fff_ffff);
        let parsed_params = ActuatorParams::from_service_reply(&json).unwrap();
        assert_eq!(parsed_params.a_gain, 64);
        assert_eq!(parsed_params.a_length, 900);
        assert_eq!(parsed_params.c_gain, 78);
        assert_eq!(parsed_params.c_length, 950);
        assert_eq!(parsed_params.b_set_immediately, 1);
        assert_eq!(parsed_params.version, 1);
    }

    #[test]
    fn discovered_device_equality_uses_fullname_only() {
        let first = DiscoveredDevice {
            fullname: "aura-3._adb-tls-connect._tcp".to_string(),
            address: "192.168.1.10:5555".parse().unwrap(),
        };
        let same_name_new_address = DiscoveredDevice {
            fullname: "aura-3._adb-tls-connect._tcp".to_string(),
            address: "[fe80::1]:5555".parse().unwrap(),
        };
        let other = DiscoveredDevice {
            fullname: "other._adb-tls-connect._tcp".to_string(),
            address: "192.168.1.10:5555".parse().unwrap(),
        };

        assert_eq!(first, same_name_new_address);
        assert_ne!(first, other);
    }
}
