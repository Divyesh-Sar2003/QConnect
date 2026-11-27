/**
 * Emoji data and the logic of the picker, kept free of React and of the DOM so that
 * it can be tested on its own (`npm test`).
 *
 * What is stored and sent is always the plain Unicode text of the emoji ("native").
 * Ids, categories and skin-tone indices exist only inside the picker.
 */

/** One emoji of the data set (`@emoji-mart/data`, Unicode Emoji 15). */
export interface EmojiEntry {
  id: string;
  name: string;
  keywords: string[];
  /** Index 0 is the default; 1 to 5 are the skin tones, where the emoji has them. */
  skins: { unified: string; native: string }[];
  version: number;
}

export interface EmojiData {
  categories: { id: string; emojis: string[] }[];
  emojis: Record<string, EmojiEntry>;
}

/** 0: default (yellow); 1 to 5: light to dark. */
export type SkinTone = 0 | 1 | 2 | 3 | 4 | 5;

export const SKIN_TONES: { tone: SkinTone; label: string; swatch: string }[] = [
  { tone: 0, label: "Default", swatch: "#ffcc22" },
  { tone: 1, label: "Light", swatch: "#fadcbc" },
  { tone: 2, label: "Medium-light", swatch: "#e0bb95" },
  { tone: 3, label: "Medium", swatch: "#bf8f68" },
  { tone: 4, label: "Medium-dark", swatch: "#9b643d" },
  { tone: 5, label: "Dark", swatch: "#594539" },
];

export const CATEGORY_LABELS: Record<string, string> = {
  recent: "Recently used",
  people: "Smileys & people",
  nature: "Animals & nature",
  foods: "Food & drink",
  activity: "Activity",
  places: "Travel & places",
  objects: "Objects",
  symbols: "Symbols",
  flags: "Flags",
};

/** How many recently used emoji are remembered. */
export const MAX_RECENT = 24;

/** The text of an emoji in a skin tone; the default form if it has no such tone. */
export function nativeOf(e: EmojiEntry, tone: SkinTone = 0): string {
  return (e.skins[tone] ?? e.skins[0]).native;
}

/** Does choosing a skin tone change this emoji? */
export function hasSkinTones(e: EmojiEntry): boolean {
  return e.skins.length > 1;
}

/**
 * Keycap emoji (1️⃣, #️⃣ …) begin with an ordinary digit or sign. The bundled emoji
 * font is deliberately kept away from those characters (see
 * `scripts/gen-emoji-font-css.mjs`), so these are drawn by the operating system.
 */
export function isKeycap(e: EmojiEntry): boolean {
  return /^[#*0-9]/.test(e.skins[0].native);
}

function words(s: string): string[] {
  return s
    .toLowerCase()
    .split(/[^a-z0-9+]+/)
    .filter(Boolean);
}

/**
 * Emoji matching every word of `query`, best first: the emoji called exactly that,
 * then a name that starts with the query, then a word of the name or a keyword that
 * starts with it, then anything that contains it. Within a rank, the order of the data set (which is the usual
 * keyboard order) is kept.
 */
export function searchEmoji(data: EmojiData, query: string, limit = 80): EmojiEntry[] {
  const q = words(query);
  if (q.length === 0) return [];
  const whole = q.join(" ");
  const ranked: { e: EmojiEntry; rank: number; at: number }[] = [];
  let at = 0;
  for (const cat of data.categories) {
    for (const id of cat.emojis) {
      const e = data.emojis[id];
      at += 1;
      if (!e) continue;
      const name = e.name.toLowerCase();
      const nameWords = words(e.name);
      const keys = [...e.keywords.map((k) => k.toLowerCase()), e.id.toLowerCase()];
      let worst = 0;
      for (const w of q) {
        const r = nameWords.some((x) => x.startsWith(w))
          ? 1
          : keys.some((k) => k.startsWith(w))
            ? 2
            : name.includes(w) || keys.some((k) => k.includes(w))
              ? 3
              : -1;
        if (r < 0) {
          worst = -1;
          break;
        }
        worst = Math.max(worst, r);
      }
      if (worst < 0) continue;
      // The name itself, then a name beginning with the query, then the rest.
      ranked.push({ e, rank: name === whole ? -1 : name.startsWith(whole) ? 0 : worst, at });
    }
  }
  ranked.sort((a, b) => a.rank - b.rank || a.at - b.at);
  return ranked.slice(0, limit).map((r) => r.e);
}

/** The recently used list after `id` was used: newest first, no repeats, capped. */
export function pushRecent(list: string[], id: string, max = MAX_RECENT): string[] {
  return [id, ...list.filter((x) => x !== id)].slice(0, max);
}

/** Recently used ids that still exist in the data, as entries. */
export function recentEntries(data: EmojiData, ids: string[]): EmojiEntry[] {
  return ids.map((id) => data.emojis[id]).filter((e): e is EmojiEntry => !!e);
}

/** A stored tone, or the default if what was stored is not a tone. */
export function parseTone(v: unknown): SkinTone {
  const n = typeof v === "string" ? Number(v) : v;
  return n === 1 || n === 2 || n === 3 || n === 4 || n === 5 ? n : 0;
}

/** A stored recent list, or an empty one if what was stored is not a list of ids. */
export function parseRecent(v: string | null): string[] {
  if (!v) return [];
  try {
    const list: unknown = JSON.parse(v);
    return Array.isArray(list) ? list.filter((x): x is string => typeof x === "string").slice(0, MAX_RECENT) : [];
  } catch {
    return [];
  }
}
