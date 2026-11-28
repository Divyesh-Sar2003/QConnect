/**
 * Module F2: what stands in front of Network Settings and Network Devices.
 *
 * Shows the password form until the Rust core reports an open administrator session,
 * then the screen itself with a bar that counts the remaining time down and offers
 * "Lock now". This component decides nothing: the core refuses the guarded commands
 * without a session, so removing this gate would show empty screens, not data.
 */
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Link } from "react-router";
import { Lock, LockOpen, ShieldAlert } from "lucide-react";
import { Button, Input } from "../ui";
import { PageHeader } from "./PageHeader";
import { formatLeft, isOpen, secondsLeft, useLockStore } from "../../stores/lock";

/** Activity on the screen is reported to the core at most this often. */
const TOUCH_EVERY_MS = 15_000;

export function SettingsLockGate({ title, children }: { title: string; children: ReactNode }) {
  const { status, receivedAt, busy, error, load, unlock, lockNow, touch, clearError } = useLockStore();
  const [password, setPassword] = useState("");
  const [now, setNow] = useState(() => Date.now());
  const lastTouch = useRef(0);

  useEffect(() => {
    void load();
    return () => clearError();
  }, [load, clearError]);

  // One tick a second drives both countdowns.
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);

  const open = isOpen(status);
  const left = secondsLeft(status, receivedAt, now);
  const wait = status ? Math.max(0, status.retry_after_secs - Math.floor((now - receivedAt) / 1000)) : 0;

  // The core ends the session and says so; this asks once more if that message was missed.
  useEffect(() => {
    if (status?.unlocked && left === 0) void load();
  }, [status?.unlocked, left, load]);
  useEffect(() => {
    if (status && !status.unlocked && status.retry_after_secs > 0 && wait === 0) void load();
  }, [status, wait, load]);

  const onActivity = () => {
    if (!status?.unlocked) return;
    const t = Date.now();
    if (t - lastTouch.current < TOUCH_EVERY_MS) return;
    lastTouch.current = t;
    void touch();
  };

  if (!status) {
    return (
      <div className="flex-1 flex flex-col min-w-0">
        <PageHeader title={title} subtitle="" />
        <p className="p-6 text-sm text-muted">Checking the lock…</p>
      </div>
    );
  }

  if (open) {
    return (
      <div className="flex-1 flex flex-col min-w-0" onPointerDown={onActivity} onKeyDown={onActivity}>
        {status.required && (
          <div
            role="status"
            data-testid="settings-lock-bar"
            className="shrink-0 flex items-center gap-2 px-5 py-1.5 text-[12.5px] bg-brand-500/10 text-brand-500 border-b border-brand-500/20"
          >
            <LockOpen size={14} className="shrink-0" />
            <span>
              Administrator session. Locks after {status.lock_minutes} min without activity, in{" "}
              <span className="font-mono" data-testid="settings-lock-left">
                {formatLeft(left)}
              </span>
              .
            </span>
            <span className="flex-1" />
            <Button size="sm" variant="ghost" onClick={() => void lockNow()}>
              <Lock size={13} /> Lock now
            </Button>
          </div>
        )}
        {children}
      </div>
    );
  }

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!password || busy || wait > 0) return;
    const entered = password;
    setPassword("");
    void unlock(entered);
  };

  return (
    <div className="flex-1 flex flex-col min-w-0">
      <PageHeader title={title} subtitle="Opens with the administrator password." />
      <div className="flex-1 grid place-items-center p-6">
        <form
          onSubmit={submit}
          data-testid="settings-lock-form"
          className="glass-2 rounded-[var(--radius-tile)] p-6 w-full max-w-sm flex flex-col gap-4"
          aria-label={`Unlock ${title}`}
        >
          <div className="flex items-center gap-3">
            <span className="h-10 w-10 rounded-xl grid place-items-center bg-brand-500/12 text-brand-500">
              <Lock size={18} />
            </span>
            <div>
              <h2 className="text-[15px] font-semibold">{title} is locked</h2>
              <p className="text-[12.5px] text-muted">Only an administrator can open it.</p>
            </div>
          </div>

          {!status.password_set ? (
            <p className="text-[13px] text-muted flex gap-2" data-testid="settings-lock-unset">
              <ShieldAlert size={16} className="shrink-0 mt-0.5 text-warning" />
              {status.is_admin_device ? (
                <span>
                  No administrator password has been set yet. Set one under{" "}
                  <Link to="/admin" className="text-brand-500 underline">
                    Administration, Policy
                  </Link>
                  ; after that this screen opens with it.
                </span>
              ) : (
                <span>
                  Your administrator has not set a password for the network settings yet. Until then this screen stays
                  closed on this computer.
                </span>
              )}
            </p>
          ) : (
            <>
              <label className="flex flex-col gap-1.5">
                <span className="text-[12.5px] font-medium">Administrator password</span>
                <Input
                  type="password"
                  autoFocus
                  autoComplete="off"
                  value={password}
                  disabled={busy || wait > 0}
                  invalid={!!error}
                  onChange={(e) => {
                    setPassword(e.target.value);
                    if (error) clearError();
                  }}
                />
              </label>
              {wait > 0 ? (
                <p role="alert" className="text-[12.5px] text-danger" data-testid="settings-lock-wait">
                  Too many wrong passwords. Try again in {formatLeft(wait)}.
                </p>
              ) : (
                error && (
                  <p role="alert" className="text-[12.5px] text-danger" data-testid="settings-lock-error">
                    {error}
                  </p>
                )
              )}
              <Button type="submit" variant="primary" disabled={!password || busy || wait > 0}>
                <LockOpen size={14} /> {busy ? "Checking…" : "Unlock"}
              </Button>
              <p className="text-[11.5px] text-faint">
                The password is checked on this computer and is not stored. The screen locks again after{" "}
                {status.lock_minutes === 1 ? "1 minute" : `${status.lock_minutes} minutes`} without activity and when the application closes.
              </p>
            </>
          )}
        </form>
      </div>
    </div>
  );
}
