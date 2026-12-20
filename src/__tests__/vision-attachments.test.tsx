// @vitest-environment jsdom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Composer } from '@/components/chat/Composer';
import { MessageBubble } from '@/components/chat/MessageBubble';
import { useChatStore } from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useStreamStore } from '@/stores/streamStore';

// Minimal valid 1x1 transparent PNG data URL
const TINY_PNG_DATA_URL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

describe('Multimodal Vision Attachments (Phase 2)', () => {
  let container: HTMLDivElement;
  let root: Root | null = null;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
      true;
    container = document.createElement('div');
    document.body.appendChild(container);

    // Reset stores cleanly
    useSettingsStore.setState({
      locale: 'en',
      theme: 'dark',
      numerals: 'latin',
      useRemoteProvider: false,
      activeModal: null,
    });
    useModelStore.setState({
      sidecar: null,
      profiles: [],
    });
    useStreamStore.setState({ streams: {} });
    useChatStore.setState({
      conversations: [],
      activeConversationId: null,
      messagesByConv: {},
      draftsByConv: {},
      pendingImages: [],
      attachmentDataUrls: {},
      errorByConv: {},
      interruptedMessageIds: {},
    });
  });

  afterEach(() => {
    if (root) {
      act(() => {
        root?.unmount();
      });
      root = null;
    }
    container.remove();
    vi.restoreAllMocks();
  });

  it('renders enqueued vision image chip, updates badge & context budget, and enables image-only send', async () => {
    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    // Initially send button is disabled
    const sendBtnBefore = container.querySelector('#fyby-send-btn') as HTMLButtonElement | null;
    expect(sendBtnBefore?.disabled).toBe(true);

    const meterBefore = container.querySelector('#fyby-context-meter')?.textContent ?? '';

    // Enqueue a vision image (e.g., from Image Studio "Discuss in Chat")
    act(() => {
      const ok = useChatStore.getState().enqueuePendingImage({
        fileName: 'persian-dome.png',
        mimeType: 'image/png',
        dataUrl: TINY_PNG_DATA_URL,
        sizeBytes: 2048,
        width: 1024,
        height: 1024,
      });
      expect(ok).toBe(true);
    });

    const chip = container.querySelector('[data-image-chip="persian-dome.png"]');
    expect(chip).not.toBeNull();
    expect(chip?.textContent).toContain('1024×1024');
    const thumbImg = chip?.querySelector('img');
    expect(thumbImg?.getAttribute('src')).toBe(TINY_PNG_DATA_URL);

    // Send button is now enabled even without text
    const sendBtnAfter = container.querySelector('#fyby-send-btn') as HTMLButtonElement | null;
    expect(sendBtnAfter?.disabled).toBe(false);

    // Context meter reflects the +512 vision token budget
    const meterAfter = container.querySelector('#fyby-context-meter')?.textContent ?? '';
    expect(meterAfter).not.toBe(meterBefore);

    // Attach badge shows count 1
    const attachBtn = container.querySelector('#fyby-attach-btn');
    expect(attachBtn?.textContent).toContain('1');

    // Removing the image returns pendingImages to empty
    const removeBtn = chip?.querySelector(
      'button[aria-label*="persian-dome.png"]',
    ) as HTMLButtonElement | null;
    expect(removeBtn).not.toBeNull();
    act(() => {
      removeBtn?.click();
    });
    expect(useChatStore.getState().pendingImages).toHaveLength(0);
    expect(container.querySelector('[data-image-chip="persian-dome.png"]')).toBeNull();
  });

  it('shows inline mmproj warning when local sidecar runs without vision projector and links to Models', () => {
    useModelStore.setState({
      sidecar: {
        running: true,
        ready: true,
        pid: 1234,
        port: 8080,
        backend: 'cuda',
        activeBackendVerified: 'cuda',
        binaryFound: true,
        binaryPath: '/bin/llama-server',
        modelProfileId: 'local-text-only',
        modelName: 'Qwen3-8B',
        nGpuLayers: 99,
        ctxSize: 8192,
        kvCacheType: 'f16',
        loraActive: false,
        mmprojActive: false,
        lastError: null,
        oomDetected: false,
        suggestedOomNgl: null,
        suggestedOomCtx: null,
        recentLogs: [],
      },
    });
    useChatStore.getState().enqueuePendingImage({
      fileName: 'diagram.png',
      mimeType: 'image/png',
      dataUrl: TINY_PNG_DATA_URL,
      sizeBytes: 1024,
      width: 512,
      height: 512,
    });

    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const warning = container.querySelector('[data-vision-warning]');
    expect(warning).not.toBeNull();
    const modelsBtn = warning?.querySelector('button') as HTMLButtonElement | null;
    expect(modelsBtn).not.toBeNull();

    act(() => {
      modelsBtn?.click();
    });
    expect(useSettingsStore.getState().activeModal).toBe('models');
  });

  it('sends an image message in preview mode and renders zoomable attachment strip in MessageBubble', async () => {
    useChatStore.getState().enqueuePendingImage({
      fileName: 'carpet-detail.png',
      mimeType: 'image/png',
      dataUrl: TINY_PNG_DATA_URL,
      sizeBytes: 4096,
      width: 800,
      height: 600,
    });

    await act(async () => {
      const imgs = [...useChatStore.getState().pendingImages];
      useChatStore.getState().clearPendingImages();
      await useChatStore.getState().sendMessage('Describe this carpet motif', imgs);
    });

    const state = useChatStore.getState();
    expect(state.pendingImages).toHaveLength(0);
    expect(state.activeConversationId).not.toBeNull();
    const convId = state.activeConversationId!;
    const messages = state.messagesByConv[convId] ?? [];
    const userMsg = messages.find((m) => m.role === 'user');
    expect(userMsg).toBeDefined();
    expect(userMsg?.attachments).toHaveLength(1);
    expect(userMsg?.attachments?.[0].fileName).toBe('carpet-detail.png');

    // Render MessageBubble and inspect thumbnail + lightbox
    act(() => {
      root = createRoot(container);
      root.render(<MessageBubble message={userMsg!} />);
    });

    const strip = container.querySelector('[data-message-attachments]');
    expect(strip).not.toBeNull();
    const thumbBtn = strip?.querySelector('button') as HTMLButtonElement | null;
    expect(thumbBtn).not.toBeNull();
    expect(thumbBtn?.querySelector('img')?.getAttribute('src')).toBe(TINY_PNG_DATA_URL);

    // Click thumbnail to open Lightbox
    act(() => {
      thumbBtn?.click();
    });
    const lightbox = document.querySelector('[data-attachment-lightbox]');
    expect(lightbox).not.toBeNull();

    // Press Escape to dismiss Lightbox
    act(() => {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    });
    expect(document.querySelector('[data-attachment-lightbox]')).toBeNull();
  });

  it('caps pending vision images at 4 per message', () => {
    for (let i = 0; i < 4; i += 1) {
      expect(
        useChatStore.getState().enqueuePendingImage({
          fileName: `img-${i}.png`,
          mimeType: 'image/png',
          dataUrl: TINY_PNG_DATA_URL,
          sizeBytes: 512,
        }),
      ).toBe(true);
    }
    expect(
      useChatStore.getState().enqueuePendingImage({
        fileName: 'img-overflow.png',
        mimeType: 'image/png',
        dataUrl: TINY_PNG_DATA_URL,
        sizeBytes: 512,
      }),
    ).toBe(false);
    expect(useChatStore.getState().pendingImages).toHaveLength(4);
  });
});
