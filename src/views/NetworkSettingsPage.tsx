import { NavLink, Navigate, Route, Routes } from "react-router";
import { clsx } from "clsx";
import { RefreshCw } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { InterfacesTable } from "../components/network/InterfacesTable";
import { DiscoveryConfigForm } from "../components/network/DiscoveryConfigForm";
import { FirewallHelp } from "../components/network/FirewallHelp";
import { DiagnosticsPanel } from "../components/network/DiagnosticsPanel";
import { Button, Section } from "../components/ui";
import { useNetworkStore } from "../stores/network";

// Absolute paths: inside a splat route, relative links resolve against the full
// current URL (react-router v7), which would nest the tabs under each other.
const BASE = "/network/settings";
const tabs = [
  { to: `${BASE}/interfaces`, label: "Interfaces" },
  { to: `${BASE}/discovery`, label: "Discovery & Peers" },
  { to: `${BASE}/diagnostics`, label: "Diagnostics" },
];

function InterfacesTab() {
  const { interfaces, refreshing, refreshInterfaces, lastChange, status } = useNetworkStore();
  return (
    <div className="flex flex-col gap-4">
      <Section
        title="Network interfaces"
        description={`${status?.interfaces_eligible ?? 0} of ${interfaces.length} interfaces are used for discovery. Re-scanned every 10 seconds.`}
        actions={
          <Button size="sm" onClick={() => void refreshInterfaces()} disabled={refreshing}>
            <RefreshCw size={14} className={clsx(refreshing && "animate-spin")} /> Refresh
          </Button>
        }
      >
        <InterfacesTable interfaces={interfaces} />
        {lastChange && (
          <p className="text-[12px] text-faint mt-3">
            Last change: {lastChange.added.length} added, {lastChange.removed.length} removed, {lastChange.changed.length}{" "}
            changed.
          </p>
        )}
      </Section>
      <FirewallHelp />
    </div>
  );
}

function DiscoveryTab() {
  const { config, interfaces } = useNetworkStore();
  if (!config) return <p className="text-sm text-muted">Loading configuration…</p>;
  return <DiscoveryConfigForm config={config} interfaces={interfaces} />;
}

function DiagnosticsTab() {
  return <DiagnosticsPanel />;
}

export function NetworkSettingsPage() {
  const error = useNetworkStore((s) => s.error);
  return (
    <div className="flex-1 flex flex-col min-w-0">
      <PageHeader title="Network Settings" subtitle="Interfaces, discovery, ports, peers and diagnostics for this device." />
      <div className="px-6 pt-3 flex gap-1 border-b border-base">
        {tabs.map((t) => (
          <NavLink
            key={t.to}
            to={t.to}
            className={({ isActive }) =>
              clsx(
                "px-3 py-2 text-[13px] font-medium rounded-t-lg border-b-2 -mb-px transition-colors",
                isActive
                  ? "border-brand-500 text-brand-500"
                  : "border-transparent text-[var(--text-muted)] hover:text-[var(--text)]",
              )
            }
          >
            {t.label}
          </NavLink>
        ))}
      </div>
      <div className="flex-1 overflow-y-auto p-6">
        {error && (
          <div className="mb-4 rounded-xl border border-danger/30 bg-danger/10 text-danger text-sm px-4 py-3">{error}</div>
        )}
        <Routes>
          <Route index element={<Navigate to={`${BASE}/interfaces`} replace />} />
          <Route path="interfaces" element={<InterfacesTab />} />
          <Route path="discovery" element={<DiscoveryTab />} />
          <Route path="diagnostics" element={<DiagnosticsTab />} />
        </Routes>
      </div>
    </div>
  );
}
