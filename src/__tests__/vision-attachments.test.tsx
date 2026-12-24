// @vitest-environment jsdom
import { isTauri } from '@tauri-apps/api/core';
import { act, Profiler } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@tauri-apps/api/core')>();
  return { ...actual, isTauri: vi.fn(() => false) };
});

import {
  Composer,
  MAX_IMAGE_DIMENSION,
  resolveNormalizedCanvasMime,
} from '@/components/chat/Composer';
import { AttachmentThumb, MessageBubble } from '@/components/chat/MessageBubble';
import { api } from '@/lib/tauri';
import type { Conversation, Message, MessageAttachment } from '@/lib/types';
import {
  MAX_CACHED_ATTACHMENT_DATA_URLS,
  MAX_CACHED_CONVERSATIONS,
  MAX_CONCURRENT_ATTACHMENT_LOADS,
  pinLightboxAttachment,
  UNDO_DELETE_TIMEOUT_MS,
  unpinLightboxAttachment,
  useChatStore,
} from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';
import {
  DEFAULT_VISION_TOKENS_PER_IMAGE,
  estimateVisionImageTokens,
  useStreamStore,
} from '@/stores/streamStore';

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeAttachment(id: string, messageId: string, dataUrl?: string): MessageAttachment {
  return {
    id,
    messageId,
    kind: 'image',
    mimeType: 'image/png',
    fileName: `${id}.png`,
    sizeBytes: 1024,
    width: 64,
    height: 64,
    dataUrl,
    createdAt: '2026-01-01T00:00:00.000Z',
  };
}

function makeMessage(
  id: string,
  conversationId: string,
  attachments: MessageAttachment[],
): Message {
  return {
    id,
    conversationId,
    parentId: null,
    role: 'user',
    content: `Message ${id}`,
    modelId: null,
    starred: false,
    edited: false,
    tokenCount: 512 * attachments.length,
    tokensPerSec: 0,
    createdAt: '2026-01-01T00:00:00.000Z',
    updatedAt: '2026-01-01T00:00:00.000Z',
    siblingIds: [id],
    siblingIndex: 0,
    attachments,
  };
}

function makeConversation(id: string): Conversation {
  return {
    id,
    title: `Conversation ${id}`,
    modelProfileId: null,
    systemPromptOverride: null,
    activeLeafId: null,
    knowledgeCollectionId: null,
    pinned: false,
    archived: false,
    createdAt: '2026-01-01T00:00:00.000Z',
    updatedAt: '2026-01-01T00:00:00.000Z',
    messageCount: 1,
    starredCount: 0,
  };
}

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
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.mocked(isTauri).mockReturnValue(false);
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

  it('estimates vision tokens from dimensions matching the backend 28px patch formula', () => {
    expect(MAX_IMAGE_DIMENSION).toBe(1280);
    // 512x512 -> ceil(512/28)^2 + 16 = 19*19 + 16 = 377
    expect(estimateVisionImageTokens(512, 512)).toBe(377);
    // 1280x720 -> ceil(1280/28) * ceil(720/28) + 16 = 46*26 + 16 = 1212
    expect(estimateVisionImageTokens(1280, 720)).toBe(1212);
    // 1280x1280 -> 46*46 + 16 = 2132
    expect(estimateVisionImageTokens(1280, 1280)).toBe(2132);
    // 2048x2048 -> 74*74 + 16 = 5492
    expect(estimateVisionImageTokens(2048, 2048)).toBe(5492);
    // Missing or invalid dimensions fall back to conservative default
    expect(estimateVisionImageTokens(null, null)).toBe(DEFAULT_VISION_TOKENS_PER_IMAGE);
    expect(estimateVisionImageTokens(undefined, 720)).toBe(DEFAULT_VISION_TOKENS_PER_IMAGE);
    expect(estimateVisionImageTokens(0, 512)).toBe(DEFAULT_VISION_TOKENS_PER_IMAGE);
  });

  it('budgets both pending and historical image dimensions in Composer context meter', () => {
    const parseMeterTokens = () => {
      const text = container.querySelector('#fyby-context-meter')?.textContent ?? '';
      const match = text.match(/~?([\d.]+)(k)?\s*\//i);
      if (!match) return 0;
      const val = Number.parseFloat(match[1]);
      return match[2] ? Math.round(val * 1000) : Math.round(val);
    };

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
        modelProfileId: 'vision-8k',
        modelName: 'Qwen2.5-VL-7B',
        nGpuLayers: 99,
        ctxSize: 8192,
        kvCacheType: 'f16',
        loraActive: false,
        mmprojActive: true,
        lastError: null,
        oomDetected: false,
        suggestedOomNgl: null,
        suggestedOomCtx: null,
        recentLogs: [],
      },
    });

    act(() => {
      root = createRoot(container);
      root.render(<Composer />);
    });

    const baseline = parseMeterTokens();

    // 1. Attach a 512x512 pending image (+377 tokens)
    act(() => {
      useChatStore.getState().enqueuePendingImage({
        fileName: 'small.png',
        mimeType: 'image/png',
        dataUrl: TINY_PNG_DATA_URL,
        sizeBytes: 1024,
        width: 512,
        height: 512,
      });
    });
    const afterSmall = parseMeterTokens();
    expect(afterSmall).toBeGreaterThan(baseline);

    // 2. Replace with a 1280x1280 pending image (+2132 tokens) -> significantly higher estimate
    act(() => {
      useChatStore.getState().clearPendingImages();
      useChatStore.getState().enqueuePendingImage({
        fileName: 'large.png',
        mimeType: 'image/png',
        dataUrl: TINY_PNG_DATA_URL,
        sizeBytes: 2048,
        width: 1280,
        height: 1280,
      });
    });
    const afterLarge = parseMeterTokens();
    expect(afterLarge).toBeGreaterThan(afterSmall + 1000);

    // 3. Historical message with a 1280x720 image attachment (+1212 tokens) is also budgeted
    act(() => {
      useChatStore.getState().clearPendingImages();
      useChatStore.setState({
        activeConversationId: 'conv-hist-img',
        conversations: [
          {
            id: 'conv-hist-img',
            title: 'Vision Thread',
            modelProfileId: 'vision-8k',
            systemPromptOverride: null,
            activeLeafId: 'm1',
            pinned: false,
            archived: false,
            createdAt: '2026-01-01T00:00:00Z',
            updatedAt: '2026-01-01T00:00:00Z',
            messageCount: 1,
            starredCount: 0,
          },
        ],
        messagesByConv: {
          'conv-hist-img': [
            {
              id: 'm1',
              conversationId: 'conv-hist-img',
              parentId: null,
              role: 'user',
              content: 'Read this screenshot',
              modelId: null,
              starred: false,
              edited: false,
              tokenCount: 0,
              tokensPerSec: 0,
              createdAt: '2026-01-01T00:00:00Z',
              updatedAt: '2026-01-01T00:00:00Z',
              siblingIds: ['m1'],
              siblingIndex: 0,
              attachments: [
                {
                  id: 'att-1',
                  messageId: 'm1',
                  kind: 'image',
                  mimeType: 'image/png',
                  fileName: 'screen.png',
                  sizeBytes: 4096,
                  width: 1280,
                  height: 720,
                  createdAt: '2026-01-01T00:00:00Z',
                },
              ],
            },
          ],
        },
      });
    });
    const afterHistorical = parseMeterTokens();
    expect(afterHistorical).toBeGreaterThanOrEqual(baseline + 1000);

    // 4. When local mmprojActive is false (and not using remote provider), historical images
    // are NOT sent to the model and must NOT inflate the context meter.
    act(() => {
      const currentSidecar = useModelStore.getState().sidecar;
      if (currentSidecar) {
        useModelStore.setState({
          sidecar: { ...currentSidecar, mmprojActive: false },
        });
      }
    });
    const afterMmprojDisabled = parseMeterTokens();
    expect(afterMmprojDisabled).toBeLessThan(baseline + 200);
  });

  it('preserves PNG output MIME for transparent WebP and oversized transparent PNG while JPEG-encoding opaque ones', () => {
    // Transparent WebP > 1280px stays image/png so alpha is not composited onto black
    expect(resolveNormalizedCanvasMime('image/webp', 500_000, true)).toBe('image/png');
    // Transparent PNG > 4 MiB stays image/png
    expect(resolveNormalizedCanvasMime('image/png', 5 * 1024 * 1024, true)).toBe('image/png');
    // Opaque PNG > 1 MiB re-encodes to image/jpeg
    expect(resolveNormalizedCanvasMime('image/png', 2 * 1024 * 1024, false)).toBe('image/jpeg');
    // Opaque WebP re-encodes to image/jpeg
    expect(resolveNormalizedCanvasMime('image/webp', 500_000, false)).toBe('image/jpeg');
    // Small opaque PNG stays image/png
    expect(resolveNormalizedCanvasMime('image/png', 300_000, false)).toBe('image/png');
  });

  it('loads 10 attachments across multiple MessageBubbles with exactly 1 IPC call each and at most 4 concurrent calls', async () => {
    vi.mocked(isTauri).mockReturnValue(true);

    const deferreds = new Map<string, Deferred<string>>();
    let inFlight = 0;
    let maxInFlight = 0;
    const callsById = new Map<string, number>();

    const readSpy = vi.spyOn(api, 'readMessageAttachmentDataUrl').mockImplementation((id) => {
      inFlight += 1;
      maxInFlight = Math.max(maxInFlight, inFlight);
      callsById.set(id, (callsById.get(id) ?? 0) + 1);
      const deferred = createDeferred<string>();
      deferreds.set(id, deferred);
      return deferred.promise.finally(() => {
        inFlight -= 1;
      });
    });

    // 5 MessageBubbles x 2 attachments each = 10 unique attachments
    const messages: Message[] = [];
    for (let m = 0; m < 5; m += 1) {
      const msgId = `msg-${m}`;
      messages.push(
        makeMessage(msgId, 'conv-10', [
          makeAttachment(`att-${m * 2 + 1}`, msgId),
          makeAttachment(`att-${m * 2 + 2}`, msgId),
        ]),
      );
    }

    useChatStore.setState({
      conversations: [makeConversation('conv-10')],
      activeConversationId: 'conv-10',
      messagesByConv: { 'conv-10': messages },
      attachmentDataUrls: {},
    });

    await act(async () => {
      root = createRoot(container);
      root.render(
        <div>
          {messages.map((msg) => (
            <MessageBubble key={msg.id} message={msg} />
          ))}
        </div>,
      );
    });

    // Immediately at most MAX_CONCURRENT_ATTACHMENT_LOADS (4) IPC calls should be active
    expect(inFlight).toBe(MAX_CONCURRENT_ATTACHMENT_LOADS);
    expect(maxInFlight).toBe(MAX_CONCURRENT_ATTACHMENT_LOADS);
    expect(readSpy).toHaveBeenCalledTimes(MAX_CONCURRENT_ATTACHMENT_LOADS);

    // Concurrent direct calls for an already in-flight attachment share the same promise
    const dupA = useChatStore.getState().ensureAttachmentDataUrl('att-1');
    const dupB = useChatStore.getState().ensureAttachmentDataUrl('att-1');
    expect(dupA).toBe(dupB);
    expect(readSpy).toHaveBeenCalledTimes(MAX_CONCURRENT_ATTACHMENT_LOADS);

    // Resolve all 10 deferreds one by one as the queue drains
    for (let i = 1; i <= 10; i += 1) {
      const id = `att-${i}`;
      const deferred = deferreds.get(id);
      expect(deferred).toBeDefined();
      await act(async () => {
        deferred!.resolve(`data:image/png;base64,${id}`);
        await Promise.resolve();
        await Promise.resolve();
      });
    }

    expect(await dupA).toBe('data:image/png;base64,att-1');
    expect(readSpy).toHaveBeenCalledTimes(10);
    expect(maxInFlight).toBe(MAX_CONCURRENT_ATTACHMENT_LOADS);
    for (let i = 1; i <= 10; i += 1) {
      expect(callsById.get(`att-${i}`)).toBe(1);
      const img = container.querySelector(`[data-attachment-thumb="att-${i}"] img`);
      expect(img?.getAttribute('src')).toBe(`data:image/png;base64,att-${i}`);
    }
  });

  it('does not re-render a mounted thumbnail for attachment B when attachment A resolves', async () => {
    vi.mocked(isTauri).mockReturnValue(true);

    const deferreds = new Map<string, Deferred<string>>();
    vi.spyOn(api, 'readMessageAttachmentDataUrl').mockImplementation((id) => {
      const deferred = createDeferred<string>();
      deferreds.set(id, deferred);
      return deferred.promise;
    });

    const attA = makeAttachment('att-iso-a', 'msg-iso-a');
    const attB = makeAttachment('att-iso-b', 'msg-iso-b');
    const msgA = makeMessage('msg-iso-a', 'conv-iso', [attA]);
    const msgB = makeMessage('msg-iso-b', 'conv-iso', [attB]);

    let bubbleARenders = 0;
    let bubbleBRenders = 0;
    let thumbBRenders = 0;
    const noopZoom = () => {};

    await act(async () => {
      root = createRoot(container);
      root.render(
        <div>
          <Profiler
            id="bubble-a"
            onRender={() => {
              bubbleARenders += 1;
            }}
          >
            <MessageBubble message={msgA} />
          </Profiler>
          <Profiler
            id="bubble-b"
            onRender={() => {
              bubbleBRenders += 1;
            }}
          >
            <MessageBubble message={msgB} />
          </Profiler>
          <Profiler
            id="thumb-b"
            onRender={() => {
              thumbBRenders += 1;
            }}
          >
            <AttachmentThumb att={attB} isEn onZoom={noopZoom} />
          </Profiler>
        </div>,
      );
    });

    const bubbleABefore = bubbleARenders;
    const bubbleBBefore = bubbleBRenders;
    const thumbBBefore = thumbBRenders;

    // Resolve attachment A only
    await act(async () => {
      deferreds.get('att-iso-a')?.resolve('data:image/png;base64,resolved-a');
      await Promise.resolve();
      await Promise.resolve();
    });

    // Attachment A updated and rendered, while attachment B's bubble and thumbnail did NOT re-render
    expect(bubbleARenders).toBeGreaterThan(bubbleABefore);
    expect(bubbleBRenders).toBe(bubbleBBefore);
    expect(thumbBRenders).toBe(thumbBBefore);

    // Cleanly resolve remaining deferred B
    await act(async () => {
      deferreds.get('att-iso-b')?.resolve('data:image/png;base64,resolved-b');
      await Promise.resolve();
    });
  });

  it('evicts least-recently-used entries outside the active conversation and protects lightbox attachments', async () => {
    vi.mocked(isTauri).mockReturnValue(true);
    vi.spyOn(api, 'readMessageAttachmentDataUrl').mockImplementation(
      async (id) => `data:image/png;base64,${id}`,
    );

    const activeAtt = makeAttachment('att-1', 'msg-active');
    const lightboxAtt = makeAttachment('att-2', 'msg-old');
    useChatStore.setState({
      conversations: [makeConversation('conv-active'), makeConversation('conv-old')],
      activeConversationId: 'conv-active',
      messagesByConv: {
        'conv-active': [makeMessage('msg-active', 'conv-active', [activeAtt])],
        'conv-old': [makeMessage('msg-old', 'conv-old', [lightboxAtt])],
      },
      attachmentDataUrls: {},
    });

    const store = useChatStore.getState();
    // Fill cache to capacity: att-1 .. att-48
    for (let i = 1; i <= MAX_CACHED_ATTACHMENT_DATA_URLS; i += 1) {
      await store.ensureAttachmentDataUrl(`att-${i}`);
    }

    // Pin att-2 via lightbox, and touch att-3 via cache hit so att-4 and att-5 are oldest unpinned
    pinLightboxAttachment('att-2');
    try {
      const hit = await store.ensureAttachmentDataUrl('att-3');
      expect(hit).toBe('data:image/png;base64,att-3');

      await store.ensureAttachmentDataUrl('att-49');
      await store.ensureAttachmentDataUrl('att-50');

      const cache = useChatStore.getState().attachmentDataUrls;
      expect(Object.keys(cache).length).toBe(MAX_CACHED_ATTACHMENT_DATA_URLS);
      expect(cache['att-1']).toBeDefined(); // pinned by active conversation
      expect(cache['att-2']).toBeDefined(); // pinned by lightbox
      expect(cache['att-3']).toBeDefined(); // touched via LRU hit
      expect(cache['att-4']).toBeUndefined(); // evicted LRU
      expect(cache['att-5']).toBeUndefined(); // evicted LRU
      expect(cache['att-49']).toBeDefined();
      expect(cache['att-50']).toBeDefined();
    } finally {
      unpinLightboxAttachment('att-2');
    }
  });

  it('prunes attachmentDataUrls and drops stale in-flight loads on deleteMessage, clearConversation, deleteConversation, and pruneMessagesByConv', async () => {
    vi.mocked(isTauri).mockReturnValue(true);

    const deferreds = new Map<string, Deferred<string>>();
    vi.spyOn(api, 'readMessageAttachmentDataUrl').mockImplementation((id) => {
      const deferred = createDeferred<string>();
      deferreds.set(id, deferred);
      return deferred.promise;
    });
    vi.spyOn(api, 'deleteMessage').mockResolvedValue(undefined);
    vi.spyOn(api, 'getConversationMessages').mockResolvedValue([]);
    vi.spyOn(api, 'listConversations').mockResolvedValue([]);
    vi.spyOn(api, 'clearConversationMessages').mockResolvedValue(undefined);
    vi.spyOn(api, 'cancelGeneration').mockResolvedValue(true);
    vi.spyOn(api, 'deleteConversation').mockResolvedValue(undefined);

    // 1. deleteMessage removes cached key and drops stale in-flight completion
    const msgDel = makeMessage('msg-del', 'conv-del', [
      makeAttachment('att-del-cached', 'msg-del'),
      makeAttachment('att-del-inflight', 'msg-del'),
    ]);
    useChatStore.setState({
      conversations: [makeConversation('conv-del')],
      activeConversationId: 'conv-del',
      messagesByConv: { 'conv-del': [msgDel] },
      attachmentDataUrls: { 'att-del-cached': 'data:image/png;base64,cached' },
    });

    const delInFlightPromise = useChatStore.getState().ensureAttachmentDataUrl('att-del-inflight');
    await useChatStore.getState().deleteMessage('msg-del');
    deferreds.get('att-del-inflight')?.resolve('data:image/png;base64,stale-del');
    expect(await delInFlightPromise).toBeNull();
    expect(useChatStore.getState().attachmentDataUrls['att-del-cached']).toBeUndefined();
    expect(useChatStore.getState().attachmentDataUrls['att-del-inflight']).toBeUndefined();

    // 2. clearConversation removes cached keys and drops stale in-flight completion
    const msgClear = makeMessage('msg-clear', 'conv-clear', [
      makeAttachment('att-clear-cached', 'msg-clear'),
      makeAttachment('att-clear-inflight', 'msg-clear'),
    ]);
    useChatStore.setState({
      conversations: [makeConversation('conv-clear')],
      activeConversationId: 'conv-clear',
      messagesByConv: { 'conv-clear': [msgClear] },
      attachmentDataUrls: { 'att-clear-cached': 'data:image/png;base64,cached' },
    });

    const clearInFlightPromise = useChatStore
      .getState()
      .ensureAttachmentDataUrl('att-clear-inflight');
    await useChatStore.getState().clearConversation('conv-clear');
    deferreds.get('att-clear-inflight')?.resolve('data:image/png;base64,stale-clear');
    expect(await clearInFlightPromise).toBeNull();
    expect(useChatStore.getState().attachmentDataUrls['att-clear-cached']).toBeUndefined();
    expect(useChatStore.getState().attachmentDataUrls['att-clear-inflight']).toBeUndefined();

    // 3. deleteConversation (immediate) removes cached keys and drops stale in-flight completion
    const msgConvDel = makeMessage('msg-conv-del', 'conv-imm-del', [
      makeAttachment('att-conv-cached', 'msg-conv-del'),
      makeAttachment('att-conv-inflight', 'msg-conv-del'),
    ]);
    useChatStore.setState({
      conversations: [makeConversation('conv-imm-del')],
      activeConversationId: 'conv-imm-del',
      messagesByConv: { 'conv-imm-del': [msgConvDel] },
      attachmentDataUrls: { 'att-conv-cached': 'data:image/png;base64,cached' },
    });

    const convInFlightPromise = useChatStore
      .getState()
      .ensureAttachmentDataUrl('att-conv-inflight');
    await useChatStore.getState().deleteConversation('conv-imm-del', { immediate: true });
    deferreds.get('att-conv-inflight')?.resolve('data:image/png;base64,stale-conv');
    expect(await convInFlightPromise).toBeNull();
    expect(useChatStore.getState().attachmentDataUrls['att-conv-cached']).toBeUndefined();
    expect(useChatStore.getState().attachmentDataUrls['att-conv-inflight']).toBeUndefined();

    // 4. Soft-delete permanent commit (commitPermanentDelete) removes cached keys & drops stale load
    vi.useFakeTimers();
    const msgSoftDel = makeMessage('msg-soft-del', 'conv-soft-del', [
      makeAttachment('att-soft-cached', 'msg-soft-del'),
      makeAttachment('att-soft-inflight', 'msg-soft-del'),
    ]);
    useChatStore.setState({
      conversations: [makeConversation('conv-soft-del')],
      activeConversationId: 'conv-soft-del',
      messagesByConv: { 'conv-soft-del': [msgSoftDel] },
      attachmentDataUrls: { 'att-soft-cached': 'data:image/png;base64,cached' },
    });

    const softInFlightPromise = useChatStore
      .getState()
      .ensureAttachmentDataUrl('att-soft-inflight');
    await useChatStore.getState().deleteConversation('conv-soft-del', { immediate: false });
    await vi.advanceTimersByTimeAsync(UNDO_DELETE_TIMEOUT_MS + 50);
    vi.useRealTimers();
    deferreds.get('att-soft-inflight')?.resolve('data:image/png;base64,stale-soft');
    expect(await softInFlightPromise).toBeNull();
    expect(useChatStore.getState().attachmentDataUrls['att-soft-cached']).toBeUndefined();
    expect(useChatStore.getState().attachmentDataUrls['att-soft-inflight']).toBeUndefined();

    // 5. pruneMessagesByConv evicts oldest conversation's attachments and drops stale in-flight load
    const messagesByConv: Record<string, Message[]> = {};
    const conversations: Conversation[] = [];
    for (let i = 0; i < MAX_CACHED_CONVERSATIONS; i += 1) {
      const cid = `conv-lru-${i}`;
      conversations.push(makeConversation(cid));
      messagesByConv[cid] = [
        makeMessage(`msg-lru-${i}`, cid, [
          makeAttachment(`att-lru-${i}-cached`, `msg-lru-${i}`),
          makeAttachment(`att-lru-${i}-inflight`, `msg-lru-${i}`),
        ]),
      ];
    }
    useChatStore.setState({
      conversations,
      activeConversationId: `conv-lru-${MAX_CACHED_CONVERSATIONS - 1}`,
      messagesByConv,
      attachmentDataUrls: {
        'att-lru-0-cached': 'data:image/png;base64,lru-0',
      },
    });

    // Touch conversations 1..19 so conv-lru-0 is strictly the oldest in messagesLruOrder
    for (let i = 1; i < MAX_CACHED_CONVERSATIONS; i += 1) {
      vi.spyOn(api, 'getConversationMessages').mockResolvedValueOnce(
        messagesByConv[`conv-lru-${i}`],
      );
      vi.spyOn(api, 'listConversationEphemeralDocuments').mockResolvedValueOnce([]);
      await useChatStore.getState().selectConversation(`conv-lru-${i}`);
    }

    const evictedInFlightPromise = useChatStore
      .getState()
      .ensureAttachmentDataUrl('att-lru-0-inflight');

    // Selecting a 21st conversation triggers pruneMessagesByConv and evicts conv-lru-0
    const newCid = 'conv-lru-overflow';
    vi.spyOn(api, 'getConversationMessages').mockResolvedValueOnce([]);
    vi.spyOn(api, 'listConversationEphemeralDocuments').mockResolvedValueOnce([]);
    await useChatStore.getState().selectConversation(newCid);

    deferreds.get('att-lru-0-inflight')?.resolve('data:image/png;base64,stale-lru-0');
    expect(await evictedInFlightPromise).toBeNull();
    expect(useChatStore.getState().messagesByConv['conv-lru-0']).toBeUndefined();
    expect(useChatStore.getState().attachmentDataUrls['att-lru-0-cached']).toBeUndefined();
    expect(useChatStore.getState().attachmentDataUrls['att-lru-0-inflight']).toBeUndefined();
  });

  it('recovers via click-to-retry after transient IPC failure or LRU eviction while mounted', async () => {
    vi.mocked(isTauri).mockReturnValue(true);

    const readSpy = vi
      .spyOn(api, 'readMessageAttachmentDataUrl')
      .mockRejectedValueOnce(new Error('transient disk lock'))
      .mockResolvedValueOnce('data:image/png;base64,recovered-after-error')
      .mockResolvedValueOnce('data:image/png;base64,recovered-after-eviction');

    const att = makeAttachment('att-retry-1', 'msg-retry-1');
    const onZoom = vi.fn();

    await act(async () => {
      root = createRoot(container);
      root.render(<AttachmentThumb att={att} isEn onZoom={onZoom} />);
      await Promise.resolve();
      await Promise.resolve();
    });

    // 1. First load failed transiently -> placeholder rendered, no auto-retry loop
    expect(readSpy).toHaveBeenCalledTimes(1);
    const thumbBtn = container.querySelector(
      '[data-attachment-thumb="att-retry-1"]',
    ) as HTMLButtonElement | null;
    expect(thumbBtn).not.toBeNull();
    expect(thumbBtn?.querySelector('img[alt="att-retry-1.png"]')).toBeNull();

    // Clicking the blank placeholder retries loading and renders the image
    await act(async () => {
      thumbBtn?.click();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(readSpy).toHaveBeenCalledTimes(2);
    expect(thumbBtn?.querySelector('img[alt="att-retry-1.png"]')?.getAttribute('src')).toBe(
      'data:image/png;base64,recovered-after-error',
    );
    expect(onZoom).not.toHaveBeenCalled();

    // Clicking the loaded thumbnail opens the lightbox
    act(() => {
      thumbBtn?.click();
    });
    expect(onZoom).toHaveBeenCalledWith(
      'att-retry-1',
      'data:image/png;base64,recovered-after-error',
      'att-retry-1.png',
    );

    // 2. Simulate LRU eviction while mounted -> placeholder shown without auto-refetch thrash
    await act(async () => {
      useChatStore.setState({ attachmentDataUrls: {} });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(thumbBtn?.querySelector('img[alt="att-retry-1.png"]')).toBeNull();
    expect(readSpy).toHaveBeenCalledTimes(2);

    // Clicking the blank placeholder reloads the evicted image cleanly
    await act(async () => {
      thumbBtn?.click();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(readSpy).toHaveBeenCalledTimes(3);
    expect(thumbBtn?.querySelector('img[alt="att-retry-1.png"]')?.getAttribute('src')).toBe(
      'data:image/png;base64,recovered-after-eviction',
    );
  });
});
