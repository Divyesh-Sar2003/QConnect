use super::FirewallGuidance;
use qtonz_net::config::DiscoveryConfig;

pub fn guidance(cfg: &DiscoveryConfig) -> FirewallGuidance {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<path to QTONZ CONNECT.exe>".into());
    FirewallGuidance {
        os: "windows".into(),
        summary: "Windows Defender Firewall must allow inbound UDP discovery and TCP messaging/file ports for the application. The installer adds these rules; run the commands below if they are missing.".into(),
        commands: vec![
            format!(
                "netsh advfirewall firewall add rule name=\"QTONZ CONNECT Discovery (UDP)\" dir=in action=allow protocol=UDP localport={} program=\"{}\" profile=any",
                cfg.discovery_port, exe
            ),
            format!(
                "netsh advfirewall firewall add rule name=\"QTONZ CONNECT Messaging (TCP)\" dir=in action=allow protocol=TCP localport={} program=\"{}\" profile=any",
                cfg.messaging_port, exe
            ),
            format!(
                "netsh advfirewall firewall add rule name=\"QTONZ CONNECT Files (TCP)\" dir=in action=allow protocol=TCP localport={} program=\"{}\" profile=any",
                cfg.file_port, exe
            ),
        ],
        needs_elevation: true,
        notes: vec![
            "Run from an elevated (Administrator) PowerShell or Command Prompt.".into(),
            "If the network is marked Public, broadcast discovery may still be blocked by the Public profile; prefer the Private profile for office networks.".into(),
        ],
    }
}
