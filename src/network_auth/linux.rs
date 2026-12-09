use super::{
    adapter::{self, Adapter, Medium},
    USAGE,
};
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::process::Command;

pub(super) fn run(args: &[String]) -> Result<()> {
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    match args.as_slice() {
        ["add-wired", name, options @ ..] => add(name, None, options),
        ["add-wifi", name, ssid, options @ ..] => add(name, Some(ssid), options),
        ["connect", uuid] => nmcli(&["--ask", "connection", "up", "uuid", uuid]),
        ["status"] => nmcli(&["device", "status"]),
        ["delete", uuid] => nmcli(&["connection", "delete", "uuid", uuid]),
        _ => bail!("invalid 802.1X command\n{USAGE}"),
    }
}

struct Peap<'a> {
    identity: &'a str,
    inner: &'a str,
    ca: &'a str,
    domain: &'a str,
    anonymous_identity: Option<&'a str>,
}

fn parse_peap<'a>(mut options: &[&'a str]) -> Result<Peap<'a>> {
    let (mut identity, mut inner, mut ca, mut domain, mut anonymous_identity) =
        (None, None, None, None, None);
    while let [flag, rest @ ..] = options {
        let slot = match *flag {
            "--identity" => &mut identity,
            "--inner" => &mut inner,
            "--ca" => &mut ca,
            "--domain" => &mut domain,
            "--anonymous-identity" => &mut anonymous_identity,
            _ => bail!("unknown 802.1X option: {flag}\n{USAGE}"),
        };
        let [value, remaining @ ..] = rest else {
            bail!("missing value for {flag}");
        };
        ensure!(
            !value.trim().is_empty() && !value.starts_with("--"),
            "missing value for {flag}"
        );
        ensure!(slot.replace(*value).is_none(), "duplicate option: {flag}");
        options = remaining;
    }
    let settings = Peap {
        identity: identity.context("--identity is required")?,
        inner: inner.context("--inner is required")?,
        ca: ca.context("--ca is required")?,
        domain: domain.context("--domain is required")?,
        anonymous_identity,
    };
    ensure!(
        matches!(settings.inner, "mschapv2" | "gtc" | "otp" | "md5"),
        "unsupported PEAP inner method: {}",
        settings.inner
    );
    ensure!(
        !settings.domain.contains('@') && !settings.domain.chars().any(char::is_whitespace),
        "--domain expects a server DNS suffix, not a user identity"
    );
    Ok(settings)
}

fn add(name: &str, ssid: Option<&str>, options: &[&str]) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && !name.starts_with("--")
            && ssid.is_none_or(|s| !s.is_empty() && !s.starts_with("--")),
        "connection name and Wi-Fi SSID must be provided\n{USAGE}"
    );
    let mut settings = parse_peap(options)?;
    ensure!(
        Path::new(settings.ca).is_file(),
        "CA certificate is not a file: {}",
        settings.ca
    );
    let ca_path =
        std::fs::canonicalize(settings.ca).context("failed to resolve CA certificate path")?;
    settings.ca = ca_path
        .to_str()
        .context("CA certificate path is not valid UTF-8")?;
    let medium = if ssid.is_some() {
        Medium::Wifi
    } else {
        Medium::Wired
    };
    let interface = adapter::resolve(medium, discover(medium)?)?;
    let uuid = format_uuid(rand::random());
    nmcli(&build_add_args(name, &interface, ssid, &uuid, &settings))?;
    println!("Created connection UUID: {uuid}");
    println!("Connect with: corplink-rs 8021x connect {uuid}");
    Ok(())
}

fn build_add_args<'a>(
    name: &'a str,
    interface: &'a str,
    ssid: Option<&'a str>,
    uuid: &'a str,
    settings: &Peap<'a>,
) -> Vec<&'a str> {
    let mut command = vec![
        "connection",
        "add",
        "type",
        if ssid.is_some() { "wifi" } else { "ethernet" },
        "con-name",
        name,
        "ifname",
        interface,
        "connection.uuid",
        uuid,
        "connection.autoconnect",
        "no",
        "802-1x.eap",
        "peap",
        "802-1x.identity",
        settings.identity,
        "802-1x.phase2-auth",
        settings.inner,
        "802-1x.ca-cert",
        settings.ca,
        "802-1x.domain-suffix-match",
        settings.domain,
        "802-1x.password-flags",
        "2",
    ];
    if let Some(ssid) = ssid {
        command.extend(["wifi.ssid", ssid, "wifi-sec.key-mgmt", "wpa-eap"]);
    }
    if let Some(identity) = settings.anonymous_identity {
        command.extend(["802-1x.anonymous-identity", identity]);
    }
    command
}

fn discover(medium: Medium) -> Result<Vec<Adapter>> {
    let output = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args([
            "--terse",
            "--escape",
            "no",
            "--fields",
            "DEVICE,TYPE,STATE",
            "device",
            "status",
        ])
        .output()
        .context("failed to execute nmcli; install and start NetworkManager")?;
    ensure!(
        output.status.success(),
        "nmcli device status failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    parse_devices(
        std::str::from_utf8(&output.stdout).context("nmcli device list is not valid UTF-8")?,
        medium,
    )
}

fn parse_devices(output: &str, medium: Medium) -> Result<Vec<Adapter>> {
    let device_type = match medium {
        Medium::Wired => "ethernet",
        Medium::Wifi => "wifi",
    };
    let mut adapters = Vec::new();
    for line in output.lines() {
        // Split from the right so a colon in a device name is not treated as a separator.
        let mut fields = line.rsplitn(3, ':');
        let (Some(state), Some(kind), Some(name)) = (fields.next(), fields.next(), fields.next())
        else {
            bail!("unexpected nmcli device listing: {line:?}");
        };
        if kind == device_type && state != "unmanaged" {
            ensure!(
                !name.is_empty() && !name.contains('/') && name != "." && name != "..",
                "invalid nmcli device name: {name:?}"
            );
            let index =
                std::fs::read_to_string(Path::new("/sys/class/net").join(name).join("ifindex"))
                    .ok()
                    .and_then(|contents| contents.trim().parse().ok());
            adapters.push(Adapter {
                name: name.into(),
                index,
            });
        }
    }
    Ok(adapters)
}

fn format_uuid(bytes: [u8; 16]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5],
        (bytes[6] & 0x0f) | 0x40, bytes[7], (bytes[8] & 0x3f) | 0x80, bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

fn nmcli(args: &[&str]) -> Result<()> {
    let status = Command::new("nmcli")
        .args(args)
        .status()
        .context("failed to execute nmcli; install and start NetworkManager")?;
    ensure!(status.success(), "nmcli failed with {status}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTIONS: &[&str] = &[
        "--domain",
        "radius.example.com",
        "--ca",
        "/path to/ca.pem",
        "--identity",
        "user@example.com",
        "--inner",
        "mschapv2",
    ];

    #[test]
    fn builds_wired_and_wifi_commands_without_password_or_autoconnect() {
        let mut settings = parse_peap(OPTIONS).unwrap();
        let expected = [
            "connection",
            "add",
            "type",
            "ethernet",
            "con-name",
            "Office profile",
            "ifname",
            "eth0",
            "connection.uuid",
            "uuid",
            "connection.autoconnect",
            "no",
            "802-1x.eap",
            "peap",
            "802-1x.identity",
            "user@example.com",
            "802-1x.phase2-auth",
            "mschapv2",
            "802-1x.ca-cert",
            "/path to/ca.pem",
            "802-1x.domain-suffix-match",
            "radius.example.com",
            "802-1x.password-flags",
            "2",
        ];
        assert_eq!(
            build_add_args("Office profile", "eth0", None, "uuid", &settings),
            expected
        );
        let options = [OPTIONS, &["--anonymous-identity", "anonymous@example.com"]].concat();
        settings = parse_peap(&options).unwrap();
        let mut wifi = expected.to_vec();
        wifi[3] = "wifi";
        wifi[7] = "wlan0";
        wifi.extend([
            "wifi.ssid",
            "Office SSID",
            "wifi-sec.key-mgmt",
            "wpa-eap",
            "802-1x.anonymous-identity",
            "anonymous@example.com",
        ]);
        assert_eq!(
            build_add_args(
                "Office profile",
                "wlan0",
                Some("Office SSID"),
                "uuid",
                &settings
            ),
            wifi
        );
    }

    #[test]
    fn rejects_swapped_duplicate_missing_and_unknown_options() {
        let mut options = OPTIONS.to_vec();
        options.swap(1, 5);
        assert!(parse_peap(&options).is_err());
        for extra in [
            &["--inner", "gtc"][..],
            &["--ca"],
            &["--password", "test"],
            &["--anonymous-identity", " "],
        ] {
            assert!(parse_peap(&[OPTIONS, extra].concat()).is_err());
        }
        assert!(parse_peap(&OPTIONS[..6]).is_err());
        options[1] = "radius.example.com";
        options[7] = "pap";
        assert!(parse_peap(&options).is_err());
    }

    #[test]
    fn discovery_only_keeps_the_requested_managed_device_type() {
        let output = "lan0:ethernet:disconnected\nlan1:ethernet:unmanaged\nwifi0:wifi:connected\n";
        assert_eq!(
            parse_devices(output, Medium::Wired).unwrap()[0].name,
            "lan0"
        );
        assert_eq!(parse_devices(output, Medium::Wired).unwrap().len(), 1);
        assert_eq!(
            parse_devices(output, Medium::Wifi).unwrap()[0].name,
            "wifi0"
        );
        assert!(parse_devices("truncated", Medium::Wired).is_err());
    }

    #[test]
    fn uuid_has_standard_format_and_version() {
        assert_eq!(format_uuid([0; 16]), "00000000-0000-4000-8000-000000000000");
        assert_eq!(
            format_uuid([255; 16]),
            "ffffffff-ffff-4fff-bfff-ffffffffffff"
        );
    }
}
