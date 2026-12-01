/**
 * Low-latency WebAudio sentence playback queue for local Persian TTS.
 * Decodes incoming base64 WAV chunks from Rust Piper/Sherpa-ONNX workers and
 * plays sentences gaplessly with Play / Pause / Stop / Speed (0.8x–1.5x) controls.
 *
 * Hardening:
 * - Relative speed scaling (`playbackRate / chunk.synthesizedSpeed`) avoids double-speed
 *   chipmunk pitch shift when Piper already synthesized via `--length_scale`.
 * - Monotonic `playbackEpoch` checked after every `await` prevents ghost audio after `stop()`.
 * - `source.disconnect()` inside `onended` + bounded queue cap (`MAX_QUEUED_CHUNKS`).
 * - Tracks `isSynthesizing` / `streamComplete` so UI smoothly bridges CPU synthesis gaps.
 */

export const MAX_QUEUED_CHUNKS = 32;

export interface QueuedSentenceChunk {
  sessionId: string;
  sentenceIndex: number;
  totalSentences: number | null;
  sentenceText: string;
  wavBase64: string;
  durationMs: number;
  isFinal: boolean;
  /** The speed already baked into the WAV by Piper's `--length_scale` (defaults to 1.0). */
  synthesizedSpeed?: number;
}

export interface AudioQueueState {
  isPlaying: boolean;
  isPaused: boolean;
  /** True while a TTS session is open and awaiting the next synthesized sentence chunk. */
  isSynthesizing: boolean;
  /** True once the active session received an `isFinal` chunk or was explicitly completed. */
  streamComplete: boolean;
  currentSentence: string;
  currentIndex: number;
  queuedCount: number;
  playbackRate: number;
  lastError: string | null;
}

type StateListener = (state: AudioQueueState) => void;

function clampSpeed(rate: number): number {
  if (!Number.isFinite(rate)) return 1.0;
  return Math.round(Math.max(0.8, Math.min(1.5, rate)) * 100) / 100;
}

function computeRelativeRate(targetSpeed: number, synthesizedSpeed: number): number {
  const synth =
    Number.isFinite(synthesizedSpeed) && synthesizedSpeed > 0 ? synthesizedSpeed : 1.0;
  const ratio = targetSpeed / synth;
  return Math.max(0.5, Math.min(2.0, Math.round(ratio * 1000) / 1000));
}

export class SentenceAudioQueue {
  private ctx: AudioContext | null = null;
  private queue: QueuedSentenceChunk[] = [];
  private currentSource: AudioBufferSourceNode | null = null;
  private currentChunkSynthesizedSpeed = 1.0;
  private isPlaying = false;
  private isPaused = false;
  private streamComplete = true;
  private currentSentence = '';
  private currentIndex = 0;
  private playbackRate = 1.0;
  private sessionId: string | null = null;
  private playbackEpoch = 0;
  private lastError: string | null = null;
  private listeners = new Set<StateListener>();

  subscribe(listener: StateListener): () => void {
    this.listeners.add(listener);
    listener(this.getState());
    return () => {
      this.listeners.delete(listener);
    };
  }

  getState(): AudioQueueState {
    const isSynthesizing =
      this.sessionId !== null &&
      !this.streamComplete &&
      !this.isPlaying &&
      !this.isPaused &&
      this.queue.length === 0;
    return {
      isPlaying: this.isPlaying,
      isPaused: this.isPaused,
      isSynthesizing,
      streamComplete: this.streamComplete,
      currentSentence: this.currentSentence,
      currentIndex: this.currentIndex,
      queuedCount: this.queue.length,
      playbackRate: this.playbackRate,
      lastError: this.lastError,
    };
  }

  private emit() {
    const snap = this.getState();
    for (const l of this.listeners) {
      l(snap);
    }
  }

  private ensureContext(): AudioContext {
    if (!this.ctx || this.ctx.state === 'closed') {
      this.ctx = new AudioContext();
    }
    return this.ctx;
  }

  /**
   * Opens a new streaming TTS session before the first WAV chunk arrives so UI can
   * indicate synthesis progress and keep controls visible across CPU gaps.
   */
  beginSession(sessionId: string) {
    if (this.sessionId && this.sessionId !== sessionId) {
      this.stop();
    }
    this.sessionId = sessionId;
    this.streamComplete = false;
    this.lastError = null;
    this.emit();
  }

  /**
   * Marks the active synthesis stream complete (no further chunks will arrive).
   */
  markSessionComplete(sessionId?: string) {
    if (sessionId && this.sessionId && this.sessionId !== sessionId) return;
    this.streamComplete = true;
    if (!this.isPlaying && !this.isPaused && this.queue.length === 0) {
      this.sessionId = null;
    }
    this.emit();
  }

  setSessionError(message: string, sessionId?: string) {
    if (sessionId && this.sessionId && this.sessionId !== sessionId) return;
    this.lastError = message;
    this.streamComplete = true;
    this.emit();
  }

  setPlaybackRate(rate: number) {
    this.playbackRate = clampSpeed(rate);
    if (this.currentSource) {
      this.currentSource.playbackRate.value = computeRelativeRate(
        this.playbackRate,
        this.currentChunkSynthesizedSpeed,
      );
    }
    this.emit();
  }

  enqueue(chunk: QueuedSentenceChunk) {
    if (
      this.sessionId &&
      this.sessionId !== chunk.sessionId &&
      !this.sessionId.startsWith('pending-')
    ) {
      this.stop();
    }
    this.sessionId = chunk.sessionId;
    this.lastError = null;

    if (chunk.isFinal) {
      this.streamComplete = true;
    } else {
      this.streamComplete = false;
    }

    // Empty sentinel final chunk (e.g. backend signals end-of-stream without audio)
    if (!chunk.wavBase64) {
      if (chunk.isFinal && !this.isPlaying && !this.isPaused && this.queue.length === 0) {
        this.sessionId = null;
      }
      this.emit();
      return;
    }

    // Enforce bounded queue cap so paused Auto-Speak replies never grow RAM unboundedly
    while (this.queue.length >= MAX_QUEUED_CHUNKS) {
      const dropIdx = this.queue.findIndex((q) => !q.isFinal);
      this.queue.splice(dropIdx === -1 ? 0 : dropIdx, 1);
    }

    this.queue.push(chunk);
    this.emit();

    if (!this.isPlaying && !this.isPaused) {
      void this.playNext(this.playbackEpoch);
    }
  }

  async pause() {
    if (!this.ctx || !this.isPlaying) return;
    const epoch = this.playbackEpoch;
    await this.ctx.suspend();
    if (epoch !== this.playbackEpoch) return;
    this.isPaused = true;
    this.emit();
  }

  async resume() {
    if (!this.ctx) {
      if (!this.isPlaying && this.queue.length > 0) {
        void this.playNext(this.playbackEpoch);
      }
      return;
    }
    if (this.isPaused) {
      const epoch = this.playbackEpoch;
      await this.ctx.resume();
      if (epoch !== this.playbackEpoch) return;
      this.isPaused = false;
      this.emit();
    } else if (!this.isPlaying && this.queue.length > 0) {
      void this.playNext(this.playbackEpoch);
    }
  }

  stop() {
    this.playbackEpoch += 1;
    this.queue = [];
    this.sessionId = null;
    this.streamComplete = true;
    this.currentChunkSynthesizedSpeed = 1.0;
    if (this.currentSource) {
      const src = this.currentSource;
      this.currentSource = null;
      try {
        src.onended = null;
        src.stop();
      } catch {
        // Ignore already-stopped source
      }
      try {
        src.disconnect();
      } catch {
        // Ignore already-disconnected source
      }
    }
    if (this.ctx && this.ctx.state === 'suspended') {
      void this.ctx.resume().catch(() => {});
    }
    this.isPlaying = false;
    this.isPaused = false;
    this.currentSentence = '';
    this.currentIndex = 0;
    this.lastError = null;
    this.emit();
  }

  private async playNext(expectedEpoch: number) {
    if (expectedEpoch !== this.playbackEpoch) return;

    const next = this.queue.shift();
    if (!next) {
      this.isPlaying = false;
      this.isPaused = false;
      this.currentSentence = '';
      if (this.streamComplete) {
        this.sessionId = null;
      }
      this.emit();
      return;
    }

    this.isPlaying = true;
    this.currentSentence = next.sentenceText;
    this.currentIndex = next.sentenceIndex;
    const chunkSynthSpeed =
      typeof next.synthesizedSpeed === 'number' &&
      Number.isFinite(next.synthesizedSpeed) &&
      next.synthesizedSpeed > 0
        ? next.synthesizedSpeed
        : 1.0;
    this.currentChunkSynthesizedSpeed = chunkSynthSpeed;
    this.emit();

    try {
      const ctx = this.ensureContext();
      if (ctx.state === 'suspended' && !this.isPaused) {
        await ctx.resume();
        if (expectedEpoch !== this.playbackEpoch) return;
      }

      const rawBinary = atob(next.wavBase64);
      const bytes = new Uint8Array(rawBinary.length);
      for (let i = 0; i < rawBinary.length; i += 1) {
        bytes[i] = rawBinary.charCodeAt(i);
      }

      // Pass exact-sized freshly allocated ArrayBuffer directly (zero redundant slice copy)
      const audioBuffer = await ctx.decodeAudioData(bytes.buffer);
      if (expectedEpoch !== this.playbackEpoch) return;

      const source = ctx.createBufferSource();
      source.buffer = audioBuffer;
      // Play at 1.0x when chunk was already synthesized at current target speed;
      // apply only relative delta if user adjusted playbackRate live mid-session.
      source.playbackRate.value = computeRelativeRate(this.playbackRate, chunkSynthSpeed);
      source.connect(ctx.destination);

      this.currentSource = source;
      source.onended = () => {
        try {
          source.disconnect();
        } catch {
          // ignore
        }
        if (this.currentSource === source) {
          this.currentSource = null;
          if (expectedEpoch === this.playbackEpoch) {
            void this.playNext(expectedEpoch);
          }
        }
      };
      source.start(0);
    } catch (err) {
      if (expectedEpoch !== this.playbackEpoch) return;
      this.currentSource = null;
      this.lastError = err instanceof Error ? err.message : String(err);
      this.emit();
      void this.playNext(expectedEpoch);
    }
  }
}

export const ttsAudioQueue = new SentenceAudioQueue();
