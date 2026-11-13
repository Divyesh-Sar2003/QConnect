import { useMemo, useState } from "react";
import { useNavigate } from "react-router";
import { Building2, MessageSquare } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { Badge, Button, EmptyState, Input } from "../components/ui";
import { Avatar } from "../components/chat/Avatar";
import { PRESENCE_LABEL, employeePresence, useChatStore } from "../stores/chat";
import { useIdentityStore } from "../stores/identity";
import { plural } from "../lib/format";

export function DirectoryView() {
  const directory = useIdentityStore((s) => s.directory);
  const peers = useIdentityStore((s) => s.peers);
  const me = useIdentityStore((s) => s.status?.employee_id ?? "");
  const openDm = useChatStore((s) => s.openDm);
  const navigate = useNavigate();
  const [filter, setFilter] = useState("");

  const groups = useMemo(() => {
    const f = filter.trim().toLowerCase();
    const employees = (directory?.employees ?? []).filter(
      (e) =>
        e.status === "active" &&
        (!f || e.display_name.toLowerCase().includes(f) || e.employee_id.toLowerCase().includes(f) || e.designation.toLowerCase().includes(f)),
    );
    const byDept = new Map<string, typeof employees>();
    for (const e of employees) {
      const list = byDept.get(e.department_id) ?? [];
      list.push(e);
      byDept.set(e.department_id, list);
    }
    return [...byDept.entries()]
      .map(([id, list]) => ({
        id,
        name: directory?.departments.find((d) => d.department_id === id)?.name || id || "No department",
        people: list.sort((a, b) => a.display_name.localeCompare(b.display_name)),
      }))
      .sort((a, b) => a.name.localeCompare(b.name));
  }, [directory, filter]);

  if (!directory || directory.employees.length === 0) {
    return (
      <div className="flex-1 flex flex-col min-w-0">
        <PageHeader title="Departments" subtitle="Employees by department, with presence." />
        <EmptyState
          icon={<Building2 size={40} strokeWidth={1.5} />}
          title="No directory yet"
          description="The employee directory is signed by an administrator and arrives when this device is enrolled and connects to a device that has it."
        />
      </div>
    );
  }

  return (
    <div className="flex-1 flex flex-col min-w-0">
      <PageHeader
        title="Departments"
        subtitle={`${plural(directory.employees.length, "employee")} in ${directory.org_name || "your organization"}. Presence is shown for people whose device is connected to this one.`}
      />
      <div className="px-6 pb-3 max-w-sm">
        <Input placeholder="Filter by name, ID or designation" value={filter} onChange={(e) => setFilter(e.target.value)} />
      </div>
      <div className="flex-1 overflow-y-auto px-6 pb-6 space-y-5">
        {groups.length === 0 && <div className="text-[13px] text-muted">Nobody matches.</div>}
        {groups.map((g) => (
          <section key={g.id}>
            <h3 className="text-[12.5px] font-semibold text-muted uppercase tracking-wide mb-2">
              {g.name} <span className="text-faint font-normal">· {g.people.length}</span>
            </h3>
            <div className="grid gap-2 [grid-template-columns:repeat(auto-fill,minmax(280px,1fr))]">
              {g.people.map((e) => {
                const presence = employeePresence(peers, e.employee_id);
                const self = e.employee_id === me;
                return (
                  <div key={e.employee_id} className="glass-2 rounded-xl px-3 py-2.5 flex items-center gap-3">
                    <Avatar id={e.employee_id} name={e.display_name} presence={self ? undefined : presence} />
                    <div className="flex-1 min-w-0">
                      <div className="flex items-center gap-1.5">
                        <span className="text-[13.5px] font-medium truncate">{e.display_name}</span>
                        {e.is_admin && <Badge tone="brand">Admin</Badge>}
                        {self && <Badge>You</Badge>}
                      </div>
                      <div className="text-[12px] text-muted truncate">
                        {e.employee_id}
                        {e.designation ? ` · ${e.designation}` : ""}
                        {!self && ` · ${PRESENCE_LABEL[presence]}`}
                      </div>
                    </div>
                    {!self && (
                      <Button
                        size="sm"
                        variant="ghost"
                        title={`Message ${e.display_name}`}
                        onClick={() => {
                          void openDm(e.employee_id);
                          void navigate("/messages/all");
                        }}
                      >
                        <MessageSquare size={15} />
                      </Button>
                    )}
                  </div>
                );
              })}
            </div>
          </section>
        ))}
      </div>
    </div>
  );
}
