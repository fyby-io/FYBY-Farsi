import { create } from 'zustand';

export interface ActiveStreamState {
  messageId: string;
  text: string;
  startedAt: number;
  firstTokenAt: number | null;
  chunkCount: number;
  charCount: number;
  persianChars: number;
  estTokensPerSec: number;
}

export type StreamBatchingMode = 'auto' | 'raf' | 'sync';

interface PendingDelta {
  messageId: string;
  delta: string;
  chunkCount: number;
  firstArrivalAt: number;
}

export interface StreamStore {
  streams: Record<string, ActiveStreamState>;
  streamingIds: ReadonlySet<string>;
  startStream: (conversationId: string, messageId: string) => void;
  appendDelta: (conversationId: string, messageId: string, delta: string) => void;
  flushStream: (conversationId?: string) => void;
  finishStream: (conversationId: string) => ActiveStreamState | null;
  getBufferedText: (conversationId: string) => string;
  isStreaming: (conversationId: string | null) => boolean;
}

const EMPTY_STREAMING_IDS: ReadonlySet<string> = new Set();

function countPersianChars(text: string): number {
  let persianChars = 0;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (
      (code >= 0x0600 && code <= 0x06ff) ||
      (code >= 0x0750 && code <= 0x077f) ||
      (code >= 0xfb50 && code <= 0xfdff) ||
      (code >= 0xfe70 && code <= 0xfeff) ||
      code === 0x200c
    ) {
      persianChars += 1;
    }
  }
  return persianChars;
}

function estimateTokensFromCounts(charCount: number, persianChars: number): number {
  if (charCount <= 0) return 0;
  const otherChars = charCount - persianChars;
  return Math.max(1, Math.ceil(persianChars / 1.9 + otherChars / 3.6));
}

/**
 * Persian-weighted token estimator tuned for Qwen/Gemma/Llama BPE vocabularies:
 * Arabic/Persian script characters (\u0600-\u06FF, presentation forms, ZWNJ)
 * average ~1.9 characters/token while Latin/code/digits average ~3.6 chars/token.
 */
export function estimateTokenCount(text: string): number {
  if (!text) return 0;
  return estimateTokensFromCounts(text.length, countPersianChars(text));
}

export const VISION_PATCH_SIZE = 28;
export const VISION_IMAGE_FRAMING_TOKENS = 16;
export const DEFAULT_VISION_TOKENS_PER_IMAGE = 512;

/**
 * Dimension-aware vision token estimator matching the Rust backend's 28px patch grid:
 * `ceil(width / 28) * ceil(height / 28) + framingOverhead`, falling back to a
 * conservative default when dimensions are absent or non-positive.
 */
export function estimateVisionImageTokens(width?: number | null, height?: number | null): number {
  if (
    typeof width === 'number' &&
    typeof height === 'number' &&
    Number.isFinite(width) &&
    Number.isFinite(height) &&
    width > 0 &&
    height > 0
  ) {
    const patchesW = Math.ceil(Math.trunc(width) / VISION_PATCH_SIZE);
    const patchesH = Math.ceil(Math.trunc(height) / VISION_PATCH_SIZE);
    return patchesW * patchesH + VISION_IMAGE_FRAMING_TOKENS;
  }
  return DEFAULT_VISION_TOKENS_PER_IMAGE;
}

function computeEstTokensPerSec(
  charCount: number,
  persianChars: number,
  startedAt: number,
  firstTokenAt: number | null,
  now: number,
): number {
  if (charCount <= 0) return 0;
  const anchor = firstTokenAt ?? startedAt;
  const elapsedMs = now - anchor;
  if (elapsedMs < 100) return 0;
  const estTokens = estimateTokensFromCounts(charCount, persianChars);
  return Math.round((estTokens / (elapsedMs / 1000)) * 10) / 10;
}

let batchingMode: StreamBatchingMode = 'auto';
const pendingDeltas = new Map<string, PendingDelta>();
let rafId: number | null = null;

function isTestEnvironment(): boolean {
  try {
    const metaEnv = (import.meta as { env?: Record<string, unknown> }).env;
    if (metaEnv && (metaEnv.VITEST || metaEnv.MODE === 'test')) {
      return true;
    }
  } catch {
    // ignore
  }
  const maybeProcess = (globalThis as { process?: { env?: Record<string, string | undefined> } })
    .process;
  if (maybeProcess?.env?.VITEST) {
    return true;
  }
  return false;
}

function shouldUseRaf(): boolean {
  if (batchingMode === 'sync') return false;
  if (batchingMode === 'raf') {
    return typeof globalThis.requestAnimationFrame === 'function';
  }
  if (isTestEnvironment()) return false;
  return typeof globalThis.requestAnimationFrame === 'function';
}

function cancelScheduledRaf(): void {
  if (rafId !== null) {
    if (typeof globalThis.cancelAnimationFrame === 'function') {
      globalThis.cancelAnimationFrame(rafId);
    }
    rafId = null;
  }
}

/**
 * Configures streaming delta batching mode.
 * - `'auto'` (default): rAF-coalesced in browser/Tauri (~60fps), synchronous in Vitest / non-rAF runtimes.
 * - `'raf'`: force requestAnimationFrame batching (useful for tests exercising coalescing).
 * - `'sync'`: flush every append immediately.
 */
export function setStreamBatchingMode(mode: StreamBatchingMode): void {
  batchingMode = mode;
}

export function getStreamBatchingMode(): StreamBatchingMode {
  return batchingMode;
}

export function hasPendingStreamDeltas(conversationId?: string): boolean {
  if (conversationId) return pendingDeltas.has(conversationId);
  return pendingDeltas.size > 0;
}

/**
 * Isolated high-frequency streaming store with requestAnimationFrame coalescing
 * so 40–100+ tok/s streams flush at most once per animation frame (~60fps)
 * and ONLY re-render the single actively streaming message bubble.
 */
export const useStreamStore = create<StreamStore>((set, get) => {
  const flushEntries = (targetConversationId?: string) => {
    const batch: Array<[string, PendingDelta]> = [];

    if (targetConversationId !== undefined) {
      const entry = pendingDeltas.get(targetConversationId);
      if (!entry) return;
      pendingDeltas.delete(targetConversationId);
      batch.push([targetConversationId, entry]);
      if (pendingDeltas.size === 0) {
        cancelScheduledRaf();
      }
    } else {
      if (pendingDeltas.size === 0) return;
      for (const pair of pendingDeltas.entries()) {
        batch.push(pair);
      }
      pendingDeltas.clear();
      cancelScheduledRaf();
    }

    const now = Date.now();
    set((state) => {
      let changed = false;
      const nextStreams = { ...state.streams };
      let nextStreamingIds: Set<string> | null = null;

      for (const [convId, pending] of batch) {
        if (!pending.delta) continue;
        changed = true;
        const existing = nextStreams[convId];
        const deltaPersianChars = countPersianChars(pending.delta);

        if (!state.streamingIds.has(convId)) {
          if (!nextStreamingIds) {
            nextStreamingIds = new Set(Object.keys(state.streams));
          }
          nextStreamingIds.add(convId);
        }

        if (!existing || existing.messageId !== pending.messageId) {
          const startedAt = pending.firstArrivalAt;
          const charCount = pending.delta.length;
          const persianChars = deltaPersianChars;
          nextStreams[convId] = {
            messageId: pending.messageId,
            text: pending.delta,
            startedAt,
            firstTokenAt: pending.firstArrivalAt,
            chunkCount: pending.chunkCount,
            charCount,
            persianChars,
            estTokensPerSec: computeEstTokensPerSec(
              charCount,
              persianChars,
              startedAt,
              pending.firstArrivalAt,
              now,
            ),
          };
        } else {
          const text = existing.text + pending.delta;
          const charCount = existing.charCount + pending.delta.length;
          const persianChars = existing.persianChars + deltaPersianChars;
          const firstTokenAt = existing.firstTokenAt ?? pending.firstArrivalAt;
          nextStreams[convId] = {
            ...existing,
            text,
            firstTokenAt,
            chunkCount: existing.chunkCount + pending.chunkCount,
            charCount,
            persianChars,
            estTokensPerSec: computeEstTokensPerSec(
              charCount,
              persianChars,
              existing.startedAt,
              firstTokenAt,
              now,
            ),
          };
        }
      }

      if (!changed) return state;
      return nextStreamingIds
        ? { streams: nextStreams, streamingIds: nextStreamingIds }
        : { streams: nextStreams };
    });
  };

  const scheduleFlush = () => {
    if (rafId !== null) return;
    rafId = globalThis.requestAnimationFrame(() => {
      rafId = null;
      flushEntries();
    });
  };

  return {
    streams: {},
    streamingIds: EMPTY_STREAMING_IDS,

    startStream: (conversationId, messageId) => {
      pendingDeltas.delete(conversationId);
      if (pendingDeltas.size === 0) {
        cancelScheduledRaf();
      }
      set((state) => {
        const nextStreams = {
          ...state.streams,
          [conversationId]: {
            messageId,
            text: '',
            startedAt: Date.now(),
            firstTokenAt: null,
            chunkCount: 0,
            charCount: 0,
            persianChars: 0,
            estTokensPerSec: 0,
          },
        };
        const alreadyTracked =
          state.streamingIds.has(conversationId) &&
          state.streamingIds.size === Object.keys(nextStreams).length;
        if (alreadyTracked) {
          return { streams: nextStreams };
        }
        const nextStreamingIds = new Set(Object.keys(nextStreams));
        return { streams: nextStreams, streamingIds: nextStreamingIds };
      });
    },

    appendDelta: (conversationId, messageId, delta) => {
      if (!delta) return;

      const existingPending = pendingDeltas.get(conversationId);
      if (existingPending && existingPending.messageId !== messageId) {
        // Flush previous message's buffered tokens before switching message IDs
        flushEntries(conversationId);
      }

      const currentPending = pendingDeltas.get(conversationId);
      if (currentPending) {
        currentPending.delta += delta;
        currentPending.chunkCount += 1;
      } else {
        pendingDeltas.set(conversationId, {
          messageId,
          delta,
          chunkCount: 1,
          firstArrivalAt: Date.now(),
        });
      }

      if (shouldUseRaf()) {
        scheduleFlush();
      } else {
        flushEntries(conversationId);
      }
    },

    flushStream: (conversationId) => {
      flushEntries(conversationId);
    },

    finishStream: (conversationId) => {
      // Synchronous flush ensures zero buffered tokens are ever dropped
      if (pendingDeltas.has(conversationId)) {
        flushEntries(conversationId);
      }

      const finalSnapshot = get().streams[conversationId] ?? null;

      set((state) => {
        if (!(conversationId in state.streams)) return state;
        const next = { ...state.streams };
        delete next[conversationId];
        const remainingKeys = Object.keys(next);
        const nextStreamingIds =
          remainingKeys.length === 0 ? EMPTY_STREAMING_IDS : new Set(remainingKeys);
        return { streams: next, streamingIds: nextStreamingIds };
      });

      return finalSnapshot;
    },

    getBufferedText: (conversationId) => {
      const committed = get().streams[conversationId]?.text ?? '';
      const pending = pendingDeltas.get(conversationId)?.delta ?? '';
      return committed + pending;
    },

    isStreaming: (conversationId) => conversationId != null && conversationId in get().streams,
  };
});

// ---------------------------------------------------------------------------
// Narrow Zustand Selectors (prevent MessageTimeline & sibling bubbles from
// re-rendering on every token frame)
// ---------------------------------------------------------------------------

/** Returns boolean only — re-renders subscribers ONLY when streaming starts or stops. */
export const selectIsConversationStreaming =
  (conversationId: string | null) =>
  (state: StreamStore): boolean =>
    conversationId != null && conversationId in state.streams;

/**
 * Returns a stable ReadonlySet of actively streaming conversation IDs.
 * The reference changes ONLY when a stream starts or stops, never on token flushes.
 */
export const selectStreamingConversationIds = (state: StreamStore): ReadonlySet<string> => {
  if (state.streamingIds.size > 0 && Object.keys(state.streams).length === 0) {
    return EMPTY_STREAMING_IDS;
  }
  return state.streamingIds;
};

/** Returns the streaming messageId for a conversation (stable across tokens). */
export const selectActiveStreamMessageId =
  (conversationId: string | null) =>
  (state: StreamStore): string | null =>
    conversationId ? (state.streams[conversationId]?.messageId ?? null) : null;

/** Returns ActiveStreamState ONLY for the single actively streaming message bubble. */
export const selectActiveMessageStream =
  (conversationId: string, messageId: string) =>
  (state: StreamStore): ActiveStreamState | null => {
    const active = state.streams[conversationId];
    return active && active.messageId === messageId ? active : null;
  };

/** Returns live text ONLY for the single actively streaming message bubble. */
export const selectActiveStreamText =
  (conversationId: string, messageId: string) =>
  (state: StreamStore): string | null => {
    const active = state.streams[conversationId];
    return active && active.messageId === messageId ? active.text : null;
  };

/** Returns true if any conversation is currently streaming. */
export const selectAnyStreaming = (state: StreamStore): boolean =>
  Object.keys(state.streams).length > 0;
