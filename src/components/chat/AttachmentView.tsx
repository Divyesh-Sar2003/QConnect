import { clsx } from "clsx";
import { useState } from "react";
import {
  Check,
  ChevronDown,
  Download,
  File as FileIcon,
  FileArchive,
  FileAudio,
  FileImage,
  FileText,
  FileVideo,
  FolderOpen,
  Pause,
  Play,
  RotateCw,
  ShieldAlert,
  X,
} from "lucide-react";
import { api, errorMessage } from "../../lib/ipc";
import { formatBytes } from "../../lib/format";
import {
  STAGE_LABEL,
  fileKind,
  fileStage,
  keptLine,
  percent,
  progressLine,
  recipientActions,
  senderDetails,
  senderLine,
  tally,
  type FileAction,
  type FileStage,
} from "../../lib/fileTransfer";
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

const NO_ONE: string[] = [];
const sameName = (id: string) => id;

/**
 * One file of a message (docs/11 §6). Only its description travels with the
 * message. For whoever receives it, it is a request: nothing is fetched until they
 * accept; then the bytes come from a computer that has them and are checked
 * against the message before the file counts as received. For whoever sent it, the
 * bubble says what the recipients answered.
 */
export function AttachmentView({
  a,
  mine,
  senderName,
  recipients = NO_ONE,
  nameOf = sameName,
}: {
  a: AttachmentRow;
  mine: boolean;
  /** Who sent the message, for the wording of a request. */
  senderName?: string;
  /** Everybody else in the conversation (employee ids): whose answers the sender waits for. */
  recipients?: string[];
  /** Display name of an employee; an employee id is never shown. */
  nameOf?: (employeeId: string) => string;
}) {
  // A transfer belongs to one request: the same file in another message is another.
  const transfer = useChatStore((s) =>
    s.transfers.find((t) => t.attachment_id === a.attachment_id && t.message_id === a.message_id),
  );
  const setError = useChatStore((s) => s.setError);
  const [details, setDetails] = useState(false);
  const fail = (e: unknown) => setError(errorMessage(e));

  const program = isProgram(a);
  const local = a.state === "local";
  const stage: FileStage = fileStage({ mine, file: a, transfer, recipients });
  // The sender's side: the file is here and the bubble reports the answers.
  const sending = mine && local;
  const actions = sending ? [] : recipientActions(stage);
  const done = transfer?.done_bytes ?? a.partial_bytes;
  const pct = percent(done, a.size);
  // The content is not what the sender said it was.
  const disguised = local && a.mime_sniffed != null && PROGRAM_TYPES.has(a.mime_sniffed) && !EXECUTABLE.has(
    (a.name.split(".").pop() ?? "").toLowerCase(),
  );

  const accept = () => void api.files.download(a.message_id, a.attachment_id).catch(fail);
  const decline = () => void api.files.decline(a.message_id, a.attachment_id).catch(fail);
  const pause = () => void api.files.pause(a.attachment_id).catch(fail);
  const cancel = () => void api.files.cancel(a.attachment_id, a.message_id).catch(fail);
  const open = () => void api.files.open(a.message_id, a.attachment_id).catch(fail);
  const reveal = () => void api.files.reveal(a.message_id, a.attachment_id).catch(fail);
  // A click on the file itself: open what is here (a program is only shown in its folder).
  const primary = local ? (program ? reveal : open) : undefined;

  const answers = tally(a.responses, recipients);
  const several = recipients.length > 1;
  const who = senderName ?? "The sender";

  let status: string;
  if (sending) {
    const line = senderLine(answers, nameOf);
    status = line ? `${formatBytes(a.size)} · ${line}` : formatBytes(a.size);
  } else {
    switch (stage) {
      case "waiting":
        status = `${fileKind(a.name, a.mime)} · ${formatBytes(a.size)}`;
        break;
      case "accepted":
        status = "Accepted · waiting for a free slot";
        break;
      case "transferring":
        status = progressLine(done, a.size, transfer?.bytes_per_sec ?? 0);
        break;
      case "paused":
        status = ["Paused", keptLine(a.partial_bytes, a.size)].filter(Boolean).join(" · ");
        break;
      case "interrupted":
        status = ["Interrupted", keptLine(a.partial_bytes, a.size)].filter(Boolean).join(" · ");
        break;
      case "failed":
        status = "Failed: nobody reachable had a copy that matches";
        break;
      case "declined":
        status = `You declined this file · ${formatBytes(a.size)}`;
        break;
      case "cancelled":
        status = `Cancelled · ${formatBytes(a.size)}`;
        break;
      default:
        status = program ? "Program or script: not opened from here" : formatBytes(a.size);
    }
  }

  const Icon = iconFor(a);
  const subtle = mine ? "text-white/75" : "text-muted";
  const showBar = stage === "transferring" || stage === "accepted" || stage === "paused" || stage === "interrupted";
  const picture = a.thumb && !program;

  const label: Record<FileAction, string> = {
    accept: stage === "declined" ? "Accept anyway" : stage === "cancelled" ? "Accept again" : "Accept",
    decline: "Decline",
    pause: "Pause",
    resume: "Resume",
    cancel: "Cancel",
    retry: "Try again",
    open: program ? "Show in folder" : "Open",
  };
  const hint: Record<FileAction, string> = {
    accept: "Fetch the file from the sender's computer and check it",
    decline: "Do not fetch it. The sender is told; you can still accept it later",
    pause: "Stop for now; what has arrived is kept",
    resume: "Continue from what has arrived",
    cancel: "Stop and discard what has arrived",
    retry: a.partial_bytes > 0 ? "Continue from what has arrived" : "Fetch it again",
    open: program ? "Show in folder" : "Open",
  };
  const run: Record<FileAction, () => void> = {
    accept,
    decline,
    pause,
    resume: accept,
    cancel,
    retry: accept,
    open: program ? reveal : open,
  };
  const glyph: Record<FileAction, React.ReactNode> = {
    accept: <Download size={13} />,
    decline: <X size={13} />,
    pause: <Pause size={13} />,
    resume: <Play size={13} />,
    cancel: <X size={13} />,
    retry: <RotateCw size={13} />,
    open: <FolderOpen size={13} />,
  };
  // "Open" is the click on the file itself; the row of buttons is for the rest.
  const buttons = actions.filter((x) => x !== "open");

  return (
    <div
      data-file-stage={stage}
      className={clsx(
        "mb-1.5 w-[300px] max-w-full rounded-xl",
        picture ? "overflow-hidden" : "px-3 py-2.5",
        mine ? "bg-white/15" : "bg-[var(--surface-2)] border border-[var(--border)]",
      )}
    >
      {/* Images show the sender's small preview, which came with the message itself. */}
      {picture && (
        <button
          type="button"
          onClick={primary}
          disabled={!primary}
          title={local ? "Open" : undefined}
          className="block w-full focus-visible:outline-2 disabled:cursor-default"
        >
          <img
            src={a.thumb ?? undefined}
            alt={a.name}
            draggable={false}
            className={clsx("block max-h-[220px] w-full object-cover", !local && "opacity-70")}
            style={a.width && a.height ? { aspectRatio: `${a.width} / ${a.height}` } : undefined}
          />
        </button>
      )}
      <div className={clsx(picture && "px-3 py-2.5")}>
        {!sending && stage === "waiting" && (
          <div className={clsx("mb-1.5 text-[12px]", subtle)}>{who} wants to send you a file</div>
        )}
        <div className="flex items-center gap-2.5">
          {!picture && (
            <button
              type="button"
              onClick={primary}
              disabled={!primary}
              title={local ? (program ? "Show in folder" : "Open") : STAGE_LABEL[stage]}
              className={clsx(
                "h-10 w-10 shrink-0 rounded-lg grid place-items-center disabled:cursor-default",
                program ? "bg-warning/20 text-warning" : mine ? "bg-white/20" : "bg-brand-500/12 text-brand-500",
              )}
            >
              <Icon size={20} />
            </button>
          )}
          <div className="flex-1 min-w-0">
            <div className="text-[13px] font-medium truncate selectable" title={a.name}>
              {a.name}
            </div>
            {/* Warnings and failures are shown in full; sizes and progress on one line. */}
            <div
              data-testid="file-status"
              className={clsx(
                "text-[11.5px]",
                !sending && (stage === "failed" || stage === "interrupted")
                  ? mine
                    ? "text-white"
                    : "text-danger"
                  : local && program && !sending
                    ? "text-warning"
                    : clsx(subtle, "truncate"),
              )}
              title={status}
            >
              {status}
            </div>
          </div>
          {local && (
            <Action title="Show in folder" onClick={reveal} mine={mine}>
              <FolderOpen size={16} />
            </Action>
          )}
          {sending && several && (
            <Action title="Who accepted, received or declined it" onClick={() => setDetails((d) => !d)} mine={mine}>
              <ChevronDown size={16} className={clsx("transition-transform", details && "rotate-180")} />
            </Action>
          )}
        </div>

        {!sending && showBar && (
          <div
            role="progressbar"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={pct}
            className={clsx("mt-2 h-1 rounded-full overflow-hidden", mine ? "bg-white/25" : "bg-[var(--border-strong)]")}
          >
            <div
              className={clsx(
                "h-full rounded-full transition-[width] duration-150",
                stage === "transferring" ? (mine ? "bg-white" : "bg-brand-500") : mine ? "bg-white/60" : "bg-[var(--text-faint)]",
              )}
              style={{ width: `${pct}%` }}
            />
          </div>
        )}

        {!sending && (stage === "failed" || stage === "interrupted") && a.transfer_error && (
          <div className={clsx("mt-1.5 text-[11.5px] break-words", subtle)}>{a.transfer_error}</div>
        )}

        {buttons.length > 0 && (
          <div className="mt-2 flex flex-wrap gap-1.5">
            {buttons.map((x, i) => (
              <button
                key={x}
                type="button"
                title={hint[x]}
                onClick={run[x]}
                data-file-action={x}
                className={clsx(
                  "h-7 px-2.5 rounded-lg inline-flex items-center gap-1.5 text-[12px] font-medium",
                  i === 0 && x !== "cancel" && x !== "pause"
                    ? mine
                      ? "bg-white text-brand-600 hover:bg-white/90"
                      : "bg-brand-500 text-white hover:bg-brand-600"
                    : mine
                      ? "bg-white/15 hover:bg-white/25"
                      : "border border-[var(--border-strong)] text-muted hover:text-[var(--text)] hover:bg-[var(--surface)]",
                )}
              >
                {glyph[x]}
                {label[x]}
              </button>
            ))}
          </div>
        )}

        {sending && several && details && (
          <ul className={clsx("mt-2 flex flex-col gap-0.5 text-[11.5px]", subtle)} data-testid="file-answers">
            {senderDetails(answers, nameOf).map((row) => (
              <li key={row.label} className="break-words">
                <span className="font-medium">{row.label}:</span> {row.who}
              </li>
            ))}
          </ul>
        )}

        {/* The file is here; only the copy for the user could not be made. */}
        {local && !sending && a.copy_error && (
          <div className={clsx("mt-2 text-[11.5px] break-words", mine ? "text-white" : "text-warning")}>
            Could not copy to Received Files: {a.copy_error}. The file is kept by the application: "Show in folder"
            leads to it.
          </div>
        )}
        {local && !sending && a.received_path && (
          <div className={clsx("mt-1.5 flex items-center gap-1 text-[11px]", subtle)}>
            <Check size={12} className="shrink-0" /> Saved to Received Files
          </div>
        )}
        {disguised && (
          <div className="mt-2 flex items-start gap-1.5 text-[11.5px] text-warning">
            <ShieldAlert size={13} className="mt-0.5 shrink-0" />
            This file is a program although its name says otherwise.
          </div>
        )}
      </div>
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
