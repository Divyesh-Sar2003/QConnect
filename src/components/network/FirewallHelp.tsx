import { useEffect, useState } from "react";
import { Copy, ShieldCheck } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import type { FirewallGuidance } from "../../lib/types";
import { Button, Section } from "../ui";

export function FirewallHelp() {
  const [g, setG] = useState<FirewallGuidance | null>(null);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    api.network.firewallGuidance().then(setG, (e) => setErr(errorMessage(e)));
  }, []);

  const copy = (text: string) => navigator.clipboard?.writeText(text).catch(() => {});

  return (
    <Section
      title="Firewall & OS permissions"
      description="Inbound rules this device needs so other peers can reach it. The installer adds them on Windows; use these commands if discovery works one way only."
    >
      {err && <p className="text-sm text-danger">{err}</p>}
      {g && (
        <div className="flex flex-col gap-3">
          <p className="text-sm text-muted flex gap-2">
            <ShieldCheck size={16} className="shrink-0 mt-0.5 text-brand-400" />
            {g.summary}
          </p>
          {g.commands.map((c) => (
            <div key={c} className="flex items-start gap-2">
              <pre className="selectable flex-1 text-[12px] font-mono whitespace-pre-wrap break-all rounded-lg p-3 bg-[var(--surface-solid)] border border-base">
                {c}
              </pre>
              <Button variant="ghost" size="sm" onClick={() => copy(c)} title="Copy">
                <Copy size={14} />
              </Button>
            </div>
          ))}
          {g.notes.length > 0 && (
            <ul className="text-[12.5px] text-muted list-disc pl-5 space-y-1">
              {g.notes.map((n) => (
                <li key={n}>{n}</li>
              ))}
            </ul>
          )}
        </div>
      )}
    </Section>
  );
}
