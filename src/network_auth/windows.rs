use super::{
    adapter::{self, Adapter, Medium},
    USAGE,
};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::path::Path;
use std::process::Command;

// Emit JSON in UTF-8 rather than parsing localized table headers or console code pages.
const ADAPTER_QUERY: &str = "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); \
    $ErrorActionPreference = 'Stop'; \
    ConvertTo-Json -InputObject @(Get-NetAdapter -Physical | Select-Object Name, InterfaceIndex, InterfaceType, \
    @{Name='InterfaceGuid'; Expression={[string]$_.InterfaceGuid}}) -Compress";

pub(super) fn run(args: &[String]) -> Result<()> {
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let system_root =
        std::env::var_os("SystemRoot").context("Windows SystemRoot is unavailable")?;
    let system32 = Path::new(&system_root).join("System32");
    let netsh_args = command_args(&args, |medium| {
        adapter::resolve(medium, discover(&system32, medium)?)
    })?;
    let status = Command::new(system32.join("netsh.exe"))
        .args(&netsh_args)
        .status()
        .context("failed to execute Windows netsh")?;
    ensure!(
        status.success(),
        "netsh {} failed with {status}",
        netsh_args
            .iter()
            .take_while(|arg| !arg.contains('='))
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    );
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NetAdapter {
    name: String,
    interface_index: u32,
    interface_type: u32,
    interface_guid: String,
}

fn discover(system32: &Path, medium: Medium) -> Result<Vec<Adapter>> {
    let output = Command::new(system32.join("WindowsPowerShell/v1.0/powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", ADAPTER_QUERY])
        .output()
        .context("failed to execute Get-NetAdapter")?;
    ensure!(
        output.status.success(),
        "Get-NetAdapter failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    parse_adapters(&output.stdout, medium)
}

fn parse_adapters(output: &[u8], medium: Medium) -> Result<Vec<Adapter>> {
    // IANA interface types for ethernetCsmacd and ieee80211, independent of locale.
    let expected_type = match medium {
        Medium::Wired => 6,
        Medium::Wifi => 71,
    };
    let adapters: Vec<NetAdapter> =
        serde_json::from_slice(output).context("could not parse Get-NetAdapter output")?;
    Ok(adapters
        .into_iter()
        .filter(|adapter| adapter.interface_type == expected_type)
        .map(|adapter| Adapter {
            name: adapter.name,
            index: Some(adapter.interface_index),
            guid: adapter.interface_guid,
        })
        .collect())
}

fn command_args(
    args: &[&str],
    resolve: impl FnOnce(Medium) -> Result<String>,
) -> Result<Vec<String>> {
    for value in args {
        validate_arg(value)?;
    }
    let interface = |medium| interface_arg(&resolve(medium)?);
    let command = match args {
        [action @ ("add-wired" | "add-wifi"), file] => {
            ensure!(
                Path::new(file).is_file(),
                "profile XML file does not exist: {file}"
            );
            let is_wifi = *action == "add-wifi";
            let mut command = vec![
                if is_wifi { "wlan" } else { "lan" }.into(),
                "add".into(),
                "profile".into(),
                format!("filename={file}"),
                interface(if is_wifi { Medium::Wifi } else { Medium::Wired })?,
            ];
            if is_wifi {
                command.push("user=current".into());
            }
            command
        }
        ["connect", "wired"] => {
            vec!["lan".into(), "reconnect".into(), interface(Medium::Wired)?]
        }
        ["connect", "wifi", profile, ssid @ ..] if ssid.len() <= 1 => {
            let mut command = vec![
                "wlan".into(),
                "connect".into(),
                profile_arg(profile)?,
                interface(Medium::Wifi)?,
            ];
            if let Some(ssid) = ssid.first() {
                command.push(format!("ssid={ssid}"));
            }
            command
        }
        ["status", medium @ ("wired" | "wifi")] => vec![
            if *medium == "wired" { "lan" } else { "wlan" }.into(),
            "show".into(),
            "interfaces".into(),
        ],
        ["delete", "wired"] => vec![
            "lan".into(),
            "delete".into(),
            "profile".into(),
            interface(Medium::Wired)?,
        ],
        ["delete", "wifi", profile] => vec![
            "wlan".into(),
            "delete".into(),
            "profile".into(),
            profile_arg(profile)?,
            interface(Medium::Wifi)?,
        ],
        _ => bail!("invalid 802.1X command\n{USAGE}"),
    };
    Ok(command)
}

fn validate_arg(value: &str) -> Result<()> {
    ensure!(
        !value.trim().is_empty() && !value.contains('"') && !value.chars().any(char::is_control),
        "802.1X arguments must be nonempty and cannot contain quotes or control characters"
    );
    Ok(())
}

fn interface_arg(name: &str) -> Result<String> {
    validate_arg(name)?;
    ensure!(
        !name.contains(['*', '?']),
        "interface name cannot contain wildcards"
    );
    Ok(format!("interface={name}"))
}

fn profile_arg(name: &str) -> Result<String> {
    ensure!(
        !name.contains(['*', '?']),
        "profile name cannot contain wildcards"
    );
    Ok(format!("name={name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(medium: Medium) -> Result<String> {
        Ok(match medium {
            Medium::Wired => "以太网 2",
            Medium::Wifi => "Wi-Fi 2",
        }
        .into())
    }

    #[test]
    fn windows_commands_keep_interface_and_network_names_as_single_arguments() {
        assert_eq!(
            command_args(&["connect", "wired"], resolve).unwrap(),
            ["lan", "reconnect", "interface=以太网 2"]
        );
        assert_eq!(
            command_args(
                &["connect", "wifi", "Office profile", "Office SSID"],
                resolve
            )
            .unwrap(),
            [
                "wlan",
                "connect",
                "name=Office profile",
                "interface=Wi-Fi 2",
                "ssid=Office SSID"
            ]
        );
        assert_eq!(
            command_args(&["delete", "wired"], resolve).unwrap(),
            ["lan", "delete", "profile", "interface=以太网 2"]
        );
        assert_eq!(
            command_args(&["delete", "wifi", "Office profile"], resolve).unwrap(),
            [
                "wlan",
                "delete",
                "profile",
                "name=Office profile",
                "interface=Wi-Fi 2"
            ]
        );
    }

    #[test]
    fn windows_rejects_unscoped_profile_modifications() {
        for args in [
            &["delete", "wifi"][..],
            &["delete", "wifi", "*"],
            &["delete", "wifi", "\"Office\""],
            &["delete", "wired", "以太网 2"],
        ] {
            assert!(command_args(args, |_| panic!("must not discover adapter")).is_err());
        }
        for name in [" ", "*", "Ethernet?", "bad\nname", "\"bad\""] {
            assert!(command_args(&["delete", "wired"], |_| Ok(name.into())).is_err());
        }
        assert!(command_args(&["delete", "wired"], |_| bail!("ambiguous NIC")).is_err());
        assert_eq!(
            command_args(&["status", "wired"], |_| panic!("status lists interfaces")).unwrap(),
            ["lan", "show", "interfaces"]
        );
    }

    #[test]
    fn wifi_import_is_scoped_to_current_user() {
        let path = std::env::temp_dir().join(format!(
            "corplink {} office profile.xml",
            rand::random::<u64>()
        ));
        std::fs::write(&path, "<WLANProfile/>").unwrap();
        let arg = path.to_str().unwrap();
        let command = command_args(&["add-wifi", arg], resolve);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            command.unwrap(),
            [
                "wlan",
                "add",
                "profile",
                &format!("filename={arg}"),
                "interface=Wi-Fi 2",
                "user=current"
            ]
        );
    }

    #[test]
    fn discovery_filters_by_type_and_preserves_unicode() {
        let json = r#"[{"Name":"以太网 2","InterfaceIndex":4,"InterfaceType":6,"InterfaceGuid":"{00000000-0000-0000-0000-000000000004}"},{"Name":"Wi-Fi 2","InterfaceIndex":8,"InterfaceType":71,"InterfaceGuid":"{00000000-0000-0000-0000-000000000008}"}]"#;
        let wired = parse_adapters(json.as_bytes(), Medium::Wired).unwrap();
        assert_eq!(wired.len(), 1);
        assert_eq!(wired[0].name, "以太网 2");
        assert_eq!(wired[0].index, Some(4));
        let wifi = parse_adapters(json.as_bytes(), Medium::Wifi).unwrap();
        assert_eq!(wifi.len(), 1);
        assert_eq!(wifi[0].name, "Wi-Fi 2");
    }
}
