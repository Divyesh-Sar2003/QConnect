import { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useNavigate } from "react-router";
import { clsx } from "clsx";
import { ArrowUpRight, Download, File as FileIcon, FolderDown, FolderOpen, Search, Settings, ShieldAlert } from "lucide-react";
import { PageHeader } from "../components/layout/PageHeader";
import { Badge, Button, EmptyState, Input } from "../components/ui";
import { SourceBadge } from "../components/chat/SourceBadge";
import { api, errorMessage } from "../lib/ipc";
import { formatBytes, plural } from "../lib/format";
import { pendingFilesTotal } from "../lib/chatList";
import type { ReceivedDirInfo, ReceivedFileView } from "../lib/types";
import { useChatStore } from "../stores/chat";
import { useNetworkStore } from "../stores/network";

/** What the list says about where a file is now. */
function condition(f: ReceivedFileView): { tone: "success" | "warning" | "danger" | "neutral"; text: string; hint: string } {
  if (f.missing)
    return {
      tone: "danger",
      text: "Missing",
      hint: "The file is no longer on this computer. It can be downloaded again while somebody who has it is reachable.",
    };
  if (f.copy_missing)
    return {
      tone: "warning",
      text: "Removed from the folder",
      hint: "The copy in Received Files was moved or deleted. The application still holds the file and can put it back.",
    };
  if (f.copy_error)
    return {
      tone: "warning",
      text: "Not copied",
      hint: `Could not copy to Received Files: ${f.copy_error}. The file is kept by the application.`,
    };
  return { tone: "success", text: "Saved", hint: f.location ?? "" };
}

/**
 * Received Files (docs/11 §6): every file this computer downloaded, with who sent
 * it, where and when, and the folder they are copied to. Changing the folder and the
 * switch for pictures are preferences and live in Settings (docs/11 §7).
 */
export function FilesView() {
  const [files, setFiles] = useState<ReceivedFileView[] | null>(null);
  const [dir, setDir] = useState<ReceivedDirInfo | null>(null);
  const [query, setQuery] = useState("");
  const [error, setError] = useState<string | null>(null);
  // The folder is a preference (Settings): read again when it changes.
  const downloadDir = useNetworkStore((s) => s.config?.ui.download_dir);
  // Something about a message or a transfer changed: the list may have too.
  const conversations = useChatStore((s) => s.conversations);
  const transfers = useChatStore((s) => s.transfers.length);
  const openChat = useChatStore((s) => s.open);
  const navigate = useNavigate();

  const load = useCallback(async () => {
    try {
      const [list, info] = await Promise.all([api.files.received(), api.files.receivedDir()]);
      setFiles(list);
      setDir(info);
    } catch (e) {
      setError(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, conversations, transfers, downloadDir]);

  const fail = (e: unknown) => setError(errorMessage(e));
  const act = (p: Promise<unknown>) => {
    setError(null);
    void p.then(() => load()).catch(fail);
  };

  // Requests nobody has answered yet: they are answered in their conversations.
  const waiting = useMemo(() => conversations.filter((c) => !c.is_notes && (c.pending_files ?? 0) > 0), [conversations]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = files ?? [];
    return q ? list.filter((f) => f.name.toLowerCase().includes(q)) : list;
  }, [files, query]);

  const goTo = (f: ReceivedFileView) => {
    void openChat(f.conversation_id, f.message_id);
    void navigate("/messages/all");
  };

  return (
    <div className="flex-1 flex flex-col min-w-0" data-testid="received-files">
      <PageHeader
        title="Received Files"
        subtitle="Files you accepted on this computer. Each was checked against its SHA-256 before it was saved."
        actions={
          <Button size="sm" onClick={() => act(api.files.openReceivedFolder())}>
            <FolderOpen size={15} /> Open Received Files folder
          </Button>
        }
      />
      <div className="flex-1 overflow-y-auto px-6 py-4 flex flex-col gap-4">
        {/* Where they go and whether pictures are asked about are preferences: in Settings. */}
        <div className="glass-2 rounded-[var(--radius-tile)] px-4 py-3 flex items-center gap-3 min-w-0">
          <FolderDown size={18} className="shrink-0 text-muted" />
          <div className="flex-1 min-w-0">
            <div className="text-[12px] text-muted">Saved to</div>
            <div className="text-[13px] font-medium break-all selectable" data-testid="download-dir">
              {dir?.path ?? "…"}
            </div>
          </div>
          <Link
            to="/settings"
            title="Change the folder, or accept pictures without asking"
            className="shrink-0 inline-flex items-center gap-2 h-8 px-3 rounded-xl text-[13px] font-medium text-[var(--text-muted)] hover:text-[var(--text)] hover:bg-[var(--surface-2)] whitespace-nowrap"
          >
            <Settings size={15} /> File settings
          </Link>
        </div>

        {waiting.length > 0 && (
          <div
            role="status"
            data-testid="pending-file-requests"
            className="rounded-[var(--radius-tile)] border border-warning/30 bg-warning/10 px-4 py-3 flex flex-wrap items-center gap-2 text-[13px]"
          >
            <span className="font-medium">
              {plural(pendingFilesTotal(waiting), "file")} waiting for your answer in
            </span>
            {waiting.map((c) => (
              <button
                key={c.conversation_id}
                type="button"
                onClick={() => {
                  void openChat(c.conversation_id);
                  void navigate("/messages/all");
                }}
                className="h-7 px-2.5 rounded-full border border-[var(--border-strong)] bg-[var(--surface-solid)] text-[12.5px] font-medium hover:border-brand-500 hover:text-brand-500 max-w-[220px] truncate"
              >
                {c.display_title} · {c.pending_files}
              </button>
            ))}
          </div>
        )}

        {error && (
          <div role="alert" className="rounded-xl border border-danger/25 bg-danger/10 text-danger text-[13px] px-3 py-2">
            {error}
          </div>
        )}

        <div className="relative max-w-sm">
          <Search size={15} className="absolute left-3 top-1/2 -translate-y-1/2 text-faint" />
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search by file name"
            aria-label="Search received files by name"
            className="pl-9"
          />
        </div>

        {files != null && files.length === 0 ? (
          <EmptyState
            icon={<FolderDown size={40} strokeWidth={1.5} />}
            title="No received files yet"
            description="When someone sends you a file, you are asked first. Files you accept are listed here and copied to the folder above."
          />
        ) : files != null && shown.length === 0 ? (
          <div className="text-[13px] text-muted px-1">No received file has "{query.trim()}" in its name.</div>
        ) : (
          <ul className="flex flex-col gap-1.5" data-testid="received-list">
            {shown.map((f) => {
              const c = condition(f);
              const here = !f.missing;
              return (
                <li
                  key={`${f.message_id}:${f.attachment_id}`}
                  data-file={f.name}
                  className="flex items-center gap-3 px-3 py-2.5 rounded-xl border border-[var(--border)] hover:bg-[var(--surface-2)]"
                >
                  <span
                    className={clsx(
                      "h-10 w-10 shrink-0 rounded-lg grid place-items-center",
                      f.is_program ? "bg-warning/20 text-warning" : "bg-brand-500/12 text-brand-500",
                    )}
                  >
                    {f.is_program ? <ShieldAlert size={20} /> : <FileIcon size={20} />}
                  </span>
                  <span className="flex-1 min-w-0">
                    <span className="flex items-center gap-2 min-w-0">
                      <span className="text-sm font-medium truncate selectable" title={f.name}>
                        {f.name}
                      </span>
                      <span title={c.hint} className="shrink-0">
                        <Badge tone={c.tone}>{c.text}</Badge>
                      </span>
                    </span>
                    <span className="flex items-center gap-1.5 min-w-0 text-[12.5px] text-muted">
                      <span className="truncate">
                        {formatBytes(f.size)} · from {f.sender_name} · {f.conversation_title}
                      </span>
                      <SourceBadge source={f.source} />
                      <span className="shrink-0 text-faint">
                        · {f.downloaded_ms ? new Date(f.downloaded_ms).toLocaleString() : ""}
                      </span>
                    </span>
                  </span>
                  <span className="shrink-0 flex items-center gap-1">
                    {(f.missing || f.copy_missing) && (
                      <Button
                        size="sm"
                        title={c.hint}
                        onClick={() => act(api.files.restoreReceived(f.message_id, f.attachment_id))}
                      >
                        <Download size={14} /> Download again
                      </Button>
                    )}
                    {here && !f.is_program && (
                      <Button size="sm" variant="ghost" onClick={() => act(api.files.open(f.message_id, f.attachment_id))}>
                        Open
                      </Button>
                    )}
                    {here && (
                      <Button
                        size="sm"
                        variant="ghost"
                        title={f.location ?? undefined}
                        onClick={() => act(api.files.reveal(f.message_id, f.attachment_id))}
                      >
                        <FolderOpen size={14} /> Show in folder
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={!f.can_jump}
                      title={
                        f.can_jump
                          ? "Show the message in its conversation"
                          : "The message is no longer shown on this computer"
                      }
                      onClick={() => goTo(f)}
                    >
                      <ArrowUpRight size={14} /> Go to message
                    </Button>
                  </span>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}
