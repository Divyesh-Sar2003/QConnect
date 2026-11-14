use super::FirewallGuidance;
use qtonz_net::config::DiscoveryConfig;

/// The rules the installer adds (`src-tauri/windows/hooks.nsh`), for the case where
/// they are missing: an install from the .msi, or rules removed by hand. Same names,
/// so running these never leaves duplicates next to the installer's rules.
pub fn guidance(_cfg: &DiscoveryConfig) -> FirewallGuidance {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<path to qtonz-connect.exe>".into());
    let rule = |name: &str, proto: &str| {
        format!(
            "netsh advfirewall firewall add rule name=\"{name}\" dir=in action=allow protocol={proto} program=\"{exe}\" profile=domain,private enable=yes"
        )
    };
    FirewallGuidance {
        os: "windows".into(),
        summary: "Windows Defender Firewall must allow inbound traffic to the application so that other devices can reach this computer. The installer (.exe) adds two rules; run the commands below if they are missing, for example after installing from the .msi.".into(),
        commands: vec![
            "netsh advfirewall firewall delete rule name=\"QTONZ CONNECT (UDP discovery)\"".into(),
            "netsh advfirewall firewall delete rule name=\"QTONZ CONNECT (TCP messaging and files)\"".into(),
            rule("QTONZ CONNECT (UDP discovery)", "UDP"),
            rule("QTONZ CONNECT (TCP messaging and files)", "TCP"),
        ],
        needs_elevation: true,
        notes: vec![
            "Run from an elevated (Administrator) PowerShell or Command Prompt.".into(),
            "The rules are tied to the program, not to port numbers, so they stay valid when the ports are changed.".into(),
            "They apply to the Domain and Private profiles. If Windows has marked the office network as Public, change it to Private (Settings, Network, properties of the connection); on a Public network other devices cannot reach this computer.".into(),
        ],
    }
}
