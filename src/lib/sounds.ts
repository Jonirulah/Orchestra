// Notification sounds, synthesized with Web Audio (no files: the app weighs the same).
// The pure part (ids, sanitizing, anti-spam) is tested with node --test; playSound() only does something in the browser
// and never throws: if audio fails, the app carries on.

export type SoundId = 'none' | 'chime' | 'bell' | 'pop' | 'ping';
/** Order in which they're shown in Settings. */
export const SOUND_IDS: readonly SoundId[] = ['none', 'chime', 'bell', 'pop', 'ping'];

/** Minimum between two sounds (ms): if several agents change at once, one plays. */
export const SOUND_GAP_MS = 1500;

export function cleanSoundId(v: unknown, d: SoundId): SoundId {
  return SOUND_IDS.includes(v as SoundId) ? (v as SoundId) : d;
}

/** Pure anti-spam: can it play now, given when the last one played? */
export function canPlay(now: number, last: number | null, gap = SOUND_GAP_MS): boolean {
  return last === null || now - last >= gap || now < last;
}

type Note = { f: number; at: number; dur: number; type: OscillatorType; gain: number; attack?: number; slideTo?: number };

/** Notes of each sound (frequency Hz, start and duration in s). All end before 0.8 s. */
export const RECIPES: Record<Exclude<SoundId, 'none'>, Note[]> = {
  // Two ascending notes (E5 → A5).
  chime: [
    { f: 659.25, at: 0, dur: 0.32, type: 'sine', gain: 0.5 },
    { f: 880, at: 0.14, dur: 0.45, type: 'sine', gain: 0.5 },
  ],
  // Little bell: fundamental + inharmonic partials with a long decay.
  bell: [
    { f: 1046.5, at: 0, dur: 0.75, type: 'sine', gain: 0.45 },
    { f: 2637, at: 0, dur: 0.4, type: 'sine', gain: 0.12 },
    { f: 3961, at: 0, dur: 0.22, type: 'sine', gain: 0.05 },
  ],
  // Bubble: quick upward sweep, very short.
  pop: [{ f: 320, at: 0, dur: 0.12, type: 'sine', gain: 0.6, attack: 0.004, slideTo: 900 }],
  // Sonar: soft high note with a tail.
  ping: [
    { f: 1568, at: 0, dur: 0.6, type: 'sine', gain: 0.35, attack: 0.01 },
    { f: 1572, at: 0, dur: 0.6, type: 'triangle', gain: 0.08, attack: 0.01 },
  ],
};

let ctx: AudioContext | null = null;
let lastAt: number | null = null;

function audio(): AudioContext | null {
  try {
    if (!ctx) {
      const C = (globalThis as { AudioContext?: typeof AudioContext }).AudioContext;
      if (!C) return null;
      ctx = new C();
    }
    if (ctx.state === 'suspended') void ctx.resume().catch(() => {});
    return ctx;
  } catch { return null; }
}

/**
 * Plays a sound. volume 0..1. With `force` the anti-spam is skipped (Settings ▶ button).
 * Returns whether it got to play. Never throws.
 */
export function playSound(id: SoundId, volume: number, force = false): boolean {
  try {
    if (id === 'none' || !(id in RECIPES)) return false;
    const vol = Math.min(1, Math.max(0, Number.isFinite(volume) ? volume : 0));
    if (vol <= 0) return false;
    const now = Date.now();
    if (!force && !canPlay(now, lastAt)) return false;
    const ac = audio();
    if (!ac) return false;
    lastAt = now;
    const t0 = ac.currentTime + 0.01;
    const master = ac.createGain();
    master.gain.value = vol * vol; // perceptual curve: the slider feels linear
    master.connect(ac.destination);
    let end = t0;
    for (const n of RECIPES[id]) {
      const o = ac.createOscillator();
      const g = ac.createGain();
      o.type = n.type;
      const s = t0 + n.at;
      const e = s + n.dur;
      o.frequency.setValueAtTime(n.f, s);
      if (n.slideTo) o.frequency.exponentialRampToValueAtTime(n.slideTo, e);
      // Ramp in and out: no clicks.
      g.gain.setValueAtTime(0, s);
      g.gain.linearRampToValueAtTime(n.gain, s + (n.attack ?? 0.008));
      g.gain.exponentialRampToValueAtTime(0.0001, e);
      g.gain.linearRampToValueAtTime(0, e + 0.01);
      o.connect(g).connect(master);
      o.start(s);
      o.stop(e + 0.02);
      end = Math.max(end, e + 0.02);
    }
    setTimeout(() => { try { master.disconnect(); } catch { /* already disconnected */ } }, (end - ac.currentTime + 0.1) * 1000);
    return true;
  } catch { return false; }
}

/** Short alias. */
export const play = playSound;
