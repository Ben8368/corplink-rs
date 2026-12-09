use anyhow::Result;

#[cfg(target_os = "linux")]
const USAGE: &str = "802.1X commands (Linux with NetworkManager):\n  8021x add-wired <name> <interface> <identity> <inner-method> <ca-file> <server-domain>\n  8021x add-wifi <name> <interface> <ssid> <identity> <inner-method> <ca-file> <server-domain>\n  8021x connect <connection-uuid>\n  8021x status <interface>\n  8021x delete <connection-uuid>\n\nThe inner method and server trust settings must match the network configuration.\nThe connection password is requested interactively by NetworkManager.";

#[cfg(target_os = "windows")]
const USAGE: &str = "802.1X commands (Windows Wired AutoConfig and WLAN AutoConfig):\n  8021x add-wired <interface> <profile.xml>\n  8021x add-wifi <interface> <profile.xml>\n  8021x connect wired <interface>\n  8021x connect wifi <interface> <profile-name> [ssid]\n  8021x status <wired|wifi>\n  8021x delete wired <interface>\n  8021x delete wifi <interface> <profile-name>\n\nUse a Windows 802.1X XML profile from your network administrator.\nWindows handles authentication and prompts for credentials when required.";

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
const USAGE: &str = "802.1X configuration is available on Linux and Windows.";

#[cfg(target_os = "windows")]
mod windows;

pub fn run(args: &[String]) -> Result<()> {
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        println!("{USAGE}");
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    return linux::run(args);
    #[cfg(target_os = "windows")]
    return windows::run(args);
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    anyhow::bail!("{USAGE}")
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Result, USAGE};
    use anyhow::{bail, Context};
    use std::path::Path;
    use std::process::{Command, Stdio};

    pub fn run(args: &[String]) -> Result<()> {
        match args[0].as_str() {
            "add-wired" if args.len() == 7 => add(&args[1..], false),
            "add-wifi" if args.len() == 8 => add(&args[1..], true),
            "connect" if args.len() == 2 => nmcli(&["--ask", "connection", "up", "uuid", &args[1]]),
            "status" if args.len() == 2 => nmcli(&["device", "show", &args[1]]),
            "delete" if args.len() == 2 => nmcli(&["connection", "delete", "uuid", &args[1]]),
            _ => bail!("invalid 802.1X command\n{USAGE}"),
        }
    }

    fn add(args: &[String], wifi: bool) -> Result<()> {
        let name = &args[0];
        let interface = &args[1];
        let offset = usize::from(wifi);
        let identity = &args[2 + offset];
        let inner = &args[3 + offset];
        let ca_path = &args[4 + offset];
        let domain = &args[5 + offset];
        if args.iter().any(|arg| arg.is_empty()) {
            bail!("802.1X parameters must not be empty");
        }
        if !matches!(inner.as_str(), "mschapv2" | "gtc" | "otp" | "md5") {
            bail!("unsupported PEAP inner method: {inner}");
        }
        if !Path::new(ca_path).is_file() {
            bail!("CA certificate is not a file: {ca_path}");
        }
        let ca_path =
            std::fs::canonicalize(ca_path).context("failed to resolve CA certificate path")?;
        let ca = ca_path
            .to_str()
            .context("CA certificate path is not valid UTF-8")?;
        let bytes: [u8; 16] = rand::random();
        let uuid = format_uuid(bytes);
        let mut command = vec![
            "connection",
            "add",
            "type",
            if wifi { "wifi" } else { "ethernet" },
            "con-name",
            name,
            "ifname",
            interface,
            "connection.uuid",
            &uuid,
            "connection.autoconnect",
            "no",
            "802-1x.eap",
            "peap",
            "802-1x.identity",
            identity,
            "802-1x.phase2-auth",
            inner,
            "802-1x.ca-cert",
            ca,
            "802-1x.domain-suffix-match",
            domain,
            "802-1x.password-flags",
            "2",
        ];
        if wifi {
            command.extend(["wifi.ssid", &args[2], "wifi-sec.key-mgmt", "wpa-eap"]);
        }
        nmcli(&command)?;
        println!("Created connection UUID: {uuid}");
        println!("Connect with: corplink-rs 8021x connect {uuid}");
        Ok(())
    }

    fn format_uuid(bytes: [u8; 16]) -> String {
        format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5],
            (bytes[6] & 0x0f) | 0x40, bytes[7], (bytes[8] & 0x3f) | 0x80, bytes[9],
            bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
        )
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn uuid_has_standard_format_and_version() {
            assert_eq!(
                super::format_uuid([0; 16]),
                "00000000-0000-4000-8000-000000000000"
            );
            assert_eq!(
                super::format_uuid([255; 16]),
                "ffffffff-ffff-4fff-bfff-ffffffffffff"
            );
        }
    }
    fn nmcli(args: &[&str]) -> Result<()> {
        let status = Command::new("nmcli")
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .context("failed to execute nmcli; install and start NetworkManager")?;
        if !status.success() {
            bail!("nmcli failed with {status}");
        }
        Ok(())
    }
}
