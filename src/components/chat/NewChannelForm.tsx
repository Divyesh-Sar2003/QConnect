import { useMemo, useState } from "react";
import { Hash } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { plural } from "../../lib/format";
import { useChatStore } from "../../stores/chat";
import { useIdentityStore } from "../../stores/identity";
import { Button, Input } from "../ui";

/**
 * Create a department channel. Shown only to employees who hold the channel
 * permission in the signed directory. There is no member list to fill in: the
 * channel's members are whoever the directory lists in the department.
 */
export function NewChannelForm({ onCreated }: { onCreated: () => void }) {
  const directory = useIdentityStore((s) => s.directory);
  const me = useIdentityStore((s) => s.status?.employee_id ?? null);
  const open = useChatStore((s) => s.open);
  const load = useChatStore((s) => s.load);
  const setError = useChatStore((s) => s.setError);

  const [department, setDepartment] = useState("");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [creating, setCreating] = useState(false);

  const departments = useMemo(() => {
    const names = new Map<string, string>();
    for (const d of directory?.departments ?? []) names.set(d.department_id, d.name || d.department_id);
    for (const e of directory?.employees ?? [])
      if (e.department_id && !names.has(e.department_id)) names.set(e.department_id, e.department_id);
    return [...names.entries()]
      .map(([id, label]) => ({
        id,
        label,
        people: (directory?.employees ?? []).filter((e) => e.status === "active" && e.department_id === id),
      }))
      .sort((a, b) => a.label.localeCompare(b.label));
  }, [directory]);

  const chosen = departments.find((d) => d.id === department);
  const iAmIn = chosen?.people.some((e) => e.employee_id === me) ?? false;

  const create = async () => {
    setCreating(true);
    try {
      const id = await api.channels.create({ department_id: department, name: name.trim(), description: description.trim() });
      await load();
      setName("");
      setDescription("");
      onCreated();
      // A channel for a department you are not in is not in your own list.
      if (iAmIn) await open(id);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setCreating(false);
    }
  };

  return (
    <div className="px-4 pb-3 flex flex-col gap-2" data-testid="new-channel">
      <select
        aria-label="Department"
        value={department}
        onChange={(e) => setDepartment(e.target.value)}
        className="h-9 rounded-xl bg-surface border border-[var(--border)] px-2 text-sm text-[var(--text)] outline-none focus:border-brand-500"
      >
        <option value="">Choose a department…</option>
        {departments.map((d) => (
          <option key={d.id} value={d.id}>
            {d.label} ({d.people.length})
          </option>
        ))}
      </select>
      <Input placeholder="Channel name" maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
      <Input
        placeholder="Description (optional)"
        maxLength={500}
        value={description}
        onChange={(e) => setDescription(e.target.value)}
      />
      <p className="text-[12px] text-muted">
        {chosen
          ? `Members: the ${plural(chosen.people.length, "person", "people")} in ${chosen.label} now, and whoever an administrator moves into it later. Someone moved out stops receiving it.`
          : "A channel belongs to one department. Its members are the people of that department, kept up to date from the directory; nobody is added or removed by hand."}
      </p>
      {chosen && !iAmIn && (
        <p className="text-[12px] text-warning">
          You are not in {chosen.label}: you can create this channel for them, but you will not see it or its messages.
        </p>
      )}
      <Button variant="primary" className="w-full" disabled={creating || !department || !name.trim()} onClick={() => void create()}>
        <Hash size={15} /> {creating ? "Creating…" : "Create channel"}
      </Button>
    </div>
  );
}
