import { clsx } from "clsx";
import {
  Download,
  File as FileIcon,
  FileArchive,
  FileAudio,
  FileImage,
  FileText,
  FileVideo,
  FolderOpen,
  RotateCw,
  ShieldAlert,
  X,
} from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { formatBytes } from "../../lib/format";
import type { AttachmentRow } from "../../lib/types";
import { useChatStore } from "../../stores/chat";

/** Extensions that run code when opened; mirrors the list enforced by the core. */
const EXECUTABLE = new Set([
  "exe", "msi", "bat", "cmd", "ps1", "sh", "app", "dmg", "deb", "rpm", "scr", "com", "js", "vbs", "jar", "apk",
  "pif", "lnk", "reg", "hta", "wsf", "msc", "cpl", "dll", "command", "pkg", "appimage", "run", "desktop",
]);
const PROGRAM_TYPES = new Set([
  "application/vnd.microsoft.portable-executable",
  "application/x-executable",
  "application/x-mach-binary",
  "application/x-msdownload",
  "application/x-msi",
  "application/vnd.android.package-archive",
  "application/java-archive",
  "application/x-sh",
  "application/x-shellscript",
]);

/** A program or script by its name as sent, or by what its content turned out to be. */
export function isProgram(a: AttachmentRow): boolean {
  const ext = a.name.includes(".") ? (a.name.split(".").pop() ?? "").toLowerCase() : "";
  return EXECUTABLE.has(ext) || (a.mime_sniffed != null && PROGRAM_TYPES.has(a.mime_sniffed));
}

function iconFor(a: AttachmentRow) {
  const mime = a.mime_sniffed ?? a.mime;
  if (isProgram(a)) return ShieldAlert;
  if (mime.startsWith("image/")) return FileImage;
  if (mime.startsWith("video/")) return FileVideo;
  if (mime.startsWith("audio/")) return FileAudio;
  if (mime.startsWith("text/") || mime === "application/pdf") return FileText;
  if (/zip|compressed|tar|rar|7z/.test(mime)) return FileArchive;
  return FileIcon;
}

/**
 * One file of a message. Only its description travels with the message; the bytes
 * are fetched from a device that has them and checked against the message before
 * the file counts as received.
 */
export function AttachmentView({ a, mine }: { a: AttachmentRow; mine: boolean }) {
  const transfer = useChatStore((s) => s.transfers.find((t) => t.attachment_id === a.attachment_id));
  const setError = useChatStore((s) => s.setError);
  const fail = (e: unknown) => setError(errorMessage(e));

  const program = isProgram(a);
  const local = a.state === "local";
  const busy = a.state === "downloading" || !!transfer;
  const done = transfer?.done_bytes ?? 0;
  const pct = a.size > 0 ? Math.min(100, Math.round((done / a.size) * 100)) : 0;
  // The content is not what the sender said it was.
  const disguised = local && a.mime_sniffed != null && PROGRAM_TYPES.has(a.mime_sniffed) && !EXECUTABLE.has(
    (a.name.split(".").pop() ?? "").toLowerCase(),
  );

  const download = () => void api.files.download(a.message_id, a.attachment_id).catch(fail);
  const open = () => void api.files.open(a.message_id, a.attachment_id).catch(fail);
  const reveal = () => void api.files.reveal(a.message_id, a.attachment_id).catch(fail);
  const cancel = () => void api.files.cancel(a.attachment_id).catch(fail);
  const primary = local ? (program ? reveal : open) : busy ? undefined : download;

  const status = busy
    ? transfer?.state === "queued"
      ? "Waiting for a free slot"
      : `${formatBytes(done)} of ${formatBytes(a.size)} · ${pct}%${
          transfer && transfer.bytes_per_sec > 0 ? ` · ${formatBytes(transfer.bytes_per_sec)}/s` : ""
        }`
    : a.state === "failed"
      ? "Could not be fetched: nobody reachable had a matching copy"
      : local
        ? program
          ? "Program or script: not opened from here"
          : formatBytes(a.size)
        : `${formatBytes(a.size)} · not downloaded`;

  const Icon = iconFor(a);
  const subtle = mine ? "text-white/75" : "text-muted";

  // Images show the sender's small preview until the file itself is here.
  if (a.thumb && !program) {
    return (
      <div className="relative mb-1.5 max-w-[280px]">
        <button
          type="button"
          onClick={primary}
          title={local ? "Open" : busy ? undefined : "Download"}
          className="block rounded-xl overflow-hidden focus-visible:outline-2"
        >
          <img
            src={a.thumb}
            alt={a.name}
            draggable={false}
            className={clsx("block max-h-[220px] w-auto", !local && "opacity-80")}
            style={a.width && a.height ? { aspectRatio: `${a.width} / ${a.height}` } : undefined}
          />
        </button>
        {!local && (
          <div className="absolute inset-0 grid place-items-center pointer-events-none">
            <span className="pointer-events-auto flex items-center gap-1.5 rounded-full bg-black/60 text-white text-[12px] px-3 py-1.5">
              {busy ? (
                <>
                  {transfer?.state === "queued" ? "Waiting…" : `${pct}%`}
                  <button type="button" title="Cancel" onClick={cancel} className="ml-1 grid place-items-center">
                    <X size={14} />
                  </button>
                </>
              ) : (
                <button type="button" onClick={download} className="flex items-center gap-1.5">
                  {a.state === "failed" ? <RotateCw size={14} /> : <Download size={14} />}
                  {a.state === "failed" ? "Try again" : formatBytes(a.size)}
                </button>
              )}
            </span>
          </div>
        )}
        <div className={clsx("mt-1 flex items-center gap-2 text-[11.5px]", subtle)}>
          <span className="flex-1 min-w-0 truncate" title={a.name}>
            {a.name}
          </span>
          {local && (
            <button type="button" title="Show in folder" onClick={reveal} className="grid place-items-center">
              <FolderOpen size={13} />
            </button>
          )}
        </div>
      </div>
    );
  }

  return (
    <div
      className={clsx(
        "mb-1.5 w-[280px] max-w-full rounded-xl px-3 py-2.5",
        mine ? "bg-white/15" : "bg-[var(--surface-2)] border border-[var(--border)]",
      )}
    >
      <div className="flex items-center gap-2.5">
        <button
          type="button"
          onClick={primary}
          disabled={!primary}
          title={local ? (program ? "Show in folder" : "Open") : "Download"}
          className={clsx(
            "h-10 w-10 shrink-0 rounded-lg grid place-items-center",
            program ? "bg-warning/20 text-warning" : mine ? "bg-white/20" : "bg-brand-500/12 text-brand-500",
          )}
        >
          <Icon size={20} />
        </button>
        <div className="flex-1 min-w-0">
          <div className="text-[13px] font-medium truncate selectable" title={a.name}>
            {a.name}
          </div>
          {/* Warnings and failures are shown in full; sizes and progress on one line. */}
          <div
            className={clsx(
              "text-[11.5px]",
              a.state === "failed" ? "text-danger" : local && program ? "text-warning" : clsx(subtle, "truncate"),
            )}
            title={status}
          >
            {status}
          </div>
        </div>
        {busy ? (
          <Action title="Cancel (what has arrived is kept)" onClick={cancel} mine={mine}>
            <X size={16} />
          </Action>
        ) : local ? (
          <Action title="Show in folder" onClick={reveal} mine={mine}>
            <FolderOpen size={16} />
          </Action>
        ) : (
          <Action title={a.state === "failed" ? "Try again" : "Download"} onClick={download} mine={mine}>
            {a.state === "failed" ? <RotateCw size={16} /> : <Download size={16} />}
          </Action>
        )}
      </div>
      {busy && (
        <div className={clsx("mt-2 h-1 rounded-full overflow-hidden", mine ? "bg-white/25" : "bg-[var(--border-strong)]")}>
          <div
            className={clsx("h-full rounded-full transition-[width] duration-150", mine ? "bg-white" : "bg-brand-500")}
            style={{ width: `${pct}%` }}
          />
        </div>
      )}
      {disguised && (
        <div className="mt-2 flex items-start gap-1.5 text-[11.5px] text-warning">
          <ShieldAlert size={13} className="mt-0.5 shrink-0" />
          This file is a program although its name says otherwise.
        </div>
      )}
    </div>
  );
}

function Action({
  title,
  onClick,
  mine,
  children,
}: {
  title: string;
  onClick: () => void;
  mine: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      onClick={onClick}
      className={clsx(
        "h-8 w-8 shrink-0 rounded-lg grid place-items-center",
        mine ? "hover:bg-white/20" : "text-muted hover:text-[var(--text)] hover:bg-[var(--surface)]",
      )}
    >
      {children}
    </button>
  );
}
