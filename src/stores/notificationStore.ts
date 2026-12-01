import { create } from 'zustand';

import { playNotificationChime } from '@/lib/sound';
import type { ErrorPayload } from '@/lib/types';
import { useSettingsStore } from '@/stores/settingsStore';

export type NotificationTone = 'info' | 'success' | 'warning' | 'error';

export type NotificationCategory =
  | 'system'
  | 'chat'
  | 'model'
  | 'download'
  | 'tts';

export interface NotificationAction {
  label: string;
  onClick: () => void;
}

export interface AppNotification {
  id: string;
  title?: string;
  message: string;
  /** Optional localized recovery hint displayed beneath the primary message. */
  suggestion?: string;
  tone: NotificationTone;
  category: NotificationCategory;
  createdAt: string;
  read: boolean;
  sticky?: boolean;
  durationMs: number;
  dedupeKey?: string;
  action?: NotificationAction;
}

export interface ActiveToast extends AppNotification {
  /** Remaining auto-dismiss milliseconds at the last start/pause checkpoint. */
  remainingMs: number;
  /** True while pointer-hovered or keyboard-focused. */
  paused: boolean;
  /** Epoch ms when the current countdown run began (null if paused or sticky). */
  startedAt: number | null;
  /** Incremented whenever a deduped toast refreshes its timer so CSS progress resets cleanly. */
  timerEpoch: number;
}

export interface NotifyOptions {
  title?: string;
  message: string;
  /** Optional actionable recovery suggestion shown beneath the message. */
  suggestion?: string;
  tone?: NotificationTone;
  category?: NotificationCategory;
  sticky?: boolean;
  durationMs?: number;
  dedupeKey?: string;
  action?: NotificationAction;
  /** Play subtle WebAudio chime when user's `notificationSound` preference is on. */
  playSound?: boolean;
  /** Fire OS/Web Notification when `document.hidden` is true and permission is granted. */
  desktopNotify?: boolean;
  /** Record entry into the persistent session Notification Center history (default: true). */
  recordHistory?: boolean;
  /** Show toast/chime even when master `notificationsEnabled` is toggled off (e.g. test preview or undo). */
  force?: boolean;
}

export type KnownErrorCode =
  | ErrorPayload['code']
  | 'CONTEXT_LENGTH_EXCEEDED'
  | 'INSUFFICIENT_DISK_SPACE'
  | 'STREAM_TIMEOUT';

export type ErrorPayloadLike = Omit<ErrorPayload, 'code'> & {
  code: KnownErrorCode | (string & {});
};

export interface NotifyErrorPayloadOptions {
  title?: string;
  category?: NotificationCategory;
  tone?: NotificationTone;
  sticky?: boolean;
  durationMs?: number;
  dedupeKey?: string;
  playSound?: boolean;
  desktopNotify?: boolean;
  recordHistory?: boolean;
  force?: boolean;
  /** Override the auto-mapped recovery CTA (`null` disables the CTA). */
  action?: NotificationAction | null;
  /** Optional custom callback when `payload.code === 'VRAM_OOM'`. */
  onRecoverVram?: () => void;
  /** Optional custom callback when `payload.code === 'CONTEXT_LENGTH_EXCEEDED'`. */
  onNewChat?: () => void;
}

export type DesktopNotificationPermission =
  | 'granted'
  | 'denied'
  | 'default'
  | 'unsupported';

export const MAX_VISIBLE_TOASTS = 4;
export const MAX_HISTORY_ITEMS = 60;
export const DEFAULT_TOAST_DURATION_MS = 5000;

interface NotificationPrefs {
  notificationsEnabled: boolean;
  notificationSound: boolean;
  toastDurationMs: number;
}

const DEFAULT_PREFS: NotificationPrefs = {
  notificationsEnabled: true,
  notificationSound: true,
  toastDurationMs: DEFAULT_TOAST_DURATION_MS,
};

const toastTimers = new Map<string, ReturnType<typeof setTimeout>>();

let idCounter = 0;

function generateNotificationId(): string {
  idCounter += 1;
  return `ntf-${Date.now()}-${idCounter}-${Math.random().toString(36).slice(2, 6)}`;
}

function clearToastTimer(id: string): void {
  const handle = toastTimers.get(id);
  if (handle !== undefined) {
    clearTimeout(handle);
    toastTimers.delete(id);
  }
}

function clearAllToastTimers(): void {
  for (const handle of toastTimers.values()) {
    clearTimeout(handle);
  }
  toastTimers.clear();
}

function readNotificationPrefs(): NotificationPrefs {
  try {
    const state = useSettingsStore?.getState?.() as unknown as
      | Partial<NotificationPrefs>
      | undefined;
    if (!state) return DEFAULT_PREFS;

    return {
      notificationsEnabled:
        typeof state.notificationsEnabled === 'boolean'
          ? state.notificationsEnabled
          : DEFAULT_PREFS.notificationsEnabled,
      notificationSound:
        typeof state.notificationSound === 'boolean'
          ? state.notificationSound
          : DEFAULT_PREFS.notificationSound,
      toastDurationMs:
        typeof state.toastDurationMs === 'number' &&
        Number.isFinite(state.toastDurationMs) &&
        state.toastDurationMs > 0
          ? state.toastDurationMs
          : DEFAULT_PREFS.toastDurationMs,
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

function countUnread(history: readonly AppNotification[]): number {
  let count = 0;
  for (const item of history) {
    if (!item.read) count += 1;
  }
  return count;
}

function stripToastRuntime(toast: ActiveToast): AppNotification {
  return {
    id: toast.id,
    title: toast.title,
    message: toast.message,
    suggestion: toast.suggestion,
    tone: toast.tone,
    category: toast.category,
    createdAt: toast.createdAt,
    read: toast.read,
    sticky: toast.sticky,
    durationMs: toast.durationMs,
    dedupeKey: toast.dedupeKey,
    action: toast.action,
  };
}

function normalizeSuggestion(raw: string | null | undefined): string | undefined {
  if (typeof raw !== 'string') return undefined;
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : undefined;
}

/**
 * Safely checks Web/Desktop Notification permission without throwing in restricted runtimes.
 */
export function getDesktopNotificationPermission(): DesktopNotificationPermission {
  if (
    typeof window === 'undefined' ||
    !('Notification' in window) ||
    typeof window.Notification !== 'function'
  ) {
    return 'unsupported';
  }
  try {
    const perm = window.Notification.permission;
    if (perm === 'granted' || perm === 'denied' || perm === 'default') {
      return perm;
    }
    return 'unsupported';
  } catch {
    return 'unsupported';
  }
}

/**
 * Requests browser/OS desktop notification permission safely.
 */
export async function requestDesktopNotificationPermission(): Promise<DesktopNotificationPermission> {
  const current = getDesktopNotificationPermission();
  if (current === 'unsupported' || current === 'granted') {
    return current;
  }
  try {
    const result = await window.Notification.requestPermission();
    if (result === 'granted' || result === 'denied' || result === 'default') {
      return result;
    }
    return 'unsupported';
  } catch {
    return 'unsupported';
  }
}

function fireDesktopNotificationIfHidden(
  title: string | undefined,
  message: string,
  dedupeKey: string | undefined,
  action: NotificationAction | undefined,
  soundAlreadyPlayed: boolean,
): void {
  if (typeof document === 'undefined' || !document.hidden) return;
  if (getDesktopNotificationPermission() !== 'granted') return;

  try {
    const notif = new window.Notification(title || 'فای بای (FYBY)', {
      body: message,
      tag: dedupeKey,
      silent: soundAlreadyPlayed,
    });
    notif.onclick = () => {
      try {
        window.focus();
      } catch {
        // ignore
      }
      action?.onClick();
      notif.close();
    };
  } catch {
    // Ignore in environments where constructing Notification is blocked
  }
}

export interface NotificationStore {
  toasts: ActiveToast[];
  history: AppNotification[];
  unreadCount: number;
  historyOpen: boolean;

  notify: (opts: NotifyOptions) => string;
  pauseToast: (id: string) => void;
  resumeToast: (id: string) => void;
  dismissToast: (id: string) => void;
  dismissAllToasts: () => void;
  markRead: (id: string) => void;
  markAllRead: () => void;
  clearHistory: () => void;
  setHistoryOpen: (open: boolean) => void;
  toggleHistory: () => void;
  triggerAction: (id: string) => void;
}

export const useNotificationStore = create<NotificationStore>((set, get) => {
  function scheduleAutoDismiss(id: string, delayMs: number): void {
    clearToastTimer(id);
    if (delayMs <= 0) return;

    const handle = setTimeout(() => {
      toastTimers.delete(id);
      get().dismissToast(id);
    }, delayMs);

    toastTimers.set(id, handle);
  }

  return {
    toasts: [],
    history: [],
    unreadCount: 0,
    historyOpen: false,

    notify: (opts) => {
      const prefs = readNotificationPrefs();
      const tone: NotificationTone = opts.tone ?? 'info';
      const category: NotificationCategory = opts.category ?? 'system';
      const sticky = Boolean(opts.sticky);
      const rawDuration =
        typeof opts.durationMs === 'number' && Number.isFinite(opts.durationMs)
          ? Math.max(0, opts.durationMs)
          : prefs.toastDurationMs;
      const effectiveSticky = sticky || rawDuration <= 0;
      const durationMs = effectiveSticky ? 0 : rawDuration;
      const recordHistory = opts.recordHistory ?? true;
      const suggestion = normalizeSuggestion(opts.suggestion);
      const now = Date.now();
      const createdAt = new Date(now).toISOString();

      const shouldShowPopup = prefs.notificationsEnabled || Boolean(opts.force);

      // 1. Check active toasts for dedupeKey match
      if (opts.dedupeKey) {
        const existing = get().toasts.find((t) => t.dedupeKey === opts.dedupeKey);
        if (existing) {
          const refreshed: ActiveToast = {
            ...existing,
            title: opts.title ?? existing.title,
            message: opts.message,
            suggestion:
              opts.suggestion !== undefined ? suggestion : existing.suggestion,
            tone,
            category,
            createdAt,
            read: false,
            sticky: effectiveSticky,
            durationMs,
            action: opts.action !== undefined ? opts.action : existing.action,
            remainingMs: durationMs,
            paused: false,
            startedAt: effectiveSticky ? null : now,
            timerEpoch: existing.timerEpoch + 1,
          };

          clearToastTimer(existing.id);

          set((state) => {
            const nextToasts = state.toasts.map((t) =>
              t.id === existing.id ? refreshed : t,
            );

            let nextHistory = state.history;
            if (recordHistory) {
              const historyItem = stripToastRuntime(refreshed);
              const filtered = state.history.filter((h) => h.id !== existing.id);
              nextHistory = [historyItem, ...filtered].slice(0, MAX_HISTORY_ITEMS);
            }

            return {
              toasts: nextToasts,
              history: nextHistory,
              unreadCount: countUnread(nextHistory),
            };
          });

          if (!effectiveSticky) {
            scheduleAutoDismiss(existing.id, durationMs);
          }

          let playedSound = false;
          if (opts.playSound && prefs.notificationSound && shouldShowPopup) {
            playedSound = playNotificationChime(tone);
          }
          if (opts.desktopNotify && shouldShowPopup) {
            fireDesktopNotificationIfHidden(
              refreshed.title,
              refreshed.message,
              refreshed.dedupeKey,
              refreshed.action,
              playedSound,
            );
          }

          return existing.id;
        }
      }

      // 2. Create fresh notification
      const id = generateNotificationId();
      const baseNotification: AppNotification = {
        id,
        title: opts.title,
        message: opts.message,
        suggestion,
        tone,
        category,
        createdAt,
        read: false,
        sticky: effectiveSticky,
        durationMs,
        dedupeKey: opts.dedupeKey,
        action: opts.action,
      };

      const evictedIds: string[] = [];

      set((state) => {
        let nextToasts = state.toasts;

        if (shouldShowPopup) {
          const working = [...state.toasts];
          while (working.length >= MAX_VISIBLE_TOASTS) {
            // Roll off the oldest non-sticky toast first; fall back to oldest overall if all are sticky
            const evictIndex = working.findIndex((t) => !t.sticky);
            const targetIndex = evictIndex !== -1 ? evictIndex : 0;
            const [removed] = working.splice(targetIndex, 1);
            if (removed) {
              evictedIds.push(removed.id);
            }
          }

          const activeToast: ActiveToast = {
            ...baseNotification,
            remainingMs: durationMs,
            paused: false,
            startedAt: effectiveSticky ? null : now,
            timerEpoch: 1,
          };

          nextToasts = [...working, activeToast];
        }

        const nextHistory = recordHistory
          ? [baseNotification, ...state.history].slice(0, MAX_HISTORY_ITEMS)
          : state.history;

        return {
          toasts: nextToasts,
          history: nextHistory,
          unreadCount: countUnread(nextHistory),
        };
      });

      for (const evictedId of evictedIds) {
        clearToastTimer(evictedId);
      }

      if (shouldShowPopup && !effectiveSticky) {
        scheduleAutoDismiss(id, durationMs);
      }

      let playedSound = false;
      if (opts.playSound && prefs.notificationSound && shouldShowPopup) {
        playedSound = playNotificationChime(tone);
      }

      if (opts.desktopNotify && shouldShowPopup) {
        fireDesktopNotificationIfHidden(
          baseNotification.title,
          baseNotification.message,
          baseNotification.dedupeKey,
          baseNotification.action,
          playedSound,
        );
      }

      return id;
    },

    pauseToast: (id) => {
      const target = get().toasts.find((t) => t.id === id);
      if (!target || target.sticky || target.paused) return;

      clearToastTimer(id);

      const now = Date.now();
      const elapsed = target.startedAt !== null ? Math.max(0, now - target.startedAt) : 0;
      const remainingMs = Math.max(0, target.remainingMs - elapsed);

      set((state) => ({
        toasts: state.toasts.map((t) =>
          t.id === id
            ? {
                ...t,
                paused: true,
                remainingMs,
                startedAt: null,
              }
            : t,
        ),
      }));
    },

    resumeToast: (id) => {
      const target = get().toasts.find((t) => t.id === id);
      if (!target || target.sticky || !target.paused) return;

      if (target.remainingMs <= 0) {
        get().dismissToast(id);
        return;
      }

      const now = Date.now();
      set((state) => ({
        toasts: state.toasts.map((t) =>
          t.id === id
            ? {
                ...t,
                paused: false,
                startedAt: now,
              }
            : t,
        ),
      }));

      scheduleAutoDismiss(id, target.remainingMs);
    },

    dismissToast: (id) => {
      clearToastTimer(id);
      set((state) => {
        if (!state.toasts.some((t) => t.id === id)) return state;
        return {
          toasts: state.toasts.filter((t) => t.id !== id),
        };
      });
    },

    dismissAllToasts: () => {
      clearAllToastTimers();
      set((state) => (state.toasts.length === 0 ? state : { toasts: [] }));
    },

    markRead: (id) => {
      set((state) => {
        let changed = false;
        const nextHistory = state.history.map((item) => {
          if (item.id === id && !item.read) {
            changed = true;
            return { ...item, read: true };
          }
          return item;
        });
        if (!changed) return state;
        return {
          history: nextHistory,
          unreadCount: countUnread(nextHistory),
        };
      });
    },

    markAllRead: () => {
      set((state) => {
        if (state.unreadCount === 0) return state;
        return {
          history: state.history.map((item) =>
            item.read ? item : { ...item, read: true },
          ),
          unreadCount: 0,
        };
      });
    },

    clearHistory: () => {
      set((state) =>
        state.history.length === 0 && state.unreadCount === 0
          ? state
          : { history: [], unreadCount: 0 },
      );
    },

    setHistoryOpen: (open) => {
      set((state) => (state.historyOpen === open ? state : { historyOpen: open }));
    },

    toggleHistory: () => {
      set((state) => ({ historyOpen: !state.historyOpen }));
    },

    triggerAction: (id) => {
      const state = get();
      const target =
        state.toasts.find((t) => t.id === id) ??
        state.history.find((h) => h.id === id);

      if (!target) return;

      const onClick = target.action?.onClick;
      state.markRead(id);
      state.dismissToast(id);
      onClick?.();
    },
  };
});

/**
 * Convenience helper so stores and non-React modules can dispatch notifications directly.
 */
export function notify(opts: NotifyOptions): string {
  return useNotificationStore.getState().notify(opts);
}

/**
 * Backwards-compatible bridge for `settingsStore.pushToast(text, tone)`.
 * Routes legacy toast calls cleanly into the rich notification engine.
 */
export function pushLegacyToast(
  text: string,
  tone: NotificationTone = 'info',
): string {
  return useNotificationStore.getState().notify({
    message: text,
    tone,
    category: 'system',
  });
}

function readLocaleSafe(): 'fa' | 'en' {
  try {
    return useSettingsStore?.getState?.()?.locale === 'en' ? 'en' : 'fa';
  } catch {
    return 'fa';
  }
}

function inferErrorCategory(code: string): NotificationCategory {
  switch (code) {
    case 'SIDECAR_NOT_FOUND':
    case 'SIDECAR_NOT_RUNNING':
    case 'SIDECAR_START_FAILED':
    case 'MODEL_NOT_FOUND':
    case 'INVALID_GGUF':
    case 'VRAM_OOM':
      return 'model';
    case 'DOWNLOAD_FAILED':
    case 'CHECKSUM_MISMATCH':
    case 'INSUFFICIENT_DISK_SPACE':
      return 'download';
    case 'TTS_BINARY_NOT_FOUND':
    case 'TTS_VOICE_NOT_INSTALLED':
    case 'TTS_SYNTHESIS_FAILED':
      return 'tts';
    case 'CONTEXT_LENGTH_EXCEEDED':
      return 'chat';
    default:
      return 'system';
  }
}

/**
 * Resolves the automatic 1-click recovery CTA for a backend `ErrorPayload['code']`.
 */
export function resolveErrorRecoveryAction(
  code: string,
  locale: 'fa' | 'en' = readLocaleSafe(),
  opts?: Pick<NotifyErrorPayloadOptions, 'onRecoverVram' | 'onNewChat'>,
): NotificationAction | undefined {
  const isFa = locale === 'fa';

  switch (code) {
    case 'SIDECAR_NOT_FOUND':
    case 'SIDECAR_NOT_RUNNING':
    case 'SIDECAR_START_FAILED':
    case 'MODEL_NOT_FOUND':
    case 'INVALID_GGUF':
      return {
        label: isFa ? 'بازکردن مدل‌ها' : 'Open Models',
        onClick: () => {
          useSettingsStore.getState().setActiveModal('models');
        },
      };

    case 'VRAM_OOM':
      return {
        label: isFa ? 'بازیابی حافظه (VRAM)' : 'Recover VRAM',
        onClick: () => {
          if (opts?.onRecoverVram) {
            opts.onRecoverVram();
            return;
          }
          void import('@/stores/modelStore')
            .then(({ useModelStore }) => {
              const ms = useModelStore.getState();
              if (typeof ms.recoverFromOom === 'function') {
                void ms.recoverFromOom();
              } else {
                useSettingsStore.getState().setActiveModal('models');
              }
            })
            .catch(() => {
              useSettingsStore.getState().setActiveModal('models');
            });
        },
      };

    case 'CONTEXT_LENGTH_EXCEEDED':
      return {
        label: isFa ? 'گفت‌وگوی جدید' : 'New Chat',
        onClick: () => {
          if (opts?.onNewChat) {
            opts.onNewChat();
            return;
          }
          void import('@/stores/chatStore')
            .then(({ useChatStore }) => {
              void useChatStore.getState().createNewChat();
            })
            .catch(() => {});
        },
      };

    case 'INSUFFICIENT_DISK_SPACE':
      return {
        label: isFa ? 'مدیریت فضا' : 'Open Storage',
        onClick: () => {
          const settings = useSettingsStore.getState();
          if (typeof settings.openSettingsTab === 'function') {
            settings.openSettingsTab('data');
          } else {
            settings.setActiveModal('settings');
          }
        },
      };

    case 'TTS_BINARY_NOT_FOUND':
    case 'TTS_VOICE_NOT_INSTALLED':
      return {
        label: isFa ? 'بازکردن صداها' : 'Open Voices',
        onClick: () => {
          useSettingsStore.getState().setActiveModal('voices');
        },
      };

    case 'PROVIDER_ERROR':
    case 'STREAM_TIMEOUT':
      return {
        label: isFa ? 'بازکردن تنظیمات' : 'Open Settings',
        onClick: () => {
          const settings = useSettingsStore.getState();
          if (typeof settings.openSettingsTab === 'function') {
            settings.openSettingsTab('hardware');
          } else {
            settings.setActiveModal('settings');
          }
        },
      };

    default:
      return undefined;
  }
}

/**
 * Surfaces a structured backend `ErrorPayload` with its `suggestionFa` hint
 * and an automatic 1-click recovery CTA mapped from `payload.code`.
 */
export function notifyErrorPayload(
  payload: ErrorPayload | ErrorPayloadLike,
  opts?: NotifyErrorPayloadOptions,
): string {
  const locale = readLocaleSafe();
  const code = String(payload.code);
  const message =
    locale === 'fa'
      ? payload.messageFa?.trim() || payload.message?.trim() || code
      : payload.message?.trim() || payload.messageFa?.trim() || code;
  const suggestion = normalizeSuggestion(
    locale === 'fa'
      ? payload.suggestionFa
      : (payload.suggestionEn ?? payload.suggestionFa),
  );

  const action =
    opts?.action === null
      ? undefined
      : (opts?.action ?? resolveErrorRecoveryAction(code, locale, opts));

  const tone: NotificationTone =
    opts?.tone ?? (code === 'CANCELLED' ? 'info' : 'error');
  const category = opts?.category ?? inferErrorCategory(code);

  const defaultDuration =
    opts?.durationMs !== undefined
      ? opts.durationMs
      : action || suggestion
        ? Math.max(readNotificationPrefs().toastDurationMs, 7000)
        : undefined;

  return useNotificationStore.getState().notify({
    title: opts?.title,
    message,
    suggestion,
    tone,
    category,
    sticky: opts?.sticky,
    durationMs: defaultDuration,
    dedupeKey: opts?.dedupeKey ?? `error:${code}`,
    action,
    playSound: opts?.playSound ?? tone === 'error',
    desktopNotify: opts?.desktopNotify,
    recordHistory: opts?.recordHistory,
    force: opts?.force,
  });
}
