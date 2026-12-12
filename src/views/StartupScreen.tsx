import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "../lib/ipc";
import logo from "../assets/qc-logo.png";
import { APP_TITLE, IS_ADMIN_APP } from "../lib/flavor";
import type { StartupSnapshot } from "../lib/types";

export const STARTUP_EVENT = "startup://progress";
/**
 * The screen stays at least this long. Five seconds is the owner's choice (round G).
 * A start that takes longer than this is not held any further.
 */
const MIN_VISIBLE_MS = 5000;
/** A short moment between "ready" and the main screen, so the change is not abrupt. */
const HANDOVER_MS = 350;

/**
 * Shown from the moment the window opens until the core is running: the logo, the
 * name and a loading bar, nothing else (the owner's choice, round H). What the
 * application does while starting is in the log, not on this screen.
 *
 * The one exception is a start that fails. Then the screen says so, gives the
 * reason, and offers to close: a loading bar that never ends would be worse.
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

  // Why it could not start: what the failed step said, or the error itself.
  const reason = snap?.error ? (snap.steps.find((s) => s.state === "failed")?.detail || snap.error) : null;

  return (
    <div className="brand-screen h-full w-full overflow-y-auto grid place-items-center p-6" data-testid="startup-screen">
      <div className="w-full max-w-[360px] flex flex-col items-center">
        <img
          src={logo}
          alt=""
          draggable={false}
          data-testid="startup-logo"
          className="h-[112px] w-[112px] select-none"
        />
        <h1 className="mt-5 text-[22px] font-semibold tracking-[0.18em] text-center">
          {IS_ADMIN_APP ? "QTONZ CONNECT ADMIN" : "QTONZ CONNECT"}
        </h1>

        {reason == null ? (
          <div
            className="startup-bar mt-8"
            role="progressbar"
            aria-label="Loading"
            aria-busy="true"
            data-testid="startup-loading"
          >
            <span className="startup-bar-fill" />
          </div>
        ) : (
          <div className="mt-8 w-full glass rounded-[var(--radius-tile)] p-5 text-center" role="alert" data-testid="startup-error">
            <p className="text-[14px] font-medium">{APP_TITLE} could not start.</p>
            <p className="mt-2 text-[13px] text-danger break-words">{reason}</p>
            <p className="mt-2 text-[12.5px] text-muted">
              Nothing has been changed or removed. Close the application and start it again; if this repeats, give this
              message to your administrator.
            </p>
            <button
              type="button"
              onClick={() => void api.startup.quit()}
              className="mt-4 h-9 px-4 rounded-xl text-sm font-medium bg-danger/10 text-danger border border-danger/20 hover:bg-danger/15"
            >
              Close {APP_TITLE}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
