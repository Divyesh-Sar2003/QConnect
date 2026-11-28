import { useEffect, useState } from "react";
import { clsx } from "clsx";
import { Check, KeyRound, RefreshCw, ShieldOff, Ticket, X } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { Badge, Button, EmptyState, Field, Input, Section, Toggle } from "../components/ui";
import { api, errorMessage } from "../lib/ipc";
import { timeAgo } from "../lib/format";
import type { AuditRow, NameChangeView, PendingEnrollment, PreAuthResult, PropagationView } from "../lib/types";
import { useIdentityStore } from "../stores/identity";
import { useUiStore } from "../stores/ui";
import { type Act, Departments, DeviceLog, EmployeeEditor, ImportKey, LogTable, PolicyEditor } from "./AdminExtras";
import type { DeviceView, EmployeeRecord } from "../lib/types";

type Tab = "pending" | "devices" | "employees" | "departments" | "policy" | "propagation" | "security" | "organization";
const tabs: { id: Tab; label: string }[] = [
  { id: "pending", label: "Pending devices" },
  { id: "devices", label: "Devices" },
  { id: "employees", label: "Employees" },
  { id: "departments", label: "Departments" },
  { id: "policy", label: "Policy" },
  { id: "propagation", label: "Propagation" },
  { id: "security", label: "Security log" },
  { id: "organization", label: "Organization" },
];

export function AdminPage() {
  const { status, pending, directory, load } = useIdentityStore();
  // Live connections: the directory snapshot's "connected" flag is only as fresh as
  // the last time the page loaded it.
  const peers = useIdentityStore((s) => s.peers);
  const isConnected = (deviceId: string) => peers.some((p) => p.info.device_id === deviceId);
  const [tab, setTab] = useState<Tab>("pending");
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  /** Device whose revocation is being confirmed, with the reason typed so far. */
  const [revoking, setRevoking] = useState<{ device: DeviceView; reason: string } | null>(null);
  /** Device whose security log is shown. */
  const [logOf, setLogOf] = useState<DeviceView | null>(null);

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
      <div className="px-6 pt-3 flex gap-1 border-b border-base overflow-x-auto" role="tablist" aria-label="Administration sections">
        {tabs.map((t) => (
          <button
            key={t.id}
            role="tab"
            aria-selected={tab === t.id}
            onClick={() => setTab(t.id)}
            className={clsx(
              "px-3 py-2 text-[13px] font-medium border-b-2 -mb-px transition-colors whitespace-nowrap",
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
                      ) : isConnected(d.device_id) ? (
                        <Badge tone="success">connected</Badge>
                      ) : (
                        <span className="text-faint">{d.last_seen_ms ? `seen ${timeAgo(d.last_seen_ms)}` : "offline"}</span>
                      )}
                    </td>
                    <td className="text-right whitespace-nowrap">
                      {d.device_id !== status.device_id && (
                        <>
                          {isConnected(d.device_id) && (
                            <Button size="sm" variant="ghost" title="Read this device's security log" onClick={() => setLogOf(d)}>
                              Log
                            </Button>
                          )}
                          {d.status === "active" && (
                            <Button
                              size="sm"
                              variant="ghost"
                              title={
                                d.trust === "blocked_local"
                                  ? "Allow this device to connect to this computer again"
                                  : "Refuse this device on this computer only (not published)"
                              }
                              onClick={() =>
                                void act(
                                  () => api.admin.blockDevice(d.device_id, d.trust !== "blocked_local"),
                                  d.trust === "blocked_local" ? "Device allowed on this computer again." : "Device blocked on this computer only.",
                                )
                              }
                            >
                              {d.trust === "blocked_local" ? "Unblock" : "Block here"}
                            </Button>
                          )}
                          {d.status === "active" && (
                            <Button size="sm" variant="danger" onClick={() => setRevoking({ device: d, reason: "device lost" })}>
                              <ShieldOff size={14} /> Revoke
                            </Button>
                          )}
                        </>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Section>
        )}

        {tab === "devices" && revoking && (
          <Section
            title={`Revoke ${revoking.device.device_name} of ${revoking.device.display_name}?`}
            description="The revocation is signed and published. Every device that receives it refuses this device from then on; devices that are offline learn of it when they reconnect. It cannot be undone: the device would have to be enrolled again."
          >
            <div className="flex items-end gap-3">
              <Field label="Reason (recorded in the log and shown in the directory)" className="flex-1">
                <Input autoFocus value={revoking.reason} onChange={(e) => setRevoking({ ...revoking, reason: e.target.value })} />
              </Field>
              <Button variant="ghost" onClick={() => setRevoking(null)}>
                Cancel
              </Button>
              <Button
                variant="danger"
                onClick={() => {
                  const { device, reason } = revoking;
                  setRevoking(null);
                  void act(() => api.admin.revokeDevice(device.device_id, reason), "Device revoked and revocation published.");
                }}
              >
                <ShieldOff size={14} /> Revoke device
              </Button>
            </div>
          </Section>
        )}
        {tab === "devices" && logOf && <DeviceLog device={logOf} onClose={() => setLogOf(null)} />}

        {tab === "employees" && <Employees act={act} />}
        {tab === "departments" && <Departments act={act} />}
        {tab === "policy" && <PolicyEditor act={act} />}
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
              <Toggle
                label="Register new employees automatically"
                description="A person who signs up with their name and designation is registered at once and gets the next employee ID, without anyone confirming it. This works on the registration authority and only while QTONZ CONNECT Admin is running. Requests with a name that is already registered, or from a computer that is already known, still wait here for you. Off: every request waits for you."
                checked={status.auto_register}
                onChange={(v) =>
                  void act(
                    () => api.admin.setAutoRegister(v),
                    v ? "New employees are registered automatically." : "Every request now waits for an administrator.",
                  )
                }
              />
            </Section>
            <ExportKey act={act} />
            <ImportKey act={act} />
            <Section title="Local vs published" description="How to read the administration pages.">
              <ul className="text-sm text-muted list-disc pl-5 space-y-1">
                <li>
                  <b>Published to organization</b>: directory, revocations and policy are signed documents. The Propagation tab shows which devices have acknowledged each version; a disconnected device is never shown as updated.
                </li>
                <li>
                  <b>Local only</b>: the two enrollment switches above, blocking a device on this computer, network settings.
                </li>
              </ul>
            </Section>
          </>
        )}
      </div>
    </div>
  );
}

function PendingCard({ p, act }: { p: PendingEnrollment; act: Act }) {
  const directory = useIdentityStore((s) => s.directory);
  // Module F5: nobody types an ID. The request is either a new employee, who gets
  // the next ID from the registration authority, or a further device of someone
  // who already has one.
  const [existing, setExisting] = useState("");
  const isAuthority = directory?.is_registration_authority ?? false;
  const isNew = existing === "";
  const [dept, setDept] = useState("");
  const [desig, setDesig] = useState(p.requested_designation);
  const [admin, setAdmin] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const r = p.row;
  return (
    <Section
      title={r.requested_name ?? "Unknown"}
      description={`${r.device_name ?? ""} · ${r.platform ?? ""} · from ${r.remote_addr ?? ""} · ${Math.floor(p.seconds_left / 60)} min left`}
    >
      {p.held_reason && (
        <p className="mb-3 text-[12.5px] text-warning" data-testid="held-reason">
          Not registered automatically: {p.held_reason}.
        </p>
      )}
      <div className="flex gap-6 items-center">
        <div className="text-center shrink-0">
          <div className="text-[11.5px] uppercase tracking-wide text-muted">Pairing code</div>
          <div className="text-4xl font-semibold tracking-[0.25em] tabular-nums selectable">{r.sas_code}</div>
        </div>
        <div className="flex-1 grid grid-cols-2 gap-3">
          <Field
            label="This device belongs to"
            className="col-span-2"
            error={
              isNew && !isAuthority
                ? "A new employee can be registered only on the registration authority (see Employees). Approve there, or choose the employee this device belongs to."
                : undefined
            }
          >
            <select
              data-testid="approve-employee"
              value={existing}
              onChange={(e) => setExisting(e.target.value)}
              className="h-9 w-full rounded-xl px-3 text-sm bg-[var(--surface-solid)] border border-[var(--border-strong)]"
            >
              <option value="">A new employee: gets {directory?.next_employee_id ?? "the next ID"}</option>
              {(directory?.employees ?? [])
                .filter((e) => e.status === "active")
                .map((e) => (
                  <option key={e.employee_id} value={e.employee_id}>
                    Another device of {e.display_name} ({e.employee_id})
                  </option>
                ))}
            </select>
          </Field>
          <Field label="Department" hint={isNew ? undefined : "Leave empty to keep theirs."}>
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
          disabled={!confirmed || (isNew && !isAuthority)}
          onClick={() =>
            void act(
              () =>
                api.admin.approve(r.request_id, {
                  employee_id: existing,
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
  const [editing, setEditing] = useState<EmployeeRecord | null>(null);
  return (
    <>
      {editing && <EmployeeEditor key={editing.employee_id} employee={editing} act={act} onClose={() => setEditing(null)} />}
      <Section
        title="Employees"
        description="Deactivating an employee disconnects all of their devices everywhere the directory reaches. The Channels column decides who may create department channels; a channel's members are always the people of its department."
      >
        <table className="w-full text-[13px]">
          <thead className="text-[12px] text-muted text-left">
            <tr className="[&>th]:py-1.5 [&>th]:font-medium">
              <th>ID</th>
              <th>Name</th>
              <th>Department</th>
              <th>Designation</th>
              <th>Status</th>
              <th title="May create department channels">Channels</th>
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
                <td>
                  {(() => {
                    const allowed = directory.channel_grants.some((g) => g.employee_id === e.employee_id && g.revoked_ms == null);
                    return (
                      <label
                        className="inline-flex items-center gap-1.5 text-[12px] text-muted"
                        title="Whether this employee may create department channels. Taking it away does not remove channels they already created."
                      >
                        <input
                          type="checkbox"
                          data-channel-creator={e.employee_id}
                          checked={allowed}
                          disabled={!allowed && e.status !== "active"}
                          onChange={() => void act(() => api.admin.setChannelCreator(e.employee_id, !allowed))}
                        />
                        {allowed ? "May create" : "No"}
                      </label>
                    );
                  })()}
                </td>
                <td className="text-right whitespace-nowrap">
                  <Button size="sm" variant="ghost" onClick={() => setEditing(e)}>
                    Edit
                  </Button>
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
      <Registrations act={act} />
      <NameChanges />
      <Section
        title="Pre-authorize an employee"
        description="Creates a single-use token (valid 7 days). A device that joins with it is approved automatically by any administrator device that is online, without the pairing-code step. For a new employee the ID is allocated when the token is created."
      >
        <div className="grid grid-cols-4 gap-3">
          <Field label="For">
            <select
              value={f.employee_id}
              onChange={(e) => {
                const known = directory?.employees.find((x) => x.employee_id === e.target.value);
                setF(
                  known
                    ? { employee_id: known.employee_id, display_name: known.display_name, department_id: known.department_id, designation: known.designation }
                    : { ...f, employee_id: "" },
                );
              }}
              className="h-9 w-full rounded-xl px-3 text-sm bg-[var(--surface-solid)] border border-[var(--border-strong)]"
            >
              <option value="">New employee ({directory?.next_employee_id ?? "next ID"})</option>
              {(directory?.employees ?? [])
                .filter((e) => e.status === "active")
                .map((e) => (
                  <option key={e.employee_id} value={e.employee_id}>
                    {e.employee_id} · {e.display_name}
                  </option>
                ))}
            </select>
          </Field>
          <Field label="Name">
            <Input
              value={f.display_name}
              readOnly={f.employee_id !== ""}
              onChange={(e) => setF({ ...f, display_name: e.target.value })}
            />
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

/** Module F5: who allocates employee IDs, and every ID allocated so far. */
function Registrations({ act }: { act: Act }) {
  const directory = useIdentityStore((s) => s.directory);
  const [confirm, setConfirm] = useState(false);
  if (!directory) return null;
  const authority = directory.devices.find((d) => d.device_id === directory.registration_authority);
  const deviceLabel = (id: string) => {
    const d = directory.devices.find((x) => x.device_id === id);
    return d ? `${d.device_name} (${d.display_name})` : `${id.slice(0, 12)}…`;
  };
  return (
    <Section
      title="Employee IDs"
      description="IDs are allocated automatically, in order, by one administrator computer: the registration authority. A number is never given twice, also not after an employee has left. Employees do not see IDs; they appear only in Administration."
    >
      <dl className="grid grid-cols-[190px_1fr] gap-y-2 text-[13px]" data-testid="registration-authority">
        <dt className="text-muted">Registration authority</dt>
        <dd>
          {directory.is_registration_authority ? (
            <Badge tone="success">This computer</Badge>
          ) : directory.registration_authority ? (
            <span>
              {authority ? `${authority.device_name} (${authority.display_name})` : "A computer this one has no record of"}{" "}
              <Badge tone={authority?.connected ? "success" : "warning"}>{authority?.connected ? "connected" : "not connected"}</Badge>
            </span>
          ) : (
            <Badge tone="danger">None</Badge>
          )}
        </dd>
        <dt className="text-muted">Next ID</dt>
        <dd className="font-mono">{directory.next_employee_id}</dd>
        <dt className="text-muted">Allocated so far</dt>
        <dd>{directory.registrations.length}</dd>
      </dl>
      {!directory.is_registration_authority && (
        <div className="mt-3 rounded-xl border border-warning/30 bg-warning/10 px-4 py-3 text-[12.5px]">
          <p>
            New employees can be registered only on the registration authority. While it is not reachable, a new
            employee&apos;s request waits; no ID is produced anywhere else. This computer can still approve a further
            device of an existing employee.
          </p>
          {confirm ? (
            <div className="mt-2 flex items-center gap-2">
              <span className="flex-1">
                Do this only if the other computer is gone for good. If both keep registering, the same ID could be given
                twice; every computer would then refuse the second one.
              </span>
              <Button size="sm" variant="ghost" onClick={() => setConfirm(false)}>
                Cancel
              </Button>
              <Button
                size="sm"
                variant="primary"
                onClick={() => {
                  setConfirm(false);
                  void act(() => api.admin.takeRegistrationAuthority(), "This computer is now the registration authority.");
                }}
              >
                Yes, move it here
              </Button>
            </div>
          ) : (
            <Button size="sm" className="mt-2" onClick={() => setConfirm(true)}>
              Make this computer the registration authority
            </Button>
          )}
        </div>
      )}
      <table className="w-full text-[12.5px] mt-4">
        <thead className="text-[12px] text-muted text-left">
          <tr className="[&>th]:py-1.5 [&>th]:font-medium">
            <th>ID</th>
            <th>Employee</th>
            <th>Registered</th>
            <th>By</th>
            <th>Registration</th>
          </tr>
        </thead>
        <tbody>
          {directory.registrations.map((r) => {
            const e = directory.employees.find((x) => x.employee_id === r.employee_id);
            return (
              <tr key={r.employee_id} className="[&>td]:py-1 border-t border-base" data-registration={r.employee_id}>
                <td className="font-mono">{r.employee_id}</td>
                <td>{e ? e.display_name : <span className="text-faint">not in the directory</span>}</td>
                <td className="text-muted">{new Date(r.registered_ms).toLocaleString()}</td>
                <td className="text-muted">{deviceLabel(r.registered_by)}</td>
                <td className="font-mono text-faint" title={r.registration_id}>
                  {r.registration_id.slice(0, 8)}…
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </Section>
  );
}

/** Module F7: the display names employees changed themselves. */
function NameChanges() {
  const version = useIdentityStore((s) => s.status?.versions.directory ?? 0);
  const directory = useIdentityStore((s) => s.directory);
  const refreshTick = useUiStore((s) => s.refreshTick);
  const [rows, setRows] = useState<NameChangeView[]>([]);
  useEffect(() => {
    api.admin.nameChanges(100).then(setRows, () => {});
  }, [version, directory, refreshTick]);
  return (
    <Section
      title="Name changes"
      description="Employees can change their own display name. Each change is listed here with the computer it was made on. To set a name yourself, use Edit in the table above: your choice then stands."
    >
      {rows.length === 0 ? (
        <p className="text-sm text-muted">No employee has changed their name.</p>
      ) : (
        <table className="w-full text-[12.5px]" data-testid="name-changes">
          <thead className="text-[12px] text-muted text-left">
            <tr className="[&>th]:py-1.5 [&>th]:font-medium">
              <th>When</th>
              <th>ID</th>
              <th>From</th>
              <th>To</th>
              <th>Computer</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={`${r.employee_id}-${r.revision}-${r.device_id}`} className="[&>td]:py-1 border-t border-base">
                <td className="text-muted whitespace-nowrap" title={`received ${new Date(r.received_ms).toLocaleString()}`}>
                  {new Date(r.changed_ms).toLocaleString()}
                </td>
                <td className="font-mono">{r.employee_id}</td>
                <td>{r.old_name}</td>
                <td className="font-medium">{r.new_name}</td>
                <td className="text-muted" title={r.device_id}>
                  {r.device_name || `${r.device_id.slice(0, 12)}…`}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Section>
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
  // Read again on "Refresh" of the right-click menu.
  const refreshTick = useUiStore((s) => s.refreshTick);
  useEffect(() => {
    api.admin.audit(null, 300).then(setRows, () => {});
  }, [refreshTick]);
  return (
    <Section
      title="Security & administration log"
      description="Recorded on this device. To read another device's log, use Log next to it on the Devices tab while it is connected."
    >
      {rows.length === 0 ? (
        <p className="text-sm text-muted">Nothing recorded yet.</p>
      ) : (
        <LogTable rows={rows} />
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
