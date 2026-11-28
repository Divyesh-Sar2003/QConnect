import { useMemo, useRef, useState } from "react";
import { clsx } from "clsx";
import { Building2, Megaphone, Paperclip, Search, Send, Smile, UserCheck, X } from "lucide-react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type { LucideIcon } from "lucide-react";
import { Button, Input } from "../ui";
import { EmojiPicker } from "../chat/EmojiPicker";
import { SourceBadge } from "../chat/SourceBadge";
import { api, errorMessage } from "../../lib/ipc";
import { plural } from "../../lib/format";
import type { DepartmentRecord, EmployeeRecord, MessageSource, SendBroadcastRequest } from "../../lib/types";

type Audience = SendBroadcastRequest["audience"];

/** Longest text the engine accepts for a broadcast. */
const MAX_CHARS = 8000;
/** Most files one broadcast can carry. */
const MAX_FILES = 10;

const AUDIENCES: { value: Audience; label: string; icon: LucideIcon; source: MessageSource }[] = [
  { value: "everyone", label: "Everyone", icon: Megaphone, source: "everyone" },
  { value: "departments", label: "Departments", icon: Building2, source: "department" },
  { value: "selected", label: "Selected people", icon: UserCheck, source: "selected" },
];

/**
 * Write a broadcast and choose who gets it. The number shown is the number of people
 * the directory on this computer lists for that audience right now; the engine
 * resolves the same list again when sending and fixes it in the broadcast.
 */
export function BroadcastComposer({
  me,
  employees,
  departments,
  onError,
  onSent,
}: {
  me: string | null;
  employees: EmployeeRecord[];
  departments: DepartmentRecord[];
  onError: (e: string | null) => void;
  onSent: (id: string) => void;
}) {
  const [audience, setAudience] = useState<Audience>("everyone");
  const [depts, setDepts] = useState<string[]>([]);
  const [people, setPeople] = useState<string[]>([]);
  const [personFilter, setPersonFilter] = useState("");
  const [text, setText] = useState("");
  const [files, setFiles] = useState<string[]>([]);
  const [picker, setPicker] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [sending, setSending] = useState(false);
  const area = useRef<HTMLTextAreaElement>(null);

  // Everyone who can receive a broadcast from this employee.
  const others = useMemo(
    () =>
      employees
        .filter((e) => e.status === "active" && e.employee_id !== me)
        .sort((a, b) => a.display_name.localeCompare(b.display_name)),
    [employees, me],
  );

  // Departments of the directory, plus any that only appear on an employee.
  const deptList = useMemo(() => {
    const names = new Map<string, string>();
    for (const d of departments) names.set(d.department_id, d.name || d.department_id);
    for (const e of employees) if (e.department_id && !names.has(e.department_id)) names.set(e.department_id, e.department_id);
    return [...names.entries()]
      .map(([id, name]) => ({ id, name, count: others.filter((e) => e.department_id === id).length }))
      .sort((a, b) => a.name.localeCompare(b.name));
  }, [departments, employees, others]);
  const deptName = (id: string) => deptList.find((d) => d.id === id)?.name ?? id;

  const recipients = useMemo(() => {
    if (audience === "everyone") return others;
    if (audience === "departments") return others.filter((e) => depts.includes(e.department_id));
    return others.filter((e) => people.includes(e.employee_id));
  }, [audience, others, depts, people]);

  const shownPeople = useMemo(() => {
    const q = personFilter.trim().toLowerCase();
    return others.filter(
      (e) =>
        !q ||
        e.display_name.toLowerCase().includes(q) ||
        e.designation.toLowerCase().includes(q) ||
        deptName(e.department_id).toLowerCase().includes(q),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [others, personFilter, deptList]);

  const trimmed = text.trim();
  const tooLong = trimmed.length > MAX_CHARS;
  const tooMany = files.length > MAX_FILES;
  const canSend =
    (trimmed.length > 0 || files.length > 0) && !tooLong && !tooMany && recipients.length > 0 && !sending;

  const pickFiles = async () => {
    try {
      const picked = await openDialog({ multiple: true, title: "Files to broadcast" });
      if (!picked) return;
      const list = Array.isArray(picked) ? picked : [picked];
      setFiles((cur) => [...cur, ...list.filter((p) => !cur.includes(p))]);
      setConfirming(false);
    } catch (e) {
      onError(errorMessage(e));
    }
  };
  const source = AUDIENCES.find((a) => a.value === audience)!.source;

  const toWhom =
    audience === "everyone"
      ? "everyone in the organization"
      : audience === "departments"
        ? depts.map(deptName).join(", ")
        : recipients.length <= 3
          ? recipients.map((e) => e.display_name).join(", ")
          : "the people you chose";

  const audienceLine = (() => {
    const n = plural(recipients.length, "person", "people");
    if (others.length === 0) return "There is nobody else in the organization directory yet.";
    if (audience === "everyone") return `To everyone in the organization: ${n}`;
    if (audience === "departments")
      return depts.length === 0
        ? "Choose one or more departments."
        : recipients.length === 0
          ? "Nobody else is in the chosen departments."
          : `To ${toWhom}: ${n}`;
    return people.length === 0 ? "Choose the people who should receive it." : `To ${n}`;
  })();

  const change = <T,>(set: (v: T) => void, v: T) => {
    set(v);
    setConfirming(false);
  };
  const toggle = (list: string[], id: string) => (list.includes(id) ? list.filter((x) => x !== id) : [...list, id]);

  const insert = (emoji: string) => {
    const el = area.current;
    const at = el ? el.selectionStart : text.length;
    const end = el ? el.selectionEnd : text.length;
    setText(text.slice(0, at) + emoji + text.slice(end));
    setPicker(false);
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(at + emoji.length, at + emoji.length);
    });
  };

  const send = async () => {
    setSending(true);
    onError(null);
    try {
      const id = await api.broadcasts.send({
        audience,
        departments: audience === "departments" ? depts : [],
        recipients: audience === "selected" ? people : [],
        text: trimmed,
        files,
      });
      setText("");
      setFiles([]);
      setConfirming(false);
      onSent(id);
    } catch (e) {
      onError(errorMessage(e));
    } finally {
      setSending(false);
    }
  };

  return (
    <section className="glass-2 rounded-2xl p-4 flex flex-col gap-3" aria-label="New broadcast">
      <div className="flex items-center gap-1 flex-wrap" role="radiogroup" aria-label="Send to">
        {AUDIENCES.map(({ value, label, icon: Icon }) => (
          <button
            key={value}
            type="button"
            role="radio"
            aria-checked={audience === value}
            onClick={() => change(setAudience, value)}
            className={clsx(
              "h-8 px-3 rounded-lg text-[13px] font-medium inline-flex items-center gap-1.5 transition-colors",
              audience === value
                ? "bg-brand-500/15 text-brand-500"
                : "text-[var(--text-muted)] hover:bg-[var(--surface-2)]",
            )}
          >
            <Icon size={14} /> {label}
          </button>
        ))}
      </div>

      {audience === "departments" && (
        <div className="flex items-center gap-1.5 flex-wrap" aria-label="Departments" data-testid="broadcast-departments">
          {deptList.length === 0 && <span className="text-[12.5px] text-faint">The directory lists no departments.</span>}
          {deptList.map((d) => {
            const on = depts.includes(d.id);
            return (
              <button
                key={d.id}
                type="button"
                aria-pressed={on}
                disabled={d.count === 0}
                data-department={d.id}
                title={d.count === 0 ? "Nobody else is in this department" : undefined}
                onClick={() => change(setDepts, toggle(depts, d.id))}
                className={clsx(
                  "h-7 px-2.5 rounded-full border text-[12.5px] inline-flex items-center gap-1.5 disabled:opacity-45 disabled:cursor-not-allowed",
                  on ? "border-brand-500/60 bg-brand-500/10 text-brand-500" : "border-[var(--border)] hover:bg-[var(--surface-2)]",
                )}
              >
                {d.name}
                <span className="text-[11.5px] text-faint">{d.count}</span>
              </button>
            );
          })}
        </div>
      )}

      {audience === "selected" && (
        <div className="flex flex-col gap-2" data-testid="broadcast-people">
          {people.length > 0 && (
            <div className="flex items-center gap-1.5 flex-wrap">
              {recipients.map((e) => (
                <span
                  key={e.employee_id}
                  className="h-7 pl-2.5 pr-1 rounded-full border border-brand-500/40 bg-brand-500/10 text-[12.5px] inline-flex items-center gap-1"
                >
                  {e.display_name}
                  <button
                    type="button"
                    title={`Remove ${e.display_name}`}
                    onClick={() => change(setPeople, toggle(people, e.employee_id))}
                    className="h-5 w-5 rounded-full grid place-items-center hover:bg-[var(--surface-2)]"
                  >
                    <X size={12} />
                  </button>
                </span>
              ))}
            </div>
          )}
          <div className="relative max-w-[320px]">
            <Search size={15} className="absolute left-3 top-[10px] text-faint pointer-events-none" />
            <Input
              className="pl-9"
              placeholder="Find people by name, ID or department"
              value={personFilter}
              onChange={(e) => setPersonFilter(e.target.value)}
            />
          </div>
          <ul className="max-h-[168px] overflow-y-auto rounded-xl border border-[var(--border)] divide-y divide-[var(--border)]">
            {shownPeople.length === 0 && <li className="px-3 py-2 text-[12.5px] text-faint">Nobody matches.</li>}
            {shownPeople.map((e) => (
              <li key={e.employee_id}>
                <label className="flex items-center gap-2.5 px-3 py-1.5 text-[13px] cursor-pointer hover:bg-[var(--surface-2)]">
                  <input
                    type="checkbox"
                    data-person={e.employee_id}
                    checked={people.includes(e.employee_id)}
                    onChange={() => change(setPeople, toggle(people, e.employee_id))}
                  />
                  <span className="flex-1 min-w-0 truncate">{e.display_name}</span>
                  <span className="text-[11.5px] text-faint shrink-0">
                    {[e.designation, e.department_id ? deptName(e.department_id) : ""].filter(Boolean).join(" · ")}
                  </span>
                </label>
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className="flex items-center gap-2 flex-wrap">
        <SourceBadge source={source} />
        <span className="text-[13px] text-muted" data-testid="broadcast-audience">
          {audienceLine}
        </span>
      </div>

      <textarea
        ref={area}
        value={text}
        onChange={(e) => change(setText, e.target.value)}
        rows={3}
        placeholder={audience === "everyone" ? "Write an announcement for everyone…" : "Write the announcement…"}
        aria-label="Broadcast text"
        className="w-full resize-y min-h-[72px] max-h-[240px] rounded-xl bg-surface border border-[var(--border)] px-3 py-2 text-sm outline-none focus:border-brand-500"
      />
      {files.length > 0 && (
        <div className="flex flex-wrap gap-1.5" data-testid="broadcast-files">
          {files.map((p) => (
            <span
              key={p}
              title={p}
              className="max-w-[260px] flex items-center gap-1.5 rounded-lg glass-2 pl-2.5 pr-1 py-1 text-[12.5px]"
            >
              <Paperclip size={13} className="text-brand-500 shrink-0" />
              <span className="truncate">{p.split(/[\\/]/).pop()}</span>
              <button
                type="button"
                title="Remove"
                onClick={() => change(setFiles, files.filter((x) => x !== p))}
                className="h-5 w-5 rounded grid place-items-center text-muted hover:bg-[var(--surface-2)]"
              >
                <X size={12} />
              </button>
            </span>
          ))}
        </div>
      )}
      <div className="flex items-center gap-2 flex-wrap">
        <Button variant="ghost" size="sm" type="button" title="Attach files (up to ten; no programs or scripts)" onClick={() => void pickFiles()}>
          <Paperclip size={16} /> Files
        </Button>
        <div className="relative">
          <Button variant="ghost" size="sm" type="button" title="Insert an emoji" onClick={() => setPicker((p) => !p)}>
            <Smile size={16} /> Emoji
          </Button>
          {picker && (
            <div className="absolute z-20 left-0 top-9">
              <EmojiPicker onPick={insert} onClose={() => setPicker(false)} />
            </div>
          )}
        </div>
        <span className={clsx("text-[12px]", tooLong || tooMany ? "text-danger" : "text-faint")}>
          {tooMany
            ? `At most ${MAX_FILES} files in one broadcast`
            : tooLong
              ? `${trimmed.length - MAX_CHARS} characters too long`
              : trimmed.length > 0
                ? `${trimmed.length} / ${MAX_CHARS}`
                : ""}
        </span>
        <div className="flex-1" />
        {confirming ? (
          <>
            <span className="text-[13px]" data-testid="broadcast-confirm">
              Send {files.length > 0 ? `${plural(files.length, "file")} ` : ""}to {plural(recipients.length, "person", "people")}
              {audience === "departments" ? ` in ${toWhom}` : audience === "selected" && recipients.length <= 3 ? ` (${toWhom})` : ""}? It
              cannot be edited afterwards.
            </span>
            <Button size="sm" type="button" onClick={() => setConfirming(false)} disabled={sending}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" type="button" onClick={() => void send()} disabled={!canSend}>
              <Send size={14} /> {sending ? "Sending…" : "Send"}
            </Button>
          </>
        ) : (
          <Button size="sm" variant="primary" type="button" onClick={() => setConfirming(true)} disabled={!canSend}>
            <Megaphone size={14} /> Broadcast
          </Button>
        )}
      </div>
      <p className="text-[12px] text-faint">
        Files are fetched from your computer by each recipient, or from a recipient who already has them, and checked
        against the broadcast before they count as received. The list of people is fixed when you send: someone who joins the organization or a department later does not get
        it. People whose computer is off receive it when it is back on the network while your computer, or the computer
        of someone who already has it, is running.
      </p>
    </section>
  );
}
