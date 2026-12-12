import { useCallback, useEffect, useState } from "react";
import { Link } from "react-router";
import { clsx } from "clsx";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import { FolderOpen, Moon, MonitorCog, Sun } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { Button, Section, Toggle } from "../components/ui";
import { api, errorMessage } from "../lib/ipc";
import { AUTO_CLEAR_DESCRIPTION, AUTO_CLEAR_HOURS } from "../lib/broadcastClear";
import { playSound } from "../lib/sounds";
import type { ReceivedDirInfo, Theme, UiConfig } from "../lib/types";
import { useNetworkStore } from "../stores/network";
import { useNotificationStore } from "../stores/notifications";
import { useUiStore } from "../stores/ui";

const THEMES: { value: Theme; label: string; icon: React.ReactNode }[] = [
  { value: "system", label: "System", icon: <MonitorCog size={16} /> },
  { value: "light", label: "Light", icon: <Sun size={16} /> },
  { value: "dark", label: "Dark", icon: <Moon size={16} /> },
];

/** The kinds a popup can be switched off for, with what each is called. */
const POPUP_KINDS = [
  ["notify_direct", "Direct messages"],
  ["notify_groups", "Group messages"],
  ["notify_channels", "Department channels"],
  ["notify_broadcasts", "Broadcasts"],
  ["notify_files", "Files"],
] as const;

const SOUNDS = ["direct", "group", "channel", "broadcast", "mention", "reaction", "file"] as const;

/**
 * Settings (docs/11 §7): this user's own preferences on this computer, in one
 * place — how the application looks, whether it starts with the computer, what is
 * announced and how, and where received files go.
 *
 * Every switch here reads and writes the one stored configuration
 * (`useNetworkStore().config`, saved with `saveConfig`); none keeps a copy of its
 * own. Only the personal part of it (`ui`) is touched: nothing about the network
 * is shown or changed here, in either application.
 */
export function SettingsPage() {
  const config = useNetworkStore((s) => s.config);
  const saving = useNetworkStore((s) => s.saving);
  const saveConfig = useNetworkStore((s) => s.saveConfig);
  const theme = useUiStore((s) => s.theme);
  const setTheme = useUiStore((s) => s.setTheme);
  const refreshTick = useUiStore((s) => s.refreshTick);
  const [dir, setDir] = useState<ReceivedDirInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  const ui = config?.ui;
  const off = !config || saving;
  const downloadDir = ui?.download_dir;

  // Where files go now, as the core works it out from the preference.
  const loadDir = useCallback(() => {
    void api.files.receivedDir().then(setDir, () => setDir(null));
  }, []);
  useEffect(loadDir, [loadDir, downloadDir, refreshTick]);

  const setUi = (patch: Partial<UiConfig>) => {
    if (!config) return;
    setError(null);
    void saveConfig({ ...config, ui: { ...config.ui, ...patch } }).then((ok) => {
      if (!ok) {
        // Why the core refused it: a problem with one of the values, or a failure to save.
        const { issues, error: failure } = useNetworkStore.getState();
        setError(issues.map((i) => i.message).join(" ") || failure || "The preference could not be saved.");
        return;
      }
      loadDir();
      // The bell follows the reaction preference.
      void useNotificationStore.getState().load();
    });
  };

  // A theme is applied at once and remembered with the other preferences.
  const chooseTheme = (t: Theme) => {
    setTheme(t);
    if (config && config.ui.theme !== t) setUi({ theme: t });
  };

  const chooseFolder = async () => {
    try {
      const picked = await pickFolder({
        directory: true,
        multiple: false,
        title: "Folder for received files",
        defaultPath: dir?.path,
      });
      if (typeof picked === "string" && picked) setUi({ download_dir: picked });
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const popups = ui?.notifications_enabled ?? true;
  const atLogin = ui?.launch_at_login ?? true;

  return (
    <div className="flex-1 flex flex-col min-w-0 min-h-0" data-testid="settings">
      <PageHeader title="Settings" subtitle="Your own preferences. They apply to this computer only." />
      <div className="flex-1 min-h-0 overflow-y-auto p-6">
        <div className="flex flex-col gap-4 max-w-3xl">
          {error && (
            <div role="alert" className="rounded-xl border border-danger/25 bg-danger/10 text-danger text-[13px] px-3 py-2">
              {error}
            </div>
          )}

          <Section title="Appearance" description="Light, dark, or the same as this computer.">
            <div className="flex flex-wrap gap-2" role="group" aria-label="Theme">
              {THEMES.map((t) => (
                <button
                  key={t.value}
                  type="button"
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
          </Section>

          <Section
            title="Starting"
            description="Messages reach this computer only while the application is running: there is no server holding them."
          >
            <Toggle
              label="Start when I sign in to this computer"
              description="Applies to the installed application."
              checked={atLogin}
              disabled={off}
              onChange={(v) => setUi({ launch_at_login: v })}
            />
            <Toggle
              label="Stay in the tray when started at sign-in"
              description="The window opens only when you open it. Starting the application yourself always shows the window."
              checked={ui?.start_minimized ?? true}
              disabled={off || !atLogin}
              onChange={(v) => setUi({ start_minimized: v })}
            />
          </Section>

          <Section
            title="Notifications"
            description="A small card at the bottom-right corner of the screen while this window is not in front. A click on it opens the conversation at that message. Do not disturb and muted conversations stay quiet; a mention, or an answer to one of your messages, is always shown."
            actions={
              <Link
                to="/notifications"
                className="shrink-0 text-[12.5px] font-medium text-brand-500 hover:underline whitespace-nowrap"
              >
                Notification history
              </Link>
            }
          >
            <Toggle
              label="Show notification popups"
              checked={popups}
              disabled={off}
              onChange={(v) => setUi({ notifications_enabled: v })}
            />
            <div className="pl-4 border-l border-base ml-1">
              {POPUP_KINDS.map(([key, label]) => (
                <Toggle
                  key={key}
                  label={label}
                  checked={ui?.[key] ?? true}
                  disabled={off || !popups}
                  onChange={(v) => setUi({ [key]: v })}
                />
              ))}
            </div>
            <Toggle
              label="Play a sound"
              description="Each kind has its own short sound: direct message, group, channel, broadcast, mention, reaction, file."
              checked={ui?.notification_sound ?? true}
              disabled={off}
              onChange={(v) => setUi({ notification_sound: v })}
            />
            <div className="flex flex-wrap gap-2 pt-1 pb-2">
              {SOUNDS.map((c) => (
                <Button key={c} size="sm" variant="ghost" onClick={() => playSound(c)}>
                  Hear: {c}
                </Button>
              ))}
            </div>
            <Toggle
              label="Tell me when someone reacts to my message"
              description="Shows the count on the bell and, while this window is not in front, a popup. Off: the notification history still lists the reactions."
              checked={ui?.reaction_notifications ?? true}
              disabled={off}
              onChange={(v) => setUi({ reaction_notifications: v })}
            />
          </Section>

          <Section
            title="Files"
            description="A copy of every file you accept is placed in this folder, in one folder per conversation. A file never replaces another one: a second report.pdf becomes report (2).pdf."
            actions={
              <Link to="/files" className="shrink-0 text-[12.5px] font-medium text-brand-500 hover:underline whitespace-nowrap">
                Received Files
              </Link>
            }
          >
            <div className="text-[12.5px] font-medium text-muted">Where files are saved</div>
            <div className="mt-1 text-[13px] font-medium break-all selectable" data-testid="download-dir">
              {dir?.path ?? "…"}
            </div>
            <div className="text-[12px] text-faint mt-1">
              {dir?.custom ? "Your own choice." : "The default: Received Files in your Documents folder."} A change
              applies to files received from now on; files already saved stay where they are.
            </div>
            <div className="flex flex-wrap items-center gap-2 mt-3 mb-2">
              <Button size="sm" disabled={off} onClick={() => void chooseFolder()}>
                Change…
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={off || !dir?.custom}
                title={dir ? `Back to ${dir.default_path}` : undefined}
                onClick={() => setUi({ download_dir: "" })}
              >
                Reset to default
              </Button>
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setError(null);
                  void api.files.openReceivedFolder().catch((e) => setError(errorMessage(e)));
                }}
              >
                <FolderOpen size={15} /> Open Received Files folder
              </Button>
            </div>
            <Toggle
              label="Accept pictures without asking"
              description="Off: nothing is fetched until you press Accept, pictures included (their small preview comes with the message). On: pictures are fetched by themselves, up to the size your organization allows. Programs and scripts are never fetched this way."
              checked={ui?.auto_accept_images ?? false}
              disabled={off}
              onChange={(v) => setUi({ auto_accept_images: v })}
            />
          </Section>

          <Section title="Broadcasts" description="What is kept on the Broadcast screen of this computer.">
            <Toggle
              label={`Clear broadcasts after ${AUTO_CLEAR_HOURS} hours`}
              description={AUTO_CLEAR_DESCRIPTION}
              checked={ui?.broadcast_auto_clear ?? false}
              disabled={off}
              onChange={(v) => setUi({ broadcast_auto_clear: v })}
            />
          </Section>
        </div>
      </div>
    </div>
  );
}
