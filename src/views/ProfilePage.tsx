import { useEffect, useState } from "react";
import { Moon, MonitorCog, Save, Sun } from "lucide-react";
import { clsx } from "clsx";
import { PageHeader } from "../components/layout/PageHeader";
import { Button, Field, Input, Section, Toggle } from "../components/ui";
import { useNetworkStore } from "../stores/network";
import { useSessionStore } from "../stores/session";
import { useUiStore } from "../stores/ui";
import { useIdentityStore } from "../stores/identity";
import { api } from "../lib/ipc";
import type { Theme } from "../lib/types";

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

export function ProfilePage() {
  const info = useSessionStore((s) => s.info);
  const identity = useIdentityStore((s) => s.status);
  const { config, saveConfig, saving, issues } = useNetworkStore();
  const { theme, setTheme } = useUiStore();
  const [deviceName, setDeviceName] = useState(config?.device_name ?? "");

  useEffect(() => setDeviceName(config?.device_name ?? ""), [config?.device_name]);

  const onSave = async () => {
    if (!config) return;
    const ok = await saveConfig({ ...config, device_name: deviceName, ui: { ...config.ui, theme } });
    if (!ok) return;
  };

  const nameIssue = issues.find((i) => i.field === "device_name")?.message;

  return (
    <div className="flex-1 flex flex-col min-w-0">
      <PageHeader title="Profile" subtitle="This device and how it appears to others." />
      <div className="flex-1 overflow-y-auto p-6 flex flex-col gap-4 max-w-3xl">
        <Section
          title="Identity"
          description="Your employee identity comes from the authorization an administrator issued for this device. The device name is yours to change."
        >
          <div className="grid grid-cols-2 gap-4">
            <Field label="Device name" hint="Shown to other peers in discovery." error={nameIssue}>
              <Input value={deviceName} invalid={!!nameIssue} onChange={(e) => setDeviceName(e.target.value)} />
            </Field>
            <Field label="Enrollment">
              <div className="h-9 flex items-center text-sm text-muted">
                {identity?.state === "enrolled"
                  ? `${identity.display_name} (${identity.employee_id}) · ${identity.org_name ?? ""}${identity.is_admin ? " · administrator" : ""}`
                  : identity?.state === "pending"
                    ? "Waiting for an administrator"
                    : "Not enrolled"}
              </div>
            </Field>
            <Field label="Device fingerprint" hint="Derived from this device's key; other devices see the same value." className="col-span-2">
              <div className="h-9 flex items-center text-sm font-mono selectable" title={info?.device_id}>
                {info?.fingerprint ?? "—"}
              </div>
            </Field>
          </div>
        </Section>

        <Section title="Appearance">
          <div className="flex gap-2">
            {themes.map((t) => (
              <button
                key={t.value}
                onClick={() => setTheme(t.value)}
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
        </Section>

        <Section
          title="Notifications"
          description="Shown by the operating system when a message arrives while this window is not in front."
        >
          <Toggle
            label="Show notifications for new messages"
            description="Muted conversations and the Do not disturb presence never notify, whatever this is set to."
            checked={config?.ui.notifications_enabled ?? true}
            disabled={!config || saving}
            onChange={(v) => {
              if (config) void saveConfig({ ...config, ui: { ...config.ui, notifications_enabled: v } });
            }}
          />
        </Section>

        <Section
          title="Startup"
          description="Messages reach this computer only while QTONZ CONNECT is running: there is no server holding them. Keeping it running in the background means you miss less."
        >
          <div className="flex flex-col gap-3">
            <Toggle
              label="Start when I sign in to this computer"
              description="Applies to the installed application."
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

        <Section title="About this installation">
          <dl className="grid grid-cols-[160px_1fr] gap-y-2 text-sm selectable">
            <dt className="text-muted">App version</dt>
            <dd>{info?.app_version ?? "—"}</dd>
            <dt className="text-muted">Protocol</dt>
            <dd>QCP v{info?.protocol_version ?? "—"}</dd>
            <dt className="text-muted">Platform</dt>
            <dd>
              {info?.os} / {info?.arch}
            </dd>
            <dt className="text-muted">Hostname</dt>
            <dd>{info?.hostname}</dd>
            <dt className="text-muted">Data directory</dt>
            <dd className="font-mono text-[12.5px] break-all">{info?.data_dir}</dd>
            <dt className="text-muted">Config file</dt>
            <dd className="font-mono text-[12.5px] break-all">{info?.config_path}</dd>
            <dt className="text-muted">Logs</dt>
            <dd className="font-mono text-[12.5px] break-all">{info?.logs_dir}</dd>
          </dl>
        </Section>

        <div className="flex justify-end">
          <Button variant="primary" onClick={onSave} disabled={saving || !config}>
            <Save size={14} /> {saving ? "Saving…" : "Save"}
          </Button>
        </div>
      </div>
    </div>
  );
}
