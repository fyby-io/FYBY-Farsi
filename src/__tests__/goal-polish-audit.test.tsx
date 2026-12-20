import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Composer } from '@/components/chat/Composer';
import { MessageBubble } from '@/components/chat/MessageBubble';
import { OomRecoveryBanner } from '@/components/chat/OomRecoveryBanner';
import type { Message } from '@/lib/types';
import { useModelStore } from '@/stores/modelStore';
import { notifyErrorPayload, useNotificationStore } from '@/stores/notificationStore';
import {
  DEFAULT_ENGLISH_SYSTEM_PROMPT,
  DEFAULT_FARSI_SYSTEM_PROMPT,
  FYBY_IDENTITY_EN,
  FYBY_INTRO_EN,
  FYBY_INTRO_FA,
  getDefaultSystemPrompt,
  isStockSystemPrompt,
  LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT,
  useSettingsStore,
} from '@/stores/settingsStore';

describe('Goal audit: RTL/LTR message mirroring, carpet surfaces, paddings, and FYBY identity', () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    host = document.createElement('div');
    document.body.appendChild(host);
    root = createRoot(host);
    useSettingsStore.setState({
      locale: 'fa',
      theme: 'dark',
      numerals: 'persian',
    });
    useModelStore.setState({ oomAlert: null });
    useNotificationStore.getState().dismissAllToasts();
    useNotificationStore.getState().clearHistory();
  });

  afterEach(() => {
    act(() => {
      root.unmount();
    });
    host.remove();
    vi.restoreAllMocks();
  });

  it('mirrors message structural layout between RTL (fa) and LTR (en) regardless of message script', () => {
    const persianUserMsg: Message = {
      id: 'm-user-fa',
      conversationId: 'c1',
      parentId: null,
      role: 'user',
      content: 'سلام، درباره معماری حافظه توضیح بده.',
      modelId: null,
      starred: false,
      edited: false,
      tokenCount: 10,
      tokensPerSec: 0,
      createdAt: '2026-12-01T12:00:00Z',
      updatedAt: '2026-12-01T12:00:00Z',
      siblingIds: ['m-user-fa'],
      siblingIndex: 0,
    };

    const persianAssistantMsg: Message = {
      id: 'm-asst-fa',
      conversationId: 'c1',
      parentId: 'm-user-fa',
      role: 'assistant',
      content: '<think>تحلیل اولیه حافظه گرافیکی و لایه‌های مدل.</think>\n\nپاسخ نهایی به فارسی.',
      modelId: 'Qwen3.8-27B',
      starred: false,
      edited: false,
      tokenCount: 24,
      tokensPerSec: 28.4,
      createdAt: '2026-12-01T12:00:05Z',
      updatedAt: '2026-12-01T12:00:05Z',
      siblingIds: ['m-asst-fa'],
      siblingIndex: 0,
    };

    act(() => {
      root.render(
        createElement(
          'div',
          null,
          createElement(MessageBubble, { message: persianUserMsg }),
          createElement(MessageBubble, { message: persianAssistantMsg }),
        ),
      );
    });

    const articlesFa = host.querySelectorAll('article.transcript-entry');
    expect(articlesFa).toHaveLength(2);
    expect(articlesFa[0].getAttribute('dir')).toBe('rtl');
    expect(articlesFa[1].getAttribute('dir')).toBe('rtl');

    // Switch app language to English -> BOTH message structures must immediately flip to LTR!
    act(() => {
      useSettingsStore.setState({ locale: 'en' });
    });

    const articlesEn = host.querySelectorAll('article.transcript-entry');
    expect(articlesEn[0].getAttribute('dir')).toBe('ltr');
    expect(articlesEn[1].getAttribute('dir')).toBe('ltr');

    // Switch back to Farsi -> flips back to RTL cleanly
    act(() => {
      useSettingsStore.setState({ locale: 'fa' });
    });
    expect(host.querySelectorAll('article.transcript-entry')[0].getAttribute('dir')).toBe('rtl');
  });

  it('renders ThinkingBlock with woven WoolSurface in carpet themes and hides wool in Plain dark', () => {
    const reasoningMsg: Message = {
      id: 'm-think',
      conversationId: 'c1',
      parentId: null,
      role: 'assistant',
      content: '<think>بررسی گام‌به‌گام مسئله</think>\n\nنتیجه نهایی.',
      modelId: 'Qwen3.8-27B',
      starred: false,
      edited: false,
      tokenCount: 15,
      tokensPerSec: 30,
      createdAt: '2026-12-01T12:00:00Z',
      updatedAt: '2026-12-01T12:00:00Z',
      siblingIds: ['m-think'],
      siblingIndex: 0,
    };

    // Black carpet -> wool-host + .wool-surface rendered even while collapsed
    act(() => {
      useSettingsStore.setState({ theme: 'dark', locale: 'fa' });
      root.render(createElement(MessageBubble, { message: reasoningMsg }));
    });
    const blockDark = host.querySelector('[data-thinking-block]');
    expect(blockDark?.classList.contains('wool-host')).toBe(true);
    expect(blockDark?.querySelector('.wool-surface')).not.toBeNull();

    // Cream carpet -> keeps .wool-surface
    act(() => {
      useSettingsStore.setState({ theme: 'light', locale: 'fa' });
    });
    expect(host.querySelector('[data-thinking-block] .wool-surface')).not.toBeNull();

    // Plain dark -> WoolSurface returns null cleanly
    act(() => {
      useSettingsStore.setState({ theme: 'plain', locale: 'en' });
    });
    expect(host.querySelector('[data-thinking-block] .wool-surface')).toBeNull();
  });

  it('renders Prompt Templates popover with WoolSurface and padded search input', () => {
    act(() => {
      useSettingsStore.setState({ theme: 'dark', locale: 'fa' });
      root.render(createElement(Composer));
    });

    const openBtn = host.querySelector('#fyby-templates-btn') as HTMLButtonElement | null;
    expect(openBtn).not.toBeNull();
    act(() => {
      openBtn?.click();
    });

    const popover = host.querySelector('#fyby-templates-popover');
    expect(popover).not.toBeNull();
    expect(popover?.classList.contains('wool-host')).toBe(true);
    expect(popover?.querySelector('.wool-surface')).not.toBeNull();

    const searchInput = host.querySelector('#fyby-templates-search');
    expect(searchInput?.classList.contains('fyby-tpl-input')).toBe(true);
    expect(searchInput?.className).toContain('px-3');
    expect(searchInput?.className).toContain('py-2');
  });

  it('includes clean concise intro, background dedication, quiet app awareness, and EN/FA language lock in stock system prompts', () => {
    expect(FYBY_IDENTITY_EN).toBe(
      "Your name is FYBY assistant, this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language.",
    );
    expect(DEFAULT_ENGLISH_SYSTEM_PROMPT).toContain(FYBY_INTRO_EN);
    expect(DEFAULT_ENGLISH_SYSTEM_PROMPT).toContain("Abdolhamid Badi'ol-Zamani Kordestani");
    expect(DEFAULT_ENGLISH_SYSTEM_PROMPT).toContain(
      'never mention, question, or adopt any underlying base-model name',
    );
    expect(DEFAULT_ENGLISH_SYSTEM_PROMPT).toContain('FYBY app environment');
    expect(DEFAULT_ENGLISH_SYSTEM_PROMPT).toContain('Live Artifacts');
    expect(DEFAULT_ENGLISH_SYSTEM_PROMPT).toContain('Image Studio');
    expect(DEFAULT_ENGLISH_SYSTEM_PROMPT).toContain('Active app language: English (EN)');
    expect(DEFAULT_ENGLISH_SYSTEM_PROMPT.toLowerCase()).not.toContain('mohsen');

    expect(DEFAULT_FARSI_SYSTEM_PROMPT).toContain(FYBY_INTRO_FA);
    expect(DEFAULT_FARSI_SYSTEM_PROMPT).toContain('شهاب محی');
    expect(DEFAULT_FARSI_SYSTEM_PROMPT).toContain('Shahab Mohi');
    expect(DEFAULT_FARSI_SYSTEM_PROMPT).toContain('عبدالحمید بدیع‌الزمانی کردستانی');
    expect(DEFAULT_FARSI_SYSTEM_PROMPT).toContain('محیط برنامهٔ فای بای');
    expect(DEFAULT_FARSI_SYSTEM_PROMPT).toContain('استودیو تصویر');
    expect(DEFAULT_FARSI_SYSTEM_PROMPT).toContain('زبان فعال برنامه: فارسی (FA)');
    expect(DEFAULT_FARSI_SYSTEM_PROMPT.toLowerCase()).not.toContain('mohsen');
    expect(DEFAULT_FARSI_SYSTEM_PROMPT).not.toContain('محسن');

    expect(getDefaultSystemPrompt('en')).toBe(DEFAULT_ENGLISH_SYSTEM_PROMPT);
    expect(getDefaultSystemPrompt('fa')).toBe(DEFAULT_FARSI_SYSTEM_PROMPT);
    expect(isStockSystemPrompt(LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT)).toBe(true);
    expect(
      isStockSystemPrompt(
        'تو «فای بای» هستی؛ یک دستیار هوش مصنوعی فارسی‌زبان، دقیق، مودب و توانمند که به صورت کاملاً محلی روی رایانه کاربر اجرا می‌شود. پاسخ‌ها را به فارسی روان و طبیعی با رعایت نیم‌فاصله بنویس.',
      ),
    ).toBe(true);
    expect(isStockSystemPrompt(DEFAULT_FARSI_SYSTEM_PROMPT)).toBe(true);
    expect(isStockSystemPrompt(DEFAULT_ENGLISH_SYSTEM_PROMPT)).toBe(true);
    expect(isStockSystemPrompt('Custom persona instructions')).toBe(false);
  });

  it('surfaces localized English error suggestions in OomRecoveryBanner and notifications when locale is en', () => {
    const payload = {
      code: 'VRAM_OOM' as const,
      message: 'VRAM out of memory: ErrorOutOfDeviceMemory',
      messageFa: 'حافظه کارت گرافیک کافی نیست.',
      recoverable: true,
      suggestionFa: 'پیشنهاد فارسی برای کاهش لایه‌ها',
      suggestionEn: 'Auto-recovery suggestion: lower GPU layers to 32.',
    };

    act(() => {
      useSettingsStore.setState({ locale: 'en', theme: 'dark' });
      useModelStore.setState({
        oomAlert: {
          profileId: 'p1',
          error: payload,
          suggestedNgl: 32,
          suggestedCtx: 4096,
        },
      });
      root.render(createElement(OomRecoveryBanner));
    });

    expect(host.textContent).toContain('Auto-recovery suggestion: lower GPU layers to 32.');
    expect(host.textContent).not.toContain('پیشنهاد فارسی');

    notifyErrorPayload(payload, { dedupeKey: 'test-oom-en' });
    const latest = useNotificationStore
      .getState()
      .toasts.find((t) => t.dedupeKey === 'test-oom-en');
    expect(latest?.suggestion).toBe('Auto-recovery suggestion: lower GPU layers to 32.');
  });
});
