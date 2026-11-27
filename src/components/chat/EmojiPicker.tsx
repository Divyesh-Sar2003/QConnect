import { useEffect, useMemo, useRef, useState } from "react";
import { clsx } from "clsx";
import { Clock, Flag, Leaf, Lightbulb, Plane, Search, Shapes, Smile, Trophy, Utensils, X } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import {
  CATEGORY_LABELS,
  SKIN_TONES,
  hasSkinTones,
  nativeOf,
  parseRecent,
  parseTone,
  pushRecent,
  recentEntries,
  searchEmoji,
  type EmojiData,
  type EmojiEntry,
  type SkinTone,
} from "../../lib/emoji";

/** Offered directly on a message or a broadcast; the first six on a message bubble. */
export const QUICK_REACTIONS = ["👍", "❤️", "😂", "🔥", "😢", "🎉", "😮", "🙏"];

const RECENT_KEY = "qtonz.emoji.recent";
const TONE_KEY = "qtonz.emoji.skin";

const CATEGORY_ICONS: Record<string, LucideIcon> = {
  recent: Clock,
  people: Smile,
  nature: Leaf,
  foods: Utensils,
  activity: Trophy,
  places: Plane,
  objects: Lightbulb,
  symbols: Shapes,
  flags: Flag,
};

/** The data set is loaded once, the first time a picker opens. */
let dataPromise: Promise<EmojiData> | null = null;
function loadData(): Promise<EmojiData> {
  dataPromise ??= import("@emoji-mart/data/sets/15/native.json").then((m) => m.default as unknown as EmojiData);
  return dataPromise;
}

function readStored(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function writeStored(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Storage unavailable: the preference simply does not persist.
  }
}

/**
 * The emoji picker used everywhere: message and broadcast composers, and reactions.
 * Categories, search, recently used and skin tones. It hands out plain Unicode text;
 * ids and tones never leave this component.
 */
export function EmojiPicker({ onPick, onClose }: { onPick: (emoji: string) => void; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const [data, setData] = useState<EmojiData | null>(null);
  const [failed, setFailed] = useState(false);
  const [query, setQuery] = useState("");
  const [tone, setTone] = useState<SkinTone>(() => parseTone(readStored(TONE_KEY)));
  const [recent, setRecent] = useState<string[]>(() => parseRecent(readStored(RECENT_KEY)));
  const [hover, setHover] = useState<EmojiEntry | null>(null);
  const [active, setActive] = useState("people");

  useEffect(() => {
    let live = true;
    loadData()
      .then((d) => live && setData(d))
      .catch(() => live && setFailed(true));
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    const down = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) onClose();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("mousedown", down);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("mousedown", down);
      window.removeEventListener("keydown", key);
    };
  }, [onClose]);

  const results = useMemo(() => (data && query.trim() ? searchEmoji(data, query, 96) : null), [data, query]);

  // What is shown without a search: recently used first, then every category.
  const sections = useMemo(() => {
    if (!data) return [];
    const recents = recentEntries(data, recent);
    return [
      ...(recents.length ? [{ id: "recent", emojis: recents }] : []),
      ...data.categories.map((c) => ({
        id: c.id,
        emojis: c.emojis.map((id) => data.emojis[id]).filter((e): e is EmojiEntry => !!e),
      })),
    ];
  }, [data, recent]);

  const pick = (e: EmojiEntry) => {
    const next = pushRecent(recent, e.id);
    setRecent(next);
    writeStored(RECENT_KEY, JSON.stringify(next));
    onPick(nativeOf(e, tone));
  };

  const chooseTone = (t: SkinTone) => {
    setTone(t);
    writeStored(TONE_KEY, String(t));
  };

  const jump = (id: string) => {
    setQuery("");
    setActive(id);
    // After the search results have given way to the sections again.
    requestAnimationFrame(() =>
      scroller.current?.querySelector(`[data-section="${id}"]`)?.scrollIntoView({ block: "start" }),
    );
  };

  // The tab of the section at the top of the list follows the scrolling.
  const onScroll = () => {
    const box = scroller.current;
    if (!box || results) return;
    const top = box.getBoundingClientRect().top;
    let current = active;
    for (const el of box.querySelectorAll<HTMLElement>("[data-section]")) {
      if (el.getBoundingClientRect().top - top <= 8) current = el.dataset.section ?? current;
    }
    if (current !== active) setActive(current);
  };

  const cell = (e: EmojiEntry) => (
    <button
      key={e.id}
      type="button"
      data-emoji={e.id}
      title={e.name}
      aria-label={e.name}
      onClick={() => pick(e)}
      onMouseEnter={() => setHover(e)}
      onFocus={() => setHover(e)}
      className="emoji h-9 w-9 rounded-lg text-[22px] leading-none grid place-items-center hover:bg-[var(--surface-2)] focus-visible:bg-[var(--surface-2)] outline-none"
    >
      {nativeOf(e, tone)}
    </button>
  );

  return (
    <div
      ref={ref}
      role="dialog"
      aria-label="Emoji"
      data-testid="emoji-picker"
      className="w-[336px] h-[400px] flex flex-col rounded-xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] overflow-hidden"
    >
      <div className="p-2 pb-1.5 flex items-center gap-2">
        <div className="relative flex-1">
          <Search size={14} className="absolute left-2.5 top-[9px] text-faint pointer-events-none" />
          <input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && results?.[0]) {
                e.preventDefault();
                pick(results[0]);
              }
            }}
            placeholder="Search emoji"
            aria-label="Search emoji"
            className="w-full h-8 rounded-lg bg-[var(--surface-2)] border border-[var(--border)] pl-8 pr-7 text-[13px] outline-none focus:border-brand-500"
          />
          {query && (
            <button
              type="button"
              title="Clear"
              onClick={() => setQuery("")}
              className="absolute right-1.5 top-[6px] h-5 w-5 rounded grid place-items-center text-faint hover:text-[var(--text)]"
            >
              <X size={13} />
            </button>
          )}
        </div>
        <div className="flex items-center gap-0.5" role="radiogroup" aria-label="Skin tone">
          {SKIN_TONES.map((s) => (
            <button
              key={s.tone}
              type="button"
              role="radio"
              aria-checked={tone === s.tone}
              title={`Skin tone: ${s.label}`}
              onClick={() => chooseTone(s.tone)}
              className={clsx(
                "h-4 w-4 rounded-full border transition-transform",
                tone === s.tone ? "border-[var(--text)] scale-125" : "border-transparent hover:scale-110",
              )}
              style={{ background: s.swatch }}
            />
          ))}
        </div>
      </div>

      <div className="px-2 flex items-center justify-between border-b border-[var(--border)]" role="tablist" aria-label="Emoji categories">
        {["recent", ...(data?.categories.map((c) => c.id) ?? [])]
          .filter((id) => id !== "recent" || recentEntries(data ?? { categories: [], emojis: {} }, recent).length > 0)
          .map((id) => {
            const Icon = CATEGORY_ICONS[id] ?? Shapes;
            const on = !results && active === id;
            return (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={on}
                title={CATEGORY_LABELS[id] ?? id}
                onClick={() => jump(id)}
                className={clsx(
                  "h-8 w-8 grid place-items-center border-b-2 -mb-px",
                  on ? "border-brand-500 text-brand-500" : "border-transparent text-faint hover:text-[var(--text)]",
                )}
              >
                <Icon size={16} />
              </button>
            );
          })}
      </div>

      <div ref={scroller} onScroll={onScroll} className="flex-1 overflow-y-auto px-2 pb-1">
        {failed ? (
          <p className="p-4 text-[13px] text-muted">The emoji list could not be loaded.</p>
        ) : !data ? (
          <p className="p-4 text-[13px] text-faint">Loading…</p>
        ) : results ? (
          <>
            <div className="px-1 pt-2 pb-1 text-[11px] font-medium text-faint uppercase tracking-wide">
              {results.length ? `${results.length} found · Enter picks the first` : "No emoji matches"}
            </div>
            <div className="grid grid-cols-8">{results.map(cell)}</div>
          </>
        ) : (
          sections.map((s) => (
            <section key={s.id} data-section={s.id} style={{ contentVisibility: "auto", containIntrinsicSize: "auto 300px" }}>
              <div className="sticky top-0 z-[1] bg-surface px-1 pt-2 pb-1 text-[11px] font-medium text-faint uppercase tracking-wide">
                {CATEGORY_LABELS[s.id] ?? s.id}
              </div>
              <div className="grid grid-cols-8">{s.emojis.map(cell)}</div>
            </section>
          ))
        )}
      </div>

      <div className="h-9 shrink-0 px-3 flex items-center gap-2 border-t border-[var(--border)] text-[12.5px] text-muted">
        {hover ? (
          <>
            <span className="emoji text-[20px] leading-none">{nativeOf(hover, tone)}</span>
            <span className="truncate">{hover.name}</span>
            {hasSkinTones(hover) && tone === 0 && <span className="text-faint shrink-0">· has skin tones</span>}
          </>
        ) : (
          <span className="text-faint">Pick an emoji</span>
        )}
      </div>
    </div>
  );
}
