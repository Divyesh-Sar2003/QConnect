import { clsx } from "clsx";
import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown, NotebookPen } from "lucide-react";
import { initials } from "../../lib/format";
import type { PresenceName, PresenceShown } from "../../lib/types";
import { PRESENCE_LABEL, useChatStore } from "../../stores/chat";

const DOT: Record<PresenceShown, string> = {
  online: "bg-success",
  away: "bg-warning",
  busy: "bg-danger",
  dnd: "bg-danger",
  offline: "bg-[var(--text-faint)]",
};

export function PresenceDot({
  presence,
  className,
  corner = false,
}: {
  presence: PresenceShown;
  className?: string;
  /** Sit on the bottom-right corner of the (positioned) parent, e.g. an avatar. */
  corner?: boolean;
}) {
  return (
    <span
      title={PRESENCE_LABEL[presence]}
      className={clsx(
        "rounded-full shrink-0",
        corner
          ? "absolute -bottom-0.5 -right-0.5 h-3 w-3 ring-2 ring-[var(--surface-solid)]"
          : "relative inline-block h-2.5 w-2.5",
        DOT[presence],
        className,
      )}
    >
      {presence === "dnd" && <span className="absolute left-[2px] right-[2px] top-[4px] h-[2px] rounded bg-white" />}
    </span>
  );
}

/** Stable hue per identifier so a person keeps their colour everywhere. */
function hueOf(id: string): number {
  let h = 0;
  for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) % 360;
  return h;
}

export function Avatar({
  id,
  name,
  size = 40,
  presence,
  image,
}: {
  id: string;
  name: string;
  size?: number;
  presence?: PresenceShown;
  /** A picture to show instead of the initials (a group's or a channel's). */
  image?: string | null;
}) {
  const hue = hueOf(id);
  if (image) {
    return (
      <span className="relative shrink-0 inline-block" style={{ width: size, height: size }}>
        <img
          src={image}
          alt=""
          draggable={false}
          className="h-full w-full rounded-full object-cover select-none bg-[var(--surface-2)]"
        />
        {presence && <PresenceDot presence={presence} corner />}
      </span>
    );
  }
  return (
    <span className="relative shrink-0 inline-block" style={{ width: size, height: size }}>
      <span
        className="h-full w-full rounded-full grid place-items-center text-white font-semibold select-none"
        style={{
          fontSize: Math.round(size * 0.38),
          background: `linear-gradient(135deg, hsl(${hue} 70% 58%), hsl(${(hue + 40) % 360} 65% 42%))`,
        }}
      >
        {initials(name)}
      </span>
      {presence && <PresenceDot presence={presence} corner />}
    </span>
  );
}

/** The picture of Notes to Self: a notebook, the same wherever they are shown. */
export function NotesAvatar({ size = 40 }: { size?: number }) {
  return (
    <span
      data-testid="notes-avatar"
      className="shrink-0 rounded-full grid place-items-center text-white select-none"
      style={{
        width: size,
        height: size,
        background: "linear-gradient(135deg, hsl(38 92% 55%), hsl(24 88% 48%))",
      }}
    >
      <NotebookPen size={Math.round(size * 0.5)} strokeWidth={2} aria-hidden />
    </span>
  );
}

const CHOICES: { value: PresenceName; hint: string }[] = [
  { value: "online", hint: "Shows as away after 5 minutes without input" },
  { value: "away", hint: "" },
  { value: "busy", hint: "" },
  { value: "dnd", hint: "No notifications on this device" },
];

/** The user's own presence: what they chose, and what peers currently see. */
export function PresenceMenu() {
  const presence = useChatStore((s) => s.presence);
  const setPresence = useChatStore((s) => s.setPresence);
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);

  if (!presence) return null;
  return (
    <div className="relative" ref={ref}>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className="h-7 pl-2 pr-1.5 rounded-full glass-2 flex items-center gap-1.5 text-[12px] text-muted hover:text-[var(--text)]"
        title="Your presence"
      >
        <PresenceDot presence={presence.effective} />
        {PRESENCE_LABEL[presence.effective]}
        <ChevronDown size={13} />
      </button>
      {open && (
        <div className="absolute right-0 top-8 z-30 w-64 rounded-xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-1">
          {CHOICES.map((c) => (
            <button
              key={c.value}
              type="button"
              onClick={() => {
                void setPresence(c.value);
                setOpen(false);
              }}
              className="w-full flex items-start gap-2.5 px-2.5 py-2 rounded-lg text-left hover:bg-[var(--surface-2)]"
            >
              <PresenceDot presence={c.value} className="mt-1" />
              <span className="flex-1 min-w-0">
                <span className="block text-[13px] font-medium">{PRESENCE_LABEL[c.value]}</span>
                {c.hint && <span className="block text-[11.5px] text-faint">{c.hint}</span>}
              </span>
              {presence.manual === c.value && <Check size={15} className="text-brand-500 mt-0.5" />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
