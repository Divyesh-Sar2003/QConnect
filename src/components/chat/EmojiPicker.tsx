import { useEffect, useRef } from "react";

/** The six offered directly on a message. */
export const QUICK_REACTIONS = ["👍", "❤️", "😂", "🎉", "😮", "🙏"];

const GROUPS: { label: string; emoji: string[] }[] = [
  {
    label: "Smileys",
    emoji: [
      "😀", "😄", "😁", "😅", "😂", "🙂", "😉", "😊", "😍", "😘", "😎", "🤔", "😐", "😴", "😮", "😢", "😭", "😡", "🤯", "🥳",
    ],
  },
  {
    label: "Gestures",
    emoji: ["👍", "👎", "👏", "🙏", "🙌", "🤝", "💪", "👋", "✌️", "👌", "🤞", "✍️"],
  },
  {
    label: "Work",
    emoji: ["✅", "❌", "⚠️", "❓", "💡", "📌", "📎", "📅", "⏰", "🚀", "🔥", "🎉", "🎯", "💬", "📞", "☕"],
  },
  {
    label: "Hearts",
    emoji: ["❤️", "🧡", "💛", "💚", "💙", "💜", "💔", "✨"],
  },
];

export function EmojiPicker({ onPick, onClose }: { onPick: (emoji: string) => void; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);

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

  return (
    <div
      ref={ref}
      className="w-[292px] max-h-[280px] overflow-y-auto rounded-xl bg-surface border border-[var(--border-strong)] shadow-[var(--shadow)] p-2"
    >
      {GROUPS.map((g) => (
        <div key={g.label} className="mb-1.5">
          <div className="px-1 py-1 text-[11px] font-medium text-faint uppercase tracking-wide">{g.label}</div>
          <div className="grid grid-cols-8 gap-0.5">
            {g.emoji.map((e) => (
              <button
                key={e}
                type="button"
                onClick={() => onPick(e)}
                className="h-8 w-8 rounded-lg text-[18px] leading-none grid place-items-center hover:bg-[var(--surface-2)]"
              >
                {e}
              </button>
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}
