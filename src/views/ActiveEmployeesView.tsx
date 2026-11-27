import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router";
import { clsx } from "clsx";
import { Laptop, MessageSquare, Search, Users, X } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { Badge, Button, EmptyState, Input } from "../components/ui";
import { Avatar } from "../components/chat/Avatar";
import { PRESENCE_LABEL, useChatStore } from "../stores/chat";
import { useIdentityStore } from "../stores/identity";
import { api } from "../lib/ipc";
import { formatClock, formatDay, plural, timeAgo } from "../lib/format";
import type { EmployeeStatus, PresenceShown } from "../lib/types";

type StatusFilter = "all" | "online" | "away" | "busy" | "offline";

const FILTERS: { value: StatusFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "online", label: "Online" },
  { value: "away", label: "Away" },
  { value: "busy", label: "Busy" },
  { value: "offline", label: "Offline" },
];

/** "Busy" in the filter covers both busy and do not disturb. */
function bucket(p: PresenceShown): StatusFilter {
  return p === "dnd" ? "busy" : p;
}

const TONE: Record<StatusFilter, "success" | "warning" | "danger" | "neutral"> = {
  all: "neutral",
  online: "success",
  away: "warning",
  busy: "danger",
  offline: "neutral",
};

/** What to say under a name: a live status, or when this computer last saw them. */
function statusLine(e: EmployeeStatus, now: number): string {
  if (e.is_self) return `${PRESENCE_LABEL[e.presence]} · this is you`;
  if (e.presence !== "offline") return PRESENCE_LABEL[e.presence];
  if (e.last_seen_ms == null) return "Offline · not seen by this computer yet";
  return `Offline · last seen ${timeAgo(e.last_seen_ms, now)}`;
}

export function ActiveEmployeesView() {
  // Both change exactly when the list has to be read again.
  const peers = useIdentityStore((s) => s.peers);
  const directory = useIdentityStore((s) => s.directory);
  const openDm = useChatStore((s) => s.openDm);
  const navigate = useNavigate();

  const [employees, setEmployees] = useState<EmployeeStatus[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState<StatusFilter>("all");
  const [department, setDepartment] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [now, setNow] = useState(Date.now());

  useEffect(() => {
    let live = true;
    api.identity
      .employees()
      .then((list) => {
        if (!live) return;
        setEmployees(list);
        setError(null);
      })
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, [peers, directory]);

  // "Last seen 3 minutes ago" has to keep moving while the page is open.
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(t);
  }, []);

  const departments = useMemo(() => {
    const m = new Map<string, string>();
    for (const e of employees ?? []) m.set(e.department_id, e.department_name || e.department_id || "No department");
    return [...m.entries()].sort((a, b) => a[1].localeCompare(b[1]));
  }, [employees]);

  const counts = useMemo(() => {
    const c: Record<StatusFilter, number> = { all: 0, online: 0, away: 0, busy: 0, offline: 0 };
    for (const e of employees ?? []) {
      c.all += 1;
      c[bucket(e.presence)] += 1;
    }
    return c;
  }, [employees]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (employees ?? []).filter(
      (e) =>
        (status === "all" || bucket(e.presence) === status) &&
        (!department || e.department_id === department) &&
        (!q ||
          e.display_name.toLowerCase().includes(q) ||
          e.employee_id.toLowerCase().includes(q) ||
          e.designation.toLowerCase().includes(q) ||
          e.department_name.toLowerCase().includes(q)),
    );
  }, [employees, query, status, department]);

  const profile = (employees ?? []).find((e) => e.employee_id === selected) ?? null;
  const connectedOthers = (employees ?? []).filter((e) => !e.is_self && e.presence !== "offline").length;

  const message = (e: EmployeeStatus) => {
    void openDm(e.employee_id);
    void navigate("/messages/all");
  };

  if (employees !== null && employees.length === 0) {
    return (
      <div className="flex-1 flex flex-col min-w-0">
        <PageHeader title="Active Employees" subtitle="Everyone in your organization, and who is reachable now." />
        <EmptyState
          icon={<Users size={40} strokeWidth={1.5} />}
          title="No directory yet"
          description="The employee directory is signed by an administrator and arrives when this device is enrolled and connects to a device that has it."
        />
      </div>
    );
  }

  return (
    <div className="flex-1 flex min-w-0">
      <div className="flex-1 flex flex-col min-w-0">
        <PageHeader
          title="Active Employees"
          subtitle={
            employees
              ? `${plural(counts.all, "employee")} · ${plural(connectedOthers, "colleague")} connected now. Status is shown only while this computer is connected to the person's device.`
              : "Loading…"
          }
        />
        <div className="px-6 pt-3 pb-3 flex flex-wrap items-center gap-2">
          <div className="relative w-72">
            <Search size={15} className="absolute left-3 top-1/2 -translate-y-1/2 text-faint pointer-events-none" />
            <Input
              className="pl-9"
              placeholder="Search name, ID, designation, department"
              aria-label="Search employees"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
          <div className="flex items-center gap-1" role="group" aria-label="Filter by status">
            {FILTERS.map((f) => (
              <button
                key={f.value}
                type="button"
                aria-pressed={status === f.value}
                onClick={() => setStatus(f.value)}
                className={clsx(
                  "h-8 px-3 rounded-xl text-[13px] border transition-colors",
                  status === f.value
                    ? "border-brand-500 bg-brand-500/10 text-brand-500"
                    : "border-[var(--border-strong)] hover:bg-[var(--surface-2)]",
                )}
              >
                {f.label} <span className="text-faint">{counts[f.value]}</span>
              </button>
            ))}
          </div>
          <select
            aria-label="Filter by department"
            value={department}
            onChange={(e) => setDepartment(e.target.value)}
            className="h-8 rounded-xl px-2 text-[13px] bg-[var(--surface-solid)] border border-[var(--border-strong)] outline-none"
          >
            <option value="">All departments</option>
            {departments.map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </div>
        {error && <div className="px-6 pb-2 text-[13px] text-danger">Could not load employees: {error}</div>}
        <div className="flex-1 overflow-y-auto px-6 pb-6">
          {employees && shown.length === 0 && <div className="text-[13px] text-muted">Nobody matches.</div>}
          <div className="grid gap-2 [grid-template-columns:repeat(auto-fill,minmax(300px,1fr))]">
            {shown.map((e) => (
              <div
                key={e.employee_id}
                className={clsx(
                  "glass-2 rounded-xl px-3 py-2.5 flex items-center gap-3 cursor-pointer transition-colors",
                  selected === e.employee_id && "ring-1 ring-brand-500",
                  e.presence === "offline" && !e.is_self && "opacity-75",
                )}
                role="button"
                tabIndex={0}
                aria-label={`${e.display_name}, ${statusLine(e, now)}`}
                onClick={() => setSelected(e.employee_id)}
                onKeyDown={(k) => (k.key === "Enter" || k.key === " ") && setSelected(e.employee_id)}
              >
                <Avatar id={e.employee_id} name={e.display_name} presence={e.presence} />
                <div className="flex-1 min-w-0">
                  <div className="flex items-center gap-1.5">
                    <span className="text-[13.5px] font-medium truncate">{e.display_name}</span>
                    {e.is_admin && <Badge tone="brand">Admin</Badge>}
                    {e.is_self && <Badge>You</Badge>}
                  </div>
                  <div className="text-[12px] text-muted truncate">
                    {e.employee_id}
                    {e.designation ? ` · ${e.designation}` : ""}
                    {e.department_name ? ` · ${e.department_name}` : ""}
                  </div>
                  <div className={clsx("text-[12px] truncate", e.presence === "offline" ? "text-faint" : "text-muted")}>
                    {statusLine(e, now)}
                  </div>
                </div>
                {!e.is_self && (
                  <Button
                    size="sm"
                    variant="ghost"
                    title={`Message ${e.display_name}`}
                    aria-label={`Message ${e.display_name}`}
                    onClick={(ev) => {
                      ev.stopPropagation();
                      message(e);
                    }}
                  >
                    <MessageSquare size={15} />
                  </Button>
                )}
              </div>
            ))}
          </div>
        </div>
      </div>

      {profile && (
        <aside className="w-[320px] shrink-0 border-l border-[var(--border)] flex flex-col" aria-label="Employee profile">
          <div className="flex items-center justify-between px-4 h-12 border-b border-[var(--border)]">
            <span className="text-[13px] font-semibold">Profile</span>
            <Button size="sm" variant="ghost" aria-label="Close profile" onClick={() => setSelected(null)}>
              <X size={15} />
            </Button>
          </div>
          <div className="flex-1 overflow-y-auto p-4 flex flex-col gap-4">
            <div className="flex flex-col items-center text-center gap-2">
              <Avatar id={profile.employee_id} name={profile.display_name} size={72} presence={profile.presence} />
              <div>
                <div className="text-[15px] font-semibold">{profile.display_name}</div>
                <div className="text-[12.5px] text-muted">{profile.designation || "No designation"}</div>
              </div>
              <Badge tone={TONE[bucket(profile.presence)]}>{PRESENCE_LABEL[profile.presence]}</Badge>
              {!profile.is_self && (
                <Button variant="primary" size="sm" onClick={() => message(profile)}>
                  <MessageSquare size={14} /> Message
                </Button>
              )}
            </div>

            <dl className="grid grid-cols-[110px_1fr] gap-y-2 text-[13px] selectable">
              <dt className="text-muted">Employee ID</dt>
              <dd>{profile.employee_id}</dd>
              <dt className="text-muted">Department</dt>
              <dd>{profile.department_name || profile.department_id || "—"}</dd>
              {profile.email && (
                <>
                  <dt className="text-muted">Email</dt>
                  <dd className="break-all">{profile.email}</dd>
                </>
              )}
              <dt className="text-muted">Role</dt>
              <dd>{profile.is_admin ? "Administrator" : "Employee"}</dd>
              <dt className="text-muted">Last seen</dt>
              <dd>
                {profile.presence !== "offline"
                  ? "Connected now"
                  : profile.last_seen_ms == null
                    ? "Not seen by this computer yet"
                    : `${formatDay(profile.last_seen_ms, now)}, ${formatClock(profile.last_seen_ms)}`}
              </dd>
            </dl>

            <div>
              <div className="text-[12.5px] font-semibold text-muted uppercase tracking-wide mb-2">
                {plural(profile.devices.length, "device")}
              </div>
              {profile.devices.length === 0 && (
                <div className="text-[12.5px] text-muted">No device of this person is enrolled.</div>
              )}
              <div className="flex flex-col gap-2">
                {profile.devices.map((d) => (
                  <div key={d.device_id} className="glass-2 rounded-xl px-3 py-2 flex items-start gap-2.5">
                    <Laptop size={16} className={clsx("mt-0.5", d.connected ? "text-success" : "text-faint")} />
                    <div className="min-w-0 flex-1">
                      <div className="text-[13px] font-medium truncate">
                        {d.device_name}
                        {d.this_device && <span className="text-faint font-normal"> · this computer</span>}
                      </div>
                      <div className="text-[12px] text-muted">
                        {d.platform ? `${d.platform} · ` : ""}
                        {d.connected
                          ? d.this_device
                            ? PRESENCE_LABEL[d.presence]
                            : `${PRESENCE_LABEL[d.presence]}${d.connected_since_ms ? ` · connected ${timeAgo(d.connected_since_ms, now)}` : ""}`
                          : d.last_seen_ms == null
                            ? "Never seen by this computer"
                            : `Last seen ${timeAgo(d.last_seen_ms, now)}`}
                      </div>
                      <div className="text-[11.5px] text-faint font-mono truncate" title={d.device_id}>
                        {d.fingerprint}
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            </div>

            <p className="text-[11.5px] text-faint">
              Status and last seen are what this computer has observed over its own secure connections. Someone this
              computer cannot reach shows as offline here even if their computer is on.
            </p>
          </div>
        </aside>
      )}
    </div>
  );
}
