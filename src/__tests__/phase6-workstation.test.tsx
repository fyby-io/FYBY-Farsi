import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { AssistantsModal } from '@/components/assistants/AssistantsModal';
import { MessageBubble } from '@/components/chat/MessageBubble';
import { SettingsModal } from '@/components/settings/SettingsModal';
import type { Message } from '@/lib/types';
import {
  PREVIEW_BUILTIN_ASSISTANTS,
  useAssistantStore,
} from '@/stores/assistantStore';
import { useSettingsStore } from '@/stores/settingsStore';

function mockDialogProto() {
  if (typeof HTMLDialogElement !== 'undefined') {
    if (!HTMLDialogElement.prototype.showModal) {
      HTMLDialogElement.prototype.showModal = function showModal() {
        this.setAttribute('open', '');
      };
    }
    if (!HTMLDialogElement.prototype.close) {
      HTMLDialogElement.prototype.close = function close() {
        this.removeAttribute('open');
      };
    }
  }
}

describe('Phase 6: Custom Assistants, Local OpenAI API Server & Privacy Web Search', () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    mockDialogProto();
    host = document.createElement('div');
    document.body.appendChild(host);
    root = createRoot(host);
    useSettingsStore.setState({
      activeModal: null,
      settingsInitialTab: 'hardware',
      locale: 'fa',
      theme: 'dark',
    });
    useAssistantStore.setState({
      assistants: [...PREVIEW_BUILTIN_ASSISTANTS],
      activeAssistantId: null,
      webSearchEnabled: false,
      webSearchConfig: {
        provider: 'duckduckgo',
        searxngUrl: '',
        apiKey: '',
        maxResults: 5,
      },
      localApiStatus: {
        running: false,
        host: '127.0.0.1',
        port: 1234,
        baseUrl: 'http://127.0.0.1:1234/v1',
        apiKey: '',
        activeModelName: null,
      },
      localApiBusy: false,
    });
  });

  afterEach(() => {
    act(() => {
      root.unmount();
    });
    host.remove();
    vi.restoreAllMocks();
  });

  it('lists 4 built-in Persian/bilingual personas, activates one, and creates a custom assistant', async () => {
    expect(useAssistantStore.getState().assistants).toHaveLength(4);
    expect(useAssistantStore.getState().webSearchEnabled).toBe(false);

    act(() => {
      useSettingsStore.setState({ activeModal: 'assistants' });
      root.render(createElement(AssistantsModal));
    });

    expect(host.textContent).toContain('ویراستار ادبی فارسی');
    expect(host.textContent).toContain('مترجم تخصصی فارسی ↔ انگلیسی');
    expect(host.textContent).toContain('مهندس Rust و React');
    expect(host.textContent).toContain('تحلیل‌گر اسناد و پژوهش');

    const saved = await act(async () =>
      useAssistantStore.getState().saveAssistant({
        name: 'Legal Reviewer',
        nameFa: 'مشاور قرارداد',
        descriptionFa: 'تحلیل بندهای قرارداد',
        systemPrompt: 'تو مشاور حقوقی دقیق هستی.',
        temperature: 0.2,
      }),
    );
    expect(saved?.nameFa).toBe('مشاور قرارداد');
    expect(useAssistantStore.getState().assistants).toHaveLength(5);

    // Built-in personas cannot be deleted; custom ones can
    await act(async () => {
      await useAssistantStore.getState().deleteAssistant('builtin-persian-editor');
    });
    expect(
      useAssistantStore
        .getState()
        .assistants.some((a) => a.id === 'builtin-persian-editor'),
    ).toBe(true);

    if (saved) {
      await act(async () => {
        await useAssistantStore.getState().deleteAssistant(saved.id);
      });
      expect(useAssistantStore.getState().assistants).toHaveLength(4);
    }
  });

  it('starts and stops the opt-in Local OpenAI API Server and configures Privacy Web Search in Settings -> Hardware', async () => {
    act(() => {
      useSettingsStore.setState({
        activeModal: 'settings',
        settingsInitialTab: 'hardware',
      });
      root.render(createElement(SettingsModal));
    });

    const localApiCard = host.querySelector('[data-local-api-card]');
    expect(localApiCard).not.toBeNull();
    expect(host.querySelector('[data-websearch-settings-card]')).not.toBeNull();

    const toggleBtn = host.querySelector('#fyby-local-api-toggle') as HTMLButtonElement;
    expect(toggleBtn).not.toBeNull();

    await act(async () => {
      toggleBtn.click();
    });
    expect(useAssistantStore.getState().localApiStatus.running).toBe(true);
    expect(useAssistantStore.getState().localApiStatus.baseUrl).toBe(
      'http://127.0.0.1:1234/v1',
    );
    expect(useAssistantStore.getState().localApiStatus.apiKey).toBeTruthy();

    await act(async () => {
      (host.querySelector('#fyby-local-api-toggle') as HTMLButtonElement).click();
    });
    expect(useAssistantStore.getState().localApiStatus.running).toBe(false);
  });

  it('renders clickable external web source links in MessageBubble citations when mode is web', () => {
    const msg: Message = {
      id: 'm-web-1',
      conversationId: 'c1',
      parentId: null,
      role: 'assistant',
      content: 'پاسخ مستند با منبع وب.',
      modelId: 'qwen3',
      starred: false,
      edited: false,
      tokenCount: 15,
      tokensPerSec: 28,
      createdAt: '2026-12-01T10:00:00Z',
      updatedAt: '2026-12-01T10:00:00Z',
      siblingIds: ['m-web-1'],
      siblingIndex: 0,
      citations: [
        {
          documentId: 'web-1',
          fileName: 'example.com',
          relativePath: 'https://example.com/persian-ai',
          heading: 'Persian Offline AI Reference',
          excerpt: 'Zero-embedding FTS5 search plus local GGUF inference.',
          mode: 'web',
        },
      ],
    };

    act(() => {
      root.render(createElement(MessageBubble, { message: msg }));
    });

    const citationsDrawer = host.querySelector('[data-knowledge-citations]');
    expect(citationsDrawer).not.toBeNull();
    const link = citationsDrawer?.querySelector('a[href="https://example.com/persian-ai"]');
    expect(link).not.toBeNull();
    expect(link?.getAttribute('target')).toBe('_blank');
  });
});
