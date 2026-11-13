import { useEffect, useState } from "react";
import { Link } from "react-router";
import { clsx } from "clsx";
import { Fingerprint, Radar, RefreshCw, Trash2 } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { Badge, Button, EmptyState } from "../components/ui";
import { useNetworkStore } from "../stores/network";
import { timeAgo } from "../lib/format";
import type { DiscoveredDevice } from "../lib/types";

function DeviceCard({ d, onForget }: { d: DiscoveredDevice; onForget: () => void }) {
  const primary = d.addresses[0];
  return (
    <div
      className={clsx(
        "glass-2 rounded-[var(--radius-tile)] p-4 flex flex-col gap-3 transition-opacity",
        !d.online && "opacity-70",
      )}
    >
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <span
              className={clsx("h-2.5 w-2.5 rounded-full shrink-0", d.online ? "bg-success" : "bg-[var(--text-faint)]")}
              title={d.online ? "heard from recently" : "not heard from recently"}
            />
            <h3 className="font-semibold truncate">{d.display_name || "Unnamed device"}</h3>
          </div>
          <div className="text-[12px] text-muted mt-0.5">
            {d.employee_id ? `Employee ${d.employee_id}` : "No employee claimed"}
          </div>
        </div>
        <div className="flex gap-1.5 shrink-0">
          {d.connected && <Badge tone="brand">connected</Badge>}
          <Badge tone={d.trust === "unauthorized" ? "warning" : d.trust === "trusted" ? "success" : "danger"}>
            {d.trust === "unauthorized" ? "not authorized" : d.trust === "trusted" ? "authorized" : d.trust}
          </Badge>
        </div>
      </div>

      <div className="flex items-center gap-2 text-[12px] font-mono text-muted selectable">
        <Fingerprint size={14} className="shrink-0" />
        <span title={d.device_id}>{d.fingerprint}</span>
      </div>

      <dl className="grid grid-cols-[90px_1fr] gap-y-1 text-[12.5px]">
        <dt className="text-muted">Address</dt>
        <dd className="font-mono selectable">
          {primary ? `${primary.ip} · tcp ${primary.msg_port} / ${primary.file_port || "?"}` : "—"}
          {d.addresses.length > 1 && (
            <span className="text-faint"> (+{d.addresses.length - 1} more)</span>
          )}
        </dd>
        <dt className="text-muted">Source</dt>
        <dd>
          {primary?.source ?? "—"}
          {d.relayed_by && <span className="text-faint"> via relay</span>}
          {d.received_on && <span className="text-faint"> on {d.received_on}</span>}
        </dd>
        <dt className="text-muted">Last seen</dt>
        <dd>
          {timeAgo(d.last_seen_ms)} · {d.seen_count}× {d.last_kind ? `(${d.last_kind})` : ""}
        </dd>
      </dl>

      <div className="flex items-center justify-between pt-1">
        <span className="text-[11.5px] text-faint">
          {d.trust === "trusted"
            ? d.connected
              ? "Authenticated over TLS with a pinned key."
              : "Authorized; connecting when reachable."
            : d.trust === "revoked"
              ? "Authorization revoked by an administrator."
              : "Seen on the network; an administrator has not authorized it."}
        </span>
        <Button variant="ghost" size="sm" onClick={onForget} title="Forget this device">
          <Trash2 size={14} />
        </Button>
      </div>
    </div>
  );
}

export function NetworkDevicesPage() {
  const { status, devices, probing, probeNow, forgetDevice } = useNetworkStore();
  // Re-render every 10 s so "last seen" stays current.
  const [, tick] = useState(0);
  useEffect(() => {
    const t = setInterval(() => tick((n) => n + 1), 10_000);
    return () => clearInterval(t);
  }, []);

  const online = devices.filter((d) => d.online);
  const offline = devices.filter((d) => !d.online);

  return (
    <div className="flex-1 flex flex-col min-w-0">
      <PageHeader
        title="Network Devices"
        subtitle={
          status?.lan_connected
            ? `This device: ${status.primary_ip} on ${status.primary_interface} · discovery ${
                status.discovery_active ? "active" : "inactive"
              } · ${online.length} online, ${devices.length} known`
            : "No eligible network interface is up."
        }
        actions={
          <Button size="sm" onClick={() => void probeNow()} disabled={probing || !status?.discovery_active}>
            <RefreshCw size={14} className={clsx(probing && "animate-spin")} /> Probe now
          </Button>
        }
      />
      <div className="flex-1 overflow-y-auto p-6">
        {devices.length === 0 ? (
          <EmptyState
            icon={<Radar size={40} strokeWidth={1.5} />}
            title={status?.discovery_active ? "Listening for other devices…" : "Discovery is inactive"}
            description={
              status?.discovery_active
                ? "Devices running QTONZ CONNECT on this network appear here as soon as their announces arrive (every few seconds). If another device is on a different VLAN, add it as a manual peer or configure its broadcast target."
                : "Enable automatic or manual discovery in Network Settings to start finding devices."
            }
            action={
              <Link to="/network/settings/discovery">
                <Button size="sm">Open discovery settings</Button>
              </Link>
            }
          />
        ) : (
          <div className="flex flex-col gap-6">
            {online.length > 0 && (
              <section>
                <h2 className="text-[12px] uppercase tracking-wide text-muted mb-3">Online · {online.length}</h2>
                <div className="grid grid-cols-[repeat(auto-fill,minmax(340px,1fr))] gap-3">
                  {online.map((d) => (
                    <DeviceCard key={d.device_id} d={d} onForget={() => void forgetDevice(d.device_id)} />
                  ))}
                </div>
              </section>
            )}
            {offline.length > 0 && (
              <section>
                <h2 className="text-[12px] uppercase tracking-wide text-muted mb-3">
                  Not heard from recently · {offline.length}
                </h2>
                <div className="grid grid-cols-[repeat(auto-fill,minmax(340px,1fr))] gap-3">
                  {offline.map((d) => (
                    <DeviceCard key={d.device_id} d={d} onForget={() => void forgetDevice(d.device_id)} />
                  ))}
                </div>
              </section>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
