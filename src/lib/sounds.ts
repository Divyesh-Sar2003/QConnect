/**
 * Notification sounds, made here so that no sound file has to be shipped.
 *
 * Each kind of news has its own short figure, so that it can be told apart without
 * looking: a direct message, a group message, a channel message, a broadcast, a
 * mention or an answer to your message, a file. The core decides whether a sound
 * is due at all (sounds on, not Do not disturb, the conversation not muted).
 */
export type SoundCategory = "direct" | "group" | "channel" | "broadcast" | "mention" | "reply" | "reaction" | "file";

/** Notes of a figure: frequency in Hz and when it starts, in seconds. */
type Note = [hz: number, at: number];

const FIGURES: Record<SoundCategory, { notes: Note[]; wave: OscillatorType; length: number }> = {
  // Two notes rising: somebody wrote to you.
  direct: { notes: [[660, 0], [990, 0.12]], wave: "sine", length: 0.24 },
  // Three quick notes: a room with several people.
  group: { notes: [[587, 0], [740, 0.09], [880, 0.18]], wave: "sine", length: 0.2 },
  // Two notes falling: softer, a department channel.
  channel: { notes: [[784, 0], [587, 0.13]], wave: "triangle", length: 0.24 },
  // A low and a high note held: an announcement.
  broadcast: { notes: [[392, 0], [784, 0.16]], wave: "triangle", length: 0.34 },
  // The same note twice: you, in particular.
  mention: { notes: [[1047, 0], [1047, 0.14]], wave: "sine", length: 0.16 },
  reply: { notes: [[880, 0], [1175, 0.1]], wave: "sine", length: 0.18 },
  // The chime the bell has always had.
  reaction: { notes: [[880, 0], [1320, 0.11]], wave: "sine", length: 0.22 },
  // One short note.
  file: { notes: [[523, 0]], wave: "triangle", length: 0.2 },
};

let shared: AudioContext | null = null;

/** Play the sound of `category`. Never throws: without an audio device there is no sound. */
export function playSound(category: string): void {
  const figure = FIGURES[category as SoundCategory] ?? FIGURES.direct;
  try {
    // One context for the life of the window: the browser limits how many may exist.
    shared ??= new AudioContext();
    const ctx = shared;
    if (ctx.state === "suspended") void ctx.resume();
    const now = ctx.currentTime + 0.01;
    for (const [hz, at] of figure.notes) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = figure.wave;
      osc.frequency.value = hz;
      const start = now + at;
      gain.gain.setValueAtTime(0.0001, start);
      gain.gain.exponentialRampToValueAtTime(0.12, start + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, start + figure.length);
      osc.connect(gain).connect(ctx.destination);
      osc.start(start);
      osc.stop(start + figure.length + 0.03);
    }
  } catch {
    // No audio device, or the system refuses: a notification without a sound.
  }
}
