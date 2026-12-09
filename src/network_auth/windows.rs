use super::USAGE;
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::process::Command;

pub(super) fn run(args: &[String]) -> Result<()> {
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let netsh_args = command_args(&args)?;
    let system_root =
        std::env::var_os("SystemRoot").context("Windows SystemRoot is unavailable")?;
    let netsh = Path::new(&system_root).join("System32").join("netsh.exe");
    let status = Command::new(netsh)
        .args(&netsh_args)
        .status()
        .context("failed to execute Windows netsh")?;
    ensure!(
        status.success(),
        "netsh {} failed with {status}",
        netsh_args[0]
    );
    Ok(())
}

fn command_args(args: &[&str]) -> Result<Vec<String>> {
    if args
        .iter()
        .any(|arg| arg.trim().is_empty() || arg.contains('"') || arg.chars().any(char::is_control))
    {
        bail!("802.1X arguments must be nonempty and cannot contain quotes or control characters");
    }

    let command = match args {
        [action @ ("add-wired" | "add-wifi"), adapter, file] => {
            let adapter = interface_arg(adapter)?;
            ensure!(
                Path::new(file).is_file(),
                "profile XML file does not exist: {file}"
            );
            let mut command = vec![
                if *action == "add-wired" {
                    "lan"
                } else {
                    "wlan"
                }
                .into(),
                "add".into(),
                "profile".into(),
                format!("filename={file}"),
                adapter,
            ];
            if *action == "add-wifi" {
                command.push("user=current".into());
            }
            command
        }
        ["connect", "wired", adapter] => {
            vec!["lan".into(), "reconnect".into(), interface_arg(adapter)?]
        }
        ["connect", "wifi", adapter, profile, ssid @ ..] if ssid.len() <= 1 => {
            let mut command = vec![
                "wlan".into(),
                "connect".into(),
                profile_arg(profile)?,
                interface_arg(adapter)?,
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
        ["delete", "wired", adapter] => vec![
            "lan".into(),
            "delete".into(),
            "profile".into(),
            interface_arg(adapter)?,
        ],
        ["delete", "wifi", adapter, profile] => vec![
            "wlan".into(),
            "delete".into(),
            "profile".into(),
            profile_arg(profile)?,
            interface_arg(adapter)?,
        ],
        _ => bail!("invalid 802.1X command\n{USAGE}"),
    };
    Ok(command)
}

fn interface_arg(name: &str) -> Result<String> {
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
    use super::command_args;

    #[test]
    fn windows_commands_keep_interface_and_network_names_as_single_arguments() {
        assert_eq!(
            command_args(&["connect", "wired", "以太网 2"]).unwrap(),
            ["lan", "reconnect", "interface=以太网 2"]
        );
        assert_eq!(
            command_args(&[
                "connect",
                "wifi",
                "Wi-Fi 2",
                "Office profile",
                "Office SSID"
            ])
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
            command_args(&["delete", "wired", "以太网 2"]).unwrap(),
            ["lan", "delete", "profile", "interface=以太网 2"]
        );
        assert_eq!(
            command_args(&["delete", "wifi", "Wi-Fi 2", "Office profile"]).unwrap(),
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
            &["delete", "wired"][..],
            &["delete", "wired", " "],
            &["delete", "wired", "*"],
            &["delete", "wifi", "*", "Office"],
            &["delete", "wifi", "Wi-Fi", "Office?"],
            &["delete", "wifi", "Wi-Fi", "Office\" interface=*"],
        ] {
            assert!(command_args(args).is_err(), "accepted {args:?}");
        }
    }
}
