import { useEffect, useState } from "react";
import { Check, Moon, MonitorCog, Pencil, Save, Sun, X } from "lucide-react";
import { clsx } from "clsx";
import { PageHeader } from "../components/layout/PageHeader";
import { Badge, Button, Input, Section, Toggle } from "../components/ui";
import { Avatar } from "../components/chat/Avatar";
import { useNetworkStore } from "../stores/network";
import { isOpen, useLockStore } from "../stores/lock";
import { APP_TITLE, IS_ADMIN_APP } from "../lib/flavor";
import { useUiStore } from "../stores/ui";
import { useIdentityStore } from "../stores/identity";
import { api, errorMessage } from "../lib/ipc";
import { NAME_MAX, cleanDisplayName, displayNameProblem } from "../lib/displayName";
import { formatUptime } from "../lib/format";
import type { DeviceIdentityInfo, InstallationInfo, Theme } from "../lib/types";

const themes: { value: Theme; label: string; icon: React.ReactNode }[] = [
  { value: "system", label: "System", icon: <MonitorCog size={16} /> },
  { value: "light", label: "Light", icon: <Sun size={16} /> },
  { value: "dark", label: "Dark", icon: <Moon size={16} /> },
];

/** Shown only in builds that can update themselves from an internal server. */
function UpdateSection() {
  const [supported, setSupported] = useState(false);
  const [available, setAvailable] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const check = async (quiet: boolean) => {
    setBusy(true);
    try {
      const u = await api.update.check();
      setSupported(u.supported);
      setAvailable(u.available);
      if (!quiet) setStatus(u.available ? null : "This is the newest version.");
    } catch (e) {
      // A build with updates but no reachable server still shows the section.
      setSupported(true);
      if (!quiet) setStatus(String(e));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void check(true);
  }, []);

  if (!supported) return null;
  return (
    <Section
      title="Updates"
      description="Updates come from your organization's own server and are installed only if their signature is valid."
    >
      <div className="flex items-center gap-3 text-sm">
        <Button onClick={() => void check(false)} disabled={busy}>
          {busy ? "Checking…" : "Check for updates"}
        </Button>
        {available && (
          <Button
            variant="primary"
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              setStatus("Downloading and installing…");
              try {
                await api.update.install();
              } catch (e) {
                setStatus(String(e));
                setBusy(false);
              }
            }}
          >
            Install {available} and restart
          </Button>
        )}
        {status && <span className="text-muted">{status}</span>}
      </div>
    </Section>
  );
}

/** A date and time, or "Not available" when the system does not record it. */
function when(ms: number | null | undefined): string {
  return ms == null ? "Not available" : new Date(ms).toLocaleString();
}

function Row({ label, children, mono }: { label: string; children: React.ReactNode; mono?: boolean }) {
  return (
    <>
      <dt className="text-muted">{label}</dt>
      <dd className={clsx("min-w-0 break-words", mono && "font-mono text-[12.5px] break-all")}>{children}</dd>
    </>
  );
}

/**
 * A. Personal information. Only the display name can be changed here (module F7);
 * department, designation and role come from the administrator.
 */
function PersonalInformation() {
  const identity = useIdentityStore((s) => s.status);
  const directory = useIdentityStore((s) => s.directory);
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);

  if (identity?.state !== "enrolled") {
    return (
      <Section title="Personal information">
        <p className="text-sm text-muted">
          {identity?.state === "pending"
            ? "Waiting for an administrator to approve this computer."
            : "This computer is not enrolled in an organization yet."}
        </p>
      </Section>
    );
  }

  const current = identity.display_name ?? "";
  const me = identity.employee_id;
  const taken = (directory?.employees ?? [])
    .filter((e) => e.status === "active" && e.employee_id !== me)
    .map((e) => e.display_name);
  const problem = editing ? displayNameProblem(name, taken) : null;
  const unchanged = cleanDisplayName(name) === current;
  const department =
    directory?.departments.find((d) => d.department_id === identity.department_id)?.name ?? identity.department_id ?? "";

  const save = async () => {
    if (problem || unchanged || busy) return;
    setBusy(true);
    setError(null);
    try {
      await api.identity.changeDisplayName(cleanDisplayName(name));
      setEditing(false);
      setDone(true);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Section
      title="Personal information"
      description="Your name is yours to change. Department, designation and role are set by an administrator."
    >
      <div className="flex items-start gap-4">
        <Avatar id={me ?? current} name={current} size={64} />
        <div className="flex-1 min-w-0 flex flex-col gap-3">
          {editing ? (
            <div className="flex flex-col gap-1.5" data-testid="name-editor">
              <label className="text-[12.5px] font-medium" htmlFor="display-name">
                Display name
              </label>
              <div className="flex items-center gap-2">
                <Input
                  id="display-name"
                  autoFocus
                  value={name}
                  maxLength={NAME_MAX + 20}
                  invalid={!!problem || !!error}
                  disabled={busy}
                  onChange={(e) => {
                    setName(e.target.value);
                    setError(null);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void save();
                    if (e.key === "Escape") setEditing(false);
                  }}
                />
                <Button variant="primary" size="sm" disabled={!!problem || unchanged || busy} onClick={() => void save()}>
                  <Check size={14} /> {busy ? "Saving…" : "Save"}
                </Button>
                <Button variant="ghost" size="sm" disabled={busy} onClick={() => setEditing(false)}>
                  <X size={14} /> Cancel
                </Button>
              </div>
              {(problem || error) && (
                <p role="alert" className="text-[12.5px] text-danger" data-testid="name-error">
                  {error ?? problem}
                </p>
              )}
              <p className="text-[11.5px] text-faint">
                2 to {NAME_MAX} characters. Everyone sees the new name as soon as their computer receives the change;
                your earlier messages show it too. The change is recorded for administrators.
              </p>
            </div>
          ) : (
            <div className="flex items-center gap-2 min-w-0">
              <span className="text-lg font-semibold truncate" data-testid="profile-name">
                {current}
              </span>
              {identity.is_admin && <Badge tone="brand">Administrator</Badge>}
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setName(current);
                  setError(null);
                  setDone(false);
                  setEditing(true);
                }}
              >
                <Pencil size={13} /> Edit name
              </Button>
              {done && (
                <span role="status" className="text-[12.5px] text-success">
                  Name changed.
                </span>
              )}
            </div>
          )}
          <dl className="grid grid-cols-[120px_1fr] gap-y-1.5 text-sm">
            <Row label="Department">{department || "Not assigned"}</Row>
            <Row label="Designation">{identity.designation || "Not assigned"}</Row>
            <Row label="Organization">{identity.org_name ?? ""}</Row>
          </dl>
        </div>
      </div>
    </Section>
  );
}

const REGISTRATION: Record<string, string> = {
  none: "Not enrolled",
  pending: "Waiting for an administrator",
  enrolled: "Enrolled",
};

/** B. Device identity. Read-only: approving and revoking a device is done in Administration. */
function DeviceIdentity({ d }: { d: DeviceIdentityInfo | null }) {
  const { config, saveConfig, saving, issues } = useNetworkStore();
  // The device name belongs to the network configuration: an administrator can
  // change it inside an administrator session (module F2), nobody else.
  const lockOpen = useLockStore((s) => isOpen(s.status));
  const lockRequired = useLockStore((s) => s.status?.required ?? false);
  const [deviceName, setDeviceName] = useState(config?.device_name ?? "");
  useEffect(() => setDeviceName(config?.device_name ?? ""), [config?.device_name]);
  const nameIssue = issues.find((i) => i.field === "device_name")?.message;
  const a = d?.authorization ?? null;
  const tone = d?.authorization_status === "active" ? "success" : d?.authorization_status === "none" ? "neutral" : "danger";

  return (
    <Section
      title="Device identity"
      description="Created on this computer the first time the application ran, and kept here. It does not depend on the computer's name, its network address or any hardware serial number, so it stays the same when those change."
    >
      <dl className="grid grid-cols-[180px_1fr] gap-y-2 text-sm selectable" data-testid="device-identity">
        <Row label="Fingerprint" mono>
          {d?.fingerprint ?? "…"}
        </Row>
        <Row label="Device ID" mono>
          {d?.device_id ?? "…"}
        </Row>
        <Row label="Device name">
          {IS_ADMIN_APP && lockOpen && lockRequired && config ? (
            <span className="flex items-center gap-2">
              <Input value={deviceName} invalid={!!nameIssue} onChange={(e) => setDeviceName(e.target.value)} className="max-w-xs" />
              <Button
                size="sm"
                disabled={saving || deviceName === config.device_name}
                onClick={() => void saveConfig({ ...config, device_name: deviceName })}
              >
                <Save size={14} /> Save
              </Button>
              {nameIssue && <span className="text-[12.5px] text-danger">{nameIssue}</span>}
            </span>
          ) : (
            (d?.device_name ?? "…")
          )}
        </Row>
        <Row label="Operating system">{d?.os_name ?? "…"}</Row>
        <Row label="Registration">
          <Badge tone={d?.registration === "enrolled" ? "success" : d?.registration === "pending" ? "warning" : "neutral"}>
            {REGISTRATION[d?.registration ?? "none"] ?? d?.registration}
          </Badge>
        </Row>
        <Row label="Authorization">
          <span className="flex items-center gap-2 flex-wrap">
            <Badge tone={tone}>
              {d?.authorization_status === "none"
                ? "None"
                : d?.authorization_status === "active"
                  ? "Active"
                  : d?.authorization_status === "expired"
                    ? "Expired"
                    : "Revoked"}
            </Badge>
            {a && (
              <span className="text-muted text-[12.5px]">
                serial {a.serial} · issued {when(a.issued_ms)} · {a.expires_ms == null ? "no expiry" : `expires ${when(a.expires_ms)}`}
              </span>
            )}
          </span>
        </Row>
        <Row label="Connection">
          {d == null
            ? "…"
            : d.registration !== "enrolled"
              ? "Not connected: this computer is not enrolled"
              : d.connected_devices > 0
                ? `Connected to ${d.connected_devices} ${d.connected_devices === 1 ? "computer" : "computers"} of the organization`
                : "No other computer of the organization is reachable right now"}
        </Row>
        <Row label="Private key kept in">
          {d?.key_protection === "os_keychain"
            ? "The operating system's secure storage (Credential Manager, Keychain or Secret Service)"
            : d?.key_protection === "local_file"
              ? "A file only this user account can read (no secure storage is available on this system)"
              : "…"}
        </Row>
        <Row label="Identity created">{when(d?.created_ms)}</Row>
      </dl>
      <p className="mt-3 text-[11.5px] text-faint">
        These values cannot be changed here. An administrator approves or revokes a device in QTONZ CONNECT Admin.
      </p>
    </Section>
  );
}

/** C. Installation details, read from the running system. */
function InstallationDetails({ i }: { i: InstallationInfo | null }) {
  if (!i) {
    return (
      <Section title="Installation details">
        <p className="text-sm text-muted">Reading…</p>
      </Section>
    );
  }
  const status = [
    i.engine_running ? "Running" : "Running, but not accepting connections (the port is in use?)",
    REGISTRATION[i.enrollment_state] ?? i.enrollment_state,
    i.enrollment_state === "enrolled"
      ? `${i.connected_devices} ${i.connected_devices === 1 ? "computer" : "computers"} connected`
      : null,
    `up ${formatUptime(i.uptime_secs)}`,
  ].filter(Boolean);
  return (
    <Section title="Installation details" description="Read from this computer just now. Nothing here can be edited.">
      <dl className="grid grid-cols-[180px_1fr] gap-y-2 text-sm selectable" data-testid="installation-details">
        <Row label="Application">{APP_TITLE}</Row>
        <Row label="Version">{i.app_version}</Row>
        <Row label="Build number">
          {i.build_commit || "Not available"}
          {i.build_ms != null && <span className="text-muted"> · built {new Date(i.build_ms).toLocaleDateString()}</span>}
          <span className="text-muted"> · protocol {i.protocol_version}</span>
        </Row>
        <Row label="Operating system">
          {i.os_name} <span className="text-muted">({i.arch})</span>
        </Row>
        <Row label="Operating system version">{i.os_version}</Row>
        <Row label="Installation type">{i.install_kind_label}</Row>
        <Row label="Installed on">
          {i.installed_ms != null
            ? when(i.installed_ms)
            : i.install_kind === "development" || i.install_kind === "portable"
              ? "Not installed"
              : "Not available on this system"}
        </Row>
        <Row label="First run on this computer">{when(i.first_run_ms)}</Row>
        <Row label="Last update">
          {i.last_update_ms != null
            ? `${when(i.last_update_ms)} (from version ${i.previous_version})`
            : "No update since the first run"}
        </Row>
        <Row label="Application directory" mono>
          {i.install_dir}
        </Row>
        <Row label="Data directory" mono>
          {i.data_dir}
        </Row>
        <Row label="Logs" mono>
          {i.logs_dir}
        </Row>
        <Row label="Status">{status.join(" · ")}</Row>
      </dl>
    </Section>
  );
}

export function ProfilePage() {
  const { config, saveConfig, saving } = useNetworkStore();
  const { theme, setTheme } = useUiStore();
  const refreshTick = useUiStore((s) => s.refreshTick);
  const identityState = useIdentityStore((s) => s.status?.state);
  const peerCount = useIdentityStore((s) => s.peers.length);
  const [install, setInstall] = useState<InstallationInfo | null>(null);
  const [device, setDevice] = useState<DeviceIdentityInfo | null>(null);

  // Read again when the screen is refreshed and when enrollment or the connections change.
  useEffect(() => {
    let alive = true;
    void api.installationInfo().then((v) => alive && setInstall(v), () => {});
    void api.deviceIdentity().then((v) => alive && setDevice(v), () => {});
    return () => {
      alive = false;
    };
  }, [refreshTick, identityState, peerCount, config?.device_name]);

  // A theme is applied at once and remembered with the other preferences.
  const chooseTheme = (t: Theme) => {
    setTheme(t);
    if (config && config.ui.theme !== t) void saveConfig({ ...config, ui: { ...config.ui, theme: t } });
  };

  return (
    <div className="flex-1 flex flex-col min-w-0">
      <PageHeader title="Profile" subtitle="You, this computer and this installation." />
      <div className="flex-1 overflow-y-auto p-6 flex flex-col gap-4 max-w-3xl">
        <PersonalInformation />
        <DeviceIdentity d={device} />
        <InstallationDetails i={install} />

        <Section title="Preferences" description="These apply to this computer only.">
          <div className="flex flex-col gap-4">
            <div>
              <div className="text-[12.5px] font-medium mb-1.5">Appearance</div>
              <div className="flex gap-2">
                {themes.map((t) => (
                  <button
                    key={t.value}
                    onClick={() => chooseTheme(t.value)}
                    aria-pressed={theme === t.value}
                    className={clsx(
                      "flex items-center gap-2 h-9 px-3 rounded-xl text-sm border transition-colors",
                      theme === t.value
                        ? "border-brand-500 bg-brand-500/10 text-brand-500"
                        : "border-[var(--border-strong)] hover:bg-[var(--surface-2)]",
                    )}
                  >
                    {t.icon} {t.label}
                  </button>
                ))}
              </div>
            </div>
            <Toggle
              label="Show notifications for new messages"
              description="A card at the bottom-right corner of the screen when a message arrives while this window is not in front; a click on it opens the conversation. Muted conversations and the Do not disturb presence never notify. Which kinds are shown, and the sounds, are under Notifications."
              checked={config?.ui.notifications_enabled ?? true}
              disabled={!config || saving}
              onChange={(v) => {
                if (config) void saveConfig({ ...config, ui: { ...config.ui, notifications_enabled: v } });
              }}
            />
            <Toggle
              label="Start when I sign in to this computer"
              description="Messages reach this computer only while QTONZ CONNECT is running: there is no server holding them. Applies to the installed application."
              checked={config?.ui.launch_at_login ?? true}
              disabled={!config || saving}
              onChange={(v) => {
                if (config) void saveConfig({ ...config, ui: { ...config.ui, launch_at_login: v } });
              }}
            />
            <Toggle
              label="Stay in the tray when started at sign-in"
              description="The window opens only when you open it. Starting the application yourself always shows the window."
              checked={config?.ui.start_minimized ?? true}
              disabled={!config || saving || !(config?.ui.launch_at_login ?? true)}
              onChange={(v) => {
                if (config) void saveConfig({ ...config, ui: { ...config.ui, start_minimized: v } });
              }}
            />
          </div>
        </Section>

        <UpdateSection />
      </div>
    </div>
  );
}
