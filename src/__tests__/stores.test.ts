import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { SentenceAudioQueue } from '@/lib/audioQueue';
import * as tauriMod from '@/lib/tauri';
import type {
  ChatStreamEvent,
  Conversation,
  Message,
  ModelProfile,
  SearchHit,
  SidecarStatus,
} from '@/lib/types';
import {
  DRAFTS_STORAGE_KEY,
  DRAFT_PERSIST_DEBOUNCE_MS,
  MAX_CACHED_CONVERSATIONS,
  NEW_CHAT_DRAFT_KEY,
  SEARCH_DEBOUNCE_MS,
  UNDO_DELETE_TIMEOUT_MS,
  flushDraftPersistence,
  formatConversationAsMarkdown,
  useChatStore,
} from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import { useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';
import {
  estimateTokenCount,
  selectActiveMessageStream,
  selectIsConversationStreaming,
  setStreamBatchingMode,
  useStreamStore,
} from '@/stores/streamStore';
import { useTtsStore } from '@/stores/ttsStore';

function makeConv(overrides: Partial<Conversation> = {}): Conversation {
  const now = new Date().toISOString();
  return {
    id: overrides.id ?? 'conv-1',
    title: overrides.title ?? 'گفت‌وگوی آزمایشی',
    modelProfileId: null,
    systemPromptOverride: null,
    activeLeafId: null,
    pinned: false,
    archived: false,
    createdAt: now,
    updatedAt: now,
    messageCount: 0,
    starredCount: 0,
    ...overrides,
  };
}

function makeMsg(overrides: Partial<Message> = {}): Message {
  const now = new Date().toISOString();
  return {
    id: overrides.id ?? 'msg-1',
    conversationId: overrides.conversationId ?? 'conv-1',
    parentId: null,
    role: 'user',
    content: 'سلام فای بای',
    modelId: null,
    starred: false,
    edited: false,
    tokenCount: 4,
    tokensPerSec: 0,
    createdAt: now,
    updatedAt: now,
    siblingIds: [],
    siblingIndex: 0,
    ...overrides,
  };
}

function makeSidecar(overrides: Partial<SidecarStatus> = {}): SidecarStatus {
  return {
    running: true,
    ready: true,
    pid: 1234,
    port: 8080,
    backend: 'cuda',
    activeBackendVerified: 'cuda',
    binaryFound: true,
    binaryPath: 'C:\\FYBY\\bin\\llama-server.exe',
    modelProfileId: 'prof-qwen',
    modelName: 'Qwen2.5-7B',
    nGpuLayers: 32,
    ctxSize: 4096,
    kvCacheType: 'q8_0',
    loraActive: false,
    mmprojActive: false,
    lastError: null,
    oomDetected: false,
    suggestedOomNgl: null,
    suggestedOomCtx: null,
    recentLogs: [],
    ...overrides,
  };
}

function makeProfile(overrides: Partial<ModelProfile> = {}): ModelProfile {
  const now = new Date().toISOString();
  return {
    id: 'prof-qwen',
    name: 'Qwen2.5-7B',
    displayNameFa: 'کوئن ۲.۵',
    filePath: 'C:\\models\\qwen.gguf',
    catalogId: null,
    sizeBytes: 4_500_000_000,
    quantization: 'Q4_K_M',
    architecture: 'qwen2',
    paramsB: 7.6,
    systemPrompt: '',
    chatTemplate: null,
    temperature: 0.7,
    topP: 0.9,
    repeatPenalty: 1.1,
    ctxSize: 4096,
    nGpuLayers: 32,
    flashAttn: true,
    kvCacheType: 'q8_0',
    mmprojPath: null,
    loraPath: null,
    loraScale: 1,
    isCustom: false,
    createdAt: now,
    updatedAt: now,
    ...overrides,
  };
}

describe('Isolated streamStore & TTS audio queue', () => {
  afterEach(() => {
    setStreamBatchingMode('auto');
    useStreamStore.setState({ streams: {} });
    vi.restoreAllMocks();
  });

  it('tracks concurrent conversation streams independently without clobbering', () => {
    const store = useStreamStore.getState();
    store.startStream('conv-a', 'msg-1');
    store.startStream('conv-b', 'msg-2');
    store.appendDelta('conv-a', 'msg-1', 'سلام ');
    store.appendDelta('conv-a', 'msg-1', 'دنیا');
    store.appendDelta('conv-b', 'msg-2', 'پاسخ دوم');

    expect(useStreamStore.getState().streams['conv-a']?.text).toBe('سلام دنیا');
    expect(useStreamStore.getState().streams['conv-b']?.text).toBe('پاسخ دوم');
    expect(useStreamStore.getState().streams['conv-a']?.chunkCount).toBe(2);
    expect(useStreamStore.getState().streams['conv-a']?.charCount).toBe('سلام دنیا'.length);

    store.finishStream('conv-a');
    expect(useStreamStore.getState().isStreaming('conv-a')).toBe(false);
    expect(useStreamStore.getState().isStreaming('conv-b')).toBe(true);
    store.finishStream('conv-b');
  });

  it('weights Persian script characters higher than ASCII in estimateTokenCount', () => {
    const persian = 'سلام دنیای هوش مصنوعی محلی فارسی برای کاربران';
    const latin = 'hello world local artificial intelligence app';
    expect(persian.length).toBeCloseTo(latin.length, -1);
    expect(estimateTokenCount(persian)).toBeGreaterThan(estimateTokenCount(latin));
    expect(estimateTokenCount('')).toBe(0);
  });

  it('coalesces rapid appendDelta calls into a single rAF flush and synchronously flushes on finishStream', () => {
    const rafQueue: FrameRequestCallback[] = [];
    vi.spyOn(globalThis, 'requestAnimationFrame').mockImplementation((cb) => {
      rafQueue.push(cb);
      return rafQueue.length;
    });
    vi.spyOn(globalThis, 'cancelAnimationFrame').mockImplementation(() => {});

    setStreamBatchingMode('raf');
    const store = useStreamStore.getState();
    store.startStream('conv-raf', 'msg-raf');

    let notifyCount = 0;
    const observedTexts: string[] = [];
    const unsubscribe = useStreamStore.subscribe((state) => {
      notifyCount += 1;
      const txt = state.streams['conv-raf']?.text;
      if (txt !== undefined) observedTexts.push(txt);
    });

    for (let i = 0; i < 30; i += 1) {
      store.appendDelta('conv-raf', 'msg-raf', `t${i} `);
    }

    expect(notifyCount).toBe(0);
    expect(rafQueue).toHaveLength(1);
    expect(useStreamStore.getState().streams['conv-raf']?.text).toBe('');

    rafQueue.shift()!(16);
    expect(notifyCount).toBe(1);
    expect(useStreamStore.getState().streams['conv-raf']?.chunkCount).toBe(30);
    expect(useStreamStore.getState().streams['conv-raf']?.text).toContain('t0 ');
    expect(useStreamStore.getState().streams['conv-raf']?.text).toContain('t29 ');

    store.appendDelta('conv-raf', 'msg-raf', 'پایان');
    store.appendDelta('conv-raf', 'msg-raf', '!');
    const finalSnapshot = store.finishStream('conv-raf');

    expect(finalSnapshot).not.toBeNull();
    expect(finalSnapshot?.text.endsWith('پایان!')).toBe(true);
    expect(finalSnapshot?.chunkCount).toBe(32);
    expect(observedTexts.some((t) => t.endsWith('پایان!'))).toBe(true);
    expect(useStreamStore.getState().isStreaming('conv-raf')).toBe(false);

    unsubscribe();
  });

  it('tracks live telemetry and isolates narrow selectors per bubble', () => {
    const nowSpy = vi.spyOn(Date, 'now');
    nowSpy.mockReturnValue(1_000);

    const store = useStreamStore.getState();
    store.startStream('conv-t', 'msg-active');

    const isStreamingSel = selectIsConversationStreaming('conv-t');
    const activeBubbleSel = selectActiveMessageStream('conv-t', 'msg-active');
    const otherBubbleSel = selectActiveMessageStream('conv-t', 'msg-old');

    expect(isStreamingSel(useStreamStore.getState())).toBe(true);
    expect(otherBubbleSel(useStreamStore.getState())).toBeNull();

    nowSpy.mockReturnValue(1_100);
    store.appendDelta('conv-t', 'msg-active', 'سلام دنیا ');
    nowSpy.mockReturnValue(2_100);
    store.appendDelta('conv-t', 'msg-active', 'این یک پاسخ آزمایشی فارسی برای سنجش سرعت است.');

    const active = activeBubbleSel(useStreamStore.getState());
    expect(active).not.toBeNull();
    expect(active?.startedAt).toBe(1_000);
    expect(active?.firstTokenAt).toBe(1_100);
    expect(active?.chunkCount).toBe(2);
    expect(active?.estTokensPerSec).toBeGreaterThan(0);
    expect(otherBubbleSel(useStreamStore.getState())).toBeNull();
    expect(isStreamingSel(useStreamStore.getState())).toBe(true);

    store.finishStream('conv-t');
    expect(isStreamingSel(useStreamStore.getState())).toBe(false);
  });

  it('clamps TTS playback speed cleanly between 0.8x and 1.5x', () => {
    const queue = new SentenceAudioQueue();
    queue.setPlaybackRate(0.4);
    expect(queue.getState().playbackRate).toBe(0.8);
    queue.setPlaybackRate(2.2);
    expect(queue.getState().playbackRate).toBe(1.5);
    queue.setPlaybackRate(1.15);
    expect(queue.getState().playbackRate).toBe(1.15);
  });
});

describe('Upgraded chatStore productivity & hardening features', () => {
  beforeEach(() => {
    localStorage.clear();
    useNotificationStore.getState().dismissAllToasts();
    useNotificationStore.getState().clearHistory();
    useStreamStore.setState({ streams: {} });
    useSettingsStore.setState({ locale: 'fa', confirmBeforeDelete: true });
    useChatStore.setState({
      conversations: [],
      activeConversationId: null,
      messagesByConv: {},
      draftsByConv: {},
      showArchived: false,
      searchQuery: '',
      searchHits: [],
      isSearching: false,
      highlightedMessageId: null,
      searchHighlightQuery: '',
      errorByConv: {},
      interruptedMessageIds: {},
      lastError: null,
    });
  });

  afterEach(() => {
    flushDraftPersistence();
    const win = window as unknown as Record<string, unknown>;
    delete win.__TAURI_INTERNALS__;
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('debounces draft persistence by 300ms and flushes cleanly to localStorage', () => {
    vi.useFakeTimers();
    const setItemSpy = vi.spyOn(Storage.prototype, 'setItem');
    const chat = useChatStore.getState();

    chat.setDraft(null, 'پ');
    chat.setDraft(null, 'پی');
    chat.setDraft(null, 'پیش‌نویس گفت‌وگوی تازه');
    chat.setDraft('conv-42', 'متن نیمه‌تمام در چت ۴۲');

    // Immediate in-memory Zustand state without synchronous localStorage churn
    expect(useChatStore.getState().getDraft(null)).toBe('پیش‌نویس گفت‌وگوی تازه');
    expect(useChatStore.getState().getDraft(NEW_CHAT_DRAFT_KEY)).toBe(
      'پیش‌نویس گفت‌وگوی تازه',
    );
    expect(useChatStore.getState().getDraft('conv-42')).toBe('متن نیمه‌تمام در چت ۴۲');
    expect(setItemSpy).not.toHaveBeenCalled();

    vi.advanceTimersByTime(DRAFT_PERSIST_DEBOUNCE_MS + 10);
    expect(setItemSpy).toHaveBeenCalledTimes(1);

    const stored = JSON.parse(localStorage.getItem(DRAFTS_STORAGE_KEY) || '{}') as Record<
      string,
      string
    >;
    expect(stored[NEW_CHAT_DRAFT_KEY]).toBe('پیش‌نویس گفت‌وگوی تازه');
    expect(stored['conv-42']).toBe('متن نیمه‌تمام در چت ۴۲');

    chat.clearDraft('conv-42');
    flushDraftPersistence();
    expect(useChatStore.getState().getDraft('conv-42')).toBe('');
    const storedAfter = JSON.parse(
      localStorage.getItem(DRAFTS_STORAGE_KEY) || '{}',
    ) as Record<string, string>;
    expect('conv-42' in storedAfter).toBe(false);
  });

  it('pins/unpins conversations with pinned-first ordering and archives/restores with filter', async () => {
    const older = makeConv({
      id: 'c-old',
      title: 'قدیمی',
      updatedAt: '2026-01-01T10:00:00.000Z',
    });
    const newer = makeConv({
      id: 'c-new',
      title: 'جدید',
      updatedAt: '2026-02-01T10:00:00.000Z',
    });
    useChatStore.setState({
      conversations: [newer, older],
      activeConversationId: 'c-new',
    });

    await useChatStore.getState().togglePinConversation('c-old');
    expect(useChatStore.getState().conversations.map((c) => c.id)).toEqual([
      'c-old',
      'c-new',
    ]);
    expect(useChatStore.getState().conversations[0].pinned).toBe(true);

    await useChatStore.getState().togglePinConversation('c-old');
    expect(useChatStore.getState().conversations.map((c) => c.id)).toEqual([
      'c-new',
      'c-old',
    ]);

    await useChatStore.getState().toggleArchiveConversation('c-new');
    expect(
      useChatStore.getState().conversations.find((c) => c.id === 'c-new')?.archived,
    ).toBe(true);
    expect(useChatStore.getState().activeConversationId).toBe('c-old');

    await useChatStore.getState().setShowArchived(true);
    expect(useChatStore.getState().showArchived).toBe(true);

    await useChatStore.getState().toggleArchiveConversation('c-new');
    expect(
      useChatStore.getState().conversations.find((c) => c.id === 'c-new')?.archived,
    ).toBe(false);
  });

  it('supports undoable soft-delete with 6s grace window and restores state cleanly on Undo', () => {
    vi.useFakeTimers();
    const conv = makeConv({ id: 'c-del', title: 'چت قابل واگرد' });
    const msg = makeMsg({ id: 'm-del', conversationId: 'c-del', content: 'محتوای مهم' });
    useChatStore.setState({
      conversations: [conv],
      activeConversationId: 'c-del',
      messagesByConv: { 'c-del': [msg] },
      draftsByConv: { 'c-del': 'پیش‌نویس من' },
    });

    useChatStore.getState().softDeleteConversation('c-del');
    expect(useChatStore.getState().conversations).toHaveLength(0);
    expect(useChatStore.getState().activeConversationId).toBeNull();

    const undoToast = useNotificationStore
      .getState()
      .toasts.find((t) => t.dedupeKey === 'undo-delete-c-del');
    expect(undoToast?.action).toBeDefined();

    vi.advanceTimersByTime(2500);
    useNotificationStore.getState().triggerAction(undoToast!.id);

    expect(useChatStore.getState().conversations).toHaveLength(1);
    expect(useChatStore.getState().conversations[0].id).toBe('c-del');
    expect(useChatStore.getState().messagesByConv['c-del']).toHaveLength(1);
    expect(useChatStore.getState().activeConversationId).toBe('c-del');

    vi.advanceTimersByTime(UNDO_DELETE_TIMEOUT_MS + 1000);
    expect(useChatStore.getState().conversations).toHaveLength(1);
  });

  it('debounces search by 180ms, normalizes Persian Kaf/Yeh, and prevents stale queries from winning', async () => {
    vi.useFakeTimers();
    const conv = makeConv({ id: 'c-search', title: 'برنامه‌نویسی راست' });
    const msg1 = makeMsg({
      id: 'm-1',
      conversationId: 'c-search',
      content: 'یادگیری کتاب‌های فارسی در راست بسیار لذت‌بخش است.',
    });
    const msg2 = makeMsg({
      id: 'm-2',
      conversationId: 'c-search',
      role: 'assistant',
      content: 'Quantum computing primer in English.',
    });
    useChatStore.setState({
      conversations: [conv],
      messagesByConv: { 'c-search': [msg1, msg2] },
    });

    const p1 = useChatStore.getState().setSearchQuery('Quantum');
    expect(useChatStore.getState().isSearching).toBe(true);
    vi.advanceTimersByTime(80);
    const p2 = useChatStore.getState().setSearchQuery('كتاب');

    vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS + 10);
    await Promise.all([p1, p2]);

    expect(useChatStore.getState().isSearching).toBe(false);
    expect(useChatStore.getState().searchHits).toHaveLength(1);
    expect(useChatStore.getState().searchHits[0].messageId).toBe('m-1');

    await useChatStore.getState().setSearchQuery('');
    expect(useChatStore.getState().searchHits).toHaveLength(0);
    expect(useChatStore.getState().isSearching).toBe(false);
  });

  it('updates per-chat system prompt, deletes single messages, clears chat, and formats Markdown export', async () => {
    const conv = makeConv({ id: 'c-ops', title: 'معماری سیستم' });
    const m1 = makeMsg({ id: 'm-u1', conversationId: 'c-ops', role: 'user', content: 'سوال اول' });
    const m2 = makeMsg({
      id: 'm-a1',
      conversationId: 'c-ops',
      role: 'assistant',
      content: 'پاسخ اول',
      modelId: 'qwen2.5-7b',
    });
    useChatStore.setState({
      conversations: [conv],
      activeConversationId: 'c-ops',
      messagesByConv: { 'c-ops': [m1, m2] },
    });

    await useChatStore.getState().updateConversationSystemPrompt('c-ops', 'پاسخ کوتاه بده.');
    expect(useChatStore.getState().conversations[0].systemPromptOverride).toBe('پاسخ کوتاه بده.');

    const md = formatConversationAsMarkdown(
      useChatStore.getState().conversations[0],
      useChatStore.getState().messagesByConv['c-ops'],
      'fa',
    );
    expect(md).toContain('# معماری سیستم');
    expect(md).toContain('پاسخ کوتاه بده.');
    expect(md).toContain('سوال اول');
    expect(md).toContain('پاسخ اول');

    await useChatStore.getState().deleteMessage('m-a1');
    expect(useChatStore.getState().messagesByConv['c-ops']).toHaveLength(1);

    await useChatStore.getState().clearConversation('c-ops');
    expect(useChatStore.getState().messagesByConv['c-ops']).toHaveLength(0);
  });

  it('streams progressively in browser preview, supports edit-and-resend branching, and notifies on background completion', async () => {
    vi.useFakeTimers();

    const sendPromise = useChatStore.getState().sendMessage('سلام فای بای!');
    const convId = useChatStore.getState().activeConversationId!;
    expect(convId).toBeTruthy();
    expect(useStreamStore.getState().isStreaming(convId)).toBe(true);

    await useChatStore.getState().createNewChat();
    expect(useChatStore.getState().activeConversationId).toBeNull();

    await vi.advanceTimersByTimeAsync(600);
    await sendPromise;

    expect(useStreamStore.getState().isStreaming(convId)).toBe(false);
    const msgs = useChatStore.getState().messagesByConv[convId];
    expect(msgs).toHaveLength(2);
    expect(msgs[1].content).toContain('فای بای');

    const bgNotif = useNotificationStore
      .getState()
      .history.find((n) => n.dedupeKey === `chat-completed-${convId}`);
    expect(bgNotif).toBeDefined();
    expect(bgNotif?.action).toBeDefined();
    bgNotif?.action?.onClick();
    expect(useChatStore.getState().activeConversationId).toBe(convId);

    const editPromise = useChatStore
      .getState()
      .editAndResendUserMessage(msgs[0].id, 'سوال ویرایش‌شده');
    await vi.advanceTimersByTimeAsync(600);
    await editPromise;

    const branched = useChatStore.getState().messagesByConv[convId];
    expect(branched[0].content).toBe('سوال ویرایش‌شده');
    expect(branched[0].siblingIds).toHaveLength(2);
    expect(branched[0].siblingIndex).toBe(1);
    expect(branched[1].content.length).toBeGreaterThan(10);
  });

  it('preserves partial text on stream error, populates errorByConv, handles contextTrimmed, and cleans empty failed shells', async () => {
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    const conv = makeConv({ id: 'c-err' });
    const userMsg = makeMsg({ id: 'u-1', conversationId: 'c-err', role: 'user', content: 'سوال' });
    const assistantMsg = makeMsg({
      id: 'a-1',
      conversationId: 'c-err',
      parentId: 'u-1',
      role: 'assistant',
      content: '',
    });

    useChatStore.setState({
      conversations: [conv],
      activeConversationId: 'c-err',
      messagesByConv: { 'c-err': [] },
    });

    vi.spyOn(tauriMod.api, 'listConversations').mockResolvedValue([conv]);
    vi.spyOn(tauriMod.api, 'sendMessageStream').mockImplementationOnce(
      async (_req, onEvent: (ev: ChatStreamEvent) => void) => {
        onEvent({
          type: 'contextTrimmed',
          conversationId: 'c-err',
          droppedMessages: 4,
          estimatedTokens: 3900,
          ctxLimit: 4096,
        });
        onEvent({
          type: 'started',
          conversationId: 'c-err',
          userMessage: userMsg,
          assistantMessage: assistantMsg,
        });
        onEvent({
          type: 'delta',
          conversationId: 'c-err',
          messageId: 'a-1',
          text: 'متن نیمه‌تمام ارزشمند',
        });
        onEvent({
          type: 'error',
          conversationId: 'c-err',
          messageId: 'a-1',
          partialContent: 'متن نیمه‌تمام ارزشمند',
          error: {
            code: 'STREAM_TIMEOUT',
            message: 'timeout',
            messageFa: 'ارتباط متوقف شد',
            recoverable: true,
            suggestionFa: 'مجدد تلاش کنید',
          },
        });
        return 'a-1';
      },
    );

    await useChatStore.getState().sendMessage('سوال');

    // Partial text MUST be preserved (never wiped!)
    const saved = useChatStore.getState().messagesByConv['c-err'];
    expect(saved.find((m) => m.id === 'a-1')?.content).toBe('متن نیمه‌تمام ارزشمند');
    expect(useChatStore.getState().interruptedMessageIds['a-1']).toBe(true);
    expect(useChatStore.getState().errorByConv['c-err']?.parentUserMessageId).toBe('u-1');
    expect(useChatStore.getState().errorByConv['c-err']?.partialSaved).toBe(true);

    // contextTrimmed notification emitted
    expect(
      useNotificationStore
        .getState()
        .history.some((n) => n.dedupeKey === 'ctx-trimmed-c-err'),
    ).toBe(true);

    // Second error with zero partial content MUST remove empty assistant shell
    const assistantMsg2 = makeMsg({
      id: 'a-empty',
      conversationId: 'c-err',
      parentId: 'u-1',
      role: 'assistant',
      content: '',
    });
    vi.spyOn(tauriMod.api, 'sendMessageStream').mockImplementationOnce(
      async (_req, onEvent: (ev: ChatStreamEvent) => void) => {
        onEvent({
          type: 'started',
          conversationId: 'c-err',
          userMessage: null,
          assistantMessage: assistantMsg2,
        });
        onEvent({
          type: 'error',
          conversationId: 'c-err',
          messageId: 'a-empty',
          partialContent: null,
          error: {
            code: 'PROVIDER_ERROR',
            message: '502',
            messageFa: 'خطای سرور',
            recoverable: true,
          },
        });
        return 'a-empty';
      },
    );

    await useChatStore.getState().sendMessage('دوم');
    expect(
      useChatStore.getState().messagesByConv['c-err'].some((m) => m.id === 'a-empty'),
    ).toBe(false);
  });

  it('unlocks stale streams when cancelGeneration returns false and guards fetchSeq + inactive-branch search hits', async () => {
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    const conv = makeConv({ id: 'c-race' });
    const msgActive = makeMsg({ id: 'm-active', conversationId: 'c-race', content: 'شاخه فعال' });
    const msgInactive = makeMsg({
      id: 'm-inactive',
      conversationId: 'c-race',
      content: 'شاخه قدیمی مخفی',
    });

    useChatStore.setState({
      conversations: [conv],
      activeConversationId: 'c-race',
      messagesByConv: { 'c-race': [msgActive] },
    });

    // 1. Stale stream unlock when backend returns false
    useStreamStore.getState().startStream('c-race', 'm-active');
    useStreamStore.getState().appendDelta('c-race', 'm-active', 'پاسخ ناتمام');
    vi.spyOn(tauriMod.api, 'cancelGeneration').mockResolvedValue(false);
    vi.spyOn(tauriMod.api, 'getConversationMessages').mockResolvedValue([msgActive]);

    await useChatStore.getState().cancelGeneration('c-race');
    expect(useStreamStore.getState().isStreaming('c-race')).toBe(false);

    // 2. selectSearchHit switches into inactive branch and highlights target message
    const switchSpy = vi
      .spyOn(tauriMod.api, 'switchMessageBranch')
      .mockResolvedValue([msgInactive]);

    await useChatStore.getState().selectSearchHit({
      messageId: 'm-inactive',
      conversationId: 'c-race',
      conversationTitle: conv.title,
      role: 'user',
      snippet: 'شاخه قدیمی مخفی',
      createdAt: msgInactive.createdAt,
    });

    expect(switchSpy).toHaveBeenCalledWith('c-race', 'm-inactive');
    expect(useChatStore.getState().highlightedMessageId).toBe('m-inactive');
    expect(useChatStore.getState().messagesByConv['c-race'][0].id).toBe('m-inactive');

    // 3. Monotonic fetchSeq prevents slow older selectConversation from overwriting newer fetch
    let resolveOld!: (msgs: Message[]) => void;
    let resolveNew!: (msgs: Message[]) => void;
    vi.spyOn(tauriMod.api, 'getConversationMessages')
      .mockImplementationOnce(
        () =>
          new Promise<Message[]>((res) => {
            resolveOld = res;
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise<Message[]>((res) => {
            resolveNew = res;
          }),
      );

    const pOld = useChatStore.getState().selectConversation('c-race');
    const pNew = useChatStore.getState().selectConversation('c-race');
    resolveNew([msgActive]);
    await pNew;
    expect(useChatStore.getState().messagesByConv['c-race'][0].id).toBe('m-active');

    resolveOld([msgInactive]);
    await pOld;
    expect(useChatStore.getState().messagesByConv['c-race'][0].id).toBe('m-active');
  });

  it('caps messagesByConv with LRU eviction while preserving active and streaming conversations', async () => {
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    vi.spyOn(tauriMod.api, 'getConversationMessages').mockImplementation(async (cid) => [
      makeMsg({ id: `m-${cid}`, conversationId: cid }),
    ]);

    // Stream conv-0 so it stays protected even though it is oldest
    useStreamStore.getState().startStream('c-0', 'm-c-0');

    for (let i = 0; i < MAX_CACHED_CONVERSATIONS + 6; i += 1) {
      await useChatStore.getState().selectConversation(`c-${i}`);
    }

    const cachedKeys = Object.keys(useChatStore.getState().messagesByConv);
    expect(cachedKeys.length).toBeLessThanOrEqual(MAX_CACHED_CONVERSATIONS);
    expect(cachedKeys).toContain('c-0'); // protected because streaming
    expect(cachedKeys).toContain(`c-${MAX_CACHED_CONVERSATIONS + 5}`); // active
    expect(cachedKeys).not.toContain('c-1'); // oldest unprotected evicted

    useStreamStore.getState().finishStream('c-0');
  });

  it('ignores out-of-order slow Tauri FTS5 search responses via sequence counter', async () => {
    vi.useFakeTimers();
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    let resolveSlow!: (hits: SearchHit[]) => void;
    let resolveFast!: (hits: SearchHit[]) => void;

    const searchSpy = vi
      .spyOn(tauriMod.api, 'searchMessages')
      .mockImplementationOnce(
        () =>
          new Promise<SearchHit[]>((res) => {
            resolveSlow = res;
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise<SearchHit[]>((res) => {
            resolveFast = res;
          }),
      );

    const pSlow = useChatStore.getState().setSearchQuery('اول');
    vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS + 10);
    expect(searchSpy).toHaveBeenCalledTimes(1);

    const pFast = useChatStore.getState().setSearchQuery('دوم');
    vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS + 10);
    expect(searchSpy).toHaveBeenCalledTimes(2);

    resolveFast([
      {
        messageId: 'm-new',
        conversationId: 'c-1',
        conversationTitle: 'جدید',
        role: 'assistant',
        snippet: 'دوم',
        createdAt: new Date().toISOString(),
      },
    ]);
    await pFast;
    expect(useChatStore.getState().searchHits[0]?.messageId).toBe('m-new');

    resolveSlow([
      {
        messageId: 'm-stale',
        conversationId: 'c-0',
        conversationTitle: 'قدیمی',
        role: 'user',
        snippet: 'اول',
        createdAt: new Date().toISOString(),
      },
    ]);
    await pSlow;
    expect(useChatStore.getState().searchHits).toHaveLength(1);
    expect(useChatStore.getState().searchHits[0]?.messageId).toBe('m-new');
  });
});

describe('Upgraded modelStore & ttsStore hardening', () => {
  afterEach(() => {
    const win = window as unknown as Record<string, unknown>;
    delete win.__TAURI_INTERNALS__;
    useModelStore.setState({
      profiles: [],
      sidecar: null,
      loadingModelId: null,
      downloads: {},
      partialDownloads: [],
      oomAlert: null,
    });
    vi.restoreAllMocks();
  });

  it('auto-loads saved model with noMmap/gpuDeviceIndex, steps down OOM without hardcoded 16/4096, and refreshes sidecar on loaded-profile delete', async () => {
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    const profile = makeProfile();
    const readySidecar = makeSidecar();

    const loadSpy = vi
      .spyOn(tauriMod.api, 'loadLocalModel')
      .mockResolvedValue(readySidecar);
    vi.spyOn(tauriMod.api, 'setSetting').mockResolvedValue(undefined);

    useSettingsStore.setState({
      autoLoadLastModel: true,
      lastLoadedModelProfileId: 'prof-qwen',
      backendPreference: 'cuda',
      llamaBinaryOverride: 'C:\\custom\\llama-server.exe',
    });
    useModelStore.setState({ profiles: [profile], sidecar: null });

    const ok = await useModelStore.getState().autoLoadSavedModel();
    expect(ok).toBe(true);
    expect(loadSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        profileId: 'prof-qwen',
        backendOverride: 'cuda',
        binaryOverride: 'C:\\custom\\llama-server.exe',
        noMmap: false,
      }),
    );
    expect(useSettingsStore.getState().lastLoadedModelProfileId).toBe('prof-qwen');

    // OOM recovery passes null/null (never hardcoded 16/4096) + forwards backend/binary overrides
    const recoverSpy = vi
      .spyOn(tauriMod.api, 'recoverFromVramOom')
      .mockResolvedValue(readySidecar);
    vi.spyOn(tauriMod.api, 'listModelProfiles').mockResolvedValue([profile]);

    useModelStore.getState().reportOomError('prof-qwen', {
      code: 'VRAM_OOM',
      message: 'oom',
      messageFa: 'کمبود VRAM',
      recoverable: true,
    });
    expect(useModelStore.getState().oomAlert?.suggestedNgl).toBeNull();
    await useModelStore.getState().recoverFromOom();
    expect(recoverSpy).toHaveBeenCalledWith(
      'prof-qwen',
      null,
      null,
      'cuda',
      'C:\\custom\\llama-server.exe',
    );

    // Deleting the currently loaded profile refreshes sidecar status
    vi.spyOn(tauriMod.api, 'deleteModelProfile').mockResolvedValue(undefined);
    const stoppedSidecar = makeSidecar({ running: false, ready: false, modelProfileId: null });
    const statusSpy = vi
      .spyOn(tauriMod.api, 'getSidecarStatus')
      .mockResolvedValue(stoppedSidecar);

    await useModelStore.getState().deleteProfile('prof-qwen', true);
    expect(statusSpy).toHaveBeenCalledWith('C:\\custom\\llama-server.exe');
    expect(useModelStore.getState().sidecar?.running).toBe(false);
  });

  it('cancels active TTS voice download via cancelDownload(tts-<voiceId>)', async () => {
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    const cancelSpy = vi.spyOn(tauriMod.api, 'cancelDownload').mockResolvedValue(true);
    await useTtsStore.getState().cancelVoiceDownload('fa_IR-mana-medium');
    expect(cancelSpy).toHaveBeenCalledWith('tts-fa_IR-mana-medium');
  });
});
