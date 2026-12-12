// One reaction per person and message (docs/11 §10): what a click on an emoji does,
// and how the reactions of a message are grouped for display. Pure, so the message
// bubble and the Broadcast screen decide alike and the rule can be tested.

/** One person's reaction, as the core reports it (`ReactionRow`). */
export interface Reaction {
  employee_id: string;
  emoji: string;
}

/** The emoji this employee has on the message, if any. */
export function myReaction(reactions: readonly Reaction[], me: string | null): string | null {
  if (me == null) return null;
  // The core reports one per person; should an older answer carry several, the
  // last one given is the one in force.
  let found: string | null = null;
  for (const r of reactions) if (r.employee_id === me) found = r.emoji;
  return found;
}

/**
 * What choosing `emoji` does: the same emoji again takes the reaction back
 * (`remove`), another one takes the place of the one before. `reactions` is the
 * list as it reads once the core has confirmed it, shown at once.
 */
export function chooseReaction(
  reactions: readonly Reaction[],
  me: string | null,
  emoji: string,
): { remove: boolean; reactions: Reaction[] } {
  if (me == null) return { remove: false, reactions: [...reactions] };
  const remove = myReaction(reactions, me) === emoji;
  // Everybody else's stay where they are; this employee's own, whichever it was,
  // goes, and the new one is the latest.
  const others = reactions.filter((r) => r.employee_id !== me);
  return { remove, reactions: remove ? others : [...others, { employee_id: me, emoji }] };
}

/** One chip of the reaction bar: an emoji and who gave it, in the order given. */
export interface ReactionGroup {
  emoji: string;
  who: string[];
  /** This employee's own current reaction. */
  mine: boolean;
}

/** The reactions per emoji, in the order each emoji first appears. A person counts once. */
export function groupReactions(reactions: readonly Reaction[], me: string | null): ReactionGroup[] {
  // One per person: a later entry of the same person replaces the earlier one.
  const latest = new Map<string, string>();
  for (const r of reactions) {
    latest.delete(r.employee_id);
    latest.set(r.employee_id, r.emoji);
  }
  const out: ReactionGroup[] = [];
  for (const [who, emoji] of latest) {
    const g = out.find((x) => x.emoji === emoji);
    if (g) g.who.push(who);
    else out.push({ emoji, who: [who], mine: false });
  }
  for (const g of out) g.mine = me != null && g.who.includes(me);
  return out;
}

/** The tooltip of a chip: who reacted, and what a click does. */
export function reactionChipTitle(g: ReactionGroup, nameOf: (id: string) => string): string {
  const names = g.who.map(nameOf).join(", ");
  return g.mine ? `${names} · click to take yours back` : `${names} · click to react with ${g.emoji} instead`;
}
