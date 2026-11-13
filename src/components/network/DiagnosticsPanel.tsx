import { useEffect, useState } from "react";
import { clsx } from "clsx";
import { Activity, CheckCircle2, DoorOpen, Radio, RefreshCw, XCircle } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { formatClock } from "../../lib/format";
import type { BroadcastTestResult, LoopbackTestResult, PortSelfTest } from "../../lib/types";
import { useNetworkStore } from "../../stores/network";
import { Badge, Button, Section } from "../ui";

function Counter({ label, value, tone }: { label: string; value: number; tone?: "warn" }) {
  return (
    <div className="rounded-xl border border-base px-3 py-2">
      <div className="text-[11.5px] text-muted">{label}</div>
      <div className={clsx("text-lg font-semibold tabular-nums", tone === "warn" && value > 0 && "text-warning")}>
        {value}
      </div>
    </div>
  );
}

export function DiagnosticsPanel() {
  const { discoveryStats: s, status, connections, loadConnections } = useNetworkStore();
  const [loop, setLoop] = useState<LoopbackTestResult | null>(null);
  const [bcast, setBcast] = useState<BroadcastTestResult | null>(null);
  const [ports, setPorts] = useState<PortSelfTest | null>(null);
  const [busy, setBusy] = useState<"loop" | "bcast" | "ports" | null>(null);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    void loadConnections();
  }, [loadConnections]);

  const runPorts = async () => {
    setBusy("ports");
    setErr(null);
    try {
      setPorts(await api.discovery.portTest());
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  const runLoop = async () => {
    setBusy("loop");
    setErr(null);
    try {
      setLoop(await api.discovery.loopbackTest());
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };
  const runBcast = async () => {
    setBusy("bcast");
    setErr(null);
    try {
      setBcast(await api.discovery.broadcastTest());
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      {err && <div className="rounded-xl border border-danger/30 bg-danger/10 text-danger text-sm px-4 py-3">{err}</div>}

      <Section
        title="Discovery packet status"
        description={
          s?.running
            ? `Listening on UDP ${s.port} since ${formatClock(s.started_ms)} · last sent ${formatClock(
                s.last_tx_ms,
              )} · last received ${formatClock(s.last_rx_ms)}`
            : "The discovery engine is not running."
        }
        actions={<Badge tone={s?.running ? "success" : "neutral"}>{s?.running ? "running" : "stopped"}</Badge>}
      >
        {s && (
          <div className="flex flex-col gap-4">
            <div>
              <div className="text-[12px] text-muted mb-2">Sent</div>
              <div className="grid grid-cols-4 gap-2">
                <Counter label="announce" value={s.sent.announce} />
                <Counter label="probe" value={s.sent.probe} />
                <Counter label="reply" value={s.sent.reply} />
                <Counter label="relay" value={s.sent.relay} />
              </div>
            </div>
            <div>
              <div className="text-[12px] text-muted mb-2">Received</div>
              <div className="grid grid-cols-4 gap-2">
                <Counter label="announce" value={s.received.announce} />
                <Counter label="probe" value={s.received.probe} />
                <Counter label="reply" value={s.received.reply} />
                <Counter label="relay" value={s.received.relay} />
              </div>
            </div>
            <div>
              <div className="text-[12px] text-muted mb-2">Dropped</div>
              <div className="grid grid-cols-4 gap-2">
                <Counter label="malformed" value={s.dropped.malformed} tone="warn" />
                <Counter label="foreign org" value={s.dropped.foreign_org} />
                <Counter label="bad signature" value={s.dropped.bad_signature} tone="warn" />
                <Counter label="own echo" value={s.dropped.own_echo} />
                <Counter label="duplicate" value={s.dropped.duplicate} />
                <Counter label="rate limited" value={s.dropped.rate_limited} tone="warn" />
                <Counter label="incompatible version" value={s.dropped.incompatible_version} tone="warn" />
              </div>
            </div>
            {s.interfaces.length > 0 && (
              <div>
                <div className="text-[12px] text-muted mb-2">Per interface</div>
                <table className="w-full text-[13px]">
                  <thead className="text-[12px] text-muted text-left">
                    <tr className="[&>th]:py-1 [&>th]:font-medium">
                      <th>Interface</th>
                      <th>Sent</th>
                      <th>Received</th>
                      <th>Last received</th>
                    </tr>
                  </thead>
                  <tbody>
                    {s.interfaces.map((i) => (
                      <tr key={i.name} className="[&>td]:py-1 border-t border-base">
                        <td className="font-mono text-[12px]">{i.name}</td>
                        <td>{i.tx}</td>
                        <td>{i.rx}</td>
                        <td>{formatClock(i.last_rx_ms)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}
      </Section>

      <Section
        title="Loopback self-test"
        description="Sends a probe to this device's own address and checks that the listener receives it. Fails when a local firewall blocks inbound UDP on the discovery port."
        actions={
          <Button size="sm" onClick={() => void runLoop()} disabled={busy !== null || !status?.discovery_active}>
            <Activity size={14} /> {busy === "loop" ? "Testing…" : "Run test"}
          </Button>
        }
      >
        {loop ? (
          <div className="flex items-start gap-3 text-sm">
            {loop.ok ? (
              <CheckCircle2 size={18} className="text-success shrink-0" />
            ) : (
              <XCircle size={18} className="text-danger shrink-0" />
            )}
            <div>
              <div>{loop.message}</div>
              <div className="text-[12px] text-muted mt-1 font-mono">
                sent to {loop.sent_to.join(", ") || "—"} · echoed from {loop.echoed_from.join(", ") || "none"}
              </div>
            </div>
          </div>
        ) : (
          <p className="text-sm text-muted">Not run yet.</p>
        )}
      </Section>

      <Section
        title="Broadcast test"
        description="Probes every broadcast target (local subnets, limited broadcast, configured VLAN targets, manual peers) and counts the replies each one produced within 3 seconds. A VLAN target with zero replies usually means the router does not forward directed broadcasts — add a manual peer in that VLAN instead."
        actions={
          <Button size="sm" onClick={() => void runBcast()} disabled={busy !== null || !status?.discovery_active}>
            <Radio size={14} /> {busy === "bcast" ? "Probing…" : "Run test"}
          </Button>
        }
      >
        {bcast ? (
          <div className="flex flex-col gap-2">
            <div className="text-sm">
              {bcast.total_replies} replies from {bcast.distinct_devices} device{bcast.distinct_devices === 1 ? "" : "s"} in{" "}
              {bcast.duration_ms} ms
            </div>
            <table className="w-full text-[13px]">
              <thead className="text-[12px] text-muted text-left">
                <tr className="[&>th]:py-1 [&>th]:font-medium">
                  <th>Target</th>
                  <th>Address</th>
                  <th>Replies</th>
                  <th>Responders</th>
                </tr>
              </thead>
              <tbody>
                {bcast.targets.map((t) => (
                  <tr key={t.target + t.label} className="[&>td]:py-1 border-t border-base">
                    <td>{t.label}</td>
                    <td className="font-mono text-[12px]">{t.target}</td>
                    <td>
                      <Badge tone={t.replies > 0 ? "success" : "neutral"}>{t.replies}</Badge>
                    </td>
                    <td className="font-mono text-[12px]">{t.responders.join(", ") || "—"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : (
          <p className="text-sm text-muted">Not run yet.</p>
        )}
      </Section>

      <Section
        title="Port self-test"
        description="Confirms this device's listeners are bound and reachable from its own loopback and LAN address. A peer-side check (asking another device to connect back) arrives with authenticated connections in Phase 5."
        actions={
          <Button size="sm" onClick={() => void runPorts()} disabled={busy !== null}>
            <DoorOpen size={14} /> {busy === "ports" ? "Checking…" : "Run test"}
          </Button>
        }
      >
        {ports ? (
          <table className="w-full text-[13px]">
            <thead className="text-[12px] text-muted text-left">
              <tr className="[&>th]:py-1 [&>th]:font-medium">
                <th>Check</th>
                <th>Address</th>
                <th>Result</th>
                <th>Detail</th>
              </tr>
            </thead>
            <tbody>
              {ports.checks.map((c) => (
                <tr key={c.label + c.addr} className="[&>td]:py-1 border-t border-base">
                  <td>{c.label}</td>
                  <td className="font-mono text-[12px]">
                    {c.protocol} {c.addr}
                  </td>
                  <td>
                    <Badge tone={c.ok ? "success" : c.detail.includes("Phase 9") ? "neutral" : "danger"}>
                      {c.ok ? "ok" : c.detail.includes("Phase 9") ? "n/a" : "fail"}
                    </Badge>
                  </td>
                  <td className="text-muted">{c.detail}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <p className="text-sm text-muted">Not run yet.</p>
        )}
      </Section>

      <Section
        title="Connection log"
        description="Inbound and outbound TCP sessions on the messaging port: Test Connection runs, peer-exchange pulls and connections from other devices. Claimed identities are unverified until Phase 5."
        actions={
          <Button size="sm" variant="ghost" onClick={() => void loadConnections()}>
            <RefreshCw size={14} /> Reload
          </Button>
        }
      >
        {connections.length === 0 ? (
          <p className="text-sm text-muted">No connections recorded yet.</p>
        ) : (
          <div className="max-h-[320px] overflow-y-auto rounded-xl border border-base">
            <table className="w-full text-[12.5px]">
              <thead className="text-[12px] text-muted text-left sticky top-0 bg-[var(--surface-solid)]">
                <tr className="[&>th]:px-2 [&>th]:py-1.5 [&>th]:font-medium">
                  <th>Time</th>
                  <th>Dir</th>
                  <th>Remote</th>
                  <th>Phase</th>
                  <th>Result</th>
                  <th>Detail</th>
                  <th>ms</th>
                </tr>
              </thead>
              <tbody>
                {connections.map((c) => (
                  <tr key={c.id || `${c.ts_ms}-${c.remote_addr}`} className="[&>td]:px-2 [&>td]:py-1 border-t border-base">
                    <td className="whitespace-nowrap">{formatClock(c.ts_ms)}</td>
                    <td>{c.direction}</td>
                    <td className="font-mono text-[12px]">{c.remote_addr}</td>
                    <td>{c.phase}</td>
                    <td>
                      <Badge tone={c.outcome === "ok" ? "success" : "danger"}>{c.outcome}</Badge>
                    </td>
                    <td className="text-muted truncate max-w-[380px]" title={c.detail ?? ""}>
                      {c.detail}
                    </td>
                    <td className="tabular-nums">{c.duration_ms ?? ""}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Section>

      <Section title="Not yet available" description="Arrive with authenticated connections in Phase 5.">
        <ul className="text-sm text-muted list-disc pl-5 space-y-1">
          <li>Port accessibility test from a peer (asks a connected device to connect back)</li>
          <li>Peer connectivity test through TLS (TCP → TLS → signed HELLO)</li>
        </ul>
      </Section>
    </div>
  );
}
