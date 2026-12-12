/**
 * Where a file stands, for both sides of a transfer (round H, stage 6), and how its
 * progress reads. Kept free of the DOM so that it can be tested with `node --test`.
 *
 * One model: Preparing → Waiting for acceptance → Accepted → Transferring →
 * Completed, and beside that line Paused, Declined, Cancelled, Failed and
 * Interrupted. The recipient's stage comes from what this computer holds and is
 * doing; the sender's from what the recipients answered (signed events), because a
 * sender cannot see another computer's progress.
 */
import { formatBytes } from "./format.ts";

export type FileStage =
  | "preparing"
  | "waiting"
  | "accepted"
  | "transferring"
  | "paused"
  | "completed"
  | "declined"
  | "cancelled"
  | "failed"
  | "interrupted";

export const STAGE_LABEL: Record<FileStage, string> = {
  preparing: "Preparing",
  waiting: "Waiting for acceptance",
  accepted: "Accepted",
  transferring: "Transferring",
  paused: "Paused",
  completed: "Completed",
  declined: "Declined",
  cancelled: "Cancelled",
  failed: "Failed",
  interrupted: "Interrupted",
};

/** What the rules need to know about a file of a message. */
export interface FileFacts {
  /** The attachment's state on this computer. */
  state: string;
  responses: { employee_id: string; status: string }[];
}

/** A transfer running on this computer. */
export interface TransferFacts {
  state: string;
  done_bytes: number;
  total_bytes: number;
  bytes_per_sec: number;
}

export interface StageInput {
  /** This employee sent the message. */
  mine: boolean;
  /** The file is still being copied and hashed before its message exists. */
  preparing?: boolean;
  file?: FileFacts | null;
  transfer?: TransferFacts | null;
  /** Everybody else in the conversation (employee ids); for the sender's side. */
  recipients?: string[];
}

/** Who answered what, and who has not answered. */
export interface Tally {
  completed: string[];
  accepted: string[];
  declined: string[];
  failed: string[];
  cancelled: string[];
  waiting: string[];
}

/**
 * The answers sorted by what they say. Somebody who is in the conversation and
 * has not answered is waiting; an answer of somebody who has since left still
 * counts under what they said.
 */
export function tally(responses: { employee_id: string; status: string }[], recipients: string[]): Tally {
  const out: Tally = { completed: [], accepted: [], declined: [], failed: [], cancelled: [], waiting: [] };
  const answered = new Set<string>();
  for (const r of responses) {
    if (answered.has(r.employee_id)) continue;
    const bucket =
      r.status === "completed" || r.status === "accepted" || r.status === "declined" || r.status === "failed" || r.status === "cancelled"
        ? out[r.status]
        : null;
    if (!bucket) continue;
    answered.add(r.employee_id);
    bucket.push(r.employee_id);
  }
  for (const id of recipients) if (!answered.has(id)) out.waiting.push(id);
  return out;
}

function recipientStage(file: FileFacts, transfer: TransferFacts | null | undefined): FileStage {
  if (file.state === "local") return "completed";
  // A transfer that is running says more than the stored state.
  if (transfer) return transfer.state === "active" ? "transferring" : "accepted";
  switch (file.state) {
    case "downloading":
      return "accepted";
    case "paused":
      return "paused";
    case "interrupted":
      return "interrupted";
    case "declined":
      return "declined";
    case "cancelled":
      return "cancelled";
    case "failed":
      return "failed";
    default:
      return "waiting";
  }
}

function senderStage(t: Tally): FileStage {
  const everyone = t.completed.length + t.accepted.length + t.declined.length + t.failed.length + t.cancelled.length + t.waiting.length;
  if (everyone === 0) return "completed"; // nobody to send it to (Notes to Self)
  if (t.completed.length === everyone) return "completed";
  if (t.accepted.length > 0 || t.completed.length > 0) return "accepted";
  if (t.waiting.length > 0) return "waiting";
  // Everybody answered and nobody has or is getting it.
  if (t.failed.length > 0) return "failed";
  if (t.declined.length > 0) return "declined";
  return "cancelled";
}

/** The stage of a file, on whichever side this computer is. */
export function fileStage(input: StageInput): FileStage {
  if (input.preparing || !input.file) return "preparing";
  if (!input.mine) return recipientStage(input.file, input.transfer);
  // One's own file that this computer does not hold (sent from another computer
  // of the same employee): it is a file to receive like any other.
  if (input.file.state !== "local") return recipientStage(input.file, input.transfer);
  return senderStage(tally(input.file.responses, input.recipients ?? []));
}

/** What the recipient can do in a stage, in the order the buttons are shown. */
export type FileAction = "accept" | "decline" | "pause" | "resume" | "cancel" | "retry" | "open";

export function recipientActions(stage: FileStage): FileAction[] {
  switch (stage) {
    case "waiting":
      return ["accept", "decline"];
    case "accepted":
      // Waiting for a free slot: nothing to pause yet.
      return ["cancel"];
    case "transferring":
      return ["pause", "cancel"];
    case "paused":
      return ["resume", "cancel"];
    case "interrupted":
    case "failed":
      return ["retry", "cancel"];
    case "declined":
    case "cancelled":
      return ["accept"];
    case "completed":
      return ["open"];
    default:
      return [];
  }
}

function names(ids: string[], nameOf: (id: string) => string): string {
  const list = ids.map(nameOf);
  if (list.length <= 2) return list.join(" and ");
  return `${list.slice(0, 2).join(", ")} and ${list.length - 2} more`;
}

/**
 * What the sender's bubble says. In a direct conversation the one answer, by
 * name; with several recipients the counts (the names are in the details).
 */
export function senderLine(t: Tally, nameOf: (id: string) => string): string {
  const total = t.completed.length + t.accepted.length + t.declined.length + t.failed.length + t.cancelled.length + t.waiting.length;
  if (total === 0) return "";
  if (total === 1) {
    if (t.completed.length) return `Received by ${nameOf(t.completed[0])}`;
    if (t.accepted.length) return `Accepted by ${nameOf(t.accepted[0])}`;
    if (t.declined.length) return `Declined by ${nameOf(t.declined[0])}`;
    if (t.failed.length) return `Failed for ${nameOf(t.failed[0])}`;
    if (t.cancelled.length) return `Cancelled by ${nameOf(t.cancelled[0])}`;
    return `Waiting for ${nameOf(t.waiting[0])} to accept`;
  }
  const parts: string[] = [];
  if (t.completed.length) parts.push(`${t.completed.length} received`);
  if (t.accepted.length) parts.push(`${t.accepted.length} accepted`);
  if (t.declined.length) parts.push(`${t.declined.length} declined`);
  if (t.failed.length) parts.push(`${t.failed.length} failed`);
  if (t.cancelled.length) parts.push(`${t.cancelled.length} cancelled`);
  if (t.waiting.length) parts.push(`${t.waiting.length} waiting`);
  return parts.join(" · ");
}

/** The lines of the details for several recipients: who, under what they answered. */
export function senderDetails(t: Tally, nameOf: (id: string) => string): { label: string; who: string }[] {
  const rows: { label: string; who: string }[] = [];
  const add = (label: string, ids: string[]) => {
    if (ids.length) rows.push({ label, who: ids.map(nameOf).join(", ") });
  };
  add("Received", t.completed);
  add("Accepted", t.accepted);
  add("Declined", t.declined);
  add("Failed", t.failed);
  add("Cancelled", t.cancelled);
  add("Waiting", t.waiting);
  return rows;
}

/** "Asha wants to send you 3 files", or the plain count when they are from several people. */
export function pendingSummary(senders: string[], nameOf: (id: string) => string): string {
  const n = senders.length;
  if (n === 0) return "";
  const files = n === 1 ? "1 file" : `${n} files`;
  const who = [...new Set(senders)];
  if (who.length === 1) return `${nameOf(who[0])} wants to send you ${files}`;
  return `${names(who, nameOf)} want to send you ${files}`;
}

/* ------------------------------------------------------------- progress */

/** Whole percent done, 0–100; 0 for a file of unknown or zero size. */
export function percent(done: number, total: number): number {
  if (!(total > 0) || !(done > 0)) return 0;
  return Math.min(100, Math.floor((done / total) * 100));
}

/**
 * Seconds left at the measured speed. `null` when that cannot be said: no speed
 * yet, a stalled transfer, nothing left, or numbers that make no sense.
 */
export function etaSeconds(total: number, done: number, bytesPerSec: number): number | null {
  if (!Number.isFinite(total) || !Number.isFinite(done) || !Number.isFinite(bytesPerSec)) return null;
  if (bytesPerSec <= 0 || total <= 0 || done < 0 || done >= total) return null;
  const secs = Math.ceil((total - done) / bytesPerSec);
  // More than a day is not an estimate anybody can use.
  return secs > 86_400 ? null : secs;
}

/** "8 s", "1 min 20 s", "2 h 5 min"; rounded to what is worth reading. */
export function formatEta(secs: number | null): string {
  if (secs == null || !Number.isFinite(secs) || secs < 0) return "";
  if (secs < 1) return "1 s";
  if (secs < 60) return `${Math.round(secs)} s`;
  if (secs < 3600) {
    const m = Math.floor(secs / 60);
    // Under ten minutes the seconds still matter, in steps of ten.
    const s = Math.round((secs % 60) / 10) * 10;
    if (m >= 10 || s === 0) return `${m} min`;
    if (s === 60) return `${m + 1} min`;
    return `${m} min ${s} s`;
  }
  const h = Math.floor(secs / 3600);
  const m = Math.round((secs % 3600) / 60);
  if (m === 60) return `${h + 1} h`;
  return m === 0 ? `${h} h` : `${h} h ${m} min`;
}

/** "1.2 MB/s"; empty while there is no measurement. */
export function formatSpeed(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return "";
  return `${formatBytes(Math.round(bytesPerSec))}/s`;
}

/**
 * "1.2 MB of 6.0 MB · 20% · 800 KB/s · 6 s left". The speed and the time are left
 * out while they are not known, rather than shown as nonsense.
 */
export function progressLine(done: number, total: number, bytesPerSec: number): string {
  const parts = [`${formatBytes(Math.max(0, done))} of ${formatBytes(Math.max(0, total))}`, `${percent(done, total)}%`];
  const speed = formatSpeed(bytesPerSec);
  if (speed) parts.push(speed);
  const eta = formatEta(etaSeconds(total, done, bytesPerSec));
  if (eta) parts.push(`${eta} left`);
  return parts.join(" · ");
}

/** "1.2 MB of 6.0 MB kept": what a paused or interrupted transfer continues from. */
export function keptLine(partial: number, total: number): string {
  if (!(partial > 0)) return "";
  return `${formatBytes(Math.min(partial, total))} of ${formatBytes(total)} kept`;
}

/** "PDF document", "Picture", "ZIP archive": the kind of a file as a request names it. */
export function fileKind(name: string, mime: string): string {
  const ext = name.includes(".") ? (name.split(".").pop() ?? "").toLowerCase() : "";
  if (mime.startsWith("image/")) return "Picture";
  if (mime.startsWith("video/")) return "Video";
  if (mime.startsWith("audio/")) return "Audio";
  if (mime === "application/pdf" || ext === "pdf") return "PDF document";
  if (/zip|compressed|tar|rar|7z/.test(mime) || ["zip", "rar", "7z", "gz", "tar"].includes(ext)) return "Archive";
  if (["doc", "docx", "odt", "rtf"].includes(ext)) return "Document";
  if (["xls", "xlsx", "ods", "csv"].includes(ext)) return "Spreadsheet";
  if (["ppt", "pptx", "odp"].includes(ext)) return "Presentation";
  if (mime.startsWith("text/")) return "Text file";
  return ext ? `${ext.toUpperCase()} file` : "File";
}
