import { useState } from "react";
import { create } from "zustand";
import { Building2, KeyRound, ShieldCheck, UserPlus } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { useIdentityStore } from "../../stores/identity";
import { Button, Field, Input, Section } from "../ui";
import { APP_TITLE, IS_ADMIN_APP } from "../../lib/flavor";

type Mode = "choose" | "create" | "join";

/**
 * The key file written when an organization was created on this computer, until the
 * administrator has said that it is stored safely.
 *
 * Kept outside the component: creating the organization enrolls this device, the
 * first-run screen is replaced by the messages at that moment, and a notice held in
 * the component's own state was gone before anybody could read it.
 */
export const useOrgCreated = create<{ path: string | null; set: (path: string | null) => void }>((set) => ({
  path: null,
  set: (path) => set({ path }),
}));

/**
 * First run. In the Admin application: create an organization (first administrator)
 * or join one. In the employee application: join, nothing else. An organization
 * is created on the administrator's computer, with the Admin application.
 */
export function Onboarding() {
  const status = useIdentityStore((s) => s.status);
  const load = useIdentityStore((s) => s.load);
  const [mode, setMode] = useState<Mode>(IS_ADMIN_APP ? "choose" : "join");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const exportPath = useOrgCreated((s) => s.path);
  const setExportPath = useOrgCreated((s) => s.set);

  const [org, setOrg] = useState({
    org_name: "",
    display_name: "",
    department_id: "IT",
    department_name: "IT",
    designation: "Administrator",
    export_passphrase: "",
  });
  const [join, setJoin] = useState({ display_name: "", admin_host: "", admin_port: "", token: "" });

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setErr(null);
    try {
      await f();
      await load();
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (IS_ADMIN_APP && exportPath) {
    return (
      <Wrap>
        <Section title="Organization created" description="This device is now the first administrator.">
          <p className="text-sm flex gap-2">
            <KeyRound size={16} className="shrink-0 mt-0.5 text-warning" />
            <span>
              The organization signing key was exported to
              <code className="selectable block my-2 text-[12.5px] break-all">{exportPath}</code>
              Copy that file to offline storage now. Without it and its passphrase, no new device can ever be enrolled
              if this computer is lost.
            </span>
          </p>
          <div className="mt-4 flex justify-end">
            <Button variant="primary" onClick={() => setExportPath(null)}>
              I have stored it safely
            </Button>
          </div>
        </Section>
      </Wrap>
    );
  }

  if (status?.state === "pending") {
    return (
      <Wrap>
        <Section title="Waiting for an administrator" description={status.pending_message ?? "Contacting an administrator device…"}>
          {status.pending_sas ? (
            <div className="text-center py-4">
              <div className="text-[12px] uppercase tracking-wide text-muted">Pairing code</div>
              <div className="text-5xl font-semibold tracking-[0.3em] my-3 selectable tabular-nums">
                {status.pending_sas.code}
              </div>
              <p className="text-sm text-muted">
                Read this code to the administrator. They must see the same code on their screen before approving.
              </p>
              <p className="text-[12px] text-faint mt-2 font-mono">
                administrator device {status.pending_sas.admin_fingerprint} at {status.pending_sas.admin_addr}
              </p>
            </div>
          ) : (
            <p className="text-sm text-muted">No pairing code yet.</p>
          )}
          <div className="flex justify-end">
            <Button onClick={() => void run(() => api.identity.enrollCancel())} disabled={busy}>
              Cancel
            </Button>
          </div>
        </Section>
      </Wrap>
    );
  }

  return (
    <Wrap>
      {err && <div className="rounded-xl border border-danger/30 bg-danger/10 text-danger text-sm px-4 py-3">{err}</div>}
      {status?.pending_message && mode === "choose" && (
        <div className="rounded-xl border border-warning/30 bg-warning/10 text-warning text-sm px-4 py-3">
          {status.pending_message}
        </div>
      )}

      {IS_ADMIN_APP && mode === "choose" && (
        <div className="grid grid-cols-2 gap-4">
          <Choice
            icon={<UserPlus size={28} />}
            title="Join your organization"
            text="Your company already uses QTONZ CONNECT. An administrator approves this device with a pairing code."
            onClick={() => setMode("join")}
          />
          <Choice
            icon={<Building2 size={28} />}
            title="Create an organization"
            text="You are setting up QTONZ CONNECT for the first time. This device becomes the first administrator."
            onClick={() => setMode("create")}
          />
        </div>
      )}

      {mode === "join" && (
        <Section title="Join your organization" description="No password is shared: an administrator verifies a 6-digit code shown on both screens.">
          <div className="grid grid-cols-2 gap-3">
            <Field
              label="Your name"
              hint="Your employee ID is assigned by the administrator's computer; you do not enter one."
              className="col-span-2"
            >
              <Input value={join.display_name} onChange={(e) => setJoin({ ...join, display_name: e.target.value })} />
            </Field>
            <Field label="Administrator address (optional)" hint="Leave blank to try devices found on the network.">
              <Input value={join.admin_host} placeholder="192.168.10.5" onChange={(e) => setJoin({ ...join, admin_host: e.target.value })} />
            </Field>
            <Field label="Port (optional)">
              <Input value={join.admin_port} placeholder="37021" onChange={(e) => setJoin({ ...join, admin_port: e.target.value })} />
            </Field>
            <Field label="Enrollment token (optional)" hint="If IT gave you one, approval is automatic." className="col-span-2">
              <Input value={join.token} placeholder="K7PQ-M2XN-4RTV" onChange={(e) => setJoin({ ...join, token: e.target.value })} />
            </Field>
          </div>
          <Actions
            busy={busy}
            onBack={IS_ADMIN_APP ? () => setMode("choose") : null}
            label="Request to join"
            onGo={() =>
              run(() =>
                api.identity.enrollStart({
                  display_name: join.display_name,
                  admin_host: join.admin_host.trim() || null,
                  admin_port: join.admin_port.trim() ? Number(join.admin_port) : null,
                  token: join.token.trim() || null,
                }),
              )
            }
          />
        </Section>
      )}

      {IS_ADMIN_APP && mode === "create" && (
        <Section title="Create an organization" description="Generates the organization signing key on this device and exports an encrypted copy.">
          <div className="grid grid-cols-2 gap-3">
            <Field label="Organization name" className="col-span-2">
              <Input value={org.org_name} placeholder="Qtonz Infosoft Pvt Ltd" onChange={(e) => setOrg({ ...org, org_name: e.target.value })} />
            </Field>
            <Field label="Your name" hint="You become the first employee; IDs are assigned automatically." className="col-span-2">
              <Input value={org.display_name} onChange={(e) => setOrg({ ...org, display_name: e.target.value })} />
            </Field>
            <Field label="Department">
              <Input value={org.department_id} onChange={(e) => setOrg({ ...org, department_id: e.target.value, department_name: e.target.value })} />
            </Field>
            <Field label="Designation">
              <Input value={org.designation} onChange={(e) => setOrg({ ...org, designation: e.target.value })} />
            </Field>
            <Field label="Key export passphrase" hint="At least 8 characters. Needed to restore or add an administrator device." className="col-span-2">
              <Input type="password" value={org.export_passphrase} onChange={(e) => setOrg({ ...org, export_passphrase: e.target.value })} />
            </Field>
          </div>
          <Actions
            busy={busy}
            onBack={() => setMode("choose")}
            label="Create organization"
            onGo={() =>
              run(async () => {
                const r = await api.identity.createOrg(org);
                setExportPath(r.export_path);
              })
            }
          />
        </Section>
      )}

      <p className="text-[12px] text-faint flex items-center gap-2">
        <ShieldCheck size={14} /> This device: <span className="font-mono selectable">{status?.fingerprint}</span>
        {status?.key_protection === "local_file" && (
          <span className="text-warning">· key stored in a local file (no OS keychain available)</span>
        )}
      </p>
    </Wrap>
  );
}

function Wrap({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex-1 overflow-y-auto">
      <div className="max-w-3xl mx-auto p-8 flex flex-col gap-4">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight">Welcome to {APP_TITLE}</h1>
          <p className="text-sm text-muted mt-1">
            Messaging works between devices that an administrator has authorized. Set this device up to continue.
          </p>
        </div>
        {children}
      </div>
    </div>
  );
}

function Choice({ icon, title, text, onClick }: { icon: React.ReactNode; title: string; text: string; onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      className="glass-2 rounded-[var(--radius-tile)] p-5 text-left transition-transform hover:-translate-y-0.5 hover:border-brand-400"
    >
      <div className="text-brand-400 mb-3">{icon}</div>
      <div className="font-semibold">{title}</div>
      <p className="text-[13px] text-muted mt-1">{text}</p>
    </button>
  );
}

function Actions({ busy, onBack, onGo, label }: { busy: boolean; onBack: (() => void) | null; onGo: () => void; label: string }) {
  return (
    <div className="flex justify-end gap-2 mt-4">
      {onBack && (
        <Button variant="ghost" onClick={onBack} disabled={busy}>
          Back
        </Button>
      )}
      <Button variant="primary" onClick={onGo} disabled={busy}>
        {busy ? "Working…" : label}
      </Button>
    </div>
  );
}
