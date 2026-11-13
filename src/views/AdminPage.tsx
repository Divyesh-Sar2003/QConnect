import { useEffect, useState } from "react";
import { clsx } from "clsx";
import { Check, KeyRound, RefreshCw, ShieldOff, Ticket, X } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { Badge, Button, EmptyState, Field, Input, Section, Toggle } from "../components/ui";
import { api, errorMessage } from "../lib/ipc";
import { formatClock, timeAgo } from "../lib/format";
import type { AuditRow, PendingEnrollment, PreAuthResult, PropagationView } from "../lib/types";
import { useIdentityStore } from "../stores/identity";

type Tab = "pending" | "devices" | "employees" | "propagation" | "security" | "organization";
const tabs: { id: Tab; label: string }[] = [
  { id: "pending", label: "Pending devices" },
  { id: "devices", label: "Devices" },
  { id: "employees", label: "Employees" },
  { id: "propagation", label: "Propagation" },
  { id: "security", label: "Security log" },
  { id: "organization", label: "Organization" },
];

export function AdminPage() {
  const { status, pending, directory, load } = useIdentityStore();
  const [tab, setTab] = useState<Tab>("pending");
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    void load();
  }, [load]);

  const act = async (f: () => Promise<unknown>, done?: string) => {
    setErr(null);
    setNote(null);
    try {
      await f();
      if (done) setNote(done);
      await load();
    } catch (e) {
      setErr(errorMessage(e));
    }
  };

  if (!status?.is_admin) {
    return (
      <div className="flex-1 flex flex-col min-w-0">
        <PageHeader title="Administration" />
        <EmptyState
          title="This is not an administrator device"
          description="Administration requires the organization signing key, which lives only on administrator devices."
        />
      </div>
    );
  }

  return (
    <div className="flex-1 flex flex-col min-w-0">
      <PageHeader
        title="Administration"
        subtitle={`${directory?.org_name ?? ""} · directory v${status.versions.directory} · revocations v${status.versions.revocation} · policy v${status.versions.policy}`}
        actions={
          <Button size="sm" variant="ghost" onClick={() => void load()}>
            <RefreshCw size={14} /> Reload
          </Button>
        }
      />
      <div className="px-6 pt-3 flex gap-1 border-b border-base">
        {tabs.map((t) => (
          <button
            key={t.id}
            onClick={() => setTab(t.id)}
            className={clsx(
              "px-3 py-2 text-[13px] font-medium border-b-2 -mb-px transition-colors",
              tab === t.id ? "border-brand-500 text-brand-500" : "border-transparent text-[var(--text-muted)] hover:text-[var(--text)]",
            )}
          >
            {t.label}
            {t.id === "pending" && pending.length > 0 && <Badge tone="warning" className="ml-2">{pending.length}</Badge>}
          </button>
        ))}
      </div>
      <div className="flex-1 overflow-y-auto p-6 flex flex-col gap-4">
        {err && <div className="rounded-xl border border-danger/30 bg-danger/10 text-danger text-sm px-4 py-3">{err}</div>}
        {note && <div className="rounded-xl border border-success/30 bg-success/10 text-success text-sm px-4 py-3">{note}</div>}

        {tab === "pending" &&
          (pending.length === 0 ? (
            <EmptyState
              title="No devices are waiting"
              description={
                status.accept_enrollment
                  ? "New devices that choose “Join your organization” appear here with a pairing code."
                  : "Enrollment is switched off on this device (Organization tab)."
              }
            />
          ) : (
            pending.map((p) => <PendingCard key={p.row.request_id} p={p} act={act} />)
          ))}

        {tab === "devices" && (
          <Section title="Authorized devices" description="Published to every device in the signed directory. Revocation is published immediately and disconnects the device.">
            <table className="w-full text-[13px]">
              <thead className="text-[12px] text-muted text-left">
                <tr className="[&>th]:py-1.5 [&>th]:font-medium">
                  <th>Employee</th>
                  <th>Device</th>
                  <th>Fingerprint</th>
                  <th>State</th>
                  <th>Connection</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {directory?.devices.map((d) => (
                  <tr key={d.device_id} className="[&>td]:py-1.5 border-t border-base">
                    <td>
                      {d.display_name} <span className="text-faint">({d.employee_id})</span>
                      {d.is_admin && <Badge tone="brand" className="ml-2">admin</Badge>}
                    </td>
                    <td>{d.device_name}</td>
                    <td className="font-mono text-[11.5px] selectable">{d.fingerprint}</td>
                    <td>
                      <Badge tone={d.status === "active" && d.trust === "active" ? "success" : "danger"}>
                        {d.trust === "blocked_local" ? "blocked here" : d.status}
                      </Badge>
                      {d.revoked_reason && <span className="text-faint text-[12px] ml-2">{d.revoked_reason}</span>}
                    </td>
                    <td>
                      {d.device_id === status.device_id ? (
                        <span className="text-faint">this device</span>
                      ) : d.connected ? (
                        <Badge tone="success">connected</Badge>
                      ) : (
                        <span className="text-faint">{d.last_seen_ms ? `seen ${timeAgo(d.last_seen_ms)}` : "offline"}</span>
                      )}
                    </td>
                    <td className="text-right">
                      {d.status === "active" && d.device_id !== status.device_id && (
                        <Button
                          size="sm"
                          variant="danger"
                          onClick={() => {
                            const reason = window.prompt(`Revoke ${d.device_name} of ${d.display_name}? Reason:`, "device lost");
                            if (reason !== null) void act(() => api.admin.revokeDevice(d.device_id, reason), "Device revoked and revocation published.");
                          }}
                        >
                          <ShieldOff size={14} /> Revoke
                        </Button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Section>
        )}

        {tab === "employees" && <Employees act={act} />}
        {tab === "propagation" && <Propagation />}
        {tab === "security" && <SecurityLog />}

        {tab === "organization" && (
          <>
            <Section title="Enrollment">
              <Toggle
                label="Accept enrollment requests on this device"
                description="When off, unknown devices cannot even open a TLS session to this device."
                checked={status.accept_enrollment}
                onChange={(v) => void act(() => api.admin.setAcceptEnrollment(v))}
              />
            </Section>
            <ExportKey act={act} />
            <Section title="Local vs published" description="How to read the administration pages.">
              <ul className="text-sm text-muted list-disc pl-5 space-y-1">
                <li>
                  <b>Published to organization</b>: directory, revocations and policy are signed documents. The Propagation tab shows which devices have acknowledged each version; a disconnected device is never shown as updated.
                </li>
                <li>
                  <b>Local only</b>: the enrollment toggle above, blocking a device on this computer, network settings.
                </li>
              </ul>
            </Section>
          </>
        )}
      </div>
    </div>
  );
}

type Act = (f: () => Promise<unknown>, done?: string) => Promise<void>;

function PendingCard({ p, act }: { p: PendingEnrollment; act: Act }) {
  const [dept, setDept] = useState("");
  const [desig, setDesig] = useState("");
  const [admin, setAdmin] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const r = p.row;
  return (
    <Section
      title={`${r.requested_name ?? "Unknown"} (${r.requested_employee ?? "?"})`}
      description={`${r.device_name ?? ""} · ${r.platform ?? ""} · from ${r.remote_addr ?? ""} · ${Math.floor(p.seconds_left / 60)} min left`}
    >
      <div className="flex gap-6 items-center">
        <div className="text-center shrink-0">
          <div className="text-[11.5px] uppercase tracking-wide text-muted">Pairing code</div>
          <div className="text-4xl font-semibold tracking-[0.25em] tabular-nums selectable">{r.sas_code}</div>
        </div>
        <div className="flex-1 grid grid-cols-2 gap-3">
          <Field label="Department">
            <Input value={dept} placeholder="DEV" onChange={(e) => setDept(e.target.value)} />
          </Field>
          <Field label="Designation">
            <Input value={desig} onChange={(e) => setDesig(e.target.value)} />
          </Field>
          <label className="col-span-2 flex items-center gap-2 text-[13px]">
            <input type="checkbox" className="accent-brand-500 h-4 w-4" checked={admin} onChange={(e) => setAdmin(e.target.checked)} />
            Grant the administrator role
          </label>
          <label className="col-span-2 flex items-center gap-2 text-[13px]">
            <input type="checkbox" className="accent-brand-500 h-4 w-4" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />
            The employee read me the same code from their screen
          </label>
        </div>
      </div>
      <div className="text-[11.5px] text-faint font-mono mt-3 selectable">device key {r.device_id}</div>
      <div className="flex justify-end gap-2 mt-3">
        <Button variant="ghost" onClick={() => void act(() => api.admin.reject(r.request_id, "rejected by administrator"), "Request rejected.")}>
          <X size={14} /> Reject
        </Button>
        <Button
          variant="primary"
          disabled={!confirmed}
          onClick={() =>
            void act(
              () =>
                api.admin.approve(r.request_id, {
                  employee_id: "",
                  display_name: "",
                  department_id: dept,
                  designation: desig,
                  roles: admin ? ["admin"] : [],
                  device_name: "",
                  platform: "",
                  expires_days: null,
                }),
              "Device approved; directory published.",
            )
          }
        >
          <Check size={14} /> Approve
        </Button>
      </div>
    </Section>
  );
}

function Employees({ act }: { act: Act }) {
  const { directory, status } = useIdentityStore();
  const [f, setF] = useState({ employee_id: "", display_name: "", department_id: "", designation: "" });
  const [tok, setTok] = useState<PreAuthResult | null>(null);
  return (
    <>
      <Section title="Employees" description="Deactivating an employee disconnects all of their devices everywhere the directory reaches.">
        <table className="w-full text-[13px]">
          <thead className="text-[12px] text-muted text-left">
            <tr className="[&>th]:py-1.5 [&>th]:font-medium">
              <th>ID</th>
              <th>Name</th>
              <th>Department</th>
              <th>Designation</th>
              <th>Status</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {directory?.employees.map((e) => (
              <tr key={e.employee_id} className="[&>td]:py-1.5 border-t border-base">
                <td className="font-mono text-[12px]">{e.employee_id}</td>
                <td>
                  {e.display_name} {e.is_admin && <Badge tone="brand" className="ml-1">admin</Badge>}
                </td>
                <td>{e.department_id}</td>
                <td>{e.designation}</td>
                <td>
                  <Badge tone={e.status === "active" ? "success" : "danger"}>{e.status}</Badge>
                </td>
                <td className="text-right">
                  {e.employee_id !== status?.employee_id && (
                    <Button size="sm" variant="ghost" onClick={() => void act(() => api.admin.setEmployeeStatus(e.employee_id, e.status !== "active"))}>
                      {e.status === "active" ? "Deactivate" : "Reactivate"}
                    </Button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </Section>
      <Section
        title="Pre-authorize an employee"
        description="Creates a single-use token (valid 7 days). A device that joins with it is approved automatically by any administrator device that is online, without the pairing-code step."
      >
        <div className="grid grid-cols-4 gap-3">
          <Field label="Employee ID">
            <Input value={f.employee_id} onChange={(e) => setF({ ...f, employee_id: e.target.value })} />
          </Field>
          <Field label="Name">
            <Input value={f.display_name} onChange={(e) => setF({ ...f, display_name: e.target.value })} />
          </Field>
          <Field label="Department">
            <Input value={f.department_id} onChange={(e) => setF({ ...f, department_id: e.target.value })} />
          </Field>
          <Field label="Designation">
            <Input value={f.designation} onChange={(e) => setF({ ...f, designation: e.target.value })} />
          </Field>
        </div>
        <div className="flex items-center justify-between mt-3">
          {tok ? (
            <span className="text-sm">
              Token for {tok.employee_id}: <code className="selectable font-semibold tracking-wider">{tok.token}</code>{" "}
              <span className="text-faint">(shown once)</span>
            </span>
          ) : (
            <span />
          )}
          <Button
            onClick={() =>
              void act(async () => {
                setTok(await api.admin.createPreauth({ ...f, email: "", is_admin: false, status: "active" }, 7));
              })
            }
          >
            <Ticket size={14} /> Create token
          </Button>
        </div>
      </Section>
    </>
  );
}

function Propagation() {
  const [v, setV] = useState<PropagationView | null>(null);
  const peers = useIdentityStore((s) => s.peers);
  useEffect(() => {
    api.admin.propagation().then(setV, () => {});
  }, [peers]);
  const cell = (have: number, want: number) => (
    <Badge tone={have >= want ? "success" : "warning"}>
      v{have} {have >= want ? "✓" : `→ v${want}`}
    </Badge>
  );
  return (
    <Section
      title="Policy propagation"
      description="Versions each device has acknowledged. Devices that are offline keep their last acknowledged version until they reconnect to any peer."
    >
      {!v || v.rows.length === 0 ? (
        <p className="text-sm text-muted">No other devices yet.</p>
      ) : (
        <table className="w-full text-[13px]">
          <thead className="text-[12px] text-muted text-left">
            <tr className="[&>th]:py-1.5 [&>th]:font-medium">
              <th>Device</th>
              <th>Employee</th>
              <th>Connected</th>
              <th>Directory</th>
              <th>Revocations</th>
              <th>Policy</th>
            </tr>
          </thead>
          <tbody>
            {v.rows.map((r) => (
              <tr key={r.device_id} className="[&>td]:py-1.5 border-t border-base">
                <td>{r.device_name}</td>
                <td>{r.employee_id}</td>
                <td>{r.connected ? <Badge tone="success">yes</Badge> : <span className="text-faint">no</span>}</td>
                <td>{cell(r.acked.directory, v.current.directory)}</td>
                <td>{cell(r.acked.revocation, v.current.revocation)}</td>
                <td>{cell(r.acked.policy, v.current.policy)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Section>
  );
}

function SecurityLog() {
  const [rows, setRows] = useState<AuditRow[]>([]);
  useEffect(() => {
    api.admin.audit(null, 300).then(setRows, () => {});
  }, []);
  return (
    <Section title="Security & administration log" description="Recorded on this device only.">
      {rows.length === 0 ? (
        <p className="text-sm text-muted">Nothing recorded yet.</p>
      ) : (
        <table className="w-full text-[12.5px]">
          <tbody>
            {rows.map((r) => (
              <tr key={r.id} className="[&>td]:py-1 [&>td]:pr-3 border-t border-base">
                <td className="whitespace-nowrap text-muted">{formatClock(r.ts_ms)}</td>
                <td>
                  <Badge tone={r.severity === "warn" ? "warning" : r.severity === "critical" ? "danger" : "neutral"}>{r.category}</Badge>
                </td>
                <td className="font-medium">{r.action}</td>
                <td className="text-muted">{r.actor_employee ?? ""}</td>
                <td className="text-muted truncate max-w-[420px]" title={`${r.subject ?? ""} ${r.detail ?? ""}`}>
                  {r.subject} {r.detail}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Section>
  );
}

function ExportKey({ act }: { act: Act }) {
  const [pass, setPass] = useState("");
  const [path, setPath] = useState<string | null>(null);
  return (
    <Section
      title="Organization signing key"
      description="Export an encrypted copy for offline backup or to make another enrolled device an administrator. Each export is logged."
    >
      <div className="flex items-end gap-3">
        <Field label="Passphrase (min 8 characters)" className="flex-1">
          <Input type="password" value={pass} onChange={(e) => setPass(e.target.value)} />
        </Field>
        <Button
          onClick={() =>
            void act(async () => {
              setPath(await api.identity.exportOrgKey(pass));
              setPass("");
            })
          }
        >
          <KeyRound size={14} /> Export
        </Button>
      </div>
      {path && <p className="text-[12.5px] mt-2 selectable font-mono break-all">Exported to {path}</p>}
    </Section>
  );
}
