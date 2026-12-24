import { create } from 'zustand';

import { ttsAudioQueue } from '@/lib/audioQueue';
import { getDict, type Locale } from '@/lib/i18n';
import { normalizePersianInput } from '@/lib/persian';
import { api, extractErrorPayload, isTauriRuntime, pickMarkdownSavePath } from '@/lib/tauri';
import type {
  ChatStreamEvent,
  Conversation,
  EphemeralChatDocument,
  ErrorPayload,
  GenerationOverrides,
  ImageAttachmentInput,
  Message,
  MessageAttachment,
  SearchHit,
  SendMessageRequest,
} from '@/lib/types';

import { useAssistantStore } from './assistantStore';
import { useMcpStore } from './mcpStore';
import { useModelStore } from './modelStore';
import { notify, notifyErrorPayload } from './notificationStore';
import { isStockSystemPrompt, useSettingsStore } from './settingsStore';
import { estimateTokenCount, useStreamStore } from './streamStore';
import { useTtsStore } from './ttsStore';

export const DRAFTS_STORAGE_KEY = 'fyby:drafts';
export const NEW_CHAT_DRAFT_KEY = '__new__';
export const SEARCH_DEBOUNCE_MS = 180;
export const DRAFT_PERSIST_DEBOUNCE_MS = 300;
export const UNDO_DELETE_TIMEOUT_MS = 6000;
export const MAX_CACHED_CONVERSATIONS = 20;
export const SEARCH_HIGHLIGHT_MS = 2600;

export const MAX_PENDING_IMAGES = 4;
export const MAX_CONCURRENT_ATTACHMENT_LOADS = 4;
export const MAX_CACHED_ATTACHMENT_DATA_URLS = 48;

export interface PendingImageAttachment {
  id: string;
  fileName: string;
  mimeType: string;
  dataUrl: string;
  sizeBytes: number;
  width?: number | null;
  height?: number | null;
}

export interface ConversationErrorState {
  error: ErrorPayload;
  /** Non-null when partial text was preserved on an assistant bubble. */
  failedMessageId: string | null;
  /** Parent user message ID for 1-click Retry via regenerateReply. */
  parentUserMessageId: string | null;
  /** Set when send failed before persisting the user message (e.g. sidecar not running). */
  retryContent: string | null;
  retryImages?: PendingImageAttachment[];
  partialSaved: boolean;
  occurredAt: number;
}

interface ExtendedSettingsSnapshot {
  locale: Locale;
  confirmBeforeDelete?: boolean;
  notifyOnGenerationComplete?: boolean;
  defaultSystemPrompt?: string;
  defaultTemperature?: number;
  defaultTopP?: number;
  defaultRepeatPenalty?: number;
  defaultMaxTokens?: number | null;
  piperBinaryOverride?: string;
}

function readExtendedSettings(): ExtendedSettingsSnapshot {
  const s = useSettingsStore.getState() as unknown as Partial<ExtendedSettingsSnapshot>;
  return {
    locale: s.locale === 'en' ? 'en' : 'fa',
    confirmBeforeDelete: typeof s.confirmBeforeDelete === 'boolean' ? s.confirmBeforeDelete : true,
    notifyOnGenerationComplete:
      typeof s.notifyOnGenerationComplete === 'boolean' ? s.notifyOnGenerationComplete : true,
    defaultSystemPrompt:
      typeof s.defaultSystemPrompt === 'string' ? s.defaultSystemPrompt : undefined,
    defaultTemperature:
      typeof s.defaultTemperature === 'number' && Number.isFinite(s.defaultTemperature)
        ? s.defaultTemperature
        : undefined,
    defaultTopP:
      typeof s.defaultTopP === 'number' && Number.isFinite(s.defaultTopP)
        ? s.defaultTopP
        : undefined,
    defaultRepeatPenalty:
      typeof s.defaultRepeatPenalty === 'number' && Number.isFinite(s.defaultRepeatPenalty)
        ? s.defaultRepeatPenalty
        : undefined,
    defaultMaxTokens:
      typeof s.defaultMaxTokens === 'number' &&
      Number.isFinite(s.defaultMaxTokens) &&
      s.defaultMaxTokens > 0
        ? Math.floor(s.defaultMaxTokens)
        : null,
    piperBinaryOverride: typeof s.piperBinaryOverride === 'string' ? s.piperBinaryOverride : '',
  };
}

function buildGenerationOverrides(): GenerationOverrides {
  const ext = readExtendedSettings();
  const activeAssistant = useAssistantStore.getState().getActiveAssistant();
  const overrides: GenerationOverrides = {};
  if (activeAssistant?.systemPrompt?.trim()) {
    overrides.defaultSystemPrompt = activeAssistant.systemPrompt.trim();
  } else if (ext.defaultSystemPrompt && !isStockSystemPrompt(ext.defaultSystemPrompt)) {
    overrides.defaultSystemPrompt = ext.defaultSystemPrompt.trim();
  }
  if (activeAssistant?.temperature !== null && activeAssistant?.temperature !== undefined) {
    overrides.temperature = activeAssistant.temperature;
  } else if (ext.defaultTemperature !== undefined) {
    overrides.temperature = ext.defaultTemperature;
  }
  if (activeAssistant?.topP !== null && activeAssistant?.topP !== undefined) {
    overrides.topP = activeAssistant.topP;
  } else if (ext.defaultTopP !== undefined) {
    overrides.topP = ext.defaultTopP;
  }
  if (ext.defaultRepeatPenalty !== undefined) {
    overrides.repeatPenalty = ext.defaultRepeatPenalty;
  }
  if (ext.defaultMaxTokens !== undefined) {
    overrides.maxTokens = ext.defaultMaxTokens;
  }
  return overrides;
}

function captureStreamDispatchContext() {
  const settings = useSettingsStore.getState();
  const modelStore = useModelStore.getState();
  const ttsStore = useTtsStore.getState();
  const mcpStore = useMcpStore.getState();
  const assistantStore = useAssistantStore.getState();
  const activeAssistant = assistantStore.getActiveAssistant();
  const generationOverrides = buildGenerationOverrides();
  return {
    settings,
    ttsStore,
    mcpStore,
    assistantStore,
    activeAssistant,
    generationOverrides,
    modelProfileId: activeAssistant?.modelProfileId ?? modelStore.sidecar?.modelProfileId ?? null,
  };
}

function buildStreamDispatchOptions(
  turn: Pick<
    SendMessageRequest,
    'conversationId' | 'content' | 'images' | 'parentId' | 'branchFromRoot' | 'regenerate'
  >,
  ctx = captureStreamDispatchContext(),
): SendMessageRequest {
  const {
    settings,
    ttsStore,
    mcpStore,
    assistantStore,
    activeAssistant,
    generationOverrides,
    modelProfileId,
  } = ctx;
  return {
    ...turn,
    modelProfileId,
    remoteProvider: settings.useRemoteProvider ? settings.remoteProvider : null,
    autoSpeak: ttsStore.autoSpeak,
    ttsVoiceId: ttsStore.selectedVoiceId,
    ttsSpeed: ttsStore.speed,
    piperBinaryOverride: settings.piperBinaryOverride || null,
    enableMcpTools: mcpStore.mcpEnabledInChat,
    allowedMcpServerIds:
      activeAssistant && activeAssistant.allowedMcpServers.length > 0
        ? activeAssistant.allowedMcpServers
        : null,
    webSearch: assistantStore.webSearchEnabled,
    webSearchConfig: assistantStore.webSearchEnabled ? assistantStore.webSearchConfig : null,
    locale: settings.locale,
    ...generationOverrides,
  };
}

function loadPersistedDrafts(): Record<string, string> {
  if (typeof localStorage === 'undefined') return {};
  try {
    const raw = localStorage.getItem(DRAFTS_STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {};
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (typeof v === 'string' && v.length > 0) {
        out[k] = v;
      }
    }
    return out;
  } catch {
    return {};
  }
}

let draftPersistTimer: ReturnType<typeof setTimeout> | null = null;
let pendingDraftsToPersist: Record<string, string> | null = null;

function writeDraftsNow(drafts: Record<string, string>): void {
  if (typeof localStorage === 'undefined') return;
  try {
    localStorage.setItem(DRAFTS_STORAGE_KEY, JSON.stringify(drafts));
  } catch {
    // ignore storage quota errors
  }
}

function scheduleDraftPersistence(drafts: Record<string, string>): void {
  pendingDraftsToPersist = drafts;
  if (draftPersistTimer !== null) {
    clearTimeout(draftPersistTimer);
  }
  draftPersistTimer = setTimeout(() => {
    draftPersistTimer = null;
    if (pendingDraftsToPersist) {
      const snapshot = pendingDraftsToPersist;
      pendingDraftsToPersist = null;
      writeDraftsNow(snapshot);
    }
  }, DRAFT_PERSIST_DEBOUNCE_MS);
}

/** Synchronously flushes any debounced draft write (called on page unload or tests). */
export function flushDraftPersistence(): void {
  if (draftPersistTimer !== null) {
    clearTimeout(draftPersistTimer);
    draftPersistTimer = null;
  }
  if (pendingDraftsToPersist) {
    const snapshot = pendingDraftsToPersist;
    pendingDraftsToPersist = null;
    writeDraftsNow(snapshot);
  }
}

if (typeof window !== 'undefined') {
  window.addEventListener('pagehide', flushDraftPersistence);
  window.addEventListener('beforeunload', flushDraftPersistence);
}

function sortConversations(list: Conversation[]): Conversation[] {
  return [...list].sort((a, b) => {
    const pinDiff = Number(Boolean(b.pinned)) - Number(Boolean(a.pinned));
    if (pinDiff !== 0) return pinDiff;
    return b.updatedAt.localeCompare(a.updatedAt);
  });
}

function sanitizeMarkdownFilename(title: string): string {
  const cleaned = Array.from(title.trim(), (ch) => (ch.charCodeAt(0) <= 0x1f ? '-' : ch))
    .join('')
    .replace(/[<>:"/\\|?*]/g, '-')
    .replace(/\s+/g, '-')
    .replace(/-+/g, '-')
    .replace(/^-|-$/g, '')
    .slice(0, 64);
  return `${cleaned || 'fyby-conversation'}.md`;
}

export function formatConversationAsMarkdown(
  conv: Conversation,
  messages: readonly Message[],
  locale: Locale = 'fa',
): string {
  const lines: string[] = [
    `# ${conv.title}`,
    '',
    `- **ID:** \`${conv.id}\``,
    `- **${locale === 'fa' ? 'تاریخ ایجاد' : 'Created'}:** ${conv.createdAt}`,
    `- **${locale === 'fa' ? 'آخرین بروزرسانی' : 'Updated'}:** ${conv.updatedAt}`,
  ];
  if (conv.systemPromptOverride) {
    lines.push(
      '',
      `> **${locale === 'fa' ? 'پرامپت سیستمی' : 'System Prompt'}:** ${conv.systemPromptOverride}`,
    );
  }
  lines.push('', '---', '');

  for (const msg of messages) {
    const roleLabel =
      msg.role === 'user'
        ? locale === 'fa'
          ? 'کاربر'
          : 'User'
        : msg.role === 'assistant'
          ? locale === 'fa'
            ? 'فای بای'
            : 'FYBY'
          : 'System';
    const meta = msg.modelId ? ` _(${msg.modelId})_` : '';
    lines.push(`## ${roleLabel}${meta}`, '', msg.content, '');
  }

  return lines.join('\n');
}

function triggerBrowserMarkdownDownload(filename: string, markdown: string): void {
  if (typeof document === 'undefined' || typeof Blob === 'undefined') return;
  if (typeof URL === 'undefined' || typeof URL.createObjectURL !== 'function') return;
  const blob = new Blob([markdown], { type: 'text/markdown;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  try {
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = filename;
    anchor.style.display = 'none';
    document.body.appendChild(anchor);
    anchor.click();
    document.body.removeChild(anchor);
  } finally {
    URL.revokeObjectURL(url);
  }
}

function buildSnippet(content: string, normalizedQuery: string): string {
  const normContent = normalizePersianInput(content).toLowerCase();
  const idx = normContent.indexOf(normalizedQuery);
  if (idx < 0) return content.slice(0, 140);
  const start = Math.max(0, idx - 42);
  const end = Math.min(content.length, idx + normalizedQuery.length + 78);
  const prefix = start > 0 ? '…' : '';
  const suffix = end < content.length ? '…' : '';
  return `${prefix}${content.slice(start, end).replace(/\s+/g, ' ').trim()}${suffix}`;
}

const PREVIEW_REPLY_CHUNKS: readonly string[] = [
  'سلام! شما در حال مشاهده پیش‌نمایش رابط کاربری **فای بای** در مرورگر هستید.\n\n',
  'در محیط دسکتاپ **Tauri v2** روی ویندوز، ',
  'این پیام مستقیماً از طریق موتور محلی `llama-server.exe` ',
  'پردازش و با صدای فارسی Piper/ONNX خوانده می‌شود:\n\n',
  '```rust\n',
  'fn normalize_persian(s: &str) -> String {\n',
  "    s.replace('ك', 'ک').replace('ي', 'ی')\n",
  '}\n',
  '```\n\n',
  'و فرمول توجه در ترنسفورمرها:\n\n',
  '$$\\text{Attention}(Q, K, V) = ',
  '\\text{softmax}\\left(\\frac{QK^T}{\\sqrt{d_k}}\\right)V$$',
];

const PREVIEW_ALT_CHUNKS: readonly string[] = [
  'پاسخ جایگزین در شاخه جدید **فای بای** آماده شد.\n\n',
  'معماری شاخه‌ای SQLite به شما اجازه می‌دهد ',
  'پرامپت خود را ویرایش کرده یا چندین پاسخ متفاوت را بدون از دست رفتن تاریخچه مقایسه کنید.\n\n',
  '```ts\n',
  'export const branchReady = true;\n',
  '```',
];

interface PendingSoftDelete {
  conversation: Conversation;
  messages: Message[];
  draft: string | undefined;
  prevActiveId: string | null;
  timer: ReturnType<typeof setTimeout>;
}

const pendingSoftDeletes = new Map<string, PendingSoftDelete>();
const previewStreamAborts = new Map<string, () => void>();
const previewBranchStore = new Map<string, Map<string, Message[]>>();
const fetchSeqByConv = new Map<string, number>();
const cancelFailsafeTimers = new Map<string, ReturnType<typeof setTimeout>>();
const messagesLruOrder: string[] = [];

let highlightClearTimer: ReturnType<typeof setTimeout> | null = null;
let searchDebounceTimer: ReturnType<typeof setTimeout> | null = null;
let pendingSearchResolve: (() => void) | null = null;
let searchSeq = 0;
let previewIdCounter = 0;

function nextPreviewId(prefix: string): string {
  previewIdCounter += 1;
  return `${prefix}-${Date.now()}-${previewIdCounter}`;
}

interface PreviewAssistantPlaceholderOptions {
  id?: string;
  conversationId: string;
  parentId: string | null;
  now: string;
  siblingIds?: string[];
  siblingIndex?: number;
  citations?: Message['citations'];
}

function createPreviewAssistantPlaceholder(options: PreviewAssistantPlaceholderOptions): Message {
  const id = options.id ?? nextPreviewId('a');
  return {
    id,
    conversationId: options.conversationId,
    parentId: options.parentId,
    role: 'assistant',
    content: '',
    modelId: 'preview-mode',
    starred: false,
    edited: false,
    tokenCount: 0,
    tokensPerSec: 0,
    createdAt: options.now,
    updatedAt: options.now,
    siblingIds: options.siblingIds ?? [id],
    siblingIndex: options.siblingIndex ?? 0,
    ...(options.citations !== undefined ? { citations: options.citations } : {}),
  };
}

function savePreviewBranchSnapshot(
  conversationId: string,
  list: readonly Message[],
  targetMessageId: string,
  siblingIds: string[],
): void {
  let branchMap = previewBranchStore.get(conversationId);
  if (!branchMap) {
    branchMap = new Map<string, Message[]>();
    previewBranchStore.set(conversationId, branchMap);
  }
  const updatedBranch = list.map((m) =>
    m.id === targetMessageId
      ? { ...m, siblingIds, siblingIndex: siblingIds.indexOf(targetMessageId) }
      : m,
  );
  branchMap.set(targetMessageId, updatedBranch);
}

function touchMessagesLru(convId: string): void {
  const existingIdx = messagesLruOrder.indexOf(convId);
  if (existingIdx >= 0) {
    messagesLruOrder.splice(existingIdx, 1);
  }
  messagesLruOrder.push(convId);
}

interface QueuedAttachmentLoad {
  attachmentId: string;
  version: number;
  start: () => void;
  cancel: () => void;
}

const inFlightAttachmentLoads = new Map<string, Promise<string | null>>();
const pendingAttachmentLoadQueue: QueuedAttachmentLoad[] = [];
const attachmentLoadVersions = new Map<string, number>();
let activeAttachmentLoadCount = 0;
let attachmentDataUrlLruOrder: string[] = [];
const pinnedLightboxAttachmentIds = new Set<string>();

function syncAttachmentLruOrderWithCache(attachmentDataUrls: Record<string, string>): void {
  const reconciled: string[] = [];
  const seen = new Set<string>();
  for (const id of attachmentDataUrlLruOrder) {
    if (id in attachmentDataUrls && !seen.has(id)) {
      reconciled.push(id);
      seen.add(id);
    }
  }
  for (const id of Object.keys(attachmentDataUrls)) {
    if (!seen.has(id)) {
      reconciled.push(id);
      seen.add(id);
    }
  }
  attachmentDataUrlLruOrder = reconciled;
}

function touchAttachmentLru(
  attachmentId: string | null,
  attachmentDataUrls: Record<string, string>,
): void {
  if (!attachmentId || !(attachmentId in attachmentDataUrls)) return;
  syncAttachmentLruOrderWithCache(attachmentDataUrls);
  const idx = attachmentDataUrlLruOrder.indexOf(attachmentId);
  if (idx !== -1 && idx !== attachmentDataUrlLruOrder.length - 1) {
    attachmentDataUrlLruOrder.splice(idx, 1);
    attachmentDataUrlLruOrder.push(attachmentId);
  }
}

function removeAttachmentFromLru(attachmentId: string): void {
  const idx = attachmentDataUrlLruOrder.indexOf(attachmentId);
  if (idx !== -1) {
    attachmentDataUrlLruOrder.splice(idx, 1);
  }
}

function collectAttachmentIdsFromMessages(messages: readonly Message[] | undefined): string[] {
  if (!messages || messages.length === 0) return [];
  const ids: string[] = [];
  for (const msg of messages) {
    if (!msg.attachments || msg.attachments.length === 0) continue;
    for (const att of msg.attachments) {
      ids.push(att.id);
    }
  }
  return ids;
}

function collectActiveConversationAttachmentIds(state: {
  activeConversationId: string | null;
  messagesByConv: Record<string, Message[]>;
}): Set<string> {
  if (!state.activeConversationId) return new Set<string>();
  return new Set(
    collectAttachmentIdsFromMessages(state.messagesByConv[state.activeConversationId]),
  );
}

function upsertAttachmentDataUrlsWithLru(
  attachmentDataUrls: Record<string, string>,
  entries: ReadonlyArray<readonly [string, string]>,
  activePinnedIds: ReadonlySet<string>,
  lightboxPinnedIds: ReadonlySet<string>,
): Record<string, string> {
  if (entries.length === 0) return attachmentDataUrls;
  syncAttachmentLruOrderWithCache(attachmentDataUrls);
  const nextUrls: Record<string, string> = { ...attachmentDataUrls };
  const newlyInserted = new Set<string>();

  for (const [attachmentId, dataUrl] of entries) {
    nextUrls[attachmentId] = dataUrl;
    newlyInserted.add(attachmentId);
    const existingIdx = attachmentDataUrlLruOrder.indexOf(attachmentId);
    if (existingIdx !== -1) {
      attachmentDataUrlLruOrder.splice(existingIdx, 1);
    }
    attachmentDataUrlLruOrder.push(attachmentId);
  }

  while (attachmentDataUrlLruOrder.length > MAX_CACHED_ATTACHMENT_DATA_URLS) {
    let evictIdx = attachmentDataUrlLruOrder.findIndex(
      (id) => !newlyInserted.has(id) && !lightboxPinnedIds.has(id) && !activePinnedIds.has(id),
    );
    if (evictIdx === -1) {
      evictIdx = attachmentDataUrlLruOrder.findIndex(
        (id) => !newlyInserted.has(id) && !lightboxPinnedIds.has(id),
      );
    }
    if (evictIdx === -1) break;
    const [evictedId] = attachmentDataUrlLruOrder.splice(evictIdx, 1);
    delete nextUrls[evictedId];
  }

  return nextUrls;
}

function upsertAttachmentDataUrlWithLru(
  attachmentDataUrls: Record<string, string>,
  attachmentId: string,
  dataUrl: string,
  activePinnedIds: ReadonlySet<string>,
  lightboxPinnedIds: ReadonlySet<string>,
): Record<string, string> {
  return upsertAttachmentDataUrlsWithLru(
    attachmentDataUrls,
    [[attachmentId, dataUrl]],
    activePinnedIds,
    lightboxPinnedIds,
  );
}

function drainAttachmentLoadQueue(): void {
  while (
    activeAttachmentLoadCount < MAX_CONCURRENT_ATTACHMENT_LOADS &&
    pendingAttachmentLoadQueue.length > 0
  ) {
    const next = pendingAttachmentLoadQueue.shift();
    if (!next) break;
    if ((attachmentLoadVersions.get(next.attachmentId) ?? 0) !== next.version) {
      next.cancel();
      continue;
    }
    next.start();
  }
}

function cancelPendingAttachmentLoads(attachmentIds: Iterable<string>): void {
  const idSet = attachmentIds instanceof Set ? attachmentIds : new Set(attachmentIds);
  if (idSet.size === 0) return;

  for (const attachmentId of idSet) {
    attachmentLoadVersions.set(attachmentId, (attachmentLoadVersions.get(attachmentId) ?? 0) + 1);
    inFlightAttachmentLoads.delete(attachmentId);
  }
  for (let i = pendingAttachmentLoadQueue.length - 1; i >= 0; i -= 1) {
    if (idSet.has(pendingAttachmentLoadQueue[i].attachmentId)) {
      const [cancelled] = pendingAttachmentLoadQueue.splice(i, 1);
      cancelled.cancel();
    }
  }
}

function pruneAttachmentDataUrls(
  attachmentDataUrls: Record<string, string>,
  removedAttachmentIds: Iterable<string>,
): Record<string, string> {
  const idSet =
    removedAttachmentIds instanceof Set ? removedAttachmentIds : new Set(removedAttachmentIds);
  if (idSet.size === 0) return attachmentDataUrls;

  cancelPendingAttachmentLoads(idSet);

  let changed = false;
  for (const id of idSet) {
    removeAttachmentFromLru(id);
    pinnedLightboxAttachmentIds.delete(id);
    if (id in attachmentDataUrls) {
      changed = true;
    }
  }
  if (!changed) return attachmentDataUrls;

  const next = { ...attachmentDataUrls };
  for (const id of idSet) {
    delete next[id];
  }
  return next;
}

export function pinLightboxAttachment(attachmentId: string): void {
  pinnedLightboxAttachmentIds.add(attachmentId);
  touchAttachmentLru(attachmentId, useChatStore.getState().attachmentDataUrls);
}

export function unpinLightboxAttachment(attachmentId: string): void {
  pinnedLightboxAttachmentIds.delete(attachmentId);
}

function pruneMessagesByConv(
  map: Record<string, Message[]>,
  activeConversationId: string | null,
  attachmentDataUrls: Record<string, string>,
): {
  messagesByConv: Record<string, Message[]>;
  attachmentDataUrls: Record<string, string>;
} {
  const keys = Object.keys(map);
  if (keys.length <= MAX_CACHED_CONVERSATIONS) {
    return { messagesByConv: map, attachmentDataUrls };
  }

  const activeStreams = useStreamStore.getState().streams;
  const next = { ...map };
  const evictedAttachmentIds: string[] = [];

  // Synchronize any untracked keys into LRU head so they are eligible for eviction
  for (const k of keys) {
    if (!messagesLruOrder.includes(k)) {
      messagesLruOrder.unshift(k);
    }
  }

  let count = keys.length;
  for (let i = 0; i < messagesLruOrder.length && count > MAX_CACHED_CONVERSATIONS; ) {
    const candidate = messagesLruOrder[i];
    const protectedKey =
      candidate === activeConversationId ||
      candidate in activeStreams ||
      pendingSoftDeletes.has(candidate);
    if (!protectedKey && candidate in next) {
      for (const attId of collectAttachmentIdsFromMessages(next[candidate])) {
        evictedAttachmentIds.push(attId);
      }
      delete next[candidate];
      messagesLruOrder.splice(i, 1);
      count -= 1;
    } else {
      i += 1;
    }
  }
  return {
    messagesByConv: next,
    attachmentDataUrls: pruneAttachmentDataUrls(attachmentDataUrls, evictedAttachmentIds),
  };
}

function clearCancelFailsafe(convId: string): void {
  const timer = cancelFailsafeTimers.get(convId);
  if (timer !== undefined) {
    clearTimeout(timer);
    cancelFailsafeTimers.delete(convId);
  }
}

export interface ChatStore {
  conversations: Conversation[];
  activeConversationId: string | null;
  messagesByConv: Record<string, Message[]>;
  draftsByConv: Record<string, string>;
  showArchived: boolean;
  searchQuery: string;
  searchHits: SearchHit[];
  isSearching: boolean;
  highlightedMessageId: string | null;
  searchHighlightQuery: string;
  errorByConv: Record<string, ConversationErrorState>;
  interruptedMessageIds: Record<string, true>;
  pendingImages: PendingImageAttachment[];
  pendingKnowledgeCollectionId: string | null;
  ephemeralDocsByConv: Record<string, EphemeralChatDocument[]>;
  pendingEphemeralDocs: EphemeralChatDocument[];
  pendingEphemeralCollectionId: string | null;
  attachmentDataUrls: Record<string, string>;
  lastError: ErrorPayload | null;

  hydrate: () => Promise<void>;
  refreshConversations: () => Promise<void>;
  createNewChat: () => Promise<string | null>;
  selectConversation: (conversationId: string) => Promise<void>;
  selectSearchHit: (hit: SearchHit) => Promise<void>;
  setHighlightedMessage: (messageId: string | null, autoClearMs?: number) => void;
  renameConversation: (conversationId: string, title: string) => Promise<void>;
  togglePinConversation: (conversationId: string) => Promise<void>;
  toggleArchiveConversation: (conversationId: string) => Promise<void>;
  setShowArchived: (show: boolean) => Promise<void>;
  updateConversationSystemPrompt: (
    conversationId: string,
    systemPrompt: string | null,
  ) => Promise<void>;
  setConversationKnowledgeCollection: (
    conversationId: string | null,
    collectionId: string | null,
  ) => Promise<void>;
  deleteConversation: (conversationId: string, options?: { immediate?: boolean }) => Promise<void>;
  softDeleteConversation: (conversationId: string) => void;
  undoDeleteConversation: (conversationId: string) => void;
  deleteMessage: (messageId: string) => Promise<void>;
  clearConversation: (conversationId: string) => Promise<void>;
  exportConversationMarkdown: (conversationId: string) => Promise<string | null>;
  setDraft: (conversationId: string | null | undefined, text: string) => void;
  getDraft: (conversationId?: string | null) => string;
  clearDraft: (conversationId?: string | null) => void;
  enqueuePendingImage: (image: Omit<PendingImageAttachment, 'id'>) => boolean;
  removePendingImage: (id: string) => void;
  clearPendingImages: () => void;
  addEphemeralDocument: (conversationId: string | null, doc: EphemeralChatDocument) => void;
  removeEphemeralDocument: (conversationId: string | null, documentId: string) => Promise<void>;
  loadConversationEphemeralDocuments: (conversationId: string) => Promise<void>;
  ensureAttachmentDataUrl: (attachmentId: string) => Promise<string | null>;
  sendMessage: (content: string, images?: PendingImageAttachment[]) => Promise<void>;
  regenerateReply: (parentUserMessageId: string) => Promise<void>;
  editAndResendUserMessage: (messageId: string, newContent: string) => Promise<void>;
  retryFailedTurn: (conversationId: string) => Promise<void>;
  cancelGeneration: (conversationId?: string) => Promise<void>;
  switchBranch: (conversationId: string, targetMessageId: string) => Promise<void>;
  toggleStar: (messageId: string, starred: boolean) => Promise<void>;
  editMessage: (messageId: string, content: string) => Promise<void>;
  setSearchQuery: (query: string) => Promise<void>;
  clearConversationError: (conversationId: string) => void;
  clearError: () => void;
}

export const useChatStore = create<ChatStore>((set, get) => {
  const bumpFetchSeq = (conversationId: string): number => {
    const next = (fetchSeqByConv.get(conversationId) ?? 0) + 1;
    fetchSeqByConv.set(conversationId, next);
    return next;
  };

  const commitMessages = (conversationId: string, messages: Message[]) => {
    touchMessagesLru(conversationId);
    set((s) =>
      pruneMessagesByConv(
        { ...s.messagesByConv, [conversationId]: messages },
        s.activeConversationId,
        s.attachmentDataUrls,
      ),
    );
  };

  const fetchConversationMessages = async (conversationId: string): Promise<Message[] | null> => {
    if (!isTauriRuntime()) {
      touchMessagesLru(conversationId);
      return get().messagesByConv[conversationId] ?? [];
    }
    const seq = bumpFetchSeq(conversationId);
    try {
      const messages = await api.getConversationMessages(conversationId);
      if (fetchSeqByConv.get(conversationId) !== seq) {
        return null;
      }
      commitMessages(conversationId, messages);
      return messages;
    } catch (err) {
      if (fetchSeqByConv.get(conversationId) === seq) {
        set({ lastError: extractErrorPayload(err) });
      }
      return null;
    }
  };

  const clearConvErrorState = (conversationId: string) => {
    set((s) => {
      if (!(conversationId in s.errorByConv)) return s;
      const next = { ...s.errorByConv };
      delete next[conversationId];
      return { errorByConv: next };
    });
  };

  const markInterruptedMessage = (messageId: string) => {
    set((s) => ({
      interruptedMessageIds: { ...s.interruptedMessageIds, [messageId]: true },
    }));
  };

  const maybeNotifyBackgroundCompletion = (convId: string, cancelled: boolean) => {
    if (cancelled) return;
    const ext = readExtendedSettings();
    if (!ext.notifyOnGenerationComplete) return;

    const isDifferentChat = get().activeConversationId !== convId;
    const isHidden = typeof document !== 'undefined' && Boolean(document.hidden);
    if (!isDifferentChat && !isHidden) return;

    const dict = getDict(ext.locale);
    const conv = get().conversations.find((c) => c.id === convId);
    const titleText = conv?.title ?? dict.appName;

    notify({
      title: dict.replyCompletedTitle,
      message:
        ext.locale === 'fa'
          ? `پاسخ در گفت‌وگوی «${titleText}» آماده شد.`
          : `Reply finished in “${titleText}”.`,
      tone: 'success',
      category: 'chat',
      playSound: true,
      desktopNotify: true,
      dedupeKey: `chat-completed-${convId}`,
      action: {
        label: dict.switchToChat,
        onClick: () => {
          void get().selectConversation(convId);
        },
      },
    });
  };

  const handleStreamError = (
    convId: string,
    error: ErrorPayload,
    meta?: {
      messageId?: string | null;
      partialContent?: string | null;
      fallbackParentUserId?: string | null;
      retryContent?: string | null;
      retryImages?: PendingImageAttachment[];
    },
  ) => {
    clearCancelFailsafe(convId);
    useMcpStore.getState().clearApprovalsForConversation(convId);
    const snap = useStreamStore.getState().finishStream(convId);
    const modelStore = useModelStore.getState();

    // Preserve partial streamed text (from Rust ErrorPayload.partialContent or buffered streamStore)
    const partialText =
      (meta?.partialContent && meta.partialContent.length > 0 ? meta.partialContent : snap?.text) ??
      '';
    const targetMsgId = meta?.messageId ?? snap?.messageId ?? null;

    let parentUserMessageId: string | null = meta?.fallbackParentUserId ?? null;
    let preservedMsgId: string | null = null;

    const existingList = get().messagesByConv[convId] ?? [];
    const targetMsg = targetMsgId ? existingList.find((m) => m.id === targetMsgId) : undefined;

    if (targetMsg?.parentId) {
      parentUserMessageId = targetMsg.parentId;
    } else if (!parentUserMessageId) {
      for (let i = existingList.length - 1; i >= 0; i -= 1) {
        if (existingList[i].role === 'user') {
          parentUserMessageId = existingList[i].id;
          break;
        }
      }
    }

    if (targetMsgId && existingList.length > 0) {
      if (partialText.trim().length > 0) {
        preservedMsgId = targetMsgId;
        const updatedList = existingList.map((m) =>
          m.id === targetMsgId
            ? {
                ...m,
                content: partialText,
                tokenCount: estimateTokenCount(partialText),
                updatedAt: new Date().toISOString(),
              }
            : m,
        );
        commitMessages(convId, updatedList);
        markInterruptedMessage(targetMsgId);
      } else {
        // Remove empty placeholder shell so failed empty bubbles never poison the UI
        const cleanedList = existingList.filter(
          (m) => !(m.id === targetMsgId && m.role === 'assistant' && !m.content.trim()),
        );
        if (cleanedList.length !== existingList.length) {
          commitMessages(convId, cleanedList);
        }
      }
    }

    set((s) => ({
      lastError: error,
      errorByConv: {
        ...s.errorByConv,
        [convId]: {
          error,
          failedMessageId: preservedMsgId,
          parentUserMessageId,
          retryContent:
            !parentUserMessageId && meta?.retryContent !== undefined ? meta.retryContent : null,
          retryImages:
            !parentUserMessageId && meta?.retryImages && meta.retryImages.length > 0
              ? meta.retryImages
              : undefined,
          partialSaved: preservedMsgId !== null,
          occurredAt: Date.now(),
        },
      },
    }));

    if (error.code === 'VRAM_OOM') {
      modelStore.reportOomError(modelStore.sidecar?.modelProfileId ?? null, error);
      notifyErrorPayload(error, {
        category: 'model',
        sticky: true,
        playSound: true,
        dedupeKey: 'err-vram-oom',
        onRecoverVram: () => {
          void useModelStore.getState().recoverFromOom();
        },
      });
      return;
    }

    if (error.code === 'SIDECAR_NOT_RUNNING' || error.code === 'MODEL_NOT_FOUND') {
      notifyErrorPayload(error, {
        category: 'model',
        tone: 'warning',
        playSound: true,
        dedupeKey: 'err-sidecar-not-running',
      });
      useSettingsStore.getState().setActiveModal('models');
      return;
    }

    notifyErrorPayload(error, {
      category: 'chat',
      playSound: true,
      dedupeKey: `chat-err-${error.code}`,
      onNewChat: () => {
        void get().createNewChat();
      },
    });
  };

  const createTauriStreamHandler = (
    refreshOnStartAndComplete: boolean,
    fallbackParentUserId: string | null = null,
  ) => {
    const ttsSpeedAtStart = useTtsStore.getState().speed;
    return (ev: ChatStreamEvent) => {
      const stream = useStreamStore.getState();
      switch (ev.type) {
        case 'started': {
          clearConvErrorState(ev.conversationId);
          clearCancelFailsafe(ev.conversationId);
          stream.startStream(ev.conversationId, ev.assistantMessage.id);

          // Cache inline base64 thumbnails returned on the newly persisted user message
          if (ev.userMessage?.attachments && ev.userMessage.attachments.length > 0) {
            const inlineEntries: Array<[string, string]> = [];
            for (const att of ev.userMessage.attachments) {
              if (att.dataUrl) {
                inlineEntries.push([att.id, att.dataUrl]);
              }
            }
            if (inlineEntries.length > 0) {
              set((s) => {
                const activePinned = collectActiveConversationAttachmentIds(s);
                if (ev.conversationId === s.activeConversationId) {
                  for (const [id] of inlineEntries) {
                    activePinned.add(id);
                  }
                }
                return {
                  attachmentDataUrls: upsertAttachmentDataUrlsWithLru(
                    s.attachmentDataUrls,
                    inlineEntries,
                    activePinned,
                    pinnedLightboxAttachmentIds,
                  ),
                };
              });
            }
          }

          if (refreshOnStartAndComplete) {
            void fetchConversationMessages(ev.conversationId);
          } else {
            // Invalidate any earlier stale fetch for this conversation
            bumpFetchSeq(ev.conversationId);
            const existing = get().messagesByConv[ev.conversationId] ?? [];
            const appended = ev.userMessage
              ? [...existing, ev.userMessage, ev.assistantMessage]
              : [...existing, ev.assistantMessage];
            commitMessages(ev.conversationId, appended);
          }
          void get().refreshConversations();
          break;
        }
        case 'delta': {
          stream.appendDelta(ev.conversationId, ev.messageId, ev.text);
          break;
        }
        case 'ttsAudio': {
          ttsAudioQueue.enqueue({
            sessionId: ev.chunk.sessionId,
            sentenceIndex: ev.chunk.sentenceIndex,
            totalSentences: ev.chunk.totalSentences,
            sentenceText: ev.chunk.sentenceText,
            wavBase64: ev.chunk.wavBase64,
            durationMs: ev.chunk.durationMs,
            isFinal: ev.chunk.isFinal,
            synthesizedSpeed: ttsSpeedAtStart,
          });
          break;
        }
        case 'contextTrimmed': {
          const ext = readExtendedSettings();
          const dict = getDict(ext.locale);
          notify({
            title: dict.contextTrimmedTitle,
            message:
              ext.locale === 'fa'
                ? `${ev.droppedMessages} پیام قدیمی‌تر برای ماندن در سقف ${ev.ctxLimit} توکن حذف شد.`
                : `Trimmed ${ev.droppedMessages} older messages to stay within ${ev.ctxLimit} tokens.`,
            tone: 'warning',
            category: 'chat',
            dedupeKey: `ctx-trimmed-${ev.conversationId}`,
            action: {
              label: dict.newChat,
              onClick: () => {
                void get().createNewChat();
              },
            },
          });
          break;
        }
        case 'toolApprovalRequired': {
          useMcpStore.getState().enqueueApproval({
            conversationId: ev.conversationId,
            callId: ev.callId,
            serverId: ev.serverId,
            serverName: ev.serverName,
            toolName: ev.toolName,
            argumentsJson: ev.argumentsJson,
          });
          break;
        }
        case 'toolCallResult': {
          useMcpStore.getState().recordToolResult({
            callId: ev.callId,
            conversationId: ev.conversationId,
            serverName: ev.serverName,
            toolName: ev.toolName,
            approved: ev.approved,
            isError: ev.isError,
            output: ev.output,
          });
          break;
        }
        case 'completed': {
          clearCancelFailsafe(ev.conversationId);
          useMcpStore.getState().clearApprovalsForConversation(ev.conversationId);
          stream.finishStream(ev.conversationId);
          if (ev.cancelled && ev.message.content.trim().length > 0) {
            markInterruptedMessage(ev.message.id);
          }

          if (refreshOnStartAndComplete) {
            // Invalidates any slower 'started' refetch via monotonic fetchSeq
            void fetchConversationMessages(ev.conversationId);
          } else {
            bumpFetchSeq(ev.conversationId);
            const list = get().messagesByConv[ev.conversationId] ?? [];
            const updated =
              ev.message.content.trim().length === 0 && ev.cancelled
                ? list.filter((m) => m.id !== ev.message.id)
                : list.map((m) => (m.id === ev.message.id ? ev.message : m));
            commitMessages(ev.conversationId, updated);
          }
          void get().refreshConversations();
          maybeNotifyBackgroundCompletion(ev.conversationId, ev.cancelled);
          break;
        }
        case 'error': {
          handleStreamError(ev.conversationId, ev.error, {
            messageId: ev.messageId,
            partialContent: ev.partialContent ?? null,
            fallbackParentUserId,
          });
          void get().refreshConversations();
          break;
        }
      }
    };
  };

  /**
   * Progressive ~400ms simulated streaming for browser preview so live token streaming,
   * stop/cancel, regeneration, edit-and-resend, and background completion work identically.
   */
  const runPreviewStream = (
    convId: string,
    assistantMsgId: string,
    chunks: readonly string[],
  ): Promise<void> => {
    previewStreamAborts.get(convId)?.();

    useStreamStore.getState().startStream(convId, assistantMsgId);
    const intervalMs = Math.max(20, Math.round(380 / Math.max(1, chunks.length)));

    return new Promise<void>((resolve) => {
      let idx = 0;
      let timer: ReturnType<typeof setTimeout> | null = null;
      let finished = false;

      const finalize = (cancelled: boolean) => {
        if (finished) return;
        finished = true;
        if (timer !== null) {
          clearTimeout(timer);
          timer = null;
        }
        previewStreamAborts.delete(convId);

        const snap = useStreamStore.getState().finishStream(convId);
        const finalText = snap?.text ?? '';
        const tokenCount = estimateTokenCount(finalText);
        const tokensPerSec = snap && snap.estTokensPerSec > 0 ? snap.estTokensPerSec : 42.5;
        const updatedAt = new Date().toISOString();

        if (cancelled && finalText.trim().length > 0) {
          markInterruptedMessage(assistantMsgId);
        }

        touchMessagesLru(convId);
        set((s) => {
          const list = s.messagesByConv[convId] ?? [];
          const updatedList =
            cancelled && finalText.trim().length === 0
              ? list.filter((m) => m.id !== assistantMsgId)
              : list.map((m) =>
                  m.id === assistantMsgId
                    ? {
                        ...m,
                        content: finalText,
                        tokenCount,
                        tokensPerSec,
                        updatedAt,
                      }
                    : m,
                );
          const convs = sortConversations(
            s.conversations.map((c) =>
              c.id === convId
                ? {
                    ...c,
                    activeLeafId: updatedList[updatedList.length - 1]?.id ?? null,
                    updatedAt,
                    messageCount: updatedList.length,
                  }
                : c,
            ),
          );
          let branchMap = previewBranchStore.get(convId);
          if (!branchMap) {
            branchMap = new Map<string, Message[]>();
            previewBranchStore.set(convId, branchMap);
          }
          for (const m of updatedList) {
            if (m.siblingIds.length > 1) {
              branchMap.set(m.id, updatedList);
            }
          }
          const pruned = pruneMessagesByConv(
            { ...s.messagesByConv, [convId]: updatedList },
            s.activeConversationId,
            s.attachmentDataUrls,
          );
          return {
            conversations: convs,
            messagesByConv: pruned.messagesByConv,
            attachmentDataUrls: pruned.attachmentDataUrls,
          };
        });

        maybeNotifyBackgroundCompletion(convId, cancelled);
        resolve();
      };

      previewStreamAborts.set(convId, () => finalize(true));

      const pump = () => {
        if (finished) return;
        if (idx >= chunks.length) {
          finalize(false);
          return;
        }
        const piece = chunks[idx];
        idx += 1;
        useStreamStore.getState().appendDelta(convId, assistantMsgId, piece);
        if (idx >= chunks.length) {
          timer = setTimeout(() => finalize(false), Math.min(25, intervalMs));
        } else {
          timer = setTimeout(pump, intervalMs);
        }
      };

      timer = setTimeout(pump, Math.min(24, intervalMs));
    });
  };

  const commitPermanentDelete = async (conversationId: string) => {
    const pending = pendingSoftDeletes.get(conversationId);
    const removedAttachmentIds = new Set<string>([
      ...collectAttachmentIdsFromMessages(pending?.messages),
      ...collectAttachmentIdsFromMessages(get().messagesByConv[conversationId]),
    ]);
    if (pending) {
      clearTimeout(pending.timer);
      pendingSoftDeletes.delete(conversationId);
    }
    cancelPendingAttachmentLoads(removedAttachmentIds);
    clearCancelFailsafe(conversationId);
    previewStreamAborts.get(conversationId)?.();
    if (isTauriRuntime()) {
      await api.cancelGeneration(conversationId).catch(() => {});
      await api.deleteConversation(conversationId).catch(() => {});
    }
    useStreamStore.getState().finishStream(conversationId);
    previewBranchStore.delete(conversationId);
    fetchSeqByConv.delete(conversationId);

    set((s) => {
      const nextDrafts = { ...s.draftsByConv };
      const hadDraft = conversationId in nextDrafts;
      if (hadDraft) {
        delete nextDrafts[conversationId];
        scheduleDraftPersistence(nextDrafts);
      }
      const nextErrors = { ...s.errorByConv };
      const hadError = conversationId in nextErrors;
      if (hadError) {
        delete nextErrors[conversationId];
      }
      const nextEph = { ...s.ephemeralDocsByConv };
      const hadEph = conversationId in nextEph;
      if (hadEph) {
        delete nextEph[conversationId];
      }
      const nextAttachmentDataUrls = pruneAttachmentDataUrls(
        s.attachmentDataUrls,
        removedAttachmentIds,
      );
      const hadAttachmentPrune = nextAttachmentDataUrls !== s.attachmentDataUrls;
      if (!hadDraft && !hadError && !hadEph && !hadAttachmentPrune) return s;
      return {
        draftsByConv: hadDraft ? nextDrafts : s.draftsByConv,
        errorByConv: hadError ? nextErrors : s.errorByConv,
        ephemeralDocsByConv: hadEph ? nextEph : s.ephemeralDocsByConv,
        attachmentDataUrls: hadAttachmentPrune ? nextAttachmentDataUrls : s.attachmentDataUrls,
      };
    });
  };

  const runClientSideSearch = (trimmedQuery: string): SearchHit[] => {
    const normalizedQuery = normalizePersianInput(trimmedQuery).toLowerCase();
    const { conversations, messagesByConv } = get();
    const convMap = new Map(conversations.map((c) => [c.id, c]));
    const hits: SearchHit[] = [];

    for (const [convId, msgs] of Object.entries(messagesByConv)) {
      const conv = convMap.get(convId);
      const convTitle = conv?.title ?? '';
      for (const msg of msgs) {
        const normBody = normalizePersianInput(msg.content).toLowerCase();
        if (normBody.includes(normalizedQuery)) {
          hits.push({
            messageId: msg.id,
            conversationId: convId,
            conversationTitle: convTitle,
            role: msg.role,
            snippet: buildSnippet(msg.content, normalizedQuery),
            createdAt: msg.createdAt,
          });
        }
      }
    }

    const matchedConvIds = new Set(hits.map((h) => h.conversationId));
    for (const conv of conversations) {
      if (matchedConvIds.has(conv.id)) continue;
      if (normalizePersianInput(conv.title).toLowerCase().includes(normalizedQuery)) {
        hits.push({
          messageId: `title-${conv.id}`,
          conversationId: conv.id,
          conversationTitle: conv.title,
          role: 'user',
          snippet: conv.title,
          createdAt: conv.updatedAt,
        });
      }
    }

    hits.sort((a, b) => b.createdAt.localeCompare(a.createdAt));
    return hits.slice(0, 30);
  };

  return {
    conversations: [],
    activeConversationId: null,
    messagesByConv: {},
    draftsByConv: loadPersistedDrafts(),
    showArchived: false,
    searchQuery: '',
    searchHits: [],
    isSearching: false,
    highlightedMessageId: null,
    searchHighlightQuery: '',
    errorByConv: {},
    interruptedMessageIds: {},
    pendingImages: [],
    pendingKnowledgeCollectionId: null,
    ephemeralDocsByConv: {},
    pendingEphemeralDocs: [],
    pendingEphemeralCollectionId: null,
    attachmentDataUrls: {},
    lastError: null,

    hydrate: async () => {
      if (!isTauriRuntime()) return;
      try {
        const [conversations, activeGenIds] = await Promise.all([
          api.listConversations(true),
          api.activeGenerationIds().catch(() => [] as string[]),
        ]);
        const sorted = sortConversations(conversations);
        set({ conversations: sorted });

        const currentActiveId = get().activeConversationId;
        if (!currentActiveId) {
          const firstActive = sorted.find((c) => !c.archived);
          if (firstActive) {
            await get().selectConversation(firstActive.id);
          }
        } else {
          await get().loadConversationEphemeralDocuments(currentActiveId);
        }

        // Reconcile any backend generations that survived a WebView reload
        if (activeGenIds.length > 0) {
          const streamStore = useStreamStore.getState();
          const candidates = Array.from(new Set(activeGenIds)).filter(
            (cid) => !streamStore.isStreaming(cid),
          );
          const cachedMessages = get().messagesByConv;
          const reconciled = await Promise.all(
            candidates.map(async (cid) => {
              const existing = cachedMessages[cid];
              const msgs =
                existing && existing.length > 0 ? existing : await fetchConversationMessages(cid);
              return [cid, msgs] as const;
            }),
          );
          for (const [cid, msgs] of reconciled) {
            if (streamStore.isStreaming(cid)) continue;
            const tail = msgs && msgs.length > 0 ? msgs[msgs.length - 1] : null;
            if (tail && tail.role === 'assistant') {
              streamStore.startStream(cid, tail.id);
              if (tail.content) {
                streamStore.appendDelta(cid, tail.id, tail.content);
              }
            }
          }
        }
      } catch {
        // ignore
      }
    },

    refreshConversations: async () => {
      if (!isTauriRuntime()) return;
      const conversations = await api.listConversations(true).catch(() => null);
      if (conversations) {
        const visible = conversations.filter((c) => !pendingSoftDeletes.has(c.id));
        set({ conversations: sortConversations(visible) });
      }
    },

    createNewChat: async () => {
      const prevPending = get().pendingEphemeralDocs;
      set({
        activeConversationId: null,
        lastError: null,
        highlightedMessageId: null,
        pendingEphemeralDocs: [],
        pendingEphemeralCollectionId: null,
      });
      if (isTauriRuntime() && prevPending.length > 0) {
        for (const doc of prevPending) {
          void api.removeChatDocument(doc.id).catch(() => {});
        }
      }
      return null;
    },

    selectConversation: async (conversationId) => {
      set({ activeConversationId: conversationId, lastError: null });
      touchMessagesLru(conversationId);
      const currentState = get();
      for (const attId of collectAttachmentIdsFromMessages(
        currentState.messagesByConv[conversationId],
      )) {
        touchAttachmentLru(attId, currentState.attachmentDataUrls);
      }
      if (!isTauriRuntime()) return;
      await Promise.all([
        fetchConversationMessages(conversationId),
        get().loadConversationEphemeralDocuments(conversationId),
      ]);
    },

    setHighlightedMessage: (messageId, autoClearMs = SEARCH_HIGHLIGHT_MS) => {
      if (highlightClearTimer !== null) {
        clearTimeout(highlightClearTimer);
        highlightClearTimer = null;
      }
      set({ highlightedMessageId: messageId });
      if (messageId && autoClearMs > 0) {
        highlightClearTimer = setTimeout(() => {
          highlightClearTimer = null;
          set((s) => (s.highlightedMessageId === messageId ? { highlightedMessageId: null } : s));
        }, autoClearMs);
      }
    },

    selectSearchHit: async (hit) => {
      const currentQuery = get().searchQuery.trim();
      set({
        activeConversationId: hit.conversationId,
        lastError: null,
        searchHighlightQuery: currentQuery,
      });

      const isTitleOnlyHit = hit.messageId.startsWith('title-');
      let [msgs] = await Promise.all([
        fetchConversationMessages(hit.conversationId),
        get().loadConversationEphemeralDocuments(hit.conversationId),
      ]);
      if (!msgs) {
        msgs = get().messagesByConv[hit.conversationId] ?? [];
      }

      if (!isTitleOnlyHit) {
        // If matched message lives on an inactive sibling branch, switch directly into it
        const onActiveBranch = msgs.some((m) => m.id === hit.messageId);
        if (!onActiveBranch) {
          await get().switchBranch(hit.conversationId, hit.messageId);
        }
        get().setHighlightedMessage(hit.messageId);
      } else {
        get().setHighlightedMessage(null, 0);
      }
    },

    renameConversation: async (conversationId, title) => {
      const trimmed = title.trim();
      if (!trimmed) return;
      if (isTauriRuntime()) {
        await api.renameConversation(conversationId, trimmed);
      }
      set((s) => ({
        conversations: s.conversations.map((c) =>
          c.id === conversationId ? { ...c, title: trimmed } : c,
        ),
      }));
    },

    togglePinConversation: async (conversationId) => {
      const target = get().conversations.find((c) => c.id === conversationId);
      if (!target) return;
      const nextPinned = !target.pinned;

      set((s) => ({
        conversations: sortConversations(
          s.conversations.map((c) => (c.id === conversationId ? { ...c, pinned: nextPinned } : c)),
        ),
      }));

      if (isTauriRuntime()) {
        try {
          await api.pinConversation(conversationId, nextPinned);
        } catch (err) {
          set((s) => ({
            conversations: sortConversations(
              s.conversations.map((c) =>
                c.id === conversationId ? { ...c, pinned: target.pinned } : c,
              ),
            ),
          }));
          notifyErrorPayload(extractErrorPayload(err), { category: 'chat' });
        }
      }
    },

    toggleArchiveConversation: async (conversationId) => {
      const target = get().conversations.find((c) => c.id === conversationId);
      if (!target) return;
      const nextArchived = !target.archived;
      const ext = readExtendedSettings();
      const dict = getDict(ext.locale);

      set((s) => {
        const nextConvs = sortConversations(
          s.conversations.map((c) =>
            c.id === conversationId ? { ...c, archived: nextArchived } : c,
          ),
        );
        let nextActiveId = s.activeConversationId;
        if (nextArchived && s.activeConversationId === conversationId && !s.showArchived) {
          nextActiveId = nextConvs.find((c) => !c.archived)?.id ?? null;
        }
        return {
          conversations: nextConvs,
          activeConversationId: nextActiveId,
        };
      });

      if (isTauriRuntime()) {
        try {
          await api.archiveConversation(conversationId, nextArchived);
        } catch (err) {
          set((s) => ({
            conversations: sortConversations(
              s.conversations.map((c) =>
                c.id === conversationId ? { ...c, archived: target.archived } : c,
              ),
            ),
          }));
          notifyErrorPayload(extractErrorPayload(err), { category: 'chat' });
          return;
        }
      }

      notify({
        message: nextArchived
          ? ext.locale === 'fa'
            ? `گفت‌وگوی «${target.title}» بایگانی شد.`
            : `Archived “${target.title}”.`
          : ext.locale === 'fa'
            ? `گفت‌وگوی «${target.title}» از بایگانی بازگردانی شد.`
            : `Restored “${target.title}” from archive.`,
        tone: 'info',
        category: 'chat',
        dedupeKey: `archive-${conversationId}`,
        action: {
          label: dict.undo,
          onClick: () => {
            void get().toggleArchiveConversation(conversationId);
          },
        },
      });
    },

    setShowArchived: async (show) => {
      set({ showArchived: show });
      if (isTauriRuntime()) {
        await get().refreshConversations();
      }
    },

    updateConversationSystemPrompt: async (conversationId, systemPrompt) => {
      const target = get().conversations.find((c) => c.id === conversationId);
      if (!target) return;
      const normalized =
        systemPrompt && systemPrompt.trim().length > 0 ? systemPrompt.trim() : null;
      const ext = readExtendedSettings();

      try {
        if (isTauriRuntime()) {
          const updated = await api.updateConversationSettings(
            conversationId,
            normalized,
            target.modelProfileId,
          );
          set((s) => ({
            conversations: sortConversations(
              s.conversations.map((c) => (c.id === conversationId ? updated : c)),
            ),
          }));
        } else {
          set((s) => ({
            conversations: s.conversations.map((c) =>
              c.id === conversationId
                ? {
                    ...c,
                    systemPromptOverride: normalized,
                    updatedAt: new Date().toISOString(),
                  }
                : c,
            ),
          }));
        }

        notify({
          message: normalized
            ? ext.locale === 'fa'
              ? 'پرامپت سیستمی اختصاصی این گفت‌وگو ذخیره شد.'
              : 'Conversation system prompt saved.'
            : ext.locale === 'fa'
              ? 'پرامپت سیستمی این گفت‌وگو به پیش‌فرض بازگشت.'
              : 'Conversation system prompt reset to default.',
          tone: 'success',
          category: 'chat',
          dedupeKey: `sysprompt-${conversationId}`,
        });
      } catch (err) {
        notifyErrorPayload(extractErrorPayload(err), { category: 'chat' });
      }
    },

    setConversationKnowledgeCollection: async (conversationId, collectionId) => {
      const normalized =
        collectionId && collectionId.trim().length > 0 ? collectionId.trim() : null;
      if (!conversationId) {
        set({ pendingKnowledgeCollectionId: normalized });
        return;
      }
      try {
        if (isTauriRuntime()) {
          const updated = await api.setConversationKnowledgeCollection(conversationId, normalized);
          set((s) => ({
            conversations: sortConversations(
              s.conversations.map((c) => (c.id === conversationId ? updated : c)),
            ),
          }));
        } else {
          set((s) => ({
            conversations: s.conversations.map((c) =>
              c.id === conversationId
                ? {
                    ...c,
                    knowledgeCollectionId: normalized,
                    updatedAt: new Date().toISOString(),
                  }
                : c,
            ),
          }));
        }
      } catch (err) {
        notifyErrorPayload(extractErrorPayload(err), { category: 'chat' });
      }
    },

    softDeleteConversation: (conversationId) => {
      const state = get();
      const target = state.conversations.find((c) => c.id === conversationId);
      if (!target) return;

      clearCancelFailsafe(conversationId);
      previewStreamAborts.get(conversationId)?.();
      if (isTauriRuntime()) {
        void api.cancelGeneration(conversationId).catch(() => {});
      }
      useStreamStore.getState().finishStream(conversationId);

      const existingPending = pendingSoftDeletes.get(conversationId);
      if (existingPending) {
        clearTimeout(existingPending.timer);
      }

      const snapshotMsgs = state.messagesByConv[conversationId] ?? [];
      const snapshotDraft = state.draftsByConv[conversationId];
      const prevActiveId = state.activeConversationId;

      set((s) => {
        const nextConvs = s.conversations.filter((c) => c.id !== conversationId);
        const nextMsgs = { ...s.messagesByConv };
        delete nextMsgs[conversationId];
        const nextActive =
          s.activeConversationId === conversationId
            ? (nextConvs.find((c) => c.archived === s.showArchived)?.id ?? nextConvs[0]?.id ?? null)
            : s.activeConversationId;
        return {
          conversations: nextConvs,
          messagesByConv: nextMsgs,
          activeConversationId: nextActive,
        };
      });

      const timer = setTimeout(() => {
        void commitPermanentDelete(conversationId);
      }, UNDO_DELETE_TIMEOUT_MS);

      pendingSoftDeletes.set(conversationId, {
        conversation: target,
        messages: snapshotMsgs,
        draft: snapshotDraft,
        prevActiveId,
        timer,
      });

      const ext = readExtendedSettings();
      const dict = getDict(ext.locale);
      notify({
        title: dict.chatDeletedUndo,
        message:
          ext.locale === 'fa'
            ? `گفت‌وگوی «${target.title}» تا ۶ ثانیه دیگر به‌طور کامل حذف می‌شود.`
            : `“${target.title}” will be permanently deleted in 6s.`,
        tone: 'info',
        category: 'chat',
        durationMs: UNDO_DELETE_TIMEOUT_MS,
        force: true,
        dedupeKey: `undo-delete-${conversationId}`,
        action: {
          label: dict.undo,
          onClick: () => {
            get().undoDeleteConversation(conversationId);
          },
        },
      });
    },

    undoDeleteConversation: (conversationId) => {
      const pending = pendingSoftDeletes.get(conversationId);
      if (!pending) return;

      clearTimeout(pending.timer);
      pendingSoftDeletes.delete(conversationId);
      touchMessagesLru(conversationId);

      set((s) => {
        const nextDrafts = { ...s.draftsByConv };
        if (pending.draft !== undefined && pending.draft.length > 0) {
          nextDrafts[conversationId] = pending.draft;
          scheduleDraftPersistence(nextDrafts);
        }
        const pruned = pruneMessagesByConv(
          { ...s.messagesByConv, [conversationId]: pending.messages },
          pending.prevActiveId === conversationId ? conversationId : s.activeConversationId,
          s.attachmentDataUrls,
        );
        return {
          conversations: sortConversations([
            pending.conversation,
            ...s.conversations.filter((c) => c.id !== conversationId),
          ]),
          messagesByConv: pruned.messagesByConv,
          attachmentDataUrls: pruned.attachmentDataUrls,
          draftsByConv: nextDrafts,
          activeConversationId:
            pending.prevActiveId === conversationId ? conversationId : s.activeConversationId,
        };
      });

      const ext = readExtendedSettings();
      notify({
        message:
          ext.locale === 'fa'
            ? `گفت‌وگوی «${pending.conversation.title}» بازگردانی شد.`
            : `Restored “${pending.conversation.title}”.`,
        tone: 'success',
        category: 'chat',
        dedupeKey: `undo-delete-${conversationId}`,
      });
    },

    deleteConversation: async (conversationId, options) => {
      const ext = readExtendedSettings();
      const shouldSoftDelete =
        options?.immediate === false ||
        (options?.immediate === undefined && ext.confirmBeforeDelete === false);

      if (shouldSoftDelete) {
        get().softDeleteConversation(conversationId);
        return;
      }

      set((s) => {
        const removedAttachmentIds = collectAttachmentIdsFromMessages(
          s.messagesByConv[conversationId],
        );
        const nextConvs = s.conversations.filter((c) => c.id !== conversationId);
        const nextMsgs = { ...s.messagesByConv };
        delete nextMsgs[conversationId];
        return {
          conversations: nextConvs,
          messagesByConv: nextMsgs,
          attachmentDataUrls: pruneAttachmentDataUrls(s.attachmentDataUrls, removedAttachmentIds),
          activeConversationId:
            s.activeConversationId === conversationId
              ? (nextConvs.find((c) => c.archived === s.showArchived)?.id ??
                nextConvs[0]?.id ??
                null)
              : s.activeConversationId,
        };
      });

      await commitPermanentDelete(conversationId);
    },

    deleteMessage: async (messageId) => {
      let ownerConvId: string | null = null;
      let removedAttachmentIds: string[] = [];
      for (const [cid, list] of Object.entries(get().messagesByConv)) {
        const target = list.find((m) => m.id === messageId);
        if (target) {
          ownerConvId = cid;
          removedAttachmentIds = collectAttachmentIdsFromMessages([target]);
          break;
        }
      }

      const ext = readExtendedSettings();
      try {
        if (isTauriRuntime()) {
          await api.deleteMessage(messageId);
          if (removedAttachmentIds.length > 0) {
            set((s) => ({
              attachmentDataUrls: pruneAttachmentDataUrls(
                s.attachmentDataUrls,
                removedAttachmentIds,
              ),
            }));
          }
          if (ownerConvId) {
            await fetchConversationMessages(ownerConvId);
          }
          await get().refreshConversations();
        } else if (ownerConvId) {
          set((s) => {
            const filtered = (s.messagesByConv[ownerConvId!] ?? []).filter(
              (m) => m.id !== messageId,
            );
            const starredCount = filtered.filter((m) => m.starred).length;
            return {
              messagesByConv: {
                ...s.messagesByConv,
                [ownerConvId!]: filtered,
              },
              attachmentDataUrls: pruneAttachmentDataUrls(
                s.attachmentDataUrls,
                removedAttachmentIds,
              ),
              conversations: s.conversations.map((c) =>
                c.id === ownerConvId
                  ? {
                      ...c,
                      messageCount: filtered.length,
                      starredCount,
                      activeLeafId: filtered[filtered.length - 1]?.id ?? null,
                    }
                  : c,
              ),
            };
          });
        }

        notify({
          message: ext.locale === 'fa' ? 'پیام حذف شد.' : 'Message deleted.',
          tone: 'info',
          category: 'chat',
          dedupeKey: 'msg-deleted',
        });
      } catch (err) {
        notifyErrorPayload(extractErrorPayload(err), { category: 'chat' });
      }
    },

    clearConversation: async (conversationId) => {
      await get().cancelGeneration(conversationId);
      clearConvErrorState(conversationId);
      const ext = readExtendedSettings();
      try {
        if (isTauriRuntime()) {
          await api.clearConversationMessages(conversationId);
        }
        previewBranchStore.delete(conversationId);
        bumpFetchSeq(conversationId);
        set((s) => {
          const removedAttachmentIds = collectAttachmentIdsFromMessages(
            s.messagesByConv[conversationId],
          );
          const nextEph = { ...s.ephemeralDocsByConv };
          delete nextEph[conversationId];
          return {
            messagesByConv: {
              ...s.messagesByConv,
              [conversationId]: [],
            },
            attachmentDataUrls: pruneAttachmentDataUrls(s.attachmentDataUrls, removedAttachmentIds),
            ephemeralDocsByConv: nextEph,
            conversations: s.conversations.map((c) =>
              c.id === conversationId
                ? {
                    ...c,
                    messageCount: 0,
                    starredCount: 0,
                    activeLeafId: null,
                    updatedAt: new Date().toISOString(),
                  }
                : c,
            ),
          };
        });
        if (isTauriRuntime()) {
          await get().refreshConversations();
        }
        notify({
          message:
            ext.locale === 'fa'
              ? 'تمام پیام‌های این گفت‌وگو پاک شد.'
              : 'Conversation messages cleared.',
          tone: 'info',
          category: 'chat',
          dedupeKey: `clear-${conversationId}`,
        });
      } catch (err) {
        notifyErrorPayload(extractErrorPayload(err), { category: 'chat' });
      }
    },

    exportConversationMarkdown: async (conversationId) => {
      const conv = get().conversations.find((c) => c.id === conversationId);
      if (!conv) return null;

      const ext = readExtendedSettings();
      const dict = getDict(ext.locale);
      const filename = sanitizeMarkdownFilename(conv.title);

      try {
        if (isTauriRuntime()) {
          const outputPath = await pickMarkdownSavePath(filename);
          if (!outputPath) return null;
          const savedPath = await api.exportConversationMarkdown(conversationId, outputPath);
          notify({
            title: dict.exportMarkdown,
            message:
              ext.locale === 'fa'
                ? `گفت‌وگو در مسیر ${savedPath} ذخیره شد.`
                : `Saved conversation to ${savedPath}.`,
            tone: 'success',
            category: 'chat',
            dedupeKey: `export-md-${conversationId}`,
          });
          return savedPath;
        }

        const msgs = get().messagesByConv[conversationId] ?? [];
        const markdown = formatConversationAsMarkdown(conv, msgs, ext.locale);
        triggerBrowserMarkdownDownload(filename, markdown);
        notify({
          title: dict.exportMarkdown,
          message:
            ext.locale === 'fa' ? `فایل «${filename}» دانلود شد.` : `Downloaded “${filename}”.`,
          tone: 'success',
          category: 'chat',
          dedupeKey: `export-md-${conversationId}`,
        });
        return filename;
      } catch (err) {
        notifyErrorPayload(extractErrorPayload(err), { category: 'chat' });
        return null;
      }
    },

    setDraft: (conversationId, text) => {
      const key = conversationId || NEW_CHAT_DRAFT_KEY;
      set((s) => {
        const prev = s.draftsByConv[key] ?? '';
        if (prev === text) return s;
        const next = { ...s.draftsByConv };
        if (text.length === 0) {
          delete next[key];
        } else {
          next[key] = text;
        }
        scheduleDraftPersistence(next);
        return { draftsByConv: next };
      });
    },

    getDraft: (conversationId) => {
      const key = conversationId || NEW_CHAT_DRAFT_KEY;
      return get().draftsByConv[key] ?? '';
    },

    clearDraft: (conversationId) => {
      get().setDraft(conversationId, '');
    },

    enqueuePendingImage: (image) => {
      const current = get().pendingImages;
      if (current.length >= MAX_PENDING_IMAGES) {
        return false;
      }
      const nextItem: PendingImageAttachment = {
        ...image,
        id: `pimg-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      };
      set({ pendingImages: [...current, nextItem] });
      return true;
    },

    removePendingImage: (id) => {
      set((s) => ({
        pendingImages: s.pendingImages.filter((item) => item.id !== id),
      }));
    },

    clearPendingImages: () => {
      set({ pendingImages: [] });
    },

    addEphemeralDocument: (conversationId, doc) => {
      if (!conversationId) {
        set((s) => ({
          pendingEphemeralCollectionId: doc.collectionId,
          pendingEphemeralDocs: [...s.pendingEphemeralDocs.filter((d) => d.id !== doc.id), doc],
        }));
        return;
      }
      set((s) => {
        const existing = s.ephemeralDocsByConv[conversationId] ?? [];
        return {
          ephemeralDocsByConv: {
            ...s.ephemeralDocsByConv,
            [conversationId]: [...existing.filter((d) => d.id !== doc.id), doc],
          },
        };
      });
    },

    removeEphemeralDocument: async (conversationId, documentId) => {
      if (isTauriRuntime()) {
        try {
          await api.removeChatDocument(documentId);
        } catch (err) {
          notifyErrorPayload(extractErrorPayload(err), { category: 'chat' });
          return;
        }
      }
      if (!conversationId) {
        set((s) => {
          const next = s.pendingEphemeralDocs.filter((d) => d.id !== documentId);
          return {
            pendingEphemeralDocs: next,
            pendingEphemeralCollectionId: next.length === 0 ? null : s.pendingEphemeralCollectionId,
          };
        });
        return;
      }
      set((s) => {
        const next = (s.ephemeralDocsByConv[conversationId] ?? []).filter(
          (d) => d.id !== documentId,
        );
        const nextMap = { ...s.ephemeralDocsByConv };
        if (next.length === 0) {
          delete nextMap[conversationId];
        } else {
          nextMap[conversationId] = next;
        }
        return { ephemeralDocsByConv: nextMap };
      });
    },

    loadConversationEphemeralDocuments: async (conversationId) => {
      if (!isTauriRuntime()) return;
      try {
        const docs = await api.listConversationEphemeralDocuments(conversationId);
        const mapped: EphemeralChatDocument[] = docs.map((d) => ({
          id: d.id,
          collectionId: d.collectionId,
          fileName: d.fileName,
          fileKind: d.fileKind,
          sizeBytes: d.sizeBytes,
          charCount: d.charCount,
          sectionCount: d.sectionCount,
        }));
        set((s) => {
          const nextMap = { ...s.ephemeralDocsByConv };
          if (mapped.length === 0) {
            delete nextMap[conversationId];
          } else {
            nextMap[conversationId] = mapped;
          }
          return { ephemeralDocsByConv: nextMap };
        });
      } catch {
        // Non-fatal
      }
    },

    ensureAttachmentDataUrl: (attachmentId) => {
      const currentState = get();
      const cached = currentState.attachmentDataUrls[attachmentId];
      if (cached) {
        touchAttachmentLru(attachmentId, currentState.attachmentDataUrls);
        return Promise.resolve(cached);
      }
      if (!isTauriRuntime()) return Promise.resolve(null);

      const existingPromise = inFlightAttachmentLoads.get(attachmentId);
      if (existingPromise) {
        return existingPromise;
      }

      const version = attachmentLoadVersions.get(attachmentId) ?? 0;

      let resolveLoad!: (value: string | null) => void;
      const loadPromise = new Promise<string | null>((resolve) => {
        resolveLoad = resolve;
      });
      inFlightAttachmentLoads.set(attachmentId, loadPromise);

      const cleanupInFlight = () => {
        if (inFlightAttachmentLoads.get(attachmentId) === loadPromise) {
          inFlightAttachmentLoads.delete(attachmentId);
        }
      };

      const task: QueuedAttachmentLoad = {
        attachmentId,
        version,
        cancel: () => {
          cleanupInFlight();
          resolveLoad(null);
        },
        start: () => {
          activeAttachmentLoadCount += 1;
          void api
            .readMessageAttachmentDataUrl(attachmentId)
            .then((dataUrl) => {
              if ((attachmentLoadVersions.get(attachmentId) ?? 0) !== version) {
                cleanupInFlight();
                resolveLoad(null);
                return;
              }
              cleanupInFlight();
              set((s) => {
                const activePinned = collectActiveConversationAttachmentIds(s);
                return {
                  attachmentDataUrls: upsertAttachmentDataUrlWithLru(
                    s.attachmentDataUrls,
                    attachmentId,
                    dataUrl,
                    activePinned,
                    pinnedLightboxAttachmentIds,
                  ),
                };
              });
              resolveLoad(dataUrl);
            })
            .catch(() => {
              cleanupInFlight();
              resolveLoad(null);
            })
            .finally(() => {
              activeAttachmentLoadCount = Math.max(0, activeAttachmentLoadCount - 1);
              drainAttachmentLoadQueue();
            });
        },
      };

      pendingAttachmentLoadQueue.push(task);
      drainAttachmentLoadQueue();
      return loadPromise;
    },

    sendMessage: async (rawContent, rawImages) => {
      const content = rawContent.trim();
      const images = rawImages && rawImages.length > 0 ? rawImages : [];
      if (!content && images.length === 0) return;
      set({ lastError: null });

      const activeBeforeSend = get().activeConversationId;
      if (activeBeforeSend) {
        clearConvErrorState(activeBeforeSend);
      }
      get().clearDraft(activeBeforeSend);

      if (!isTauriRuntime()) {
        const now = new Date().toISOString();
        let convId = get().activeConversationId;
        if (!convId) {
          convId = nextPreviewId('preview');
          const pendingColId = get().pendingKnowledgeCollectionId;
          const convTitle = content
            ? content.slice(0, 42)
            : images[0]?.fileName
              ? `تحلیل تصویر · ${images[0].fileName}`
              : 'تحلیل تصویر';
          const conv: Conversation = {
            id: convId,
            title: convTitle,
            modelProfileId: null,
            systemPromptOverride: null,
            activeLeafId: null,
            knowledgeCollectionId: pendingColId,
            pinned: false,
            archived: false,
            createdAt: now,
            updatedAt: now,
            messageCount: 0,
            starredCount: 0,
          };
          set((s) => {
            const pruned = pruneMessagesByConv(
              { ...s.messagesByConv, [convId!]: [] },
              convId,
              s.attachmentDataUrls,
            );
            return {
              conversations: sortConversations([conv, ...s.conversations]),
              activeConversationId: convId,
              pendingKnowledgeCollectionId: null,
              ephemeralDocsByConv:
                s.pendingEphemeralDocs.length > 0
                  ? {
                      ...s.ephemeralDocsByConv,
                      [convId!]: s.pendingEphemeralDocs,
                    }
                  : s.ephemeralDocsByConv,
              pendingEphemeralDocs: [],
              pendingEphemeralCollectionId: null,
              messagesByConv: pruned.messagesByConv,
              attachmentDataUrls: pruned.attachmentDataUrls,
            };
          });
        }

        const existingMsgs = get().messagesByConv[convId] ?? [];
        const parentId = existingMsgs[existingMsgs.length - 1]?.id ?? null;
        const userMsgId = nextPreviewId('u');
        const previewAttachments: MessageAttachment[] = images.map((img, idx) => ({
          id: `${userMsgId}-att-${idx}`,
          messageId: userMsgId,
          kind: 'image',
          mimeType: img.mimeType,
          fileName: img.fileName,
          sizeBytes: img.sizeBytes,
          width: img.width ?? null,
          height: img.height ?? null,
          dataUrl: img.dataUrl,
          createdAt: now,
        }));

        const userMsg: Message = {
          id: userMsgId,
          conversationId: convId,
          parentId,
          role: 'user',
          content,
          modelId: null,
          starred: false,
          edited: false,
          tokenCount: estimateTokenCount(content) + images.length * 512,
          tokensPerSec: 0,
          createdAt: now,
          updatedAt: now,
          siblingIds: [],
          siblingIndex: 0,
          attachments: previewAttachments,
        };
        userMsg.siblingIds = [userMsg.id];

        const activeConvForPreview = get().conversations.find((c) => c.id === convId);
        let previewCitations: Message['citations'];
        if (activeConvForPreview?.knowledgeCollectionId) {
          const { previewBuildCitations } = await import('@/stores/knowledgeStore');
          const built = previewBuildCitations(activeConvForPreview.knowledgeCollectionId, content);
          if (built.length > 0) {
            previewCitations = built;
          }
        }
        const previewEphDocs = get().ephemeralDocsByConv[convId] ?? [];
        if (previewEphDocs.length > 0) {
          const ephCites = previewEphDocs.map((doc) => ({
            documentId: doc.id,
            fileName: doc.fileName,
            relativePath: doc.fileName,
            heading: doc.fileKind === 'pdf' ? 'Page 1' : 'Section 1',
            excerpt:
              content.trim().slice(0, 140) ||
              `${doc.fileName} (${doc.sectionCount} sections indexed via FTS5 BM25)`,
            mode: 'bm25',
          }));
          previewCitations = [...(previewCitations ?? []), ...ephCites];
        }
        const assistantState = useAssistantStore.getState();
        if (assistantState.webSearchEnabled) {
          const webCites = [
            {
              documentId: 'web-1',
              fileName: 'llama.cpp',
              relativePath: 'https://github.com/ggml-org/llama.cpp',
              heading: 'Local GGUF & Multimodal Inference Reference',
              excerpt:
                'Fast local LLM inference with GGUF quantization, mmproj vision, and OpenAI-compatible HTTP server.',
              mode: 'web',
            },
          ];
          previewCitations = [...(previewCitations ?? []), ...webCites];
        }

        const assistantMsg = createPreviewAssistantPlaceholder({
          conversationId: convId,
          parentId: userMsg.id,
          now,
          citations: previewCitations,
        });

        commitMessages(convId, [...existingMsgs, userMsg, assistantMsg]);

        const lowerPrompt = content.toLowerCase();
        const wantsThinking =
          lowerPrompt.includes('استدلال') ||
          lowerPrompt.includes('تفکر') ||
          lowerPrompt.includes('think') ||
          lowerPrompt.includes('reason');
        const wantsMermaid =
          lowerPrompt.includes('mermaid') ||
          lowerPrompt.includes('نمودار') ||
          lowerPrompt.includes('فلوچارت');
        const wantsHtml =
          lowerPrompt.includes('html') ||
          lowerPrompt.includes('آرتیفکت') ||
          lowerPrompt.includes('صفحه وب');

        const previewChunks =
          images.length > 0
            ? [
                `تصویر پیوست‌شده (${images.map((i) => i.fileName).join('، ')}) دریافت شد. `,
                'در نسخه دسکتاپ فای بای، این تصویر به‌صورت مستقیم به مدل بینایی محلی (`mmproj` روی `llama-server`) یا سرویس‌دهنده راه دور ارسال می‌شود.',
              ]
            : wantsThinking
              ? [
                  '<think>',
                  'ابتدا ساختار مسئله را بررسی می‌کنم: کاربر درباره نحوه مدیریت VRAM برای مدل‌های ترکیبی مانند Qwen3.8-27B پرسیده است.\n',
                  '۱. مقدار حافظه مورد نیاز برای وزن‌ها، کش KV و کش حالت بازگشتی (rs cache) را برآورد می‌کنم.\n',
                  '۲. با فعال‌سازی --fit on و حاشیه امن ۱۵۳۶ مگابایت، لایه‌ها به شکل خودکار روی GPU و RAM تقسیم می‌شوند.\n',
                  '</think>\n\n',
                  'مدل‌های بزرگ ۲۷ میلیارد پارامتری به‌طور خودکار با قابلیت **Auto-Fit VRAM** و محافظت از کش `rs cache` بارگذاری می‌شوند تا بدون خطای کمبود حافظه اجرا شوند.',
                ]
              : wantsMermaid
                ? [
                    'نمودار معماری آفلاین فای بای آماده است. روی دکمه **پیش‌نمایش زنده** کلیک کنید:\n\n',
                    '```mermaid\nflowchart LR\n  U[کاربر فارسی] --> K[جستجوی FTS5 BM25]\n  K --> L[مدل محلی GGUF]\n  L --> A(پنل پیش‌نمایش زنده)\n  L --> M{ابزارهای MCP}\n```\n',
                  ]
                : wantsHtml
                  ? [
                      'یک کارت تعاملی HTML آماده شده است. با کلیک بر **پیش‌نمایش زنده** می‌توانید آن را ایزوله اجرا کنید:\n\n',
                      '```html\n<div style="padding:20px;border-radius:14px;border:1px solid #e2bc7266;text-align:center">\n  <h1 style="margin:0 0 8px">کارت تعاملی فای بای</h1>\n  <p style="opacity:.85">اجرا در محیط ایزوله آفلاین بدون دسترسی به شبکه</p>\n  <button onclick="this.textContent=\'تأیید شد ✓\'" style="padding:8px 18px;border-radius:8px;border:0;background:#882b36;color:#fff;cursor:pointer">آزمایش دکمه</button>\n</div>\n```\n',
                    ]
                  : previewCitations && previewCitations.length > 0
                    ? [
                        `بر اساس منابع متصل‌شده (${[...new Set(previewCitations.map((c) => `\`${c.fileName}\``))].join('، ')})، `,
                        `بخش مرتبط **${previewCitations[0].heading}** بازیابی و مستندسازی شد.\n\n`,
                        `> ${previewCitations[0].excerpt}`,
                      ]
                    : PREVIEW_REPLY_CHUNKS;

        await runPreviewStream(convId, assistantMsg.id, previewChunks);
        return;
      }

      const streamCtx = captureStreamDispatchContext();

      let convId = get().activeConversationId;
      if (!convId) {
        const pendingColId =
          get().pendingKnowledgeCollectionId ??
          streamCtx.activeAssistant?.knowledgeCollectionId ??
          null;
        let created = await api.createConversation({
          modelProfileId: streamCtx.modelProfileId,
        });
        if (pendingColId) {
          try {
            created = await api.setConversationKnowledgeCollection(created.id, pendingColId);
          } catch {
            // Non-fatal if collection was removed before first message
          }
        }
        const pendingEphColId = get().pendingEphemeralCollectionId;
        const pendingEphDocs = get().pendingEphemeralDocs;
        if (pendingEphColId) {
          try {
            await api.bindEphemeralKnowledgeCollection(pendingEphColId, created.id);
          } catch {
            // Non-fatal if ephemeral collection was removed
          }
        }
        convId = created.id;
        set((s) => {
          const pruned = pruneMessagesByConv(
            { ...s.messagesByConv, [created.id]: [] },
            created.id,
            s.attachmentDataUrls,
          );
          return {
            conversations: sortConversations([created, ...s.conversations]),
            activeConversationId: created.id,
            pendingKnowledgeCollectionId: null,
            ephemeralDocsByConv:
              pendingEphDocs.length > 0
                ? {
                    ...s.ephemeralDocsByConv,
                    [created.id]: pendingEphDocs,
                  }
                : s.ephemeralDocsByConv,
            pendingEphemeralDocs: [],
            pendingEphemeralCollectionId: null,
            messagesByConv: pruned.messagesByConv,
            attachmentDataUrls: pruned.attachmentDataUrls,
          };
        });
      }

      const imageInputs: ImageAttachmentInput[] = images.map((img) => ({
        fileName: img.fileName,
        mimeType: img.mimeType,
        base64Data: img.dataUrl,
        width: img.width ?? null,
        height: img.height ?? null,
      }));

      try {
        await api.sendMessageStream(
          buildStreamDispatchOptions(
            {
              conversationId: convId,
              content,
              images: imageInputs.length > 0 ? imageInputs : undefined,
            },
            streamCtx,
          ),
          createTauriStreamHandler(false),
        );
      } catch (err) {
        handleStreamError(convId, extractErrorPayload(err), {
          retryContent: content,
          retryImages: images,
        });
      }
    },

    regenerateReply: async (parentUserMessageId) => {
      const convId = get().activeConversationId;
      if (!convId) return;
      clearConvErrorState(convId);

      if (!isTauriRuntime()) {
        const list = get().messagesByConv[convId] ?? [];
        const parentIdx = list.findIndex((m) => m.id === parentUserMessageId);
        if (parentIdx < 0) return;

        const existingChild = list[parentIdx + 1];
        const prevSiblings =
          existingChild && existingChild.parentId === parentUserMessageId
            ? existingChild.siblingIds.length > 0
              ? existingChild.siblingIds
              : [existingChild.id]
            : [];

        const newAssistantId = nextPreviewId('a');
        const siblingIds = [...prevSiblings, newAssistantId];
        const now = new Date().toISOString();

        if (existingChild) {
          savePreviewBranchSnapshot(convId, list, existingChild.id, siblingIds);
        }

        const assistantMsg = createPreviewAssistantPlaceholder({
          id: newAssistantId,
          conversationId: convId,
          parentId: parentUserMessageId,
          now,
          siblingIds,
          siblingIndex: siblingIds.length - 1,
        });

        const prefix = list.slice(0, parentIdx + 1);
        commitMessages(convId, [...prefix, assistantMsg]);

        await runPreviewStream(convId, newAssistantId, PREVIEW_ALT_CHUNKS);
        return;
      }

      const request = buildStreamDispatchOptions({
        conversationId: convId,
        content: '',
        parentId: parentUserMessageId,
        regenerate: true,
      });

      try {
        await api.sendMessageStream(request, createTauriStreamHandler(true, parentUserMessageId));
      } catch (err) {
        handleStreamError(convId, extractErrorPayload(err), {
          fallbackParentUserId: parentUserMessageId,
        });
      }
    },

    editAndResendUserMessage: async (messageId, newContent) => {
      const trimmed = newContent.trim();
      if (!trimmed) return;

      let ownerConvId: string | null = null;
      let targetMsg: Message | null = null;
      let targetIdx = -1;

      for (const [cid, list] of Object.entries(get().messagesByConv)) {
        const idx = list.findIndex((m) => m.id === messageId);
        if (idx >= 0) {
          ownerConvId = cid;
          targetMsg = list[idx];
          targetIdx = idx;
          break;
        }
      }

      if (!ownerConvId || !targetMsg || targetMsg.role !== 'user') return;
      set({ lastError: null });
      clearConvErrorState(ownerConvId);

      await get().cancelGeneration(ownerConvId);

      if (!isTauriRuntime()) {
        const list = get().messagesByConv[ownerConvId] ?? [];
        const prevSiblings =
          targetMsg.siblingIds.length > 0 ? targetMsg.siblingIds : [targetMsg.id];
        const newUserId = nextPreviewId('u');
        const siblingIds = [...prevSiblings, newUserId];
        const now = new Date().toISOString();

        savePreviewBranchSnapshot(ownerConvId, list, targetMsg.id, siblingIds);

        const newUserMsg: Message = {
          id: newUserId,
          conversationId: ownerConvId,
          parentId: targetMsg.parentId,
          role: 'user',
          content: trimmed,
          modelId: null,
          starred: false,
          edited: true,
          tokenCount: estimateTokenCount(trimmed),
          tokensPerSec: 0,
          createdAt: now,
          updatedAt: now,
          siblingIds,
          siblingIndex: siblingIds.length - 1,
        };

        const newAssistantMsg = createPreviewAssistantPlaceholder({
          conversationId: ownerConvId,
          parentId: newUserId,
          now,
        });

        const prefix = list.slice(0, targetIdx);
        commitMessages(ownerConvId, [...prefix, newUserMsg, newAssistantMsg]);

        await runPreviewStream(ownerConvId, newAssistantMsg.id, PREVIEW_ALT_CHUNKS);
        return;
      }

      const request = buildStreamDispatchOptions({
        conversationId: ownerConvId,
        content: trimmed,
        parentId: targetMsg.parentId,
        branchFromRoot: targetMsg.parentId === null,
        regenerate: false,
      });

      try {
        await api.sendMessageStream(request, createTauriStreamHandler(true));
      } catch (err) {
        handleStreamError(ownerConvId, extractErrorPayload(err));
      }
    },

    retryFailedTurn: async (conversationId) => {
      const errState = get().errorByConv[conversationId];
      if (!errState) return;
      clearConvErrorState(conversationId);

      if (get().activeConversationId !== conversationId) {
        await get().selectConversation(conversationId);
      }

      if (errState.parentUserMessageId) {
        await get().regenerateReply(errState.parentUserMessageId);
        return;
      }
      if (errState.retryContent || (errState.retryImages && errState.retryImages.length > 0)) {
        await get().sendMessage(errState.retryContent ?? '', errState.retryImages);
      }
    },

    cancelGeneration: async (conversationId) => {
      const target = conversationId ?? get().activeConversationId;
      if (!target) return;
      useMcpStore.getState().clearApprovalsForConversation(target);

      const abortPreview = previewStreamAborts.get(target);
      if (abortPreview) {
        abortPreview();
        return;
      }

      const unlockStaleStream = async () => {
        clearCancelFailsafe(target);
        const snap = useStreamStore.getState().finishStream(target);
        if (snap && snap.text.trim().length > 0) {
          const list = get().messagesByConv[target] ?? [];
          if (list.some((m) => m.id === snap.messageId)) {
            commitMessages(
              target,
              list.map((m) => (m.id === snap.messageId ? { ...m, content: snap.text } : m)),
            );
            markInterruptedMessage(snap.messageId);
          }
        }
        if (isTauriRuntime()) {
          await fetchConversationMessages(target);
        }
      };

      if (!isTauriRuntime()) {
        await unlockStaleStream();
        return;
      }

      const cancelledOnBackend = await api.cancelGeneration(target).catch(() => false);
      if (!cancelledOnBackend) {
        // Backend already exited or dropped channel: immediately unlock UI
        await unlockStaleStream();
        return;
      }

      // Failsafe unlock if backend channel dropped before emitting Completed
      clearCancelFailsafe(target);
      const timer = setTimeout(() => {
        cancelFailsafeTimers.delete(target);
        if (useStreamStore.getState().isStreaming(target)) {
          void unlockStaleStream();
        }
      }, 2500);
      cancelFailsafeTimers.set(target, timer);
    },

    switchBranch: async (conversationId, targetMessageId) => {
      if (!isTauriRuntime()) {
        const branchMap = previewBranchStore.get(conversationId);
        const saved = branchMap?.get(targetMessageId);
        if (saved) {
          commitMessages(conversationId, saved);
        }
        return;
      }
      const seq = bumpFetchSeq(conversationId);
      const messages = await api.switchMessageBranch(conversationId, targetMessageId);
      if (fetchSeqByConv.get(conversationId) === seq) {
        commitMessages(conversationId, messages);
      }
    },

    toggleStar: async (messageId, starred) => {
      if (isTauriRuntime()) {
        await api.toggleStarMessage(messageId, starred);
      }
      set((s) => {
        const next: Record<string, Message[]> = {};
        let touchedConvId: string | null = null;
        for (const [cid, list] of Object.entries(s.messagesByConv)) {
          const updated = list.map((m) => {
            if (m.id === messageId) {
              touchedConvId = cid;
              return { ...m, starred };
            }
            return m;
          });
          next[cid] = updated;
        }
        const nextConvs =
          touchedConvId && !isTauriRuntime()
            ? s.conversations.map((c) =>
                c.id === touchedConvId
                  ? {
                      ...c,
                      starredCount: (next[touchedConvId] ?? []).filter((m) => m.starred).length,
                    }
                  : c,
              )
            : s.conversations;
        return { messagesByConv: next, conversations: nextConvs };
      });
      void get().refreshConversations();
    },

    editMessage: async (messageId, content) => {
      let updated: Message | null = null;
      if (isTauriRuntime()) {
        updated = await api.editMessageContent(messageId, content);
      }
      set((s) => {
        const next: Record<string, Message[]> = {};
        for (const [cid, list] of Object.entries(s.messagesByConv)) {
          next[cid] = list.map((m) =>
            m.id === messageId ? (updated ?? { ...m, content, edited: true }) : m,
          );
        }
        return { messagesByConv: next };
      });
      const ext = readExtendedSettings();
      notify({
        message: ext.locale === 'fa' ? 'متن پیام ویرایش و ذخیره شد.' : 'Message edited and saved.',
        tone: 'success',
        category: 'chat',
        dedupeKey: 'msg-edited',
      });
    },

    setSearchQuery: (query) => {
      set({ searchQuery: query });
      searchSeq += 1;
      const mySeq = searchSeq;

      if (searchDebounceTimer !== null) {
        clearTimeout(searchDebounceTimer);
        searchDebounceTimer = null;
      }
      if (pendingSearchResolve !== null) {
        const prevResolve = pendingSearchResolve;
        pendingSearchResolve = null;
        prevResolve();
      }

      const trimmed = query.trim();
      if (!trimmed) {
        set({ searchHits: [], isSearching: false });
        return Promise.resolve();
      }

      set({ isSearching: true });

      return new Promise<void>((resolve) => {
        pendingSearchResolve = resolve;
        searchDebounceTimer = setTimeout(() => {
          searchDebounceTimer = null;
          if (pendingSearchResolve === resolve) {
            pendingSearchResolve = null;
          }
          if (mySeq !== searchSeq) {
            resolve();
            return;
          }

          if (!isTauriRuntime()) {
            const hits = runClientSideSearch(trimmed);
            if (mySeq === searchSeq) {
              set({ searchHits: hits, isSearching: false });
            }
            resolve();
            return;
          }

          void api
            .searchMessages(trimmed, 30)
            .then((hits) => {
              if (mySeq === searchSeq) {
                set({ searchHits: hits, isSearching: false });
              }
            })
            .catch(() => {
              if (mySeq === searchSeq) {
                set({ isSearching: false });
              }
            })
            .finally(() => {
              resolve();
            });
        }, SEARCH_DEBOUNCE_MS);
      });
    },

    clearConversationError: (conversationId) => {
      clearConvErrorState(conversationId);
    },

    clearError: () => set({ lastError: null }),
  };
});
