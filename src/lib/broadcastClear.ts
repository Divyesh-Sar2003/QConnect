// Clearing the Broadcast screen (docs/11 §10): what the confirmation says. Pure, so
// the numbers and the wording can be tested.

/** What the wording needs of a broadcast (`BroadcastView`). */
export interface ClearableBroadcast {
  mine: boolean;
  unread_count: number;
  deleted_ms: number | null;
}

/** After how many hours a read broadcast is removed when the switch is on. */
export const AUTO_CLEAR_HOURS = 12;

/** Received and not read yet: what the rail counts, and what is never cleared by itself. */
export function isUnreadBroadcast(b: ClearableBroadcast): boolean {
  return !b.mine && b.unread_count > 0 && b.deleted_ms == null;
}

export interface ClearCounts {
  /** Broadcasts in this computer's list, sent and received. */
  total: number;
  /** Of them, received and not read yet. */
  unread: number;
}

export function clearCounts(list: readonly ClearableBroadcast[]): ClearCounts {
  return { total: list.length, unread: list.filter(isUnreadBroadcast).length };
}

/** The heading of the confirmation for "Clear". */
export function clearQuestion(c: ClearCounts): string {
  if (c.total === 1) return "Remove the 1 broadcast from this computer?";
  return `Remove all ${c.total} broadcasts from this computer?`;
}

/** The warning about unread ones; `null` when everything has been read. */
export function clearUnreadLine(c: ClearCounts): string | null {
  if (c.unread <= 0) return null;
  if (c.total === 1) return "You have not read it yet.";
  if (c.unread === c.total) return `You have not read any of them yet (${c.unread} unread).`;
  return c.unread === 1 ? "1 of them is unread: you have not read it yet." : `${c.unread} of them are unread: you have not read them yet.`;
}

/** What "remove" and "clear" mean, the same wherever it is asked. */
export const CLEAR_IS_LOCAL =
  "Only this computer is affected. Nothing is sent: everyone else keeps their copy, and a broadcast you sent stays with the people who received it. A removed broadcast does not come back here. Files you received through it stay in Received Files.";

/** The description of the automatic-clearing switch. */
export const AUTO_CLEAR_DESCRIPTION = `Off: broadcasts stay until you remove them. On: a broadcast is removed from this computer once it has been here for more than ${AUTO_CLEAR_HOURS} hours and you have read it. One you have not read is never removed by itself. Only this computer is affected.`;
