import { useEffect, useState } from "react";
import { Building2, FileDown, KeyRound, Pencil, Plus, Save, ScrollText, Trash2, X } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { Badge, Button, Field, Input, Section, Toggle } from "../components/ui";
import { api, errorMessage } from "../lib/ipc";
import { formatClock } from "../lib/format";
import type { AuditRow, DeviceView, EmployeeRecord, PolicyBundle } from "../lib/types";
import { useLockStore } from "../stores/lock";
import { useIdentityStore } from "../stores/identity";

export type Act = (f: () => Promise<unknown>, done?: string) => Promise<void>;

/* -------------------------------------------------------------- departments */

export function Departments({ act }: { act: Act }) {
  const directory = useIdentityStore((s) => s.directory);
  const [form, setForm] = useState({ department_id: "", name: "", description: "" });
  const [editing, setEditing] = useState<string | null>(null);
  const count = (id: string) => directory?.employees.filter((e) => e.department_id === id).length ?? 0;
  const reset = () => {
    setForm({ department_id: "", name: "", description: "" });
    setEditing(null);
  };
  return (
    <>
      <Section
        title="Departments"
        description="Part of the signed directory. A department can be removed once nobody belongs to it."
      >
        {!directory?.departments.length ? (
          <p className="text-sm text-muted">No departments yet.</p>
        ) : (
          <table className="w-full text-[13px]">
            <thead className="text-[12px] text-muted text-left">
              <tr className="[&>th]:py-1.5 [&>th]:font-medium">
                <th>ID</th>
                <th>Name</th>
                <th>Description</th>
                <th>Employees</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {directory.departments.map((d) => {
                const n = count(d.department_id);
                return (
                  <tr key={d.department_id} className="[&>td]:py-1.5 border-t border-base">
                    <td className="font-mono text-[12px]">{d.department_id}</td>
                    <td>{d.name}</td>
                    <td className="text-muted">{d.description}</td>
                    <td>{n}</td>
                    <td className="text-right whitespace-nowrap">
                      <Button
                        size="sm"
                        variant="ghost"
                        aria-label={`Edit ${d.name}`}
                        onClick={() => {
                          setForm({ ...d });
                          setEditing(d.department_id);
                        }}
                      >
                        <Pencil size={14} /> Edit
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={n > 0}
                        title={n > 0 ? "Move its employees to another department first" : undefined}
                        onClick={() => void act(() => api.admin.removeDepartment(d.department_id), "Department removed; directory published.")}
                      >
                        <Trash2 size={14} /> Remove
                      </Button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </Section>
      <Section title={editing ? `Edit department ${editing}` : "Add a department"}>
        <div className="grid grid-cols-[160px_1fr_2fr] gap-3">
          <Field label="ID" hint="Short code, e.g. DEV">
            <Input
              value={form.department_id}
              disabled={!!editing}
              onChange={(e) => setForm({ ...form, department_id: e.target.value.toUpperCase() })}
            />
          </Field>
          <Field label="Name">
            <Input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
          </Field>
          <Field label="Description">
            <Input value={form.description} onChange={(e) => setForm({ ...form, description: e.target.value })} />
          </Field>
        </div>
        <div className="flex justify-end gap-2 mt-3">
          {editing && (
            <Button variant="ghost" onClick={reset}>
              Cancel
            </Button>
          )}
          <Button
            variant="primary"
            disabled={!form.department_id.trim() || !form.name.trim()}
            onClick={() =>
              void act(async () => {
                await api.admin.upsertDepartment({
                  department_id: form.department_id.trim(),
                  name: form.name.trim(),
                  description: form.description.trim(),
                });
                reset();
              }, "Department saved; directory published.")
            }
          >
            {editing ? <Save size={14} /> : <Plus size={14} />} {editing ? "Save" : "Add"}
          </Button>
        </div>
      </Section>
    </>
  );
}

/* ------------------------------------------------------------ employee edit */

/** Change an employee's name, department, designation or e-mail in the directory. */
export function EmployeeEditor({ employee, act, onClose }: { employee: EmployeeRecord; act: Act; onClose: () => void }) {
  const departments = useIdentityStore((s) => s.directory?.departments) ?? [];
  const [f, setF] = useState(employee);
  return (
    <Section title={`Edit ${employee.employee_id}`} description="Published in the directory; every device shows the new details once it has received it.">
      <div className="grid grid-cols-4 gap-3">
        <Field label="Name">
          <Input value={f.display_name} onChange={(e) => setF({ ...f, display_name: e.target.value })} />
        </Field>
        <Field label="Department">
          <select
            value={f.department_id}
            onChange={(e) => setF({ ...f, department_id: e.target.value })}
            className="h-9 w-full rounded-xl px-3 text-sm bg-[var(--surface-solid)] border border-[var(--border-strong)]"
          >
            {!departments.some((d) => d.department_id === f.department_id) && (
              <option value={f.department_id}>{f.department_id || "(none)"}</option>
            )}
            {departments.map((d) => (
              <option key={d.department_id} value={d.department_id}>
                {d.name} ({d.department_id})
              </option>
            ))}
          </select>
        </Field>
        <Field label="Designation">
          <Input value={f.designation} onChange={(e) => setF({ ...f, designation: e.target.value })} />
        </Field>
        <Field label="E-mail">
          <Input value={f.email} onChange={(e) => setF({ ...f, email: e.target.value })} />
        </Field>
      </div>
      <div className="flex justify-end gap-2 mt-3">
        <Button variant="ghost" onClick={onClose}>
          Cancel
        </Button>
        <Button
          variant="primary"
          disabled={!f.display_name.trim()}
          onClick={() =>
            void act(async () => {
              await api.admin.upsertEmployee({ ...f, display_name: f.display_name.trim() });
              onClose();
            }, "Employee saved; directory published.")
          }
        >
          <Save size={14} /> Save
        </Button>
      </div>
    </Section>
  );
}

/* ------------------------------------------------------------------- policy */

const lines = (s: string) =>
  s
    .split(/[\n,]/)
    .map((x) => x.trim())
    .filter(Boolean);

export function PolicyEditor({ act }: { act: Act }) {
  const version = useIdentityStore((s) => s.status?.versions.policy ?? 0);
  const [p, setP] = useState<PolicyBundle | null>(null);
  const [networks, setNetworks] = useState("");
  const [seeds, setSeeds] = useState("");
  const passwordSet = useLockStore((s) => s.status?.password_set ?? false);
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const pwProblem =
    pw.length === 0
      ? undefined
      : pw.length < 10
        ? "At least 10 characters."
        : pw.length > 128
          ? "At most 128 characters."
          : pw.trim() !== pw
            ? "Must not begin or end with a space."
            : undefined;

  useEffect(() => {
    api.admin.policy().then(
      (b) => {
        setP(b);
        setNetworks(b.broadcast_targets.join("\n"));
        setSeeds(b.seed_peers.join("\n"));
      },
      () => {},
    );
  }, [version]);

  if (!p) return <p className="text-sm text-muted">Loading…</p>;
  const badNetworks = lines(networks).filter((n) => !/^\d{1,3}(\.\d{1,3}){3}\/\d{1,2}$/.test(n));

  return (
    <>
      <Section
        title="Network policy"
        description="Added to what each device has configured itself; a device's own settings are never changed. Takes effect on a device as soon as it receives the policy."
      >
        <div className="grid grid-cols-2 gap-4">
          <Field
            label="Networks every device announces to"
            hint="One per line, as CIDR: 192.168.20.0/24. Use this for VLANs whose router forwards directed broadcasts."
            error={badNetworks.length ? `Not a network: ${badNetworks.join(", ")}` : undefined}
          >
            <textarea
              rows={5}
              value={networks}
              onChange={(e) => setNetworks(e.target.value)}
              spellCheck={false}
              className="w-full rounded-xl px-3 py-2 text-sm font-mono bg-[var(--surface-solid)] border border-[var(--border-strong)] resize-none"
            />
          </Field>
          <Field
            label="Peers every device probes"
            hint="One per line: an address or host name, optionally with the messaging port (10.0.5.20 or pc-reception:37021). A few always-on PCs in other VLANs are enough."
          >
            <textarea
              rows={5}
              value={seeds}
              onChange={(e) => setSeeds(e.target.value)}
              spellCheck={false}
              className="w-full rounded-xl px-3 py-2 text-sm font-mono bg-[var(--surface-solid)] border border-[var(--border-strong)] resize-none"
            />
          </Field>
        </div>
        <p className="mt-3 text-[12px] text-faint">
          Ports are set on each device (Network Settings) and are not changed by policy: a port change that reached only some
          devices would cut them off from the rest.
        </p>
      </Section>

      <Section title="Application policy">
        <div className="grid grid-cols-2 gap-4">
          <Field label="Download images automatically up to (MB)" hint="0 = never. Other files are always downloaded on request; programs never automatically.">
            <Input
              type="number"
              min={0}
              value={p.auto_download_mb}
              onChange={(e) => setP({ ...p, auto_download_mb: Math.max(0, Number(e.target.value) || 0) })}
            />
          </Field>
          <Field label="Messages can be edited for (minutes)" hint="0 = no limit. Checked on the device that edits.">
            <Input
              type="number"
              min={0}
              value={p.message_edit_window_min}
              onChange={(e) => setP({ ...p, message_edit_window_min: Math.max(0, Number(e.target.value) || 0) })}
            />
          </Field>
        </div>
        <Toggle
          label="New groups show earlier messages to people who join"
          description="The default when a group is created; each group's administrators can change it for their group."
          checked={p.share_history_on_join}
          onChange={(v) => setP({ ...p, share_history_on_join: v })}
        />
        <p className="text-[12px] text-faint">Files have no size limit and transfers are not throttled.</p>
      </Section>

      <Section
        title="Network settings lock"
        description="Network Settings and Network Devices open on any computer of the organization only with the administrator password, and close again after the time set here without activity."
      >
        <div className="grid grid-cols-2 gap-4">
          <Field
            label="Lock after (minutes without activity)"
            hint="1 to 60. Published with the policy below."
          >
            <Input
              type="number"
              min={1}
              max={60}
              value={p.settings_lock_minutes}
              onChange={(e) =>
                setP({ ...p, settings_lock_minutes: Math.min(60, Math.max(1, Number(e.target.value) || 1)) })
              }
            />
          </Field>
          <Field label="Administrator password">
            <div className="h-9 flex items-center text-sm" data-testid="settings-password-state">
              {passwordSet ? (
                <Badge tone="success">Set</Badge>
              ) : (
                <Badge tone="warning">Not set: the screens stay closed on every enrolled computer</Badge>
              )}
            </div>
          </Field>
          <Field label={passwordSet ? "New password" : "Password"} hint="At least 10 characters." error={pwProblem}>
            <Input
              type="password"
              autoComplete="new-password"
              value={pw}
              invalid={!!pwProblem}
              onChange={(e) => setPw(e.target.value)}
            />
          </Field>
          <Field label="Repeat it" error={pw2 && pw !== pw2 ? "The two entries differ." : undefined}>
            <Input
              type="password"
              autoComplete="new-password"
              value={pw2}
              invalid={!!pw2 && pw !== pw2}
              onChange={(e) => setPw2(e.target.value)}
            />
          </Field>
        </div>
        <div className="mt-3 flex items-center justify-between gap-4">
          <p className="text-[12px] text-faint">
            Only a hash of the password (Argon2id) is published, inside the signed policy; the password itself is not
            stored anywhere. Keep it in your password manager: it cannot be read back. Replacing it ends open sessions.
          </p>
          <Button
            disabled={pw.length < 10 || pw !== pw2 || !!pwProblem}
            onClick={() =>
              void act(async () => {
                await api.admin.setSettingsPassword(pw);
                setPw("");
                setPw2("");
                await useLockStore.getState().load();
              }, "Administrator password set. Connected computers have it now; the others receive it when they next connect.")
            }
          >
            <KeyRound size={14} /> {passwordSet ? "Replace password" : "Set password"}
          </Button>
        </div>
      </Section>

      <div className="flex items-center justify-between">
        <span className="text-[12.5px] text-muted">
          Current policy: v{version}. Publishing signs a new version; the Propagation tab shows which devices have it.
        </span>
        <Button
          variant="primary"
          disabled={badNetworks.length > 0}
          onClick={() =>
            void act(
              () => api.admin.publishPolicy({ ...p, broadcast_targets: lines(networks), seed_peers: lines(seeds) }),
              "Policy published. Connected devices have it now; the others receive it when they next connect to anyone who has it.",
            )
          }
        >
          <Save size={14} /> Publish policy
        </Button>
      </div>
    </>
  );
}

/* --------------------------------------------------------------- key import */

export function ImportKey({ act }: { act: Act }) {
  const isAdmin = useIdentityStore((s) => s.status?.is_admin ?? false);
  const [path, setPath] = useState("");
  const [pass, setPass] = useState("");
  return (
    <Section
      title="Import the organization signing key"
      description={
        isAdmin
          ? "This device already holds the key. Importing a newer export replaces it (for example after the key was used on another administrator device)."
          : "Makes this enrolled device an administrator device. Use the file exported on an existing administrator device and its passphrase."
      }
    >
      <div className="grid grid-cols-[1fr_auto] gap-3 items-end">
        <Field label="Key file (.qtk)">
          <Input value={path} placeholder="Choose the exported key file" onChange={(e) => setPath(e.target.value)} />
        </Field>
        <Button
          onClick={() =>
            void open({ multiple: false, title: "Organization key file", filters: [{ name: "Organization key", extensions: ["qtk"] }] }).then(
              (p) => {
                if (typeof p === "string") setPath(p);
              },
              () => {},
            )
          }
        >
          Browse…
        </Button>
        <Field label="Passphrase">
          <Input type="password" value={pass} onChange={(e) => setPass(e.target.value)} />
        </Field>
        <Button
          variant="primary"
          disabled={!path.trim() || pass.length < 8}
          onClick={() =>
            void act(async () => {
              await api.admin.importOrgKey({
                path: path.trim(),
                passphrase: pass,
                employee_id: null,
                display_name: null,
                department_id: null,
                designation: null,
              });
              setPass("");
            }, "Key imported. This device can now approve devices and publish the directory and policy.")
          }
        >
          <KeyRound size={14} /> Import
        </Button>
      </div>
    </Section>
  );
}

/* ---------------------------------------------------------- remote log view */

/** The security log of another device, read over its connection to this one. */
export function DeviceLog({ device, onClose }: { device: DeviceView; onClose: () => void }) {
  const [rows, setRows] = useState<AuditRow[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    setRows(null);
    setErr(null);
    api.admin.pullAudit(device.device_id, 300).then(setRows, (e) => setErr(errorMessage(e)));
  }, [device.device_id]);
  return (
    <Section
      title={`Security log of ${device.device_name} (${device.display_name})`}
      description="Read from that device just now. The device has recorded that you read it."
      actions={
        <Button size="sm" variant="ghost" onClick={onClose}>
          <X size={14} /> Close
        </Button>
      }
    >
      {err ? (
        <p className="text-sm text-danger">{err}</p>
      ) : !rows ? (
        <p className="text-sm text-muted">Asking the device…</p>
      ) : rows.length === 0 ? (
        <p className="text-sm text-muted">Nothing recorded on that device.</p>
      ) : (
        <LogTable rows={rows} />
      )}
    </Section>
  );
}

export function LogTable({ rows }: { rows: AuditRow[] }) {
  return (
    <table className="w-full text-[12.5px]">
      <tbody>
        {rows.map((r) => (
          <tr key={r.id} className="[&>td]:py-1 [&>td]:pr-3 border-t border-base">
            <td className="whitespace-nowrap text-muted" title={new Date(r.ts_ms).toLocaleString()}>
              {formatClock(r.ts_ms)}
            </td>
            <td>
              <Badge tone={r.severity === "warn" ? "warning" : r.severity === "critical" ? "danger" : "neutral"}>{r.category}</Badge>
            </td>
            <td className="font-medium">{r.action}</td>
            <td className="text-muted">{r.actor_employee ?? ""}</td>
            <td className="text-muted truncate max-w-[420px] selectable" title={`${r.subject ?? ""} ${r.detail ?? ""}`}>
              {r.subject} {r.detail}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/* ------------------------------------------------------- diagnostics report */

export function DiagnosticsReport() {
  const [path, setPath] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <Section
      title="Diagnostics report"
      description="One file with this device's network state, discovery counters, connections, failed connection attempts, port self-test, synchronization and storage figures, policy and security log. It contains no message text, no file contents and no keys."
      actions={
        <Button
          size="sm"
          disabled={busy}
          onClick={() => {
            setBusy(true);
            setErr(null);
            api.admin
              .diagnosticsExport()
              .then(setPath, (e) => setErr(errorMessage(e)))
              .finally(() => setBusy(false));
          }}
        >
          <FileDown size={14} /> {busy ? "Collecting…" : "Create report"}
        </Button>
      }
    >
      {err && <p className="text-sm text-danger">{err}</p>}
      {path ? (
        <p className="text-[12.5px] selectable font-mono break-all">
          <ScrollText size={13} className="inline mr-1.5 -mt-0.5" />
          {path}
        </p>
      ) : (
        <p className="text-sm text-muted">
          <Building2 size={13} className="inline mr-1.5 -mt-0.5" />
          Send the file to your IT administrator when asked.
        </p>
      )}
    </Section>
  );
}
