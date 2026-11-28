/**
 * Module F7: the rules for a display name an employee chooses. The Rust core applies
 * the same rules and has the last word; this copy only tells the user sooner.
 */
export const NAME_MIN = 2;
export const NAME_MAX = 60;

/** The name as it will be stored: trimmed, inner runs of spaces made one. */
export function cleanDisplayName(name: string): string {
  return name.trim().replace(/\s+/g, " ");
}

/**
 * Why `name` cannot be used, or null. `taken` are the display names of the other
 * active employees.
 */
export function displayNameProblem(name: string, taken: string[]): string | null {
  // Looked at before cleaning: a tab or a line break is not quietly made a space.
  if ([...name].some((c) => c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127)) {
    return "The name contains a character that cannot be shown.";
  }
  const n = cleanDisplayName(name);
  const length = [...n].length;
  if (length < NAME_MIN) return `The name needs at least ${NAME_MIN} characters.`;
  if (length > NAME_MAX) return `The name can have at most ${NAME_MAX} characters.`;
  const lower = n.toLowerCase();
  if (taken.some((t) => cleanDisplayName(t).toLowerCase() === lower)) {
    return "Another employee already uses this name.";
  }
  return null;
}
