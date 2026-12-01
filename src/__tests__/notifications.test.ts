import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { NotificationCenter } from '@/components/notifications/NotificationCenter';
import { ToastViewport } from '@/components/notifications/ToastViewport';
import {
  closeAudioContext,
  playNotificationChime,
  type SoundTone,
} from '@/lib/sound';
import {
  MAX_HISTORY_ITEMS,
  MAX_VISIBLE_TOASTS,
  notifyErrorPayload,
  pushLegacyToast,
  useNotificationStore,
} from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

function resetNotificationStore() {
  const store = useNotificationStore.getState();
  store.dismissAllToasts();
  store.clearHistory();
  store.setHistoryOpen(false);
}

describe('Notification Store & Audio Feedback', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-04-15T10:00:00.000Z'));
    resetNotificationStore();
    closeAudioContext();
  });

  afterEach(() => {
    resetNotificationStore();
    closeAudioContext();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('deduplicates active toasts with matching dedupeKey and refreshes timer & message', () => {
    const store = useNotificationStore.getState();

    const firstId = store.notify({
      title: 'بارگذاری مدل',
      message: 'در حال بارگذاری…',
      tone: 'info',
      category: 'model',
      dedupeKey: 'model-load',
      durationMs: 4000,
    });

    vi.advanceTimersByTime(3000);
    expect(useNotificationStore.getState().toasts).toHaveLength(1);

    const secondId = store.notify({
      title: 'مدل آماده است',
      message: 'Qwen 2.5 با موفقیت بارگذاری شد.',
      tone: 'success',
      category: 'model',
      dedupeKey: 'model-load',
      durationMs: 4000,
    });

    const stateAfterUpdate = useNotificationStore.getState();
    expect(secondId).toBe(firstId);
    expect(stateAfterUpdate.toasts).toHaveLength(1);
    expect(stateAfterUpdate.history).toHaveLength(1);
    expect(stateAfterUpdate.toasts[0]?.message).toBe(
      'Qwen 2.5 با موفقیت بارگذاری شد.',
    );
    expect(stateAfterUpdate.toasts[0]?.tone).toBe('success');
    expect(stateAfterUpdate.toasts[0]?.timerEpoch).toBe(2);

    // Original 4000ms deadline (only 1000ms away) must NOT dismiss because timer refreshed
    vi.advanceTimersByTime(2500);
    expect(useNotificationStore.getState().toasts).toHaveLength(1);

    // Full refreshed 4000ms elapses -> now dismisses
    vi.advanceTimersByTime(1600);
    expect(useNotificationStore.getState().toasts).toHaveLength(0);

    // Once dismissed, a new notification with the same dedupeKey spawns a fresh toast
    const thirdId = store.notify({
      message: 'بارگذاری مجدد',
      dedupeKey: 'model-load',
      durationMs: 3000,
    });
    expect(thirdId).not.toBe(firstId);
    expect(useNotificationStore.getState().toasts).toHaveLength(1);
    expect(useNotificationStore.getState().history).toHaveLength(2);
  });

  it('enforces max 4 visible toasts and rolls off the oldest non-sticky toast first', () => {
    const store = useNotificationStore.getState();

    const stickyId = store.notify({
      message: 'کمبود حافظه گرافیکی',
      tone: 'error',
      category: 'model',
      sticky: true,
    });
    const id2 = store.notify({ message: 'اعلان ۲', durationMs: 5000 });
    const id3 = store.notify({ message: 'اعلان ۳', durationMs: 5000 });
    const id4 = store.notify({ message: 'اعلان ۴', durationMs: 5000 });
    const id5 = store.notify({ message: 'اعلان ۵', durationMs: 5000 });
    const id6 = store.notify({ message: 'اعلان ۶', durationMs: 5000 });

    const { toasts, history } = useNotificationStore.getState();
    expect(toasts).toHaveLength(MAX_VISIBLE_TOASTS);
    // Sticky toast stays pinned while oldest non-sticky toasts (id2, id3) roll off
    expect(toasts.map((t) => t.id)).toEqual([stickyId, id4, id5, id6]);
    expect(toasts.some((t) => t.id === id2)).toBe(false);
    expect(toasts.some((t) => t.id === id3)).toBe(false);
    // All 6 items remain recorded in chronological history (newest first)
    expect(history).toHaveLength(6);
    expect(history[0]?.id).toBe(id6);
  });

  it('accurately pauses and resumes remaining auto-dismiss time across hover cycles', () => {
    const store = useNotificationStore.getState();

    const id = store.notify({
      message: 'ذخیره انجام شد',
      tone: 'success',
      durationMs: 5000,
    });

    // 2000ms elapses -> 3000ms remaining
    vi.advanceTimersByTime(2000);
    store.pauseToast(id);

    let active = useNotificationStore.getState().toasts[0];
    expect(active?.paused).toBe(true);
    expect(active?.remainingMs).toBe(3000);

    // Stay paused for 15 seconds -> must remain visible
    vi.advanceTimersByTime(15_000);
    expect(useNotificationStore.getState().toasts).toHaveLength(1);

    // Resume and let 1000ms elapse -> pause again (2000ms remaining)
    store.resumeToast(id);
    vi.advanceTimersByTime(1000);
    store.pauseToast(id);

    active = useNotificationStore.getState().toasts[0];
    expect(active?.paused).toBe(true);
    expect(active?.remainingMs).toBe(2000);

    vi.advanceTimersByTime(10_000);
    expect(useNotificationStore.getState().toasts).toHaveLength(1);

    // Final resume -> should survive 1900ms, dismiss after 2000ms
    store.resumeToast(id);
    vi.advanceTimersByTime(1900);
    expect(useNotificationStore.getState().toasts).toHaveLength(1);

    vi.advanceTimersByTime(150);
    expect(useNotificationStore.getState().toasts).toHaveLength(0);
  });

  it('tracks unreadCount accurately across markRead, markAllRead, clearHistory, and 60-item cap', () => {
    const store = useNotificationStore.getState();

    const id1 = store.notify({ message: 'پیام اول', category: 'chat' });
    const id2 = store.notify({ message: 'پیام دوم', category: 'download' });
    store.notify({ message: 'پیام سوم', tone: 'error', category: 'model' });

    expect(useNotificationStore.getState().unreadCount).toBe(3);

    store.markRead(id1);
    expect(useNotificationStore.getState().unreadCount).toBe(2);
    // Marking an already-read item is idempotent
    store.markRead(id1);
    expect(useNotificationStore.getState().unreadCount).toBe(2);

    store.markAllRead();
    expect(useNotificationStore.getState().unreadCount).toBe(0);
    expect(useNotificationStore.getState().history.every((h) => h.read)).toBe(true);

    // Clear history resets list and unread count
    store.notify({ message: 'جدید', category: 'system' });
    expect(useNotificationStore.getState().unreadCount).toBe(1);
    store.clearHistory();
    expect(useNotificationStore.getState().history).toHaveLength(0);
    expect(useNotificationStore.getState().unreadCount).toBe(0);

    // Cap history at MAX_HISTORY_ITEMS (60)
    for (let i = 0; i < MAX_HISTORY_ITEMS + 15; i += 1) {
      store.notify({ message: `رویداد ${i}`, durationMs: 5000 });
    }
    expect(useNotificationStore.getState().history).toHaveLength(MAX_HISTORY_ITEMS);
    expect(useNotificationStore.getState().unreadCount).toBe(MAX_HISTORY_ITEMS);
    expect(useNotificationStore.getState().history[0]?.message).toBe(
      `رویداد ${MAX_HISTORY_ITEMS + 14}`,
    );
    expect(id2).toBeTruthy();
  });

  it('triggers notification action, marks it read, and dismisses the active toast', () => {
    const store = useNotificationStore.getState();
    const undoSpy = vi.fn();

    const id = store.notify({
      title: 'گفت‌وگو حذف شد',
      message: 'برای بازیابی کلیک کنید.',
      tone: 'info',
      category: 'chat',
      durationMs: 6000,
      action: {
        label: 'بازگردانی',
        onClick: undoSpy,
      },
    });

    expect(useNotificationStore.getState().toasts).toHaveLength(1);
    expect(useNotificationStore.getState().unreadCount).toBe(1);

    store.triggerAction(id);

    expect(undoSpy).toHaveBeenCalledTimes(1);
    expect(useNotificationStore.getState().toasts).toHaveLength(0);
    expect(useNotificationStore.getState().unreadCount).toBe(0);
    expect(useNotificationStore.getState().history[0]?.read).toBe(true);
  });

  it('supports pushLegacyToast helper cleanly without breaking existing callers', () => {
    const id = pushLegacyToast('کپی شد', 'success');
    const state = useNotificationStore.getState();

    expect(id).toBeTruthy();
    expect(state.toasts).toHaveLength(1);
    expect(state.toasts[0]?.message).toBe('کپی شد');
    expect(state.toasts[0]?.tone).toBe('success');
    expect(state.toasts[0]?.category).toBe('system');
  });

  it('respects settingsStore notificationsEnabled and toastDurationMs preferences', () => {
    const prev = useSettingsStore.getState();
    try {
      useSettingsStore.setState({
        notificationsEnabled: true,
        toastDurationMs: 8000,
      });

      const store = useNotificationStore.getState();
      store.notify({ message: 'اعلان ۸ ثانیه‌ای' });
      expect(useNotificationStore.getState().toasts[0]?.durationMs).toBe(8000);

      // Disable notifications globally -> non-forced toast does not pop up, forced toast still shows
      useSettingsStore.setState({ notificationsEnabled: false });
      store.dismissAllToasts();

      store.notify({ message: 'اعلان عادی خاموش' });
      expect(useNotificationStore.getState().toasts).toHaveLength(0);
      expect(useNotificationStore.getState().history[0]?.message).toBe(
        'اعلان عادی خاموش',
      );

      store.notify({ message: 'اعلان آزمایشی اجباری', force: true });
      expect(useNotificationStore.getState().toasts).toHaveLength(1);
    } finally {
      useSettingsStore.setState(prev, true);
    }
  });

  it('synthesizes WebAudio chimes safely and respects prefers-reduced-motion', () => {
    // Without AudioContext (default jsdom), fails silently and returns false
    expect(playNotificationChime('success')).toBe(false);

    // Provide a lightweight AudioContext stub
    const startSpy = vi.fn();
    const stopSpy = vi.fn();

    class MockAudioContext {
      state: AudioContextState = 'running';
      currentTime = 0;
      destination = {};
      createOscillator() {
        return {
          type: 'sine',
          frequency: { setValueAtTime: vi.fn() },
          connect: vi.fn(),
          disconnect: vi.fn(),
          start: startSpy,
          stop: stopSpy,
          onended: null as null | (() => void),
        };
      }
      createGain() {
        return {
          gain: {
            setValueAtTime: vi.fn(),
            linearRampToValueAtTime: vi.fn(),
            exponentialRampToValueAtTime: vi.fn(),
          },
          connect: vi.fn(),
          disconnect: vi.fn(),
        };
      }
      close() {
        this.state = 'closed';
        return Promise.resolve();
      }
    }

    vi.stubGlobal('AudioContext', MockAudioContext);

    const tones: SoundTone[] = ['info', 'success', 'warning', 'error'];
    for (const tone of tones) {
      expect(playNotificationChime(tone)).toBe(true);
    }
    expect(startSpy).toHaveBeenCalled();
    expect(stopSpy).toHaveBeenCalled();

    // Respects prefers-reduced-motion: reduce
    vi.stubGlobal('matchMedia', () => ({ matches: true }));
    expect(playNotificationChime('success')).toBe(false);
  });

  it('fires Web/Desktop Notification only when desktopNotify is true and document is hidden', () => {
    const notificationCtor = vi.fn();
    Object.assign(notificationCtor, {
      permission: 'granted',
      requestPermission: vi.fn().mockResolvedValue('granted'),
    });
    vi.stubGlobal('Notification', notificationCtor);

    const hiddenGetter = vi.spyOn(document, 'hidden', 'get');

    // Visible tab -> no desktop notification
    hiddenGetter.mockReturnValue(false);
    useNotificationStore.getState().notify({
      title: 'دانلود کامل شد',
      message: 'مدل آماده استفاده است.',
      tone: 'success',
      category: 'download',
      desktopNotify: true,
    });
    expect(notificationCtor).not.toHaveBeenCalled();

    // Hidden tab -> fires desktop notification
    hiddenGetter.mockReturnValue(true);
    useNotificationStore.getState().notify({
      title: 'پاسخ آماده شد',
      message: 'تولید متن در پس‌زمینه پایان یافت.',
      tone: 'success',
      category: 'chat',
      desktopNotify: true,
    });
    expect(notificationCtor).toHaveBeenCalledTimes(1);
    expect(notificationCtor).toHaveBeenCalledWith(
      'پاسخ آماده شد',
      expect.objectContaining({
        body: 'تولید متن در پس‌زمینه پایان یافت.',
      }),
    );
  });
});

describe('ToastViewport & NotificationCenter UI interactions', () => {
  const prevSettings = useSettingsStore.getState();

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    resetNotificationStore();
    useSettingsStore.setState({ locale: 'fa', numerals: 'persian', calendar: 'jalali' });
  });

  afterEach(() => {
    resetNotificationStore();
    useSettingsStore.setState(prevSettings, true);
    vi.unstubAllGlobals();
  });

  it('renders ToastViewport with pause-on-hover countdown bar and clickable action', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);
    const onRecover = vi.fn();

    try {
      await act(() => root.render(createElement(ToastViewport)));

      await act(() => {
        useNotificationStore.getState().notify({
          title: 'هشدار حافظه',
          message: 'برای بازیابی کلیک کنید.',
          tone: 'warning',
          category: 'model',
          durationMs: 6000,
          action: { label: 'بازیابی', onClick: onRecover },
        });
      });

      const region = host.querySelector('#fyby-toast-viewport');
      expect(region?.getAttribute('role')).toBe('region');
      expect(region?.getAttribute('dir')).toBe('rtl');
      expect(region?.className).toContain('bottom-36');
      expect(region?.className).toContain('end-5');

      const toastCard = host.querySelector('[data-toast-id]') as HTMLElement | null;
      const countdown = host.querySelector('[data-toast-countdown]') as HTMLElement | null;
      expect(toastCard).not.toBeNull();
      expect(countdown).not.toBeNull();
      expect(countdown?.style.animationPlayState).toBe('running');

      // Hover pauses both store timer and visual countdown bar
      await act(() => {
        toastCard!.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }));
      });
      expect(toastCard?.getAttribute('data-paused')).toBe('true');
      expect(countdown?.style.animationPlayState).toBe('paused');

      // Clicking action runs callback and auto-dismisses toast
      const actionBtn = Array.from(host.querySelectorAll('button')).find(
        (b) => b.textContent?.trim() === 'بازیابی',
      );
      expect(actionBtn).toBeDefined();
      await act(() => {
        actionBtn!.click();
      });
      expect(onRecover).toHaveBeenCalledTimes(1);
      expect(host.querySelector('[data-toast-id]')).toBeNull();
    } finally {
      await act(() => root.unmount());
      host.remove();
    }
  });

  it('renders NotificationCenter with Persian unread badge, filters, mark-all-read, and Escape close', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    try {
      useNotificationStore.getState().notify({
        message: 'خطای اتصال موتور',
        tone: 'error',
        category: 'model',
      });
      useNotificationStore.getState().notify({
        message: 'پاسخ پس‌زمینه آماده شد',
        tone: 'success',
        category: 'chat',
      });
      useNotificationStore.getState().notify({
        message: 'دانلود مدل کامل شد',
        tone: 'success',
        category: 'download',
      });

      await act(() => root.render(createElement(NotificationCenter)));

      const bell = host.querySelector('#fyby-notification-bell') as HTMLButtonElement | null;
      expect(bell).not.toBeNull();
      expect(bell?.getAttribute('data-unread-count')).toBe('3');
      // Persian digit badge for 3
      expect(bell?.textContent).toContain('۳');

      // Open popover
      await act(() => {
        bell!.click();
      });
      expect(host.querySelector('#fyby-notification-panel')).not.toBeNull();
      expect(host.querySelectorAll('[data-notification-id]')).toHaveLength(3);

      // Filter to Errors tab
      const errorsTab = Array.from(host.querySelectorAll('[role="tab"]')).find((el) =>
        el.textContent?.includes('خطاها'),
      ) as HTMLButtonElement | undefined;
      expect(errorsTab).toBeDefined();
      await act(() => {
        errorsTab!.click();
      });
      expect(host.querySelectorAll('[data-notification-id]')).toHaveLength(1);

      // Mark all read clears unread badge
      const markAllBtn = Array.from(host.querySelectorAll('button')).find((el) =>
        el.textContent?.includes('خواندن همه'),
      ) as HTMLButtonElement | undefined;
      expect(markAllBtn).toBeDefined();
      await act(() => {
        markAllBtn!.click();
      });
      expect(useNotificationStore.getState().unreadCount).toBe(0);
      expect(bell?.getAttribute('data-unread-count')).toBe('0');

      // Press Escape -> closes panel cleanly
      await act(() => {
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      });
      expect(host.querySelector('#fyby-notification-panel')).toBeNull();
    } finally {
      await act(() => root.unmount());
      host.remove();
    }
  });

  it('renders suggestion hints in ToastViewport & NotificationCenter and maps ErrorPayload codes to 1-click recovery CTAs', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);
    const recoverSpy = vi.fn();
    const newChatSpy = vi.fn();

    try {
      // 1. SIDECAR_NOT_RUNNING -> opens Models modal + surfaces suggestionFa
      const sidecarId = notifyErrorPayload({
        code: 'SIDECAR_NOT_RUNNING',
        message: 'Sidecar is not running',
        messageFa: 'موتور مدل محلی فعال نیست.',
        recoverable: true,
        suggestionFa: 'ابتدا از بخش مدل‌ها یک مدل بارگذاری کنید.',
      });

      const sidecarToast = useNotificationStore
        .getState()
        .toasts.find((t) => t.id === sidecarId);
      expect(sidecarToast?.suggestion).toBe(
        'ابتدا از بخش مدل‌ها یک مدل بارگذاری کنید.',
      );
      expect(sidecarToast?.action?.label).toBe('بازکردن مدل‌ها');
      useNotificationStore.getState().triggerAction(sidecarId);
      expect(useSettingsStore.getState().activeModal).toBe('models');

      // 2. VRAM_OOM -> calls onRecoverVram hook
      const oomId = notifyErrorPayload(
        {
          code: 'VRAM_OOM',
          message: 'Out of VRAM',
          messageFa: 'حافظه گرافیکی پر شد.',
          recoverable: true,
          suggestionFa: 'لایه‌های GPU را کاهش دهید.',
        },
        { onRecoverVram: recoverSpy },
      );
      useNotificationStore.getState().triggerAction(oomId);
      expect(recoverSpy).toHaveBeenCalledTimes(1);

      // 3. CONTEXT_LENGTH_EXCEEDED -> calls onNewChat hook
      const ctxId = notifyErrorPayload(
        {
          code: 'CONTEXT_LENGTH_EXCEEDED',
          message: 'Context limit exceeded',
          messageFa: 'طول گفت‌وگو از سقف زمینه مدل بیشتر شد.',
          recoverable: true,
          suggestionFa: 'گفت‌وگوی جدیدی آغاز کنید.',
        },
        { onNewChat: newChatSpy },
      );
      useNotificationStore.getState().triggerAction(ctxId);
      expect(newChatSpy).toHaveBeenCalledTimes(1);

      // 4. INSUFFICIENT_DISK_SPACE -> opens Settings Data tab
      const diskId = notifyErrorPayload({
        code: 'INSUFFICIENT_DISK_SPACE',
        message: 'Not enough disk space',
        messageFa: 'فضای دیسک کافی نیست.',
        recoverable: true,
        suggestionFa: 'فایل‌های نیمه‌تمام را پاک کنید.',
      });
      useNotificationStore.getState().triggerAction(diskId);
      expect(useSettingsStore.getState().activeModal).toBe('settings');
      expect(useSettingsStore.getState().settingsInitialTab).toBe('data');

      // 5. TTS_VOICE_NOT_INSTALLED -> opens Voices modal
      const ttsId = notifyErrorPayload({
        code: 'TTS_VOICE_NOT_INSTALLED',
        message: 'Voice missing',
        messageFa: 'مدل صدای فارسی نصب نشده است.',
        recoverable: true,
        suggestionFa: 'یک صدای فارسی دانلود کنید.',
      });
      useNotificationStore.getState().triggerAction(ttsId);
      expect(useSettingsStore.getState().activeModal).toBe('voices');

      // 6. PROVIDER_ERROR & STREAM_TIMEOUT -> opens Settings Hardware/Remote tab
      const providerId = notifyErrorPayload({
        code: 'STREAM_TIMEOUT',
        message: 'Stream timed out',
        messageFa: 'زمان انتظار برای پاسخ به پایان رسید.',
        recoverable: true,
        suggestionFa: 'اتصال یا نشانی سرویس‌دهنده را بررسی کنید.',
      });

      // Render both ToastViewport & NotificationCenter to verify suggestion DOM display
      await act(() =>
        root.render(
          createElement(
            'div',
            null,
            createElement(ToastViewport),
            createElement(NotificationCenter),
          ),
        ),
      );

      const toastSuggestion = host.querySelector('[data-toast-suggestion]');
      expect(toastSuggestion?.textContent).toBe(
        'اتصال یا نشانی سرویس‌دهنده را بررسی کنید.',
      );

      const bell = host.querySelector('#fyby-notification-bell') as HTMLButtonElement;
      await act(() => {
        bell.click();
      });

      const feedSuggestion = host.querySelector('[data-notification-suggestion]');
      expect(feedSuggestion?.textContent).toBe(
        'اتصال یا نشانی سرویس‌دهنده را بررسی کنید.',
      );

      await act(() => {
        useNotificationStore.getState().triggerAction(providerId);
      });
      expect(useSettingsStore.getState().activeModal).toBe('settings');
      expect(useSettingsStore.getState().settingsInitialTab).toBe('hardware');
    } finally {
      await act(() => root.unmount());
      host.remove();
    }
  });
});
