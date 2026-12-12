import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Loader2 } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { useIdentityStore } from "../../stores/identity";
import { Button, Field, Input } from "../ui";
import logo from "../../assets/qc-logo.png";

const NAME_MAX = 60;

/**
 * The employee application's first screen (`docs/10` §3): a name and a designation,
 * asked once. There is nothing to join and nobody to wait for at the desk: the
 * request is sent in the background, again after a restart, until the
 * administrator's computer has answered. Until then nothing else of the application
 * is shown, because nobody can be written to without being registered.
 */
export function SignUp() {
  const status = useIdentityStore((s) => s.status);
  const load = useIdentityStore((s) => s.load);
  const [name, setName] = useState("");
  const [designation, setDesignation] = useState("");
  const [advanced, setAdvanced] = useState(false);
  const [host, setHost] = useState("");
  const [port, setPort] = useState("");
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const waiting = status?.state === "pending";

  // After a restart, or after "Change": what was entered before.
  useEffect(() => {
    let alive = true;
    void api.identity.signupProfile().then(
      (p) => {
        if (!alive || !p) return;
        setName((v) => v || p.display_name);
        setDesignation((v) => v || p.designation);
        if (p.admin_host) {
          setHost((v) => v || (p.admin_host ?? ""));
          setPort((v) => v || (p.admin_port != null ? String(p.admin_port) : ""));
          setAdvanced(true);
        }
      },
      () => {},
    );
    return () => {
      alive = false;
    };
  }, [waiting]);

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

  const portNumber = port.trim() === "" ? null : Number(port);
  const portBad = portNumber != null && (!Number.isInteger(portNumber) || portNumber < 1 || portNumber > 65535);
  const ready = name.trim().length >= 2 && designation.trim().length >= 2 && !portBad;

  const submit = () =>
    run(() =>
      api.identity.signupStart({
        display_name: name,
        designation,
        admin_host: host.trim() || null,
        admin_port: portNumber,
        token: token.trim() || null,
      }),
    );

  // The administrator's answer when a request was refused.
  const refused = !waiting && status?.pending_message ? status.pending_message.replace(/^Rejected:\s*/, "") : null;

  return (
    <div className="brand-screen h-full w-full overflow-y-auto grid place-items-center p-6" data-testid="signup-screen">
      <div className="w-full max-w-[460px] flex flex-col items-center">
        <img src={logo} alt="QTONZ CONNECT" draggable={false} className="h-[88px] w-[88px] select-none" />
        <h1 className="mt-3 text-[20px] font-semibold tracking-[0.18em]">QTONZ CONNECT</h1>

        {waiting ? (
          <div className="mt-6 w-full glass rounded-[var(--radius-tile)] p-6 text-center" data-testid="signup-waiting">
            <Loader2 size={26} className="animate-spin text-brand-500 mx-auto" aria-hidden />
            <h2 className="mt-3 text-[17px] font-semibold">Setting up your account</h2>
            <p className="mt-2 text-[13.5px] text-muted">
              Your name is saved. This computer is registered as soon as the administrator&apos;s computer is reachable
              on the network; you do not have to do anything, and you can close this window.
            </p>
            {status?.pending_message && (
              <p className="mt-3 text-[12.5px] text-faint break-words" data-testid="signup-progress">
                {status.pending_message}
              </p>
            )}
            {status?.pending_sas && (
              <p className="mt-3 text-[12.5px] text-muted">
                If the administrator asks for a confirmation code, it is{" "}
                <span className="font-semibold tabular-nums tracking-widest selectable">{status.pending_sas.code}</span>
              </p>
            )}
            <div className="mt-5 flex justify-center">
              <Button variant="ghost" disabled={busy} onClick={() => void run(() => api.identity.signupCancel())}>
                Change my name or designation
              </Button>
            </div>
          </div>
        ) : (
          <form
            className="mt-6 w-full glass rounded-[var(--radius-tile)] p-6 flex flex-col gap-4"
            onSubmit={(e) => {
              e.preventDefault();
              if (ready && !busy) void submit();
            }}
          >
            <div>
              <h2 className="text-[17px] font-semibold">Set up your profile</h2>
              <p className="mt-1 text-[13px] text-muted">This is how your colleagues will see you.</p>
            </div>
            {refused && (
              <div role="alert" className="rounded-xl border border-warning/30 bg-warning/10 text-warning text-[13px] px-3 py-2">
                {refused}
              </div>
            )}
            {err && (
              <div role="alert" className="rounded-xl border border-danger/30 bg-danger/10 text-danger text-[13px] px-3 py-2">
                {err}
              </div>
            )}
            <Field label="Your name">
              <Input
                autoFocus
                data-testid="signup-name"
                value={name}
                maxLength={NAME_MAX}
                placeholder="Asha Patel"
                onChange={(e) => setName(e.target.value)}
              />
            </Field>
            <Field label="Designation">
              <Input
                data-testid="signup-designation"
                value={designation}
                maxLength={NAME_MAX}
                placeholder="QA Engineer"
                onChange={(e) => setDesignation(e.target.value)}
              />
            </Field>

            <button
              type="button"
              className="self-start flex items-center gap-1 text-[12.5px] text-muted hover:text-[var(--text)]"
              aria-expanded={advanced}
              onClick={() => setAdvanced((v) => !v)}
            >
              {advanced ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
              My administrator gave me an address or a token
            </button>
            {advanced && (
              <div className="grid grid-cols-3 gap-3">
                <Field label="Administrator's address" className="col-span-2">
                  <Input value={host} placeholder="192.168.10.5" onChange={(e) => setHost(e.target.value)} />
                </Field>
                <Field label="Port" error={portBad ? "1 to 65535" : undefined}>
                  <Input value={port} placeholder="37021" invalid={portBad} onChange={(e) => setPort(e.target.value)} />
                </Field>
                <Field label="Enrollment token" className="col-span-3">
                  <Input value={token} placeholder="K7PQ-M2XN-4RTV" onChange={(e) => setToken(e.target.value)} />
                </Field>
              </div>
            )}

            <Button type="submit" variant="primary" data-testid="signup-continue" disabled={!ready || busy}>
              {busy ? "Saving…" : "Continue"}
            </Button>
          </form>
        )}
      </div>
    </div>
  );
}
