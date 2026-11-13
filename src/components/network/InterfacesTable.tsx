import { Cable, Globe, Layers, RotateCw, Wifi } from "lucide-react";
import { clsx } from "clsx";
import type { NetInterface } from "../../lib/types";
import { Badge } from "../ui";

function KindIcon({ kind }: { kind: NetInterface["kind"] }) {
  const cls = "text-muted";
  switch (kind) {
    case "ethernet":
      return <Cable size={16} className={cls} />;
    case "wifi":
      return <Wifi size={16} className={cls} />;
    case "virtual":
      return <Layers size={16} className={cls} />;
    case "loopback":
      return <RotateCw size={16} className={cls} />;
    default:
      return <Globe size={16} className={cls} />;
  }
}

const kindLabel: Record<NetInterface["kind"], string> = {
  ethernet: "Ethernet",
  wifi: "Wi-Fi",
  virtual: "Virtual",
  loopback: "Loopback",
  other: "Other",
};

export function InterfacesTable({ interfaces }: { interfaces: NetInterface[] }) {
  if (interfaces.length === 0) {
    return <p className="text-sm text-muted">No network interfaces were detected.</p>;
  }
  return (
    <div className="overflow-x-auto rounded-xl border border-base">
      <table className="w-full text-[13px] selectable">
        <thead className="text-left text-[12px] text-muted">
          <tr className="[&>th]:px-3 [&>th]:py-2 [&>th]:font-medium border-b border-base">
            <th>Interface</th>
            <th>Type</th>
            <th>IPv4</th>
            <th>Subnet mask</th>
            <th>Broadcast</th>
            <th>Gateway</th>
            <th>Status</th>
            <th>Discovery</th>
          </tr>
        </thead>
        <tbody>
          {interfaces.map((i) => (
            <tr
              key={`${i.index}-${i.name}`}
              className={clsx(
                "[&>td]:px-3 [&>td]:py-2 border-b border-base last:border-b-0 transition-colors",
                i.eligible ? "" : "text-[var(--text-muted)]",
              )}
            >
              <td className="font-medium text-[var(--text)]">
                <div className="flex items-center gap-2">
                  <KindIcon kind={i.kind} />
                  <span className="truncate max-w-[220px]" title={i.name}>
                    {i.friendly_name}
                  </span>
                  {i.is_default && (
                    <Badge tone="brand" className="ml-1">
                      default route
                    </Badge>
                  )}
                </div>
                {i.mac && <div className="text-[11px] text-faint font-mono mt-0.5">{i.mac}</div>}
              </td>
              <td>{kindLabel[i.kind]}</td>
              <td className="font-mono">{i.ipv4 ?? "—"}</td>
              <td className="font-mono">{i.netmask ?? "—"}</td>
              <td className="font-mono">{i.broadcast ?? "—"}</td>
              <td className="font-mono">{i.gateway ?? "—"}</td>
              <td>
                <Badge tone={i.is_up ? "success" : "neutral"}>{i.is_up ? "up" : "down"}</Badge>
              </td>
              <td>
                {i.eligible ? (
                  <Badge tone="success">eligible</Badge>
                ) : (
                  <span className="text-[12px]">{i.ineligible_reason ?? "excluded"}</span>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
