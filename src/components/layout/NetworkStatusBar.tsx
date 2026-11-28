import { Link } from "react-router";
import { ArrowDownUp, Clock, Radar, Users, Wifi, WifiOff } from "lucide-react";
import { useNetworkStore } from "../../stores/network";
import { useIdentityStore } from "../../stores/identity";
import { isOpen, useLockStore } from "../../stores/lock";
import { isTauri } from "../../lib/ipc";
import { IS_ADMIN_APP } from "../../lib/flavor";
import { plural } from "../../lib/format";
import { clsx } from "clsx";

function Item({
  icon,
  children,
  tone = "neutral",
  title,
}: {
  icon: React.ReactNode;
  children: React.ReactNode;
  tone?: "neutral" | "good" | "warn" | "bad";
  title?: string;
}) {
  const color =
    tone === "good" ? "text-success" : tone === "warn" ? "text-warning" : tone === "bad" ? "text-danger" : "text-muted";
  return (
    <span className={clsx("inline-flex items-center gap-1.5 text-[12.5px]", color)} title={title}>
      {icon}
      <span className="text-[var(--text)]/90">{children}</span>
    </span>
  );
}

export function NetworkStatusBar() {
  const status = useNetworkStore((s) => s.status);
  const error = useNetworkStore((s) => s.error);
  const isAdmin = useIdentityStore((s) => s.status?.is_admin ?? false);
  const lockOpen = useLockStore((s) => isOpen(s.status));
  // Without an administrator session the core gives no addresses, ports or device counts.
  const restricted = status?.restricted ?? false;

  if (!isTauri()) {
    return (
      <footer className="glass rounded-[var(--radius-tile)] h-10 px-4 flex items-center text-[12.5px] text-warning">
        Not running inside the desktop shell — start with <code className="mx-1">npm run tauri dev</code>.
      </footer>
    );
  }

  const lan = status?.lan_connected ?? false;
  const lanItem = (
    <Item
      icon={lan ? <Wifi size={14} /> : <WifiOff size={14} />}
      tone={lan ? "good" : "bad"}
      title={status?.primary_interface ? `${status.primary_interface} · ${status.primary_ip}` : undefined}
    >
      {lan ? `Connected to LAN${status?.primary_ip ? ` · ${status.primary_ip}` : ""}` : "No LAN connection"}
    </Item>
  );

  return (
    <footer className="glass rounded-[var(--radius-tile)] h-10 px-4 flex items-center gap-5 overflow-hidden">
      {/* The network screens exist in the Admin application only. */}
      {IS_ADMIN_APP ? (
        <Link to="/network/settings" className="contents">
          {lanItem}
        </Link>
      ) : (
        lanItem
      )}
      <Item icon={<Users size={14} />} title="Authenticated peer connections arrive in Phase 5">
        {plural(status?.peers_online ?? 0, "Peer")} Online
      </Item>
      {IS_ADMIN_APP && (isAdmin || lockOpen) ? (
        <Link to="/network/devices" className="contents">
          <Item icon={<Radar size={14} />} tone={status?.discovery_active ? "good" : "neutral"}>
            {status?.discovery_active
              ? restricted
                ? "Discovery Active"
                : `Discovery Active · ${plural(status.devices_online, "Device")} Found`
              : "Discovery Inactive"}
          </Item>
        </Link>
      ) : (
        <Item icon={<Radar size={14} />} tone={status?.discovery_active ? "good" : "neutral"}>
          {status?.discovery_active ? "Discovery Active" : "Discovery Inactive"}
        </Item>
      )}
      <Item icon={<Clock size={14} />}>{plural(status?.pending_messages ?? 0, "Pending Message")}</Item>
      <Item icon={<ArrowDownUp size={14} />}>{plural(status?.active_transfers ?? 0, "File Transfer")}</Item>
      <span className="flex-1" />
      {error && (
        <span className="text-[12px] text-danger truncate max-w-[40%]" title={error}>
          {error}
        </span>
      )}
      <span
        className={clsx("text-[11.5px]", status && !status.listener_bound ? "text-warning" : "text-faint")}
        title={status?.listener_bound ? "TCP listener bound" : "TCP listener not bound (port in use?)"}
      >
        {restricted
          ? status && !status.listener_bound
            ? "not listening"
            : ""
          : `udp ${status?.ports.discovery ?? "—"} · tcp ${status?.ports.messaging ?? "—"} / ${status?.ports.file ?? "—"}${
              status && !status.listener_bound ? " · not listening" : ""
            }`}
      </span>
    </footer>
  );
}
