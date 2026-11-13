import { useEffect, useMemo, useState } from "react";
import { clsx } from "clsx";
import { CheckCircle2, Plug, Plus, Save, Trash2, Undo2, XCircle } from "lucide-react";
import type {
  AppConfig,
  BroadcastTarget,
  ConfigIssue,
  ManualPeer,
  NetInterface,
  PeerTestResult,
  TargetStat,
} from "../../lib/types";
import { api, errorMessage } from "../../lib/ipc";
import { timeAgo } from "../../lib/format";
import { useNetworkStore } from "../../stores/network";
import { Badge, Button, Field, Input, Section, Toggle } from "../ui";

function issueFor(issues: ConfigIssue[], field: string): string | undefined {
  return issues.find((i) => i.field === field)?.message;
}

/** Reply statistics for a broadcast target row (matched by `broadcast:port`). */
function TargetStatBadge({ stat }: { stat: TargetStat | undefined }) {
  if (!stat) return <Badge>not sent yet</Badge>;
  if (stat.replies === 0) {
    return (
      <Badge tone="warning" className="whitespace-nowrap">
        no replies after {stat.sent} sends
      </Badge>
    );
  }
  return (
    <Badge tone="success" className="whitespace-nowrap">
      {stat.replies} replies · last {timeAgo(stat.last_reply_ms)}
    </Badge>
  );
}

/** Inline Test Connection result for a manual peer row. */
function PeerTestOutcome({ r }: { r: PeerTestResult }) {
  return (
    <div
      className={clsx(
        "rounded-xl border px-3 py-2 text-[12.5px]",
        r.reachable ? "border-success/30 bg-success/8" : "border-danger/30 bg-danger/8",
      )}
    >
      <div className="flex items-center gap-2 font-medium">
        {r.reachable ? <CheckCircle2 size={14} className="text-success" /> : <XCircle size={14} className="text-danger" />}
        {r.summary}
      </div>
      <ul className="mt-1.5 space-y-0.5 font-mono text-[11.5px] text-muted">
        {r.steps.map((s, i) => (
          <li key={i} className="flex gap-2">
            <span className={s.ok ? "text-success" : "text-danger"}>{s.ok ? "OK " : "FAIL"}</span>
            <span className="shrink-0">{s.name}</span>
            <span className="text-faint">{s.duration_ms} ms</span>
            <span className="truncate">{s.detail}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Compute the directed broadcast of a CIDR, or null when invalid. */
function broadcastOf(cidr: string): string | null {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})\/(\d{1,2})$/.exec(cidr.trim());
  if (!m) return null;
  const octets = m.slice(1, 5).map(Number);
  const prefix = Number(m[5]);
  if (octets.some((o) => o > 255) || prefix > 30) return null;
  const ip = ((octets[0] << 24) | (octets[1] << 16) | (octets[2] << 8) | octets[3]) >>> 0;
  const mask = prefix === 0 ? 0 : (0xffffffff << (32 - prefix)) >>> 0;
  const bc = (ip | (~mask >>> 0)) >>> 0;
  return [bc >>> 24, (bc >>> 16) & 255, (bc >>> 8) & 255, bc & 255].join(".");
}

export function DiscoveryConfigForm({ config, interfaces }: { config: AppConfig; interfaces: NetInterface[] }) {
  const { saveConfig, saving, issues, clearIssues, discoveryStats } = useNetworkStore();
  const [draft, setDraft] = useState<AppConfig>(config);
  const [savedAt, setSavedAt] = useState<number | null>(null);
  const [tests, setTests] = useState<Record<number, PeerTestResult | "running" | { error: string }>>({});

  const runTest = async (idx: number, peer: ManualPeer) => {
    setTests((t) => ({ ...t, [idx]: "running" }));
    try {
      const r = await api.peers.test(peer);
      setTests((t) => ({ ...t, [idx]: r }));
    } catch (e) {
      setTests((t) => ({ ...t, [idx]: { error: errorMessage(e) } }));
    }
  };

  // Re-sync when the persisted config changes (e.g. from another command).
  useEffect(() => setDraft(config), [config]);

  const dirty = useMemo(() => JSON.stringify(draft) !== JSON.stringify(config), [draft, config]);
  const d = draft.discovery;

  const setDisc = (patch: Partial<AppConfig["discovery"]>) =>
    setDraft((c) => ({ ...c, discovery: { ...c.discovery, ...patch } }));

  const setTargets = (targets: BroadcastTarget[]) => setDisc({ broadcast_targets: targets });
  const setPeers = (peers: ManualPeer[]) => setDisc({ manual_peers: peers });

  const onSave = async () => {
    const ok = await saveConfig(draft);
    if (ok) setSavedAt(Date.now());
  };
  const onRevert = () => {
    setDraft(config);
    clearIssues();
  };

  const toggleIface = (name: string, enabled: boolean) => {
    const sel = d.interfaces;
    if (sel.mode === "auto") {
      const disabled = enabled ? sel.disabled.filter((n) => n !== name) : [...new Set([...sel.disabled, name])];
      setDisc({ interfaces: { ...sel, disabled } });
    } else {
      const en = enabled ? [...new Set([...sel.enabled, name])] : sel.enabled.filter((n) => n !== name);
      setDisc({ interfaces: { ...sel, enabled: en } });
    }
  };
  const ifaceChecked = (i: NetInterface) =>
    d.interfaces.mode === "auto"
      ? !d.interfaces.disabled.includes(i.name) && !d.interfaces.disabled.includes(i.friendly_name)
      : d.interfaces.enabled.includes(i.name) || d.interfaces.enabled.includes(i.friendly_name);

  return (
    <div className="flex flex-col gap-4">
      {/* Sticky action bar */}
      <div className="flex items-center gap-2 justify-end">
        {savedAt && !dirty && <span className="text-[12px] text-success mr-auto">Saved and applied.</span>}
        {issues.length > 0 && (
          <span className="text-[12px] text-danger mr-auto">
            {issues.length} problem{issues.length > 1 ? "s" : ""} — fix the highlighted fields.
          </span>
        )}
        <Button variant="ghost" size="sm" onClick={onRevert} disabled={!dirty || saving}>
          <Undo2 size={14} /> Revert
        </Button>
        <Button variant="primary" size="sm" onClick={onSave} disabled={!dirty || saving}>
          <Save size={14} /> {saving ? "Saving…" : "Save & apply"}
        </Button>
      </div>

      <Section title="Discovery" description="How this device finds other QTONZ CONNECT devices on the office network.">
        <Toggle
          label="Enable automatic discovery"
          description="Announce this device and listen for others. Turning this off leaves only manual peers and the peer cache."
          checked={d.auto_discovery}
          onChange={(v) => setDisc({ auto_discovery: v })}
        />
        <Toggle
          label="UDP broadcast"
          description="Send announces to each interface's subnet broadcast and to the configured broadcast targets."
          checked={d.udp_broadcast}
          onChange={(v) => setDisc({ udp_broadcast: v })}
          disabled={!d.auto_discovery}
        />
        <Toggle
          label="Reply to announces"
          description="Answer other devices' announces directly (unicast) so routed peers learn about us."
          checked={d.reply_to_announce}
          onChange={(v) => setDisc({ reply_to_announce: v })}
          disabled={!d.auto_discovery}
        />
        <Toggle
          label="Manual discovery"
          description="Dial the manually configured peers below."
          checked={d.manual_discovery}
          onChange={(v) => setDisc({ manual_discovery: v })}
        />
        <Toggle
          label="Discovery relay (peer exchange)"
          description="Share addresses of devices you can see with the peers you are connected to, and re-broadcast announces across your own interfaces. Essential for multi-VLAN offices."
          checked={d.relay_enabled}
          onChange={(v) => setDisc({ relay_enabled: v })}
        />
        <div className="grid grid-cols-4 gap-3 mt-3">
          <Field label="Discovery port (UDP)" error={issueFor(issues, "discovery_port")}>
            <Input
              type="number"
              min={1024}
              max={65535}
              value={d.discovery_port}
              invalid={!!issueFor(issues, "discovery_port")}
              onChange={(e) => setDisc({ discovery_port: Number(e.target.value) })}
            />
          </Field>
          <Field label="Messaging port (TCP)" error={issueFor(issues, "messaging_port")}>
            <Input
              type="number"
              min={1024}
              max={65535}
              value={d.messaging_port}
              invalid={!!issueFor(issues, "messaging_port")}
              onChange={(e) => setDisc({ messaging_port: Number(e.target.value) })}
            />
          </Field>
          <Field label="File transfer port (TCP)" error={issueFor(issues, "file_port")}>
            <Input
              type="number"
              min={1024}
              max={65535}
              value={d.file_port}
              invalid={!!issueFor(issues, "file_port")}
              onChange={(e) => setDisc({ file_port: Number(e.target.value) })}
            />
          </Field>
          <Field label="Discovery interval (s)" hint="3–120" error={issueFor(issues, "interval_secs")}>
            <Input
              type="number"
              min={3}
              max={120}
              value={d.interval_secs}
              invalid={!!issueFor(issues, "interval_secs")}
              onChange={(e) => setDisc({ interval_secs: Number(e.target.value) })}
            />
          </Field>
        </div>
      </Section>

      <Section
        title="Interfaces used for discovery"
        description="Automatic mode uses every Ethernet and Wi-Fi interface that is up. Untick to exclude one, or switch to manual selection."
        actions={
          <div className="flex items-center gap-2 text-[12.5px]">
            <select
              className="h-8 rounded-lg px-2 bg-[var(--surface-solid)] border border-[var(--border-strong)]"
              value={d.interfaces.mode}
              onChange={(e) => setDisc({ interfaces: { ...d.interfaces, mode: e.target.value as "auto" | "manual" } })}
            >
              <option value="auto">Automatic</option>
              <option value="manual">Manual</option>
            </select>
          </div>
        }
      >
        <Toggle
          label="Include virtual adapters"
          description="Hyper-V, VirtualBox, WSL, VPN tunnels. Usually off."
          checked={d.interfaces.include_virtual}
          onChange={(v) => setDisc({ interfaces: { ...d.interfaces, include_virtual: v } })}
        />
        <ul className="mt-2 divide-y divide-[var(--border)]">
          {interfaces
            .filter((i) => i.kind !== "loopback")
            .map((i) => (
              <li key={i.name} className="flex items-center justify-between py-2 text-sm">
                <div className="flex items-center gap-3 min-w-0">
                  <input
                    type="checkbox"
                    className="accent-brand-500 h-4 w-4"
                    checked={ifaceChecked(i)}
                    onChange={(e) => toggleIface(i.friendly_name, e.target.checked)}
                  />
                  <span className="truncate">{i.friendly_name}</span>
                  <span className="text-[12px] text-faint font-mono">{i.ipv4 ?? "no IPv4"}</span>
                </div>
                <div className="flex items-center gap-2">
                  {i.kind === "virtual" && <Badge>virtual</Badge>}
                  {!i.is_up && <Badge>down</Badge>}
                </div>
              </li>
            ))}
        </ul>
      </Section>

      <Section
        title="Broadcast targets (other VLANs)"
        description="Directed-broadcast addresses of other subnets. These only work if the router forwards directed broadcasts or has a UDP helper configured; otherwise add a manual peer in that VLAN."
        actions={
          <Button
            size="sm"
            onClick={() =>
              setTargets([
                ...d.broadcast_targets,
                { label: `VLAN ${d.broadcast_targets.length + 1}`, network: "", broadcast: "0.0.0.0", enabled: true },
              ])
            }
          >
            <Plus size={14} /> Add target
          </Button>
        }
      >
        {d.broadcast_targets.length === 0 ? (
          <p className="text-sm text-muted">None configured. Same-subnet discovery needs no targets.</p>
        ) : (
          <div className="flex flex-col gap-2">
            {d.broadcast_targets.map((t, idx) => {
              const err = issueFor(issues, `broadcast_targets[${idx}]`);
              const computed = broadcastOf(t.network);
              const stat = discoveryStats?.targets.find((s) => s.target === `${t.broadcast}:${d.discovery_port}`);
              return (
                <div key={idx} className="grid grid-cols-[1fr_1.2fr_1fr_auto_auto_auto] gap-2 items-end">
                  <Field label="Label">
                    <Input
                      value={t.label}
                      onChange={(e) =>
                        setTargets(d.broadcast_targets.map((x, i) => (i === idx ? { ...x, label: e.target.value } : x)))
                      }
                    />
                  </Field>
                  <Field label="Network (CIDR)" error={err}>
                    <Input
                      placeholder="192.168.20.0/24"
                      value={t.network}
                      invalid={!!err}
                      onChange={(e) => {
                        const network = e.target.value;
                        const bc = broadcastOf(network);
                        setTargets(
                          d.broadcast_targets.map((x, i) =>
                            i === idx ? { ...x, network, broadcast: bc ?? x.broadcast } : x,
                          ),
                        );
                      }}
                    />
                  </Field>
                  <Field label="Broadcast" hint={computed && computed !== t.broadcast ? `expected ${computed}` : undefined}>
                    <Input
                      value={t.broadcast}
                      onChange={(e) =>
                        setTargets(
                          d.broadcast_targets.map((x, i) => (i === idx ? { ...x, broadcast: e.target.value } : x)),
                        )
                      }
                    />
                  </Field>
                  <label className="flex items-center gap-2 h-9 text-[12.5px]">
                    <input
                      type="checkbox"
                      className="accent-brand-500 h-4 w-4"
                      checked={t.enabled}
                      onChange={(e) =>
                        setTargets(
                          d.broadcast_targets.map((x, i) => (i === idx ? { ...x, enabled: e.target.checked } : x)),
                        )
                      }
                    />
                    enabled
                  </label>
                  <div className="h-9 flex items-center">
                    <TargetStatBadge stat={stat} />
                  </div>
                  <Button
                    variant="ghost"
                    size="sm"
                    className="h-9"
                    onClick={() => setTargets(d.broadcast_targets.filter((_, i) => i !== idx))}
                    title="Remove"
                  >
                    <Trash2 size={14} />
                  </Button>
                </div>
              );
            })}
            <p className="text-[12px] text-faint">
              Reply counts update live after Save & apply. A target that never replies while devices run in that
              VLAN means the router does not forward directed broadcasts — add a manual peer there instead.
            </p>
          </div>
        )}
      </Section>

      <Section
        title="Manual peers"
        description="Devices to connect to directly by IP or hostname — the reliable way to seed another VLAN. Test Connection checks name resolution, TCP, the QTONZ CONNECT handshake and a UDP discovery reply."
        actions={
          <Button
            size="sm"
            onClick={() =>
              setPeers([
                ...d.manual_peers,
                {
                  label: "",
                  host: "",
                  msg_port: d.messaging_port,
                  file_port: d.file_port,
                  discovery_port: null,
                  enabled: true,
                },
              ])
            }
          >
            <Plus size={14} /> Add peer
          </Button>
        }
      >
        {d.manual_peers.length === 0 ? (
          <p className="text-sm text-muted">No manual peers.</p>
        ) : (
          <div className="flex flex-col gap-2">
            {d.manual_peers.map((p, idx) => {
              const err = issueFor(issues, `manual_peers[${idx}]`);
              const test = tests[idx];
              return (
                <div key={idx} className="flex flex-col gap-2">
                <div className="grid grid-cols-[1fr_1.4fr_0.6fr_0.6fr_0.6fr_auto_auto_auto] gap-2 items-end">
                  <Field label="Label">
                    <Input
                      value={p.label}
                      onChange={(e) =>
                        setPeers(d.manual_peers.map((x, i) => (i === idx ? { ...x, label: e.target.value } : x)))
                      }
                    />
                  </Field>
                  <Field label="Host / IP" error={err}>
                    <Input
                      placeholder="192.168.20.15 or design-lead-pc"
                      value={p.host}
                      invalid={!!err}
                      onChange={(e) =>
                        setPeers(d.manual_peers.map((x, i) => (i === idx ? { ...x, host: e.target.value } : x)))
                      }
                    />
                  </Field>
                  <Field label="Msg port">
                    <Input
                      type="number"
                      value={p.msg_port}
                      onChange={(e) =>
                        setPeers(
                          d.manual_peers.map((x, i) => (i === idx ? { ...x, msg_port: Number(e.target.value) } : x)),
                        )
                      }
                    />
                  </Field>
                  <Field label="File port">
                    <Input
                      type="number"
                      value={p.file_port}
                      onChange={(e) =>
                        setPeers(
                          d.manual_peers.map((x, i) => (i === idx ? { ...x, file_port: Number(e.target.value) } : x)),
                        )
                      }
                    />
                  </Field>
                  <Field label="Disc. port" hint="blank = ours">
                    <Input
                      type="number"
                      placeholder={String(d.discovery_port)}
                      value={p.discovery_port ?? ""}
                      onChange={(e) =>
                        setPeers(
                          d.manual_peers.map((x, i) =>
                            i === idx
                              ? { ...x, discovery_port: e.target.value === "" ? null : Number(e.target.value) }
                              : x,
                          ),
                        )
                      }
                    />
                  </Field>
                  <label className="flex items-center gap-2 h-9 text-[12.5px]">
                    <input
                      type="checkbox"
                      className="accent-brand-500 h-4 w-4"
                      checked={p.enabled}
                      onChange={(e) =>
                        setPeers(d.manual_peers.map((x, i) => (i === idx ? { ...x, enabled: e.target.checked } : x)))
                      }
                    />
                    enabled
                  </label>
                  <Button
                    size="sm"
                    className="h-9"
                    disabled={test === "running" || !p.host.trim()}
                    onClick={() => void runTest(idx, p)}
                    title="Test Connection"
                  >
                    <Plug size={14} /> {test === "running" ? "Testing…" : "Test"}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    className="h-9"
                    onClick={() => {
                      setPeers(d.manual_peers.filter((_, i) => i !== idx));
                      setTests({});
                    }}
                    title="Remove"
                  >
                    <Trash2 size={14} />
                  </Button>
                </div>
                {test && test !== "running" && ("error" in test ? (
                  <div className="text-[12.5px] text-danger">{test.error}</div>
                ) : (
                  <PeerTestOutcome r={test} />
                ))}
                </div>
              );
            })}
          </div>
        )}
      </Section>
    </div>
  );
}
