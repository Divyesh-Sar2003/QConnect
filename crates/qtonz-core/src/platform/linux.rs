use super::FirewallGuidance;
use qtonz_net::config::DiscoveryConfig;

pub fn guidance(cfg: &DiscoveryConfig) -> FirewallGuidance {
    let has = |bin: &str| {
        std::path::Path::new("/usr/sbin").join(bin).exists()
            || std::path::Path::new("/usr/bin").join(bin).exists()
    };
    let mut commands = Vec::new();
    if has("ufw") {
        commands.push(format!(
            "sudo ufw allow {}/udp comment 'QTONZ CONNECT discovery'",
            cfg.discovery_port
        ));
        commands.push(format!(
            "sudo ufw allow {}/tcp comment 'QTONZ CONNECT messaging'",
            cfg.messaging_port
        ));
        commands.push(format!(
            "sudo ufw allow {}/tcp comment 'QTONZ CONNECT files'",
            cfg.file_port
        ));
    }
    if has("firewall-cmd") {
        commands.push(format!(
            "sudo firewall-cmd --permanent --add-port={}/udp",
            cfg.discovery_port
        ));
        commands.push(format!(
            "sudo firewall-cmd --permanent --add-port={}/tcp",
            cfg.messaging_port
        ));
        commands.push(format!(
            "sudo firewall-cmd --permanent --add-port={}/tcp",
            cfg.file_port
        ));
        commands.push("sudo firewall-cmd --reload".into());
    }
    if commands.is_empty() {
        commands.push(format!(
            "sudo iptables -I INPUT -p udp --dport {} -j ACCEPT && sudo iptables -I INPUT -p tcp --dport {} -j ACCEPT && sudo iptables -I INPUT -p tcp --dport {} -j ACCEPT",
            cfg.discovery_port, cfg.messaging_port, cfg.file_port
        ));
    }
    FirewallGuidance {
        os: "linux".into(),
        summary: "Ubuntu does not block inbound traffic by default unless ufw/firewalld is enabled. If it is, open the discovery (UDP) and messaging/file (TCP) ports.".into(),
        commands,
        needs_elevation: true,
        notes: vec!["The .deb/AppImage never changes firewall rules automatically.".into()],
    }
}
