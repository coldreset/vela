//! Wi-Fi as a recovery can do it: `wpa_supplicant` + `wpa_cli`, no Android
//! service behind it.
//!
//! Everything here is text in, text out — parsing what `wpa_cli` prints and
//! building the config `wpa_supplicant` reads — so the parts that decide
//! "which network, is it open, what did we connect to" can be tested without a
//! radio.

/// Return true only when the most-specific mount covering path is volatile.
pub fn is_volatile_mount(mounts: &str, path: &str) -> bool {
    if !path.starts_with('/') {
        return false;
    }
    let mut best: Option<(usize, bool)> = None;
    for line in mounts.lines() {
        let mut fields = line.split_whitespace();
        let _source = match fields.next() {
            Some(value) => value,
            None => continue,
        };
        let mount_point = match fields.next() {
            Some(value) => value.replace("\\040", " "),
            None => continue,
        };
        let fs_type = match fields.next() {
            Some(value) => value,
            None => continue,
        };
        let covers = mount_point == "/"
            || path == mount_point
            || path
                .strip_prefix(&mount_point)
                .map(|suffix| suffix.starts_with('/'))
                .unwrap_or(false);
        if covers && best.map(|(len, _)| mount_point.len() > len).unwrap_or(true) {
            best = Some((
                mount_point.len(),
                matches!(fs_type, "tmpfs" | "ramfs" | "rootfs"),
            ));
        }
    }
    best.map(|(_, volatile)| volatile).unwrap_or(false)
}

/// One row of `wpa_cli scan_results`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanEntry {
    pub bssid: String,
    /// dBm, as the supplicant reports it (negative).
    pub signal: i32,
    /// The `[...]` flags, e.g. `[WPA2-PSK-CCMP][ESS]`.
    pub flags: String,
    pub ssid: String,
}

impl ScanEntry {
    /// No WPA/RSN in the flags means anyone can join.
    pub fn secured(&self) -> bool {
        let flags = self.flags.to_ascii_uppercase();
        flags.contains("WPA") || flags.contains("RSN") || flags.contains("WEP")
    }

    /// 0..=4 bars, the same scale the rest of the UI uses.
    pub fn bars(&self) -> u8 {
        match self.signal {
            s if s >= -55 => 4,
            s if s >= -66 => 3,
            s if s >= -77 => 2,
            s if s >= -88 => 1,
            _ => 0,
        }
    }
}

/// Parse `wpa_cli scan_results`: a header line, then tab-separated rows.
/// Hidden networks come back with an empty SSID and are dropped, because a
/// name nobody can see is not something to offer.
pub fn parse_scan_results(text: &str) -> Vec<ScanEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with("bssid") {
            continue;
        }
        let mut parts = line.split('\t');
        let Some(bssid) = parts.next() else { continue };
        // frequency sits between the bssid and the signal level
        let Some(_frequency) = parts.next() else {
            continue;
        };
        let Some(signal) = parts.next().and_then(|s| s.trim().parse::<i32>().ok()) else {
            continue;
        };
        let flags = parts.next().unwrap_or("").to_string();
        let ssid = parts.collect::<Vec<_>>().join("\t").trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        out.push(ScanEntry {
            bssid: bssid.trim().to_string(),
            signal,
            flags,
            ssid,
        });
    }
    out
}

/// What `wpa_cli status` says, reduced to what the UI shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SupplicantStatus {
    /// `wpa_state`, e.g. `COMPLETED`, `SCANNING`, `DISCONNECTED`.
    pub state: String,
    pub ssid: Option<String>,
    pub ip: Option<String>,
}

impl SupplicantStatus {
    pub fn connected(&self) -> bool {
        self.state.eq_ignore_ascii_case("COMPLETED")
    }
}

/// Parse `wpa_cli status`, which is `key=value` lines.
pub fn parse_supplicant_status(text: &str) -> SupplicantStatus {
    let mut out = SupplicantStatus::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "wpa_state" => out.state = value.to_string(),
            "ssid" if !value.is_empty() => out.ssid = Some(value.to_string()),
            "ip_address" if !value.is_empty() => out.ip = Some(value.to_string()),
            _ => {}
        }
    }
    out
}

/// The first IPv4 address in `ip -4 addr show <iface>` output.
pub fn parse_ip_addr(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("inet ") {
            let ip = rest.split('/').next().unwrap_or("").trim();
            if !ip.is_empty() {
                return Some(ip.to_string());
            }
        }
    }
    None
}

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// One `network={}` block. `psk: None` is an open network.
pub fn network_block(ssid: &str, psk: Option<&str>) -> String {
    let mut out = String::from("network={\n");
    out.push_str(&format!("\tssid=\"{}\"\n", escape(ssid)));
    match psk {
        Some(psk) => {
            out.push_str(&format!("\tpsk=\"{}\"\n", escape(psk)));
            out.push_str("\tkey_mgmt=WPA-PSK\n");
        }
        None => out.push_str("\tkey_mgmt=NONE\n"),
    }
    out.push_str("}\n");
    out
}

/// Volatile config only. update_config=0 prevents supplicant from writing
/// runtime credentials back to this file.
pub fn supplicant_conf(ctrl_interface: &str, networks: &[(String, Option<String>)]) -> String {
    let mut out = format!("ctrl_interface={ctrl_interface}\nupdate_config=0\n");
    for (ssid, psk) in networks {
        out.push_str(&network_block(ssid, psk.as_deref()));
    }
    out
}

/// Rewrite the config so `ssid` is joined (or forgotten), keeping the others.
pub fn with_network(
    networks: &[(String, Option<String>)],
    ssid: &str,
    psk: Option<&str>,
) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = networks
        .iter()
        .filter(|(name, _)| name != ssid)
        .cloned()
        .collect();
    out.push((ssid.to_string(), psk.map(|p| p.to_string())));
    out
}

/// The same list without `ssid`.
pub fn without_network(
    networks: &[(String, Option<String>)],
    ssid: &str,
) -> Vec<(String, Option<String>)> {
    networks
        .iter()
        .filter(|(name, _)| name != ssid)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volatile_mount_detection_uses_the_most_specific_mount() {
        assert!(is_volatile_mount(
            "tmpfs /tmp tmpfs rw 0 0\n",
            "/tmp/vela-wifi"
        ));
        assert!(is_volatile_mount("rootfs / rootfs rw 0 0\n", "/tmp"));
        assert!(!is_volatile_mount("ext4 / ext4 rw 0 0\n", "/tmp"));
        assert!(!is_volatile_mount(
            "rootfs / rootfs rw 0 0\next4 /tmp ext4 rw 0 0\n",
            "/tmp/vela-wifi",
        ));
        assert!(!is_volatile_mount("tmpfs /tmp tmpfs rw 0 0\n", "tmp/vela"));
        assert!(!is_volatile_mount(
            "tmpfs /tmp tmpfs rw 0 0\n",
            "/tmpish/vela-wifi"
        ));
        assert!(is_volatile_mount(
            "tmpfs /mnt/data\\040vol tmpfs rw 0 0\n",
            "/mnt/data vol/vela-wifi"
        ));
    }

    const SCAN: &str = "bssid / frequency / signal level / flags / ssid\n\
00:11:22:33:44:55\t2412\t-46\t[WPA2-PSK-CCMP][ESS]\tHomeNet\n\
de:ad:be:ef:00:01\t5180\t-70\t[ESS]\tOpenNet\n\
aa:bb:cc:dd:ee:ff\t2412\t-91\t[WPA2-PSK-CCMP][ESS]\t\n";

    #[test]
    fn scan_rows_keep_their_signal_and_flags() {
        let rows = parse_scan_results(SCAN);
        assert_eq!(rows.len(), 2, "the hidden network is dropped");
        assert_eq!(rows[0].ssid, "HomeNet");
        assert_eq!(rows[0].signal, -46);
        assert!(rows[0].secured());
        assert_eq!(rows[1].ssid, "OpenNet");
        assert!(!rows[1].secured());
    }

    #[test]
    fn bars_follow_the_signal() {
        assert_eq!(
            ScanEntry {
                bssid: String::new(),
                signal: -40,
                flags: String::new(),
                ssid: "x".into()
            }
            .bars(),
            4
        );
        assert_eq!(
            ScanEntry {
                bssid: String::new(),
                signal: -70,
                flags: String::new(),
                ssid: "x".into()
            }
            .bars(),
            2
        );
        assert_eq!(
            ScanEntry {
                bssid: String::new(),
                signal: -95,
                flags: String::new(),
                ssid: "x".into()
            }
            .bars(),
            0
        );
    }

    #[test]
    fn status_is_key_value() {
        let text = "Selected interface 'wlan0'\nbssid=00:11:22:33:44:55\nssid=HomeNet\nwpa_state=COMPLETED\nip_address=192.0.2.20\n";
        let status = parse_supplicant_status(text);
        assert!(status.connected());
        assert_eq!(status.ssid.as_deref(), Some("HomeNet"));
        assert_eq!(status.ip.as_deref(), Some("192.0.2.20"));
    }

    #[test]
    fn a_scanning_supplicant_is_not_connected() {
        let status = parse_supplicant_status("wpa_state=SCANNING\nssid=\n");
        assert!(!status.connected());
        assert_eq!(status.ssid, None);
    }

    #[test]
    fn the_address_comes_out_of_ip_addr() {
        let text =
            "3: wlan0: <BROADCAST,UP>\n    inet 192.0.2.20/24 brd 192.0.2.255 scope global wlan0\n";
        assert_eq!(parse_ip_addr(text).as_deref(), Some("192.0.2.20"));
        assert_eq!(parse_ip_addr("3: wlan0: <NO-CARRIER>\n"), None);
    }

    #[test]
    fn a_network_block_says_whether_it_needs_a_password() {
        let secured = network_block("HomeNet", Some("secret"));
        assert!(secured.contains("ssid=\"HomeNet\""));
        assert!(secured.contains("psk=\"secret\""));
        assert!(secured.contains("key_mgmt=WPA-PSK"));
        let open = network_block("OpenNet", None);
        assert!(open.contains("key_mgmt=NONE"));
        assert!(!open.contains("psk="));
    }

    #[test]
    fn quotes_and_backslashes_cannot_break_the_block() {
        let block = network_block("we\"ird\\net", Some("pa\"ss"));
        assert!(block.contains("ssid=\"we\\\"ird\\\\net\""));
        assert!(block.contains("psk=\"pa\\\"ss\""));
    }

    #[test]
    fn joining_a_network_replaces_its_old_entry() {
        let known = vec![
            ("HomeNet".to_string(), Some("old".to_string())),
            ("OpenNet".to_string(), None),
        ];
        let next = with_network(&known, "HomeNet", Some("new"));
        assert_eq!(next.len(), 2);
        assert_eq!(next[0], ("OpenNet".to_string(), None));
        assert_eq!(next[1], ("HomeNet".to_string(), Some("new".to_string())));

        let gone = without_network(&next, "HomeNet");
        assert_eq!(gone, vec![("OpenNet".to_string(), None)]);
    }

    #[test]
    fn the_conf_lists_every_network() {
        let conf = supplicant_conf(
            "/tmp/vela-wifi/ctrl",
            &[
                ("HomeNet".to_string(), Some("secret".to_string())),
                ("OpenNet".to_string(), None),
            ],
        );
        assert!(conf.starts_with("ctrl_interface=/tmp/vela-wifi/ctrl\n"));
        assert!(conf.contains("update_config=0"));
        assert!(!conf.contains("update_config=1"));
        assert_eq!(conf.matches("network={").count(), 2);
    }
}
