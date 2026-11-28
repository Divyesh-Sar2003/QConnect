import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { clsx } from "clsx";
import { AlertTriangle, Check, Circle, Loader2, Minus, X } from "lucide-react";
import { api } from "../lib/ipc";
import logo from "../assets/qtonz-logo.png";
import { APP_TITLE, IS_ADMIN_APP } from "../lib/flavor";
import type { StartupSnapshot, StartupStepView } from "../lib/types";

export const STARTUP_EVENT = "startup://progress";
/**
 * The screen stays at least this long. Five seconds is the owner's choice (round G):
 * the steps below are still the real ones and usually finish sooner, after which the
 * finished list stays up for the rest of the time. A start that takes longer than
 * this is not held any further.
 */
const MIN_VISIBLE_MS = 5000;
/** How long the finished list is shown before the main screen replaces it. */
const HANDOVER_MS = 350;

function StepIcon({ state }: { state: StartupStepView["state"] }) {
  switch (state) {
    case "running":
      return <Loader2 size={15} className="animate-spin text-brand-500" aria-label="In progress" />;
    case "done":
      return <Check size={15} className="text-success" aria-label="Done" />;
    case "warning":
      return <AlertTriangle size={15} className="text-warning" aria-label="Done, with a note" />;
    case "skipped":
      return <Minus size={15} className="text-faint" aria-label="Not needed now" />;
    case "failed":
      return <X size={15} className="text-danger" aria-label="Failed" />;
    default:
      return <Circle size={15} className="text-faint opacity-50" aria-label="Waiting" />;
  }
}

/**
 * Shown from the moment the window opens until the core is running. Every line is a
 * step the application really carries out, with what actually happened: nothing here
 * is timed or simulated, and the list never waits for a computer that is not there.
 */
export function StartupScreen({ onReady }: { onReady: () => void }) {
  const [snap, setSnap] = useState<StartupSnapshot | null>(null);
  const shownAt = useRef(Date.now());
  const handed = useRef(false);

  useEffect(() => {
    let live = true;
    const take = (s: StartupSnapshot) => live && setSnap(s);
    const unlisten = listen<StartupSnapshot>(STARTUP_EVENT, (e) => take(e.payload));
    // The event may have been sent before this screen listened; and should one be
    // missed, asking again catches up.
    const ask = () => void api.startup.status().then(take).catch(() => undefined);
    ask();
    const poll = setInterval(ask, 400);
    return () => {
      live = false;
      clearInterval(poll);
      void unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!snap?.ready || handed.current) return;
    handed.current = true;
    const wait = Math.max(HANDOVER_MS, MIN_VISIBLE_MS - (Date.now() - shownAt.current));
    const t = setTimeout(onReady, wait);
    return () => clearTimeout(t);
  }, [snap?.ready, onReady]);

  const steps = snap?.steps ?? [];
  const finished = steps.filter((s) => s.state && s.state !== "running").length;
  const percent = steps.length ? Math.round((finished / steps.length) * 100) : 0;
  const current = steps.find((s) => s.state === "running");
  const offline = steps.find((s) => s.step === "interfaces")?.state === "warning";

  return (
    // Always on the company's navy, whatever theme the application is in: the logo
    // is drawn for that background.
    <div className="brand-screen h-full w-full overflow-y-auto grid place-items-center p-6" data-testid="startup-screen">
      <div className="w-full max-w-[520px] flex flex-col items-center">
        <img
          src={logo}
          alt="Qtonz"
          draggable={false}
          data-testid="startup-logo"
          className="h-[132px] w-auto select-none"
        />
        <h1 className="mt-4 text-[22px] font-semibold tracking-[0.18em]">{IS_ADMIN_APP ? "CONNECT ADMIN" : "CONNECT"}</h1>
        <p className="mt-1 text-[12.5px] text-muted">Qtonz Infosoft Pvt Ltd</p>
        <p className="mt-2 text-[15px] text-brand-400 font-medium">Communication Without Boundaries.</p>

        <div className="mt-6 w-full glass rounded-[var(--radius-tile)] p-5">
          <div
            className="h-1.5 w-full rounded-full bg-[var(--surface-2)] overflow-hidden"
            role="progressbar"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={percent}
            aria-label="Startup progress"
          >
            <div
              className={clsx("h-full rounded-full transition-[width] duration-300", snap?.error ? "bg-danger" : "bg-brand-500")}
              style={{ width: `${percent}%` }}
            />
          </div>
          <p className="mt-2.5 text-[12.5px] text-muted h-4" data-testid="startup-current">
            {snap?.error
              ? `${APP_TITLE} could not start.`
              : snap?.ready
                ? "Ready."
                : current
                  ? `${current.label}…`
                  : "Starting…"}
          </p>

          <ol className="mt-3 flex flex-col gap-1.5">
            {steps.map((s) => (
              <li
                key={s.step}
                data-step={s.step}
                data-state={s.state ?? "waiting"}
                className={clsx("flex items-start gap-2.5 text-[13px]", !s.state && "opacity-55")}
              >
                <span className="mt-[3px] shrink-0">
                  <StepIcon state={s.state} />
                </span>
                <span className="min-w-0">
                  <span className={clsx(s.state === "running" && "font-medium")}>{s.label}</span>
                  {s.detail && (
                    <span
                      className={clsx(
                        "block text-[12px] break-words",
                        s.state === "failed" ? "text-danger" : s.state === "warning" ? "text-warning" : "text-faint",
                      )}
                    >
                      {s.detail}
                    </span>
                  )}
                </span>
              </li>
            ))}
          </ol>

          {offline && !snap?.error && (
            <p className="mt-3 text-[12.5px] text-warning" data-testid="startup-offline">
              Starting offline: you can read and write in the conversations stored on this computer. Messages are sent
              when the network is back.
            </p>
          )}

          {snap?.error && (
            <div className="mt-4" role="alert">
              {/* The reason is already on the step that failed; repeat it only if no step carries it. */}
              {!steps.some((s) => s.state === "failed") && (
                <p className="text-[13px] text-danger break-words">{snap.error}</p>
              )}
              <p className="mt-1.5 text-[12.5px] text-muted">
                Nothing has been changed or removed. Close the application and start it again; if this repeats, give
                this message to your administrator.
              </p>
              <button
                type="button"
                onClick={() => void api.startup.quit()}
                className="mt-3 h-9 px-4 rounded-xl text-sm font-medium bg-danger/10 text-danger border border-danger/20 hover:bg-danger/15"
              >
                Close {APP_TITLE}
              </button>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
