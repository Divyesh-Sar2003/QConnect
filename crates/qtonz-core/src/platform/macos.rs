use super::FirewallGuidance;
use qtonz_net::config::DiscoveryConfig;

pub fn guidance(cfg: &DiscoveryConfig) -> FirewallGuidance {
    FirewallGuidance {
        os: "macos".into(),
        summary: format!(
            "macOS asks for Local Network permission the first time the app broadcasts; allow it. If the macOS Application Firewall is on, allow incoming connections for QTONZ CONNECT (UDP {}, TCP {} and {}).",
            cfg.discovery_port, cfg.messaging_port, cfg.file_port
        ),
        commands: vec![
            "/usr/libexec/ApplicationFirewall/socketfilterfw --add \"/Applications/QTONZ CONNECT.app\"".into(),
            "/usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp \"/Applications/QTONZ CONNECT.app\"".into(),
        ],
        needs_elevation: true,
        notes: vec![
            "System Settings ▸ Privacy & Security ▸ Local Network ▸ QTONZ CONNECT must be ON (macOS 14+).".into(),
            "System Settings ▸ Network ▸ Firewall ▸ Options: ensure the app is set to Allow incoming connections.".into(),
        ],
    }
}
