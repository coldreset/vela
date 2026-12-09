//! Read-only parsers for the facts a recovery can get from `/proc` and sysfs.
//!
//! The phone-side reader lives in `vela-drm`; keeping the parsing here means it
//! can be tested with the exact text a device produced, without a device.

/// The boot facts Vela needs before it can draw the home page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cmdline {
    pub codename: Option<String>,
    pub slot: Option<u8>,
    pub verified_boot: Option<String>,
    pub dynamic_partitions: Option<bool>,
    pub virtual_ab: Option<bool>,
}

pub fn parse_cmdline(text: &str) -> Cmdline {
    let mut out = Cmdline::default();
    let mut sku = None;
    for token in text.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "androidboot.slot_suffix" => {
                out.slot = match value {
                    "_a" => Some(0),
                    "_b" => Some(1),
                    _ => None,
                };
            }
            "androidboot.hardware" => {
                if out.codename.is_none() {
                    out.codename = Some(value.to_string());
                }
            }
            "androidboot.hardware.sku" | "androidboot.product.hardware.sku" => {
                sku = Some(value.to_string());
            }
            "androidboot.verifiedbootstate" => out.verified_boot = Some(value.to_string()),
            "androidboot.dynamic_partitions" => out.dynamic_partitions = parse_switch(value),
            "androidboot.virtual_ab" => out.virtual_ab = parse_switch(value),
            _ => {}
        }
    }
    // the SKU is the product code (`mars`); hardware is the platform (`qcom`)
    if let Some(sku) = sku {
        out.codename = Some(sku);
    }
    out
}

/// The fields `cmd wifi status` gives us. Everything is optional because a
/// recovery build may not have the Android Wi-Fi service at all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiFacts {
    pub enabled: bool,
    pub connected: bool,
    pub ssid: Option<String>,
    pub ip: Option<String>,
    pub rssi: Option<i32>,
}

pub fn parse_wifi_status(text: &str) -> WifiFacts {
    let mut f = WifiFacts::default();
    for line in text.lines() {
        let line = line.trim();
        if line == "Wifi is enabled" {
            f.enabled = true;
        } else if line.contains("Wifi is not enabled") || line.contains("Wifi is disabled") {
            f.enabled = false;
        }
        if let Some(rest) = line.strip_prefix("Wifi is connected to ") {
            f.connected = true;
            let ssid = rest.trim().trim_matches('"');
            if !ssid.is_empty() {
                f.ssid = Some(ssid.to_string());
            }
        } else if line.starts_with("Wifi is not connected") {
            f.connected = false;
        }
        if line.starts_with("WifiInfo:") {
            if f.ssid.is_none() {
                if let Some(v) = between(line, "SSID: \"", "\"") {
                    f.ssid = Some(v.to_string());
                }
            }
            if f.ip.is_none() {
                if let Some(rest) = line.split("IP: /").nth(1) {
                    let ip = rest
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .next()
                        .unwrap_or("");
                    if !ip.is_empty() {
                        f.ip = Some(ip.to_string());
                    }
                }
            }
            if f.rssi.is_none() {
                if let Some(rest) = line.split("RSSI: ").nth(1) {
                    let value: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_digit() || *c == '-')
                        .collect();
                    f.rssi = value.parse().ok();
                }
            }
        }
    }
    f
}

/// RSSI to the four bars the transfer card draws.
pub fn signal_bars(rssi: Option<i32>) -> u8 {
    match rssi {
        Some(r) if r >= -50 => 4,
        Some(r) if r >= -60 => 3,
        Some(r) if r >= -70 => 2,
        Some(r) if r >= -80 => 1,
        _ => 0,
    }
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let rest = text.split(start).nth(1)?;
    rest.split(end).next()
}

/// What `gsi_tool status` says about the DSU guest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GsiStatus {
    /// `normal`: no GSI installed.
    Absent,
    /// Installed and enabled, but not the running system.
    Installed,
    /// The guest is the current system.
    Running,
    /// Installed but disabled.
    Disabled,
    Unknown,
}

pub fn parse_gsi_status(text: &str) -> GsiStatus {
    let mut running = false;
    let mut installed = false;
    let mut disabled = false;
    let mut normal = false;
    for line in text.lines() {
        match line.trim() {
            "running" => running = true,
            "installed" => installed = true,
            "disabled" => disabled = true,
            "normal" => normal = true,
            _ => {}
        }
    }
    if running {
        GsiStatus::Running
    } else if installed {
        if disabled {
            GsiStatus::Disabled
        } else {
            GsiStatus::Installed
        }
    } else if normal {
        GsiStatus::Absent
    } else {
        GsiStatus::Unknown
    }
}

/// Battery capacity, `0..=100`.
pub fn parse_percent(text: &str) -> Option<u8> {
    text.trim()
        .parse::<u16>()
        .ok()
        .filter(|v| *v <= 100)
        .map(|v| v as u8)
}

/// Battery temperature is reported in tenths of a degree Celsius.
pub fn parse_tenths_c(text: &str) -> Option<f32> {
    let raw: i32 = text.trim().parse().ok()?;
    let c = raw as f32 / 10.0;
    (-40.0..=150.0).contains(&c).then_some(c)
}

/// `status` is "Charging"/"Discharging"/"Full"; `online` is "1"/"0".
pub fn parse_charging(text: &str) -> Option<bool> {
    let s = text.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if s == "1" {
        return Some(true);
    }
    if s == "0" {
        return Some(false);
    }
    // "discharging" contains "charging", so it has to be checked first
    if s.contains("discharg") || s.contains("not charging") || s == "full" {
        Some(false)
    } else if s.contains("charg") {
        Some(true)
    } else {
        None
    }
}

/// `/proc/meminfo` in bytes: `(total, available)`. Falls back to `MemFree` on
/// kernels that do not export `MemAvailable`.
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let mut total = None;
    let mut available = None;
    let mut free = None;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else {
            continue;
        };
        let Some(value) = fields.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        match name {
            "MemTotal:" => total = Some(value.saturating_mul(1024)),
            "MemAvailable:" => available = Some(value.saturating_mul(1024)),
            "MemFree:" => free = Some(value.saturating_mul(1024)),
            _ => {}
        }
    }
    Some((total?, available.or(free)?))
}

/// `/proc/uptime` starts with seconds since boot; render `HH:MM`.
pub fn parse_uptime(text: &str) -> Option<String> {
    let seconds = text.split_whitespace().next()?.parse::<f64>().ok()?;
    let seconds = seconds.max(0.0) as u64;
    Some(format!(
        "{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60
    ))
}

fn parse_switch(value: &str) -> Option<bool> {
    match value {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// Android 14 keeps every persisted property in one protobuf file:
/// repeated `field 1 { field 1: name, field 2: value }`. Reading it directly
/// works in recovery even when init never loaded the props into its service.
pub fn parse_persistent_props(data: &[u8], want: &str) -> Option<String> {
    let mut i = 0usize;
    while i < data.len() {
        let (tag, n) = varint(&data[i..])?;
        i += n;
        if tag >> 3 != 1 || tag & 7 != 2 {
            return None;
        }
        let (len, n) = varint(&data[i..])?;
        i += n;
        let end = i.checked_add(len as usize)?;
        if end > data.len() {
            return None;
        }
        let mut j = i;
        let mut key = None;
        let mut value = None;
        while j < end {
            let (t2, n2) = varint(&data[j..])?;
            j += n2;
            if t2 & 7 != 2 {
                return None;
            }
            let (l2, n2) = varint(&data[j..])?;
            j += n2;
            let e2 = j.checked_add(l2 as usize)?;
            if e2 > end {
                return None;
            }
            match t2 >> 3 {
                1 => key = Some(&data[j..e2]),
                2 => value = Some(&data[j..e2]),
                _ => {}
            }
            j = e2;
        }
        if key == Some(want.as_bytes()) {
            return value.map(|v| String::from_utf8_lossy(v).trim().to_string());
        }
        i = end;
    }
    None
}

fn varint(data: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    let mut shift = 0;
    for (n, &byte) in data.iter().enumerate() {
        value |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some((value, n + 1));
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARSLINE: &str = "console=ttyMSM0,115200n8 androidboot.hardware=qcom \
        androidboot.hardware.sku=mars androidboot.product.hardware.sku=mars \
        androidboot.verifiedbootstate=orange androidboot.dynamic_partitions=true \
        androidboot.slot_suffix=_a rootwait ro init=/init";

    #[test]
    fn reads_the_phone_cmdline() {
        let c = parse_cmdline(MARSLINE);
        assert_eq!(c.codename.as_deref(), Some("mars"));
        assert_eq!(c.slot, Some(0));
        assert_eq!(c.verified_boot.as_deref(), Some("orange"));
        assert_eq!(c.dynamic_partitions, Some(true));
    }

    #[test]
    fn reads_slot_b_and_virtual_ab() {
        let c = parse_cmdline("androidboot.slot_suffix=_b androidboot.virtual_ab=1");
        assert_eq!(c.slot, Some(1));
        assert_eq!(c.virtual_ab, Some(true));
    }

    #[test]
    fn battery_values_are_bounded() {
        assert_eq!(parse_percent("87\n"), Some(87));
        assert_eq!(parse_percent("101"), None);
        assert_eq!(parse_percent("  "), None);
        assert_eq!(parse_tenths_c("341\n"), Some(34.1));
        assert_eq!(parse_tenths_c("-55"), Some(-5.5));
        assert_eq!(parse_tenths_c("9999"), None);
    }

    #[test]
    fn reads_gsi_tool_status() {
        assert_eq!(parse_gsi_status("normal\n"), GsiStatus::Absent);
        assert_eq!(
            parse_gsi_status("installed\nenabled\n[0] dsu\n"),
            GsiStatus::Installed
        );
        assert_eq!(
            parse_gsi_status("installed\ndisabled\n"),
            GsiStatus::Disabled
        );
        assert_eq!(
            parse_gsi_status("running\ninstalled\nenabled\n"),
            GsiStatus::Running
        );
        assert_eq!(parse_gsi_status(""), GsiStatus::Unknown);
        assert_eq!(parse_gsi_status("error: no service"), GsiStatus::Unknown);
    }

    #[test]
    fn reads_wifi_status() {
        let text = "Wifi is enabled\nWifi scanning is always available\n\
            Wifi is connected to \"HomeNet\"\n\
            WifiInfo: SSID: \"HomeNet\", BSSID: 00:11:22:33:44:55, \
            IP: /192.0.2.20, Security type: 2, RSSI: -23, Link speed: 2401Mbps\n";
        let wifi = parse_wifi_status(text);
        assert!(wifi.enabled);
        assert!(wifi.connected);
        assert_eq!(wifi.ssid.as_deref(), Some("HomeNet"));
        assert_eq!(wifi.ip.as_deref(), Some("192.0.2.20"));
        assert_eq!(wifi.rssi, Some(-23));
        assert_eq!(signal_bars(wifi.rssi), 4);

        let off = parse_wifi_status("Wifi is enabled\nWifi is not connected\n");
        assert!(off.enabled);
        assert!(!off.connected);
        assert_eq!(off.ssid, None);
        assert_eq!(signal_bars(off.rssi), 0);
    }

    #[test]
    fn reads_memory_and_uptime() {
        let mem = "MemTotal:       12288000 kB\nMemFree:         1000000 kB\nMemAvailable:    7000000 kB\n";
        assert_eq!(
            parse_meminfo(mem),
            Some((12_288_000 * 1024, 7_000_000 * 1024))
        );
        assert_eq!(parse_uptime("252.37 900.00\n"), Some("00:04".to_string()));
        assert_eq!(parse_uptime("7325.0 1.0"), Some("02:02".to_string()));
    }

    #[test]
    fn charging_status_is_unambiguous() {
        assert_eq!(parse_charging("Charging"), Some(true));
        assert_eq!(parse_charging("Discharging"), Some(false));
        assert_eq!(parse_charging("Not charging"), Some(false));
        assert_eq!(parse_charging("Full"), Some(false));
        assert_eq!(parse_charging("1"), Some(true));
        assert_eq!(parse_charging("0"), Some(false));
    }

    fn prop_entry(key: &str, value: &str) -> Vec<u8> {
        let mut inner = Vec::new();
        inner.push(0x0a);
        inner.push(key.len() as u8);
        inner.extend_from_slice(key.as_bytes());
        inner.push(0x12);
        inner.push(value.len() as u8);
        inner.extend_from_slice(value.as_bytes());
        let mut out = vec![0x0a, inner.len() as u8];
        out.extend_from_slice(&inner);
        out
    }

    #[test]
    fn reads_timezone_from_persistent_props() {
        let mut data = prop_entry("persist.sys.locale", "zh-CN");
        data.extend(prop_entry("persist.sys.timezone", "Asia/Shanghai"));
        data.extend(prop_entry("persist.vendor.vcb.enable", "false"));
        assert_eq!(
            parse_persistent_props(&data, "persist.sys.timezone").as_deref(),
            Some("Asia/Shanghai")
        );
        assert_eq!(parse_persistent_props(&data, "persist.missing"), None);
    }

    #[test]
    fn rejects_truncated_persistent_props() {
        let data = prop_entry("persist.sys.timezone", "Asia/Shanghai");
        assert_eq!(
            parse_persistent_props(&data[..data.len() - 1], "persist.sys.timezone"),
            None
        );
    }
}
