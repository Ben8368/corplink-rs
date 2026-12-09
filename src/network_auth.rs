use anyhow::Result;

#[cfg(target_os = "linux")]
const USAGE: &str = "802.1X commands (Linux with NetworkManager):\n  8021x add-wired <name> --identity <identity> --inner <method> --ca <file> --domain <suffix> [--anonymous-identity <identity>]\n  8021x add-wifi <name> <ssid> --identity <identity> --inner <method> --ca <file> --domain <suffix> [--anonymous-identity <identity>]\n  8021x connect <connection-uuid>\n  8021x status\n  8021x delete <connection-uuid>\n\nFor add commands, set CORPLINK_8021X_INTERFACE to the device name or interface index, or leave it unset to use the only matching device.\nNetworkManager prompts for the connection password.";

#[cfg(target_os = "windows")]
const USAGE: &str = "802.1X commands (Windows Wired AutoConfig and WLAN AutoConfig):\n  8021x add-wired <profile.xml>\n  8021x add-wifi <profile.xml>\n  8021x connect wired\n  8021x connect wifi <profile-name> [ssid]\n  8021x status <wired|wifi>\n  8021x delete wired\n  8021x delete wifi <profile-name>\n\nSet CORPLINK_8021X_INTERFACE to the adapter name, interface index or interface GUID, or leave it unset to use the only matching physical adapter.\nUse a Windows 802.1X XML profile from your network administrator. Windows prompts for credentials when required.";

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
const USAGE: &str = "802.1X configuration is available on Linux and Windows.";

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod adapter;
#[cfg(target_os = "linux")]
mod linux;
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
