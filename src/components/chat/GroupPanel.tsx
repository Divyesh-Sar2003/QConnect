import { useMemo, useState } from "react";
import { Check, LogOut, Pencil, ShieldCheck, ShieldOff, UserMinus, UserPlus, X } from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import type { GroupInfo, GroupPermissionsView } from "../../lib/types";
import { employeePresence, useChatStore } from "../../stores/chat";
import { useIdentityStore } from "../../stores/identity";
import { Badge, Button, Input, Toggle } from "../ui";
import { Avatar } from "./Avatar";

/** Group details and member management, shown beside the conversation. */
export function GroupPanel({ info, onClose }: { info: GroupInfo; onClose: () => void }) {
  const id = info.conversation_id;
  const me = useIdentityStore((s) => s.status?.employee_id ?? "");
  const peers = useIdentityStore((s) => s.peers);
  const employees = useIdentityStore((s) => s.directory?.employees);
  const setError = useChatStore((s) => s.setError);

  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(info.name);
  const [description, setDescription] = useState(info.description);
  const [adding, setAdding] = useState(false);
  const [filter, setFilter] = useState("");
  const [confirmLeave, setConfirmLeave] = useState(false);

  const admin = info.my_role === "admin";
  const inside = info.my_role !== null;
  const canInvite = admin || (inside && info.permissions.allow_member_invite);
  const admins = info.members.filter((m) => m.role === "admin").length;
  const soleAdmin = admin && admins === 1 && info.members.length > 1;

  // Every change is a signed event; a refusal comes back as an error to show.
  const run = (p: Promise<unknown>) => void p.catch((e) => setError(errorMessage(e)));

  const candidates = useMemo(() => {
    const inGroup = new Set(info.members.map((m) => m.employee_id));
    const f = filter.trim().toLowerCase();
    return (employees ?? [])
      .filter((e) => e.status === "active" && !inGroup.has(e.employee_id))
      .filter((e) => !f || e.display_name.toLowerCase().includes(f) || e.designation.toLowerCase().includes(f))
      .sort((a, b) => a.display_name.localeCompare(b.display_name));
  }, [employees, info.members, filter]);

  const setPermission = (change: Partial<GroupPermissionsView>) =>
    run(api.groups.update(id, { permissions: { ...info.permissions, ...change } }));

  return (
    <aside className="w-[320px] shrink-0 border-l border-base flex flex-col min-h-0">
      <div className="h-[64px] shrink-0 px-4 flex items-center gap-2 border-b border-base">
        <h2 className="flex-1 text-[15px] font-semibold">Group details</h2>
        <button
          type="button"
          title="Close"
          onClick={onClose}
          className="h-8 w-8 rounded-xl grid place-items-center text-muted hover:bg-[var(--surface-2)]"
        >
          <X size={16} />
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-4 flex flex-col gap-5">
        <section className="flex flex-col items-center text-center gap-2">
          <Avatar id={id} name={info.name} size={64} />
          {editing ? (
            <div className="w-full flex flex-col gap-2">
              <Input value={name} maxLength={80} onChange={(e) => setName(e.target.value)} placeholder="Group name" />
              <textarea
                value={description}
                maxLength={500}
                rows={3}
                onChange={(e) => setDescription(e.target.value)}
                placeholder="What this group is for"
                className="w-full rounded-xl px-3 py-2 text-sm bg-[var(--surface-solid)] border border-[var(--border-strong)] resize-none"
              />
              <div className="flex justify-end gap-2">
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    setEditing(false);
                    setName(info.name);
                    setDescription(info.description);
                  }}
                >
                  Cancel
                </Button>
                <Button
                  size="sm"
                  variant="primary"
                  disabled={!name.trim()}
                  onClick={() => {
                    const change: { name?: string; description?: string } = {};
                    if (name.trim() !== info.name) change.name = name.trim();
                    if (description.trim() !== info.description) change.description = description.trim();
                    if (change.name !== undefined || change.description !== undefined) run(api.groups.update(id, change));
                    setEditing(false);
                  }}
                >
                  <Check size={14} /> Save
                </Button>
              </div>
            </div>
          ) : (
            <>
              <div className="flex items-center gap-1.5">
                <span className="text-[16px] font-semibold break-words">{info.name}</span>
                {admin && (
                  <button
                    type="button"
                    title="Rename or change the description"
                    onClick={() => {
                      setName(info.name);
                      setDescription(info.description);
                      setEditing(true);
                    }}
                    className="h-7 w-7 rounded-md grid place-items-center text-muted hover:bg-[var(--surface-2)]"
                  >
                    <Pencil size={14} />
                  </button>
                )}
              </div>
              {info.description && <p className="text-[13px] text-muted selectable break-words">{info.description}</p>}
              {!inside && <Badge tone="warning">You are no longer a member</Badge>}
            </>
          )}
        </section>

        <section>
          <header className="flex items-center mb-1.5">
            <h3 className="flex-1 text-[12.5px] font-semibold text-muted uppercase tracking-wide">
              {info.members.length} member{info.members.length === 1 ? "" : "s"}
            </h3>
            {canInvite && (
              <Button size="sm" variant="ghost" onClick={() => setAdding((a) => !a)}>
                <UserPlus size={15} /> {adding ? "Done" : "Add"}
              </Button>
            )}
          </header>

          {adding && (
            <div className="mb-2 rounded-xl glass-2 p-2">
              <Input autoFocus placeholder="Name or employee ID" value={filter} onChange={(e) => setFilter(e.target.value)} />
              <div className="max-h-[180px] overflow-y-auto mt-1.5">
                {candidates.length === 0 && (
                  <div className="py-3 text-center text-[12.5px] text-muted">Nobody else to add.</div>
                )}
                {candidates.map((e) => (
                  <button
                    key={e.employee_id}
                    type="button"
                    onClick={() => run(api.groups.addMember(id, e.employee_id))}
                    className="w-full flex items-center gap-2.5 px-2 py-1.5 rounded-lg text-left hover:bg-[var(--surface-2)]"
                  >
                    <Avatar id={e.employee_id} name={e.display_name} size={28} />
                    <span className="flex-1 min-w-0 text-[13px] truncate">{e.display_name}</span>
                    <UserPlus size={14} className="text-muted" />
                  </button>
                ))}
              </div>
              <p className="mt-1.5 px-1 text-[11.5px] text-faint">
                {info.permissions.share_history_on_join
                  ? "People you add will see the earlier messages."
                  : "People you add will see only what is said from now on."}
              </p>
            </div>
          )}

          {info.members.map((m) => {
            const self = m.employee_id === me;
            return (
              <div key={m.employee_id} className="group/row flex items-center gap-2.5 px-1.5 py-1.5 rounded-lg hover:bg-[var(--surface-2)]">
                <Avatar
                  id={m.employee_id}
                  name={m.display_name}
                  size={32}
                  presence={self ? undefined : employeePresence(peers, m.employee_id)}
                />
                <span className="flex-1 min-w-0">
                  <span className="block text-[13px] font-medium truncate">
                    {m.display_name}
                    {self && <span className="text-faint font-normal"> (you)</span>}
                  </span>
                  <span className="block text-[11.5px] text-muted">
                    {(employees ?? []).find((e) => e.employee_id === m.employee_id)?.designation ?? ""}
                  </span>
                </span>
                {m.role === "admin" && <Badge tone="brand">Admin</Badge>}
                {admin && !self && (
                  <span className="hidden group-hover/row:flex items-center">
                    <button
                      type="button"
                      title={m.role === "admin" ? "Remove administrator role" : "Make administrator"}
                      onClick={() => run(api.groups.setAdmin(id, m.employee_id, m.role !== "admin"))}
                      className="h-7 w-7 rounded-md grid place-items-center text-muted hover:text-[var(--text)] hover:bg-[var(--surface)]"
                    >
                      {m.role === "admin" ? <ShieldOff size={15} /> : <ShieldCheck size={15} />}
                    </button>
                    <button
                      type="button"
                      title="Remove from the group"
                      onClick={() => run(api.groups.removeMember(id, m.employee_id))}
                      className="h-7 w-7 rounded-md grid place-items-center text-danger hover:bg-[var(--surface)]"
                    >
                      <UserMinus size={15} />
                    </button>
                  </span>
                )}
              </div>
            );
          })}
        </section>

        <section>
          <h3 className="text-[12.5px] font-semibold text-muted uppercase tracking-wide mb-1">Permissions</h3>
          <Toggle
            label="Members can post"
            description="When off, only administrators can send messages."
            checked={info.permissions.allow_member_post}
            disabled={!admin}
            onChange={(v) => setPermission({ allow_member_post: v })}
          />
          <Toggle
            label="Members can add people"
            checked={info.permissions.allow_member_invite}
            disabled={!admin}
            onChange={(v) => setPermission({ allow_member_invite: v })}
          />
          <Toggle
            label="New members see earlier messages"
            description="Applies to people added from now on."
            checked={info.permissions.share_history_on_join}
            disabled={!admin}
            onChange={(v) => setPermission({ share_history_on_join: v })}
          />
          {!admin && inside && <p className="text-[11.5px] text-faint mt-1">Only administrators can change these.</p>}
        </section>

        {inside && (
          <section>
            {confirmLeave ? (
              <div className="rounded-xl border border-danger/30 bg-danger/5 p-3">
                <p className="text-[13px]">
                  Leave <b>{info.name}</b>? You keep the messages you already have and receive nothing new. An
                  administrator can add you again.
                </p>
                <div className="mt-2.5 flex justify-end gap-2">
                  <Button size="sm" variant="ghost" onClick={() => setConfirmLeave(false)}>
                    Cancel
                  </Button>
                  <Button
                    size="sm"
                    variant="danger"
                    onClick={() => {
                      setConfirmLeave(false);
                      run(api.groups.removeMember(id, me));
                    }}
                  >
                    Leave group
                  </Button>
                </div>
              </div>
            ) : (
              <>
                <Button variant="danger" className="w-full" disabled={soleAdmin} onClick={() => setConfirmLeave(true)}>
                  <LogOut size={15} /> Leave group
                </Button>
                {soleAdmin && (
                  <p className="text-[11.5px] text-faint mt-1.5">
                    You are the only administrator. Make someone else an administrator before you leave.
                  </p>
                )}
              </>
            )}
          </section>
        )}
      </div>
    </aside>
  );
}
