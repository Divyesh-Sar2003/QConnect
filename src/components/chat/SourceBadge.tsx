import { clsx } from "clsx";
import { Building2, CircleHelp, Hash, Megaphone, NotebookPen, User, UserCheck, Users } from "lucide-react";
import type { ConversationKind, MessageSource } from "../../lib/types";

/**
 * The source for a stored conversation kind. Mirrors `qtonz_core::source::of_kind`:
 * only `dm` is direct, `notes` are one's own Notes to Self, and a kind this build
 * does not know is `unknown`.
 */
export function sourceOfKind(kind: ConversationKind | undefined | null): MessageSource {
  switch (kind) {
    case "dm":
      return "direct";
    case "group":
      return "group";
    case "channel":
      return "channel";
    case "notes":
      return "notes";
    case "broadcast_dept":
      return "department";
    case "broadcast_all":
      return "everyone";
    case "broadcast_custom":
      return "selected";
    default:
      return "unknown";
  }
}

const SOURCES: Record<MessageSource, { label: string; hint: string; icon: typeof User; tone: string }> = {
  direct: {
    label: "Direct",
    hint: "Direct message: only you and this person",
    icon: User,
    tone: "bg-[var(--surface-2)] text-[var(--text-muted)] border-[var(--border-strong)]",
  },
  group: {
    label: "Group",
    hint: "Group: everyone in the member list",
    icon: Users,
    tone: "bg-brand-500/12 text-brand-500 border-brand-500/25",
  },
  channel: {
    label: "Channel",
    hint: "Department channel: everyone the directory lists in the department",
    icon: Hash,
    tone: "bg-success/12 text-success border-success/25",
  },
  notes: {
    label: "Notes",
    hint: "Notes to Self: only you can see this",
    icon: NotebookPen,
    tone: "bg-warning/12 text-warning border-warning/25",
  },
  department: {
    label: "Department",
    hint: "Department broadcast",
    icon: Building2,
    tone: "bg-success/12 text-success border-success/25",
  },
  everyone: {
    label: "Everyone",
    hint: "Company broadcast: everyone in the organization",
    icon: Megaphone,
    tone: "bg-warning/12 text-warning border-warning/25",
  },
  selected: {
    label: "Selected people",
    hint: "Broadcast to chosen people",
    icon: UserCheck,
    tone: "bg-warning/12 text-warning border-warning/25",
  },
  unknown: {
    label: "Other",
    hint: "A kind of conversation this version does not know. Update QTONZ CONNECT to see where it comes from.",
    icon: CircleHelp,
    tone: "bg-[var(--surface-2)] text-[var(--text-faint)] border-[var(--border)]",
  },
};

export function sourceLabel(source: MessageSource): string {
  return (SOURCES[source] ?? SOURCES.unknown).label;
}

/** Says where a conversation or message comes from, with an icon and a word. */
export function SourceBadge({ source, className }: { source: MessageSource; className?: string }) {
  const s = SOURCES[source] ?? SOURCES.unknown;
  const Icon = s.icon;
  return (
    <span
      title={s.hint}
      data-source={source in SOURCES ? source : "unknown"}
      className={clsx(
        "inline-flex items-center gap-1 shrink-0 rounded-full border px-1.5 py-px text-[10.5px] font-medium leading-4",
        s.tone,
        className,
      )}
    >
      <Icon size={10} aria-hidden />
      {s.label}
    </span>
  );
}
