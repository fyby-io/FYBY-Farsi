/**
 * Pure WebAudio API soft harmonic chime synthesizer for FYBY notifications.
 *
 * - Zero external audio assets, zero network calls (100% offline).
 * - Distinct gentle musical intervals for `info`, `success`, `warning`, and `error`.
 * - Handles locked/suspended AudioContext gracefully without throwing.
 * - Respects `prefers-reduced-motion: reduce` and fails silently in jsdom/SSR/headless runtimes.
 */

export type SoundTone = 'info' | 'success' | 'warning' | 'error';

export interface PlayChimeOptions {
  /** Peak master gain (clamped between 0 and 0.25). Default: 0.11. */
  volume?: number;
  /** Skip audio when the OS/browser prefers reduced motion. Default: true. */
  respectReducedMotion?: boolean;
}

interface ChimeNote {
  freq: number;
  offsetSec: number;
  durationSec: number;
  type: OscillatorType;
  gainScale?: number;
}

const CHIME_PATTERNS: Record<SoundTone, readonly ChimeNote[]> = {
  // Calm ascending major third (D5 -> F#5)
  info: [
    { freq: 587.33, offsetSec: 0, durationSec: 0.24, type: 'sine', gainScale: 0.85 },
    { freq: 739.99, offsetSec: 0.085, durationSec: 0.32, type: 'sine', gainScale: 0.72 },
  ],
  // Uplifting warm major triad shimmer (C5 -> E5 -> G5)
  success: [
    { freq: 523.25, offsetSec: 0, durationSec: 0.24, type: 'sine', gainScale: 0.85 },
    { freq: 659.25, offsetSec: 0.075, durationSec: 0.28, type: 'sine', gainScale: 0.82 },
    { freq: 783.99, offsetSec: 0.15, durationSec: 0.4, type: 'sine', gainScale: 0.75 },
  ],
  // Gentle attentive descending third (A4 -> F4)
  warning: [
    { freq: 440.0, offsetSec: 0, durationSec: 0.22, type: 'triangle', gainScale: 0.75 },
    { freq: 349.23, offsetSec: 0.11, durationSec: 0.3, type: 'sine', gainScale: 0.82 },
  ],
  // Soft low-register muted resolution (D4 -> Bb3), never shrill
  error: [
    { freq: 293.66, offsetSec: 0, durationSec: 0.24, type: 'triangle', gainScale: 0.8 },
    { freq: 233.08, offsetSec: 0.115, durationSec: 0.34, type: 'sine', gainScale: 0.85 },
  ],
};

let sharedAudioContext: AudioContext | null = null;

type AudioContextCtor = new () => AudioContext;

function resolveAudioContextCtor(): AudioContextCtor | null {
  if (typeof window === 'undefined') return null;
  const win = window as Window & {
    AudioContext?: AudioContextCtor;
    webkitAudioContext?: AudioContextCtor;
  };
  return win.AudioContext ?? win.webkitAudioContext ?? null;
}

/**
 * Returns true if the user's environment requests reduced motion.
 */
export function isReducedMotionPreferred(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return false;
  }
  try {
    return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  } catch {
    return false;
  }
}

function getAudioContext(): AudioContext | null {
  if (sharedAudioContext && sharedAudioContext.state !== 'closed') {
    return sharedAudioContext;
  }
  const Ctor = resolveAudioContextCtor();
  if (!Ctor) return null;
  try {
    sharedAudioContext = new Ctor();
    return sharedAudioContext;
  } catch {
    sharedAudioContext = null;
    return null;
  }
}

function scheduleChime(
  ctx: AudioContext,
  notes: readonly ChimeNote[],
  masterVolume: number,
): void {
  const baseTime = ctx.currentTime + 0.01;

  for (const note of notes) {
    const start = baseTime + note.offsetSec;
    const peak = Math.max(0.001, masterVolume * (note.gainScale ?? 1));
    const end = start + note.durationSec;

    // Fundamental oscillator
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = note.type;
    osc.frequency.setValueAtTime(note.freq, start);

    // Soft attack (~12ms) and smooth exponential decay to near-silence
    gain.gain.setValueAtTime(0.0001, start);
    gain.gain.linearRampToValueAtTime(peak, start + 0.012);
    gain.gain.exponentialRampToValueAtTime(0.0001, end);

    osc.connect(gain);
    gain.connect(ctx.destination);

    // Subtle octave shimmer harmonic for glassy bell warmth
    const harmonic = ctx.createOscillator();
    const harmonicGain = ctx.createGain();
    harmonic.type = 'sine';
    harmonic.frequency.setValueAtTime(note.freq * 2, start);

    harmonicGain.gain.setValueAtTime(0.0001, start);
    harmonicGain.gain.linearRampToValueAtTime(peak * 0.18, start + 0.01);
    harmonicGain.gain.exponentialRampToValueAtTime(0.0001, start + note.durationSec * 0.72);

    harmonic.connect(harmonicGain);
    harmonicGain.connect(ctx.destination);

    osc.onended = () => {
      try {
        osc.disconnect();
        gain.disconnect();
      } catch {
        // ignore cleanup failures
      }
    };
    harmonic.onended = () => {
      try {
        harmonic.disconnect();
        harmonicGain.disconnect();
      } catch {
        // ignore cleanup failures
      }
    };

    osc.start(start);
    osc.stop(end + 0.02);
    harmonic.start(start);
    harmonic.stop(start + note.durationSec * 0.75 + 0.02);
  }
}

/**
 * Plays a gentle synthesized harmonic chime for the given notification tone.
 * Returns `true` if WebAudio scheduling succeeded, or `false` if silenced/unavailable.
 */
export function playNotificationChime(
  tone: SoundTone = 'info',
  options?: PlayChimeOptions,
): boolean {
  const respectReducedMotion = options?.respectReducedMotion ?? true;
  if (respectReducedMotion && isReducedMotionPreferred()) {
    return false;
  }

  const ctx = getAudioContext();
  if (!ctx) return false;

  const rawVolume = options?.volume ?? 0.11;
  const masterVolume = Number.isFinite(rawVolume)
    ? Math.min(0.25, Math.max(0, rawVolume))
    : 0.11;
  if (masterVolume <= 0) return false;

  const notes = CHIME_PATTERNS[tone] ?? CHIME_PATTERNS.info;

  try {
    if (ctx.state === 'suspended' && typeof ctx.resume === 'function') {
      void ctx
        .resume()
        .then(() => {
          if (ctx.state === 'running') {
            scheduleChime(ctx, notes, masterVolume);
          }
        })
        .catch(() => {
          // AudioContext remains locked until a user gesture; fail silently
        });
      return true;
    }

    scheduleChime(ctx, notes, masterVolume);
    return true;
  } catch {
    return false;
  }
}

/**
 * Releases the singleton AudioContext (useful for teardown and tests).
 */
export function closeAudioContext(): void {
  if (!sharedAudioContext) return;
  const ctx = sharedAudioContext;
  sharedAudioContext = null;
  try {
    if (typeof ctx.close === 'function' && ctx.state !== 'closed') {
      void ctx.close().catch(() => {});
    }
  } catch {
    // ignore
  }
}
