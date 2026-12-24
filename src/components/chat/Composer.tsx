import {
  type ChangeEvent,
  type ClipboardEvent,
  type DragEvent,
  type KeyboardEvent,
  useCallback,
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';

import {
  CheckIcon,
  CloseIcon,
  ComposerSendIcon,
  GlobeIcon,
  KnowledgeBookIcon,
  McpPlugIcon,
  MicIcon,
  PackUiIcon,
  PlusIcon,
  SearchIcon,
  SparkPersonaIcon,
  StopIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { McpApprovalBanner } from '@/components/mcp/McpToolsModal';
import { getDict } from '@/lib/i18n';
import { formatDigits } from '@/lib/persian';
import {
  addCustomPrompt,
  deleteCustomPrompt,
  getAllPrompts,
  type PromptTemplate,
  searchPrompts,
} from '@/lib/prompts';
import { isImeComposing } from '@/lib/shortcuts';
import { api, extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import type { EphemeralChatDocument, MessageAttachment } from '@/lib/types';
import { useAssistantStore } from '@/stores/assistantStore';
import {
  MAX_PENDING_IMAGES,
  NEW_CHAT_DRAFT_KEY,
  type PendingImageAttachment,
  useChatStore,
} from '@/stores/chatStore';
import { useKnowledgeStore } from '@/stores/knowledgeStore';
import { useMcpStore } from '@/stores/mcpStore';
import { useModelStore } from '@/stores/modelStore';
import { notify } from '@/stores/notificationStore';
import {
  getDefaultSystemPrompt,
  isStockSystemPrompt,
  useSettingsStore,
} from '@/stores/settingsStore';
import {
  estimateTokenCount,
  estimateVisionImageTokens,
  selectIsConversationStreaming,
  useStreamStore,
} from '@/stores/streamStore';
import { useSttStore } from '@/stores/sttStore';

const MAX_ATTACHMENT_BYTES = 512 * 1024;
const MAX_DOCUMENT_ATTACHMENT_BYTES = 15 * 1024 * 1024;
const MAX_IMAGE_ATTACHMENT_BYTES = 12 * 1024 * 1024;
export const MAX_IMAGE_DIMENSION = 1280;
const OPAQUE_PNG_REENCODE_BYTES = 1024 * 1024;
const MAX_ATTACHMENTS = 6;
const LARGE_PASTE_BYTES = 8 * 1024;
const LARGE_PASTE_LINES = 150;

const ALLOWED_DOCUMENT_EXTENSIONS = new Set(['pdf', 'docx']);
const ALLOWED_DOCUMENT_MIME_TYPES = new Set([
  'application/pdf',
  'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
]);

const ALLOWED_IMAGE_MIME_TYPES = new Set([
  'image/png',
  'image/jpeg',
  'image/jpg',
  'image/webp',
  'image/gif',
]);
const ALLOWED_IMAGE_EXTENSIONS = new Set(['png', 'jpg', 'jpeg', 'webp', 'gif']);

const ALLOWED_EXTENSIONS = new Set([
  'txt',
  'md',
  'markdown',
  'json',
  'jsonl',
  'csv',
  'tsv',
  'yaml',
  'yml',
  'toml',
  'xml',
  'html',
  'htm',
  'css',
  'scss',
  'less',
  'js',
  'jsx',
  'mjs',
  'cjs',
  'ts',
  'tsx',
  'py',
  'rs',
  'go',
  'java',
  'kt',
  'kts',
  'c',
  'h',
  'cpp',
  'hpp',
  'cc',
  'cs',
  'rb',
  'php',
  'sh',
  'bash',
  'zsh',
  'ps1',
  'bat',
  'cmd',
  'sql',
  'ini',
  'cfg',
  'conf',
  'env',
  'log',
  'svg',
  'tex',
  'r',
  'swift',
  'dart',
  'lua',
  'vue',
  'svelte',
  'graphql',
  'gql',
  'dockerfile',
  'pdf',
  'docx',
]);

const EXTENSION_TO_LANG: Record<string, string> = {
  ts: 'ts',
  tsx: 'tsx',
  js: 'js',
  jsx: 'jsx',
  mjs: 'js',
  cjs: 'js',
  py: 'python',
  rs: 'rust',
  go: 'go',
  json: 'json',
  jsonl: 'json',
  md: 'markdown',
  markdown: 'markdown',
  yaml: 'yaml',
  yml: 'yaml',
  toml: 'toml',
  sql: 'sql',
  sh: 'bash',
  bash: 'bash',
  zsh: 'bash',
  ps1: 'powershell',
  html: 'html',
  htm: 'html',
  css: 'css',
  scss: 'css',
  cpp: 'cpp',
  cc: 'cpp',
  hpp: 'cpp',
  c: 'c',
  h: 'c',
  csv: 'csv',
  xml: 'xml',
  svg: 'xml',
};

interface AttachedContextFile {
  id: string;
  name: string;
  sizeBytes: number;
  lineCount: number;
  language: string;
  content: string;
  isPastedText?: boolean;
  mode?: 'inline' | 'retrieval';
  fileKind?: string;
}

function getFileExtension(name: string): string {
  const base = name.trim().toLowerCase();
  const dot = base.lastIndexOf('.');
  if (dot <= 0 || dot === base.length - 1) return base;
  return base.slice(dot + 1);
}

function isSupportedImageFile(file: File): boolean {
  const mime = (file.type || '').toLowerCase();
  if (ALLOWED_IMAGE_MIME_TYPES.has(mime)) return true;
  const ext = getFileExtension(file.name);
  return ALLOWED_IMAGE_EXTENSIONS.has(ext);
}

function inferImageMime(file: File): string {
  const mime = (file.type || '').toLowerCase();
  if (mime === 'image/jpg') return 'image/jpeg';
  if (ALLOWED_IMAGE_MIME_TYPES.has(mime)) return mime;
  const ext = getFileExtension(file.name);
  if (ext === 'jpg' || ext === 'jpeg') return 'image/jpeg';
  if (ext === 'webp') return 'image/webp';
  if (ext === 'gif') return 'image/gif';
  return 'image/png';
}

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === 'string' ? reader.result : '');
    reader.onerror = () => reject(reader.error ?? new Error('Failed to read image'));
    reader.readAsDataURL(file);
  });
}

export function resolveNormalizedCanvasMime(
  mimeType: string,
  fileSize: number,
  hasAlpha: boolean,
): 'image/png' | 'image/jpeg' {
  if (hasAlpha) {
    return 'image/png';
  }
  const oversizedPng = mimeType === 'image/png' && fileSize > OPAQUE_PNG_REENCODE_BYTES;
  return mimeType === 'image/png' && !oversizedPng && fileSize <= 4 * 1024 * 1024
    ? 'image/png'
    : 'image/jpeg';
}

function canvasHasTransparency(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
): boolean {
  try {
    const { data } = ctx.getImageData(0, 0, width, height);
    for (let i = 3; i < data.length; i += 4) {
      if (data[i] < 255) return true;
    }
    return false;
  } catch {
    return true;
  }
}

async function prepareImageForVision(file: File): Promise<Omit<PendingImageAttachment, 'id'>> {
  const mimeType = inferImageMime(file);
  const rawDataUrl = await readFileAsDataUrl(file);
  const fallbackName =
    file.name?.trim() ||
    `pasted-image-${Date.now()}.${mimeType === 'image/jpeg' ? 'jpg' : mimeType === 'image/webp' ? 'webp' : 'png'}`;

  // Inspect dimensions and downscale oversized >1280px images in real browsers
  if (typeof Image === 'undefined' || typeof document === 'undefined' || mimeType === 'image/gif') {
    return {
      fileName: fallbackName,
      mimeType,
      dataUrl: rawDataUrl,
      sizeBytes: file.size || Math.round((rawDataUrl.length * 3) / 4),
      width: null,
      height: null,
    };
  }

  return new Promise((resolve) => {
    const img = new Image();
    img.onload = () => {
      const natW = img.naturalWidth || 0;
      const natH = img.naturalHeight || 0;
      const oversizedPng = mimeType === 'image/png' && file.size > OPAQUE_PNG_REENCODE_BYTES;
      const needsResize =
        natW > MAX_IMAGE_DIMENSION ||
        natH > MAX_IMAGE_DIMENSION ||
        oversizedPng ||
        file.size > 4 * 1024 * 1024;

      if (!needsResize || natW === 0 || natH === 0) {
        resolve({
          fileName: fallbackName,
          mimeType,
          dataUrl: rawDataUrl,
          sizeBytes: file.size || Math.round((rawDataUrl.length * 3) / 4),
          width: natW || null,
          height: natH || null,
        });
        return;
      }

      try {
        const scale = Math.min(1, MAX_IMAGE_DIMENSION / Math.max(natW, natH));
        const targetW = Math.max(1, Math.round(natW * scale));
        const targetH = Math.max(1, Math.round(natH * scale));
        const canvas = document.createElement('canvas');
        canvas.width = targetW;
        canvas.height = targetH;
        const ctx = canvas.getContext('2d');
        if (!ctx) {
          resolve({
            fileName: fallbackName,
            mimeType,
            dataUrl: rawDataUrl,
            sizeBytes: file.size,
            width: natW,
            height: natH,
          });
          return;
        }
        ctx.drawImage(img, 0, 0, targetW, targetH);
        const hasAlpha = mimeType !== 'image/jpeg' && canvasHasTransparency(ctx, targetW, targetH);
        if (
          hasAlpha &&
          mimeType === 'image/png' &&
          natW <= MAX_IMAGE_DIMENSION &&
          natH <= MAX_IMAGE_DIMENSION &&
          file.size <= 4 * 1024 * 1024
        ) {
          resolve({
            fileName: fallbackName,
            mimeType,
            dataUrl: rawDataUrl,
            sizeBytes: file.size || Math.round((rawDataUrl.length * 3) / 4),
            width: natW,
            height: natH,
          });
          return;
        }
        const outMime = resolveNormalizedCanvasMime(mimeType, file.size, hasAlpha);
        const resizedUrl = canvas.toDataURL(outMime, 0.88);
        resolve({
          fileName: fallbackName,
          mimeType: outMime,
          dataUrl: resizedUrl,
          sizeBytes: Math.round((resizedUrl.length * 3) / 4),
          width: targetW,
          height: targetH,
        });
      } catch {
        resolve({
          fileName: fallbackName,
          mimeType,
          dataUrl: rawDataUrl,
          sizeBytes: file.size,
          width: natW || null,
          height: natH || null,
        });
      }
    };
    img.onerror = () => {
      resolve({
        fileName: fallbackName,
        mimeType,
        dataUrl: rawDataUrl,
        sizeBytes: file.size || Math.round((rawDataUrl.length * 3) / 4),
        width: null,
        height: null,
      });
    };
    img.src = rawDataUrl;
  });
}

function isSupportedDocumentFile(file: File): boolean {
  const ext = getFileExtension(file.name);
  if (ALLOWED_DOCUMENT_EXTENSIONS.has(ext)) return true;
  const mime = (file.type || '').toLowerCase();
  return ALLOWED_DOCUMENT_MIME_TYPES.has(mime);
}

function isSupportedTextFile(file: File): boolean {
  const ext = getFileExtension(file.name);
  if (ALLOWED_EXTENSIONS.has(ext)) return true;
  if (file.type) {
    const mime = file.type.toLowerCase();
    if (ALLOWED_DOCUMENT_MIME_TYPES.has(mime)) return true;
    if (mime.startsWith('text/')) return true;
    if (
      mime === 'application/json' ||
      mime === 'application/xml' ||
      mime === 'application/javascript' ||
      mime === 'application/x-javascript' ||
      mime === 'application/x-yaml' ||
      mime === 'text/yaml'
    ) {
      return true;
    }
  }
  return false;
}

function formatDocumentExtractionError(
  err: unknown,
  fileName: string,
  dict: ReturnType<typeof getDict>,
): string {
  const payload = extractErrorPayload(err);
  const combined = `${payload.message} ${payload.messageFa}`;
  if (combined.includes('PDF_SCANNED_OR_EMPTY')) {
    return `${fileName}: ${dict.pdfScannedError}`;
  }
  if (combined.includes('PDF_ENCRYPTED')) {
    return `${fileName}: ${dict.pdfEncryptedError}`;
  }
  if (combined.includes('DOCUMENT_TOO_LARGE')) {
    return `${fileName}: ${dict.documentTooLarge}`;
  }
  return `${fileName}: ${dict.documentExtractFailed}`;
}

function readFileAsUtf8(file: File): Promise<string> {
  if (typeof file.text === 'function') {
    return file.text();
  }
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === 'string' ? reader.result : '');
    reader.onerror = () => reject(reader.error ?? new Error('Failed to read file'));
    reader.readAsText(file, 'utf-8');
  });
}

function formatCompactCount(count: number, numerals: 'persian' | 'latin'): string {
  if (count >= 1000) {
    const k = (count / 1000).toFixed(count >= 10_000 ? 0 : 1).replace(/\.0$/, '');
    return formatDigits(`${k}k`, numerals);
  }
  return formatDigits(count, numerals);
}

function formatAttachmentSize(
  bytes: number,
  locale: 'fa' | 'en',
  numerals: 'persian' | 'latin',
): string {
  if (bytes < 1024) {
    return formatDigits(locale === 'fa' ? `${bytes} بایت` : `${bytes} B`, numerals);
  }
  if (bytes >= 1024 * 1024) {
    const mb = (bytes / (1024 * 1024)).toFixed(1).replace(/\.0$/, '');
    return formatDigits(locale === 'fa' ? `${mb} مگابایت` : `${mb} MB`, numerals);
  }
  const kb = (bytes / 1024).toFixed(bytes >= 10_240 ? 0 : 1).replace(/\.0$/, '');
  return formatDigits(locale === 'fa' ? `${kb} کیلوبایت` : `${kb} KB`, numerals);
}

function buildAttachedBlocks(files: readonly AttachedContextFile[]): string {
  return files
    .map((file) => {
      const fence = file.content.includes('```') ? '````' : '```';
      return `[Attached File: ${file.name}]\n${fence}${file.language}\n${file.content}\n${fence}`;
    })
    .join('\n\n');
}

function extractTrailingSlashToken(value: string): { prefix: string; query: string } | null {
  const lastNewline = value.lastIndexOf('\n');
  const currentLine = lastNewline === -1 ? value : value.slice(lastNewline + 1);
  if (!currentLine.startsWith('/')) return null;
  const query = currentLine.slice(1);
  // Stop treating as slash command once user types path separator (e.g. /usr/bin) or space
  if (query.includes('/') || query.includes(' ')) return null;
  const prefix = lastNewline === -1 ? '' : value.slice(0, lastNewline + 1);
  return { prefix, query };
}

const EMPTY_MESSAGES: readonly {
  role: string;
  content: string;
  tokenCount: number;
  attachments?: readonly MessageAttachment[];
}[] = [];
const EMPTY_EPHEMERAL_DOCS: readonly EphemeralChatDocument[] = [];

export function Composer() {
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const templatesContainerRef = useRef<HTMLDivElement | null>(null);
  const templatesSearchRef = useRef<HTMLInputElement | null>(null);
  const templateTitleInputRef = useCallback((el: HTMLInputElement | null) => {
    el?.focus();
  }, []);
  const dragDepthRef = useRef(0);
  const slashTriggeredRef = useRef(false);
  const lastSentPromptRef = useRef('');
  const pastedCountRef = useRef(0);

  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const theme = useSettingsStore((s) => s.theme);
  const sendKey = useSettingsStore((s) => s.sendKey);
  const defaultSystemPrompt = useSettingsStore((s) => s.defaultSystemPrompt);
  const useRemoteProvider = useSettingsStore((s) => s.useRemoteProvider);

  const activeConversationId = useChatStore((s) => s.activeConversationId);
  const activeConversation = useChatStore((s) =>
    s.activeConversationId
      ? (s.conversations.find((c) => c.id === s.activeConversationId) ?? null)
      : null,
  );
  const draftKey = activeConversationId ?? NEW_CHAT_DRAFT_KEY;
  const text = useChatStore((s) => s.draftsByConv[draftKey] ?? '');
  const activeMessages = useChatStore((s) =>
    s.activeConversationId
      ? (s.messagesByConv[s.activeConversationId] ?? EMPTY_MESSAGES)
      : EMPTY_MESSAGES,
  );
  const setDraft = useChatStore((s) => s.setDraft);
  const sendMessage = useChatStore((s) => s.sendMessage);
  const cancelGeneration = useChatStore((s) => s.cancelGeneration);
  const pendingImages = useChatStore((s) => s.pendingImages);
  const enqueuePendingImage = useChatStore((s) => s.enqueuePendingImage);
  const removePendingImage = useChatStore((s) => s.removePendingImage);
  const clearPendingImages = useChatStore((s) => s.clearPendingImages);
  const setConversationKnowledgeCollection = useChatStore(
    (s) => s.setConversationKnowledgeCollection,
  );
  const pendingKnowledgeCollectionId = useChatStore((s) => s.pendingKnowledgeCollectionId);
  const ephemeralDocs = useChatStore((s) =>
    s.activeConversationId
      ? (s.ephemeralDocsByConv[s.activeConversationId] ?? EMPTY_EPHEMERAL_DOCS)
      : s.pendingEphemeralDocs,
  );
  const pendingEphemeralCollectionId = useChatStore((s) => s.pendingEphemeralCollectionId);
  const addEphemeralDocument = useChatStore((s) => s.addEphemeralDocument);
  const removeEphemeralDocument = useChatStore((s) => s.removeEphemeralDocument);
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);

  const sttRecording = useSttStore((s) => s.recording);
  const sttTranscribing = useSttStore((s) => s.transcribing);
  const sttElapsedSec = useSttStore((s) => s.elapsedSec);
  const sttLanguage = useSttStore((s) => s.language);
  const startSttRecording = useSttStore((s) => s.startRecording);
  const stopAndTranscribeStt = useSttStore((s) => s.stopAndTranscribe);
  const cancelSttRecording = useSttStore((s) => s.cancelRecording);

  const knowledgeCollections = useKnowledgeStore((s) => s.collections);
  const assistants = useAssistantStore((s) => s.assistants);
  const activeAssistantId = useAssistantStore((s) => s.activeAssistantId);
  const setActiveAssistantId = useAssistantStore((s) => s.setActiveAssistantId);
  const webSearchEnabled = useAssistantStore((s) => s.webSearchEnabled);
  const setWebSearchEnabled = useAssistantStore((s) => s.setWebSearchEnabled);
  const mcpRuntimes = useMcpStore((s) => s.runtimes);
  const mcpEnabledInChat = useMcpStore((s) => s.mcpEnabledInChat);
  const setMcpEnabledInChat = useMcpStore((s) => s.setMcpEnabledInChat);

  const activeAssistant = useMemo(
    () => (activeAssistantId ? (assistants.find((a) => a.id === activeAssistantId) ?? null) : null),
    [assistants, activeAssistantId],
  );
  const connectedMcpToolCount = useMemo(
    () =>
      Object.values(mcpRuntimes).reduce((sum, rt) => sum + (rt.connected ? rt.tools.length : 0), 0),
    [mcpRuntimes],
  );

  const attachedKnowledge = useMemo(() => {
    const cid =
      activeConversation?.knowledgeCollectionId ??
      (activeConversationId ? null : pendingKnowledgeCollectionId);
    if (!cid) return null;
    return knowledgeCollections.find((c) => c.id === cid) ?? null;
  }, [
    activeConversation?.knowledgeCollectionId,
    activeConversationId,
    knowledgeCollections,
    pendingKnowledgeCollectionId,
  ]);

  const isStreaming = useStreamStore(selectIsConversationStreaming(activeConversationId));

  const sidecar = useModelStore((s) => s.sidecar);
  const profiles = useModelStore((s) => s.profiles);

  const [attachments, setAttachments] = useState<AttachedContextFile[]>([]);
  const [extractingFiles, setExtractingFiles] = useState<string[]>([]);
  const [isDragOver, setIsDragOver] = useState(false);
  const activeConversationIdRef = useRef<string | null>(activeConversationId);
  const draftSessionRef = useRef(0);

  useEffect(() => {
    if (activeConversationIdRef.current !== activeConversationId) {
      activeConversationIdRef.current = activeConversationId;
      draftSessionRef.current += 1;
      setAttachments([]);
      setExtractingFiles([]);
    }
  }, [activeConversationId]);

  // Prompt Templates popover state
  const [templatesOpen, setTemplatesOpen] = useState(false);
  const [templatesList, setTemplatesList] = useState<PromptTemplate[]>(() => getAllPrompts());
  const [templateQuery, setTemplateQuery] = useState('');
  const [selectedTemplateIdx, setSelectedTemplateIdx] = useState(0);
  const [showSaveTemplateForm, setShowSaveTemplateForm] = useState(false);
  const [newTemplateTitle, setNewTemplateTitle] = useState('');
  const [savedTemplateFlash, setSavedTemplateFlash] = useState(false);

  const dict = getDict(locale);
  const isRtl = locale === 'fa';
  const plain = theme === 'plain';

  const setText = useCallback(
    (next: string) => {
      setDraft(activeConversationId, next);
    },
    [activeConversationId, setDraft],
  );

  // Auto-resize textarea height smoothly and follow container width changes
  useLayoutEffect(() => {
    const field = textareaRef.current;
    if (!field) return;
    field.style.height = '';
    if (!text) return;
    const fit = () => {
      field.style.height = '1px';
      field.style.height = `${field.scrollHeight}px`;
    };
    fit();
    let width = field.clientWidth;
    const observer =
      typeof ResizeObserver !== 'undefined' &&
      new ResizeObserver(() => {
        if (field.clientWidth !== width) {
          width = field.clientWidth;
          fit();
        }
      });
    if (observer) observer.observe(field);
    return () => {
      if (observer) observer.disconnect();
    };
  }, [text]);

  // Refresh template list on open; ONLY focus popover search when opened via button (never hijack focus on `/`)
  useEffect(() => {
    if (!templatesOpen) return;
    setTemplatesList(getAllPrompts());
    setSelectedTemplateIdx(0);
    setShowSaveTemplateForm(false);
    setNewTemplateTitle('');
    if (slashTriggeredRef.current) {
      return;
    }
    setTemplateQuery('');
    if (templatesSearchRef.current) {
      templatesSearchRef.current.focus();
      return;
    }
    const timer = window.setTimeout(() => {
      templatesSearchRef.current?.focus();
    }, 0);
    return () => window.clearTimeout(timer);
  }, [templatesOpen]);

  const focusComposerEnd = useCallback(() => {
    const apply = () => {
      const el = textareaRef.current;
      if (!el) return;
      el.focus();
      const len = el.value.length;
      if (typeof el.setSelectionRange === 'function') {
        el.setSelectionRange(len, len);
      }
    };
    apply();
    window.setTimeout(apply, 0);
  }, []);

  // Close Prompt Templates popover on Escape (from any focus) or outside click
  useEffect(() => {
    if (!templatesOpen) return;
    const handleKeyDown = (e: globalThis.KeyboardEvent) => {
      if (isImeComposing(e)) return;
      if (useSettingsStore.getState().confirmDialog) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setTemplatesOpen(false);
        slashTriggeredRef.current = false;
        focusComposerEnd();
      }
    };
    const handleOutside = (e: Event) => {
      const target = e.target as Node | null;
      if (
        templatesContainerRef.current &&
        target &&
        !templatesContainerRef.current.contains(target)
      ) {
        setTemplatesOpen(false);
        slashTriggeredRef.current = false;
      }
    };
    const eventName =
      typeof window !== 'undefined' && 'PointerEvent' in window ? 'pointerdown' : 'mousedown';
    window.addEventListener('keydown', handleKeyDown, true);
    document.addEventListener(eventName, handleOutside);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
      document.removeEventListener(eventName, handleOutside);
    };
  }, [focusComposerEnd, templatesOpen]);

  const filteredTemplates = useMemo(
    () => searchPrompts(templateQuery, templatesList),
    [templateQuery, templatesList],
  );

  useEffect(() => {
    if (selectedTemplateIdx >= filteredTemplates.length) {
      setSelectedTemplateIdx(0);
    }
  }, [filteredTemplates.length, selectedTemplateIdx]);

  // Effective system prompt (matches Rust precedence so context meter includes system prompt tokens)
  const activeProfile = useMemo(() => {
    const pid = activeConversation?.modelProfileId ?? sidecar?.modelProfileId;
    if (!pid) return null;
    return profiles.find((p) => p.id === pid) ?? null;
  }, [activeConversation?.modelProfileId, profiles, sidecar?.modelProfileId]);

  const effectiveSystemPrompt = useMemo(() => {
    if (activeConversation?.systemPromptOverride?.trim()) {
      return activeConversation.systemPromptOverride.trim();
    }
    const profPrompt = activeProfile?.systemPrompt?.trim() ?? '';
    if (profPrompt && !isStockSystemPrompt(profPrompt)) {
      return profPrompt;
    }
    if (defaultSystemPrompt.trim() && !isStockSystemPrompt(defaultSystemPrompt)) {
      return defaultSystemPrompt.trim();
    }
    return getDefaultSystemPrompt(locale);
  }, [
    activeConversation?.systemPromptOverride,
    activeProfile?.systemPrompt,
    defaultSystemPrompt,
    locale,
  ]);

  const systemPromptTokens = useMemo(
    () => estimateTokenCount(effectiveSystemPrompt),
    [effectiveSystemPrompt],
  );

  const includeHistoricalImages = useRemoteProvider || Boolean(sidecar?.mmprojActive);

  // Conversation + draft token estimation & context window ratio
  const conversationTokens = useMemo(() => {
    let total = 0;
    for (const msg of activeMessages) {
      total += msg.tokenCount > 0 ? msg.tokenCount : estimateTokenCount(msg.content);
      if (includeHistoricalImages && msg.attachments && msg.attachments.length > 0) {
        for (const att of msg.attachments) {
          if (att.kind === 'image') {
            total += estimateVisionImageTokens(att.width, att.height);
          }
        }
      }
    }
    return total;
  }, [activeMessages, includeHistoricalImages]);

  const attachmentPayload = useMemo(
    () => (attachments.length > 0 ? buildAttachedBlocks(attachments) : ''),
    [attachments],
  );

  const attachmentTokens = useMemo(
    () => (attachmentPayload ? estimateTokenCount(attachmentPayload) : 0),
    [attachmentPayload],
  );

  const hasAttachmentPayload = attachmentPayload.length > 0;
  const deferredText = useDeferredValue(text);

  const draftTextTokens = useMemo(() => {
    if (hasAttachmentPayload && !deferredText.trim()) {
      return 0;
    }
    return estimateTokenCount(deferredText);
  }, [hasAttachmentPayload, deferredText]);

  const pendingImageTokens = useMemo(
    () =>
      pendingImages.reduce((sum, img) => sum + estimateVisionImageTokens(img.width, img.height), 0),
    [pendingImages],
  );

  const draftTokens = attachmentTokens + draftTextTokens + pendingImageTokens;

  const activeProfileCtx = activeProfile?.ctxSize ?? null;

  const ctxLimit = useRemoteProvider
    ? 16384
    : sidecar?.ctxSize && sidecar.ctxSize > 0
      ? sidecar.ctxSize
      : activeProfileCtx && activeProfileCtx > 0
        ? activeProfileCtx
        : 4096;

  const totalEstimatedTokens = systemPromptTokens + conversationTokens + draftTokens;
  const contextRatio = ctxLimit > 0 ? totalEstimatedTokens / ctxLimit : 0;
  const isContextCritical = contextRatio >= 0.95;
  const isContextWarning = contextRatio >= 0.85;

  const handleInsertTemplate = useCallback(
    (tpl: PromptTemplate) => {
      let base = text;
      if (slashTriggeredRef.current) {
        const slashToken = extractTrailingSlashToken(base);
        if (slashToken) {
          base = slashToken.prefix;
        } else if (base === '/') {
          base = '';
        } else if (base.endsWith('\n/')) {
          base = base.slice(0, -1);
        }
        slashTriggeredRef.current = false;
      }
      const next = base.trim().length > 0 ? `${base.trimEnd()}\n\n${tpl.content}` : tpl.content;
      setText(next);
      setTemplatesOpen(false);
      setTemplateQuery('');
      focusComposerEnd();
    },
    [focusComposerEnd, setText, text],
  );

  const handleSaveCurrentAsTemplate = () => {
    const cleanDraft = slashTriggeredRef.current && text === '/' ? '' : text.trim();
    const title = newTemplateTitle.trim();
    if (!title || !cleanDraft) return;
    try {
      addCustomPrompt({ title, content: cleanDraft });
      setTemplatesList(getAllPrompts());
      setNewTemplateTitle('');
      setShowSaveTemplateForm(false);
      setSavedTemplateFlash(true);
      window.setTimeout(() => setSavedTemplateFlash(false), 1800);
      notify({
        message:
          locale === 'fa' ? `الگوی «${title}» ذخیره شد.` : `Saved custom template “${title}”.`,
        tone: 'success',
        category: 'chat',
        dedupeKey: 'template-saved',
      });
    } catch {
      // ignore invalid input
    }
  };

  const handleDeleteCustomTemplate = (id: string) => {
    deleteCustomPrompt(id);
    setTemplatesList(getAllPrompts());
  };

  const handlePasteInlineAttachment = (file: AttachedContextFile) => {
    setAttachments((prev) => prev.filter((a) => a.id !== file.id));
    const next = text.trim().length > 0 ? `${text}\n\n${file.content}` : file.content;
    setText(next);
    focusComposerEnd();
  };

  const ingestFiles = useCallback(
    async (fileList: FileList | File[]) => {
      const incoming = Array.from(fileList);
      if (incoming.length === 0) return;

      const targetConvId = activeConversationId;
      const startSession = draftSessionRef.current;
      const added: AttachedContextFile[] = [];
      let cumulativeInlineTokens = attachmentTokens;
      let remainingSlots = Math.max(0, MAX_ATTACHMENTS - attachments.length - ephemeralDocs.length);
      let remainingImageSlots = Math.max(
        0,
        MAX_PENDING_IMAGES - useChatStore.getState().pendingImages.length,
      );
      let activeEphemeralColId =
        ephemeralDocs[0]?.collectionId ?? (targetConvId ? null : pendingEphemeralCollectionId);

      for (const file of incoming) {
        if (isSupportedImageFile(file)) {
          if (remainingImageSlots <= 0) {
            notify({
              message:
                locale === 'fa'
                  ? `حداکثر ${formatDigits(MAX_PENDING_IMAGES, numerals)} تصویر می‌توان در هر پیام پیوست کرد.`
                  : `Up to ${MAX_PENDING_IMAGES} images can be attached per message.`,
              tone: 'warning',
              category: 'chat',
              dedupeKey: 'attach-image-limit',
            });
            continue;
          }
          if (file.size > MAX_IMAGE_ATTACHMENT_BYTES) {
            notify({
              message:
                locale === 'fa'
                  ? `${file.name}: حجم تصویر باید کمتر از ۱۲ مگابایت باشد.`
                  : `${file.name}: Image must be smaller than 12 MB.`,
              tone: 'warning',
              category: 'chat',
              dedupeKey: 'attach-image-too-large',
            });
            continue;
          }
          try {
            const prepared = await prepareImageForVision(file);
            if (enqueuePendingImage(prepared)) {
              remainingImageSlots -= 1;
            }
          } catch {
            notify({
              message:
                locale === 'fa'
                  ? `خطا در خواندن تصویر «${file.name}».`
                  : `Failed to read image “${file.name}”.`,
              tone: 'error',
              category: 'chat',
            });
          }
          continue;
        }

        if (remainingSlots <= 0) {
          notify({
            message:
              locale === 'fa'
                ? `حداکثر ${formatDigits(MAX_ATTACHMENTS, numerals)} فایل می‌توان پیوست کرد.`
                : `Up to ${MAX_ATTACHMENTS} files can be attached at once.`,
            tone: 'warning',
            category: 'chat',
            dedupeKey: 'attach-limit',
          });
          break;
        }

        if (isSupportedDocumentFile(file)) {
          if (file.size > MAX_DOCUMENT_ATTACHMENT_BYTES) {
            notify({
              message: `${file.name}: ${dict.documentTooLarge}`,
              tone: 'warning',
              category: 'chat',
              dedupeKey: 'attach-doc-too-large',
            });
            continue;
          }

          setExtractingFiles((prev) => [...prev, file.name]);
          try {
            const dataUrl = await readFileAsDataUrl(file);
            const commaIdx = dataUrl.indexOf(',');
            const bytesBase64 = commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : dataUrl;

            let result: Awaited<ReturnType<typeof api.extractChatDocument>>;
            try {
              result = await api.extractChatDocument({
                fileName: file.name,
                bytesBase64,
                conversationId: targetConvId,
                ephemeralCollectionId: activeEphemeralColId,
                ctxLimit,
                existingInlineTokens: cumulativeInlineTokens,
              });
            } catch (invokeErr) {
              if (!isTauriRuntime() && invokeErr instanceof TypeError) {
                const ext = getFileExtension(file.name);
                const isLarge = file.size > 120 * 1024;
                result = isLarge
                  ? {
                      mode: 'retrieval' as const,
                      fileName: file.name,
                      fileKind: ext,
                      sizeBytes: file.size,
                      charCount: Math.max(12000, Math.round(file.size / 2)),
                      lineCount: 240,
                      sectionCount: Math.max(8, Math.round(file.size / 15000)),
                      estimatedTokens: 6000,
                      tokenBudget: Math.min(
                        10000,
                        Math.max(1600, Math.floor((ctxLimit * 30) / 100)),
                      ),
                      text: null,
                      collectionId: activeEphemeralColId ?? `preview-eph-${Date.now()}`,
                      documentId: `preview-doc-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
                    }
                  : {
                      mode: 'inline' as const,
                      fileName: file.name,
                      fileKind: ext,
                      sizeBytes: file.size,
                      charCount: 160,
                      lineCount: 4,
                      sectionCount: 1,
                      estimatedTokens: 64,
                      tokenBudget: Math.min(
                        10000,
                        Math.max(1600, Math.floor((ctxLimit * 30) / 100)),
                      ),
                      text: `### Page 1\nExtracted preview text from ${file.name}.`,
                      collectionId: null,
                      documentId: null,
                    };
              } else {
                throw invokeErr;
              }
            }

            const stillActiveDraft =
              draftSessionRef.current === startSession &&
              activeConversationIdRef.current === targetConvId;

            if (result.mode === 'inline' && result.text !== null) {
              if (stillActiveDraft) {
                added.push({
                  id: `doc-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
                  name: result.fileName,
                  sizeBytes: result.sizeBytes || file.size,
                  lineCount:
                    result.lineCount ||
                    (result.text.length === 0 ? 0 : result.text.split(/\r?\n/).length),
                  language: 'markdown',
                  content: result.text,
                  mode: 'inline',
                  fileKind: result.fileKind,
                });
                cumulativeInlineTokens += result.estimatedTokens || estimateTokenCount(result.text);
                remainingSlots -= 1;
              }
            } else if (result.mode === 'retrieval' && result.collectionId && result.documentId) {
              if (targetConvId !== null || stillActiveDraft) {
                activeEphemeralColId = result.collectionId;
                addEphemeralDocument(targetConvId, {
                  id: result.documentId,
                  collectionId: result.collectionId,
                  fileName: result.fileName,
                  fileKind: result.fileKind,
                  sizeBytes: result.sizeBytes || file.size,
                  charCount: result.charCount,
                  sectionCount: result.sectionCount,
                });
                remainingSlots -= 1;
              } else if (isTauriRuntime()) {
                // Unbound New Chat draft was abandoned mid-extraction -> discard orphan
                void api.removeChatDocument(result.documentId).catch(() => {});
              }
            }
          } catch (err) {
            notify({
              message: formatDocumentExtractionError(err, file.name, dict),
              tone: 'error',
              category: 'chat',
            });
          } finally {
            setExtractingFiles((prev) => {
              const idx = prev.indexOf(file.name);
              if (idx === -1) return prev;
              const next = [...prev];
              next.splice(idx, 1);
              return next;
            });
          }
          continue;
        }

        if (!isSupportedTextFile(file)) {
          notify({
            message: `${file.name}: ${dict.unsupportedFileType}`,
            tone: 'warning',
            category: 'chat',
            dedupeKey: 'attach-unsupported',
          });
          continue;
        }

        if (file.size > MAX_ATTACHMENT_BYTES) {
          notify({
            message: `${file.name}: ${dict.fileTooLarge}`,
            tone: 'warning',
            category: 'chat',
            dedupeKey: 'attach-too-large',
          });
          continue;
        }

        try {
          const content = await readFileAsUtf8(file);
          if (content.includes('\u0000')) {
            notify({
              message: `${file.name}: ${dict.unsupportedFileType}`,
              tone: 'warning',
              category: 'chat',
              dedupeKey: 'attach-binary',
            });
            continue;
          }

          const ext = getFileExtension(file.name);
          const lineCount = content.length === 0 ? 0 : content.split(/\r?\n/).length;
          added.push({
            id: `att-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
            name: file.name,
            sizeBytes: file.size || content.length,
            lineCount,
            language: EXTENSION_TO_LANG[ext] ?? '',
            content,
          });
          cumulativeInlineTokens += estimateTokenCount(content);
          remainingSlots -= 1;
        } catch {
          notify({
            message:
              locale === 'fa'
                ? `خطا در خواندن فایل «${file.name}».`
                : `Failed to read “${file.name}”.`,
            tone: 'error',
            category: 'chat',
          });
        }
      }

      if (
        added.length > 0 &&
        draftSessionRef.current === startSession &&
        activeConversationIdRef.current === targetConvId
      ) {
        setAttachments((prev) => [...prev, ...added]);
      }
    },
    [
      activeConversationId,
      addEphemeralDocument,
      attachmentTokens,
      attachments.length,
      ctxLimit,
      dict,
      enqueuePendingImage,
      ephemeralDocs,
      locale,
      numerals,
      pendingEphemeralCollectionId,
    ],
  );

  const handleFileInputChange = (e: ChangeEvent<HTMLInputElement>) => {
    if (e.target.files && e.target.files.length > 0) {
      void ingestFiles(e.target.files);
    }
    e.target.value = '';
  };

  // Clipboard paste: supports pasted PNG/JPEG/WebP vision images + large text auto-chips (>8 KB or >150 lines)
  const handlePaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const clipboard = e.clipboardData;
    if (!clipboard) return;

    const pastedText = clipboard.getData('text/plain');
    const items = Array.from(clipboard.items ?? []);
    const pastedImageFiles: File[] = [];
    for (const item of items) {
      if (item.type.startsWith('image/')) {
        const file = item.getAsFile?.();
        if (file) pastedImageFiles.push(file);
      }
    }
    if (pastedImageFiles.length === 0) {
      for (const f of Array.from(clipboard.files ?? [])) {
        if (f.type.startsWith('image/')) pastedImageFiles.push(f);
      }
    }

    if (pastedImageFiles.length > 0 && !pastedText) {
      e.preventDefault();
      void ingestFiles(pastedImageFiles);
      return;
    }

    if (!pastedText) return;

    const byteSize =
      typeof TextEncoder !== 'undefined'
        ? new TextEncoder().encode(pastedText).length
        : pastedText.length * 2;
    const lineCount = pastedText.split(/\r?\n/).length;

    if (
      (byteSize > LARGE_PASTE_BYTES || lineCount > LARGE_PASTE_LINES) &&
      attachments.length < MAX_ATTACHMENTS
    ) {
      if (byteSize > MAX_ATTACHMENT_BYTES) {
        e.preventDefault();
        notify({
          message: dict.fileTooLarge,
          tone: 'warning',
          category: 'chat',
          dedupeKey: 'paste-too-large',
        });
        return;
      }

      e.preventDefault();
      pastedCountRef.current += 1;
      const chipName = `pasted-text-${pastedCountRef.current}.txt`;
      const chip: AttachedContextFile = {
        id: `paste-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        name: chipName,
        sizeBytes: byteSize,
        lineCount,
        language: '',
        content: pastedText,
        isPastedText: true,
      };
      setAttachments((prev) => [...prev, chip]);
      notify({
        message: isRtl
          ? `متن طولانی (${formatDigits(lineCount, numerals)} خط) به پیوست تبدیل شد؛ با «${dict.pasteInline}» می‌توانید آن را داخل کادر باز کنید.`
          : `Large paste (${lineCount} lines) converted into an attachment chip. Click “${dict.pasteInline}” to expand it.`,
        tone: 'info',
        category: 'chat',
        dedupeKey: 'large-paste-chip',
      });
    }
  };

  const handleDragEnter = (e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.types?.includes('Files')) return;
    e.preventDefault();
    dragDepthRef.current += 1;
    setIsDragOver(true);
  };

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.types?.includes('Files')) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
  };

  const handleDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.types?.includes('Files')) return;
    e.preventDefault();
    dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
    if (dragDepthRef.current === 0) {
      setIsDragOver(false);
    }
  };

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    dragDepthRef.current = 0;
    setIsDragOver(false);
    if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
      void ingestFiles(e.dataTransfer.files);
    }
  };

  const handleSubmit = async () => {
    const trimmed = text.trim();
    if ((!trimmed && attachments.length === 0 && pendingImages.length === 0) || isStreaming) {
      return;
    }

    const payload =
      attachments.length > 0
        ? trimmed
          ? `${buildAttachedBlocks(attachments)}\n\n${trimmed}`
          : buildAttachedBlocks(attachments)
        : trimmed;

    const imagesToSend = [...pendingImages];
    if (trimmed) {
      lastSentPromptRef.current = trimmed;
    }
    draftSessionRef.current += 1;
    setAttachments([]);
    clearPendingImages();
    setTemplatesOpen(false);
    slashTriggeredRef.current = false;
    setTemplateQuery('');
    setText('');
    await sendMessage(payload, imagesToSend);
  };

  const handleTextChange = (nextValue: string) => {
    const wasSlashBoundary = text === '' || text.endsWith('\n');
    const isNowSlashTrigger = nextValue === '/' || (wasSlashBoundary && nextValue.endsWith('\n/'));
    setText(nextValue);

    if (isNowSlashTrigger) {
      slashTriggeredRef.current = true;
      setTemplateQuery('');
      setSelectedTemplateIdx(0);
      setTemplatesOpen(true);
      return;
    }

    if (templatesOpen && slashTriggeredRef.current) {
      const token = extractTrailingSlashToken(nextValue);
      if (!token) {
        setTemplatesOpen(false);
        slashTriggeredRef.current = false;
        setTemplateQuery('');
      } else {
        setTemplateQuery(token.query);
        setSelectedTemplateIdx(0);
        // Auto-dismiss unobtrusively if user types a path/word with zero template matches
        if (token.query.length >= 2 && searchPrompts(token.query, templatesList).length === 0) {
          setTemplatesOpen(false);
          slashTriggeredRef.current = false;
          setTemplateQuery('');
        }
      }
    }
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (isImeComposing(e)) return;

    // Inline keyboard nav for non-hijacking `/` slash-triggered templates popover
    if (templatesOpen && slashTriggeredRef.current) {
      if (e.key === 'ArrowDown' && filteredTemplates.length > 0) {
        e.preventDefault();
        setSelectedTemplateIdx((prev) => (prev + 1) % filteredTemplates.length);
        return;
      }
      if (e.key === 'ArrowUp' && filteredTemplates.length > 0) {
        e.preventDefault();
        setSelectedTemplateIdx(
          (prev) => (prev - 1 + filteredTemplates.length) % filteredTemplates.length,
        );
        return;
      }
      if (
        e.key === 'Enter' &&
        !e.shiftKey &&
        !e.ctrlKey &&
        !e.metaKey &&
        filteredTemplates[selectedTemplateIdx]
      ) {
        e.preventDefault();
        handleInsertTemplate(filteredTemplates[selectedTemplateIdx]);
        return;
      }
    }

    // Recall last user prompt with ArrowUp when composer is empty
    if (
      e.key === 'ArrowUp' &&
      !e.shiftKey &&
      !e.ctrlKey &&
      !e.metaKey &&
      !e.altKey &&
      text.length === 0 &&
      !templatesOpen
    ) {
      let lastUserPrompt = '';
      for (let i = activeMessages.length - 1; i >= 0; i -= 1) {
        if (activeMessages[i].role === 'user') {
          lastUserPrompt = activeMessages[i].content;
          break;
        }
      }
      const recall = lastUserPrompt || lastSentPromptRef.current;
      if (recall) {
        e.preventDefault();
        setText(recall);
        focusComposerEnd();
      }
      return;
    }

    if (e.key === 'Escape' && templatesOpen) {
      e.preventDefault();
      e.stopPropagation();
      setTemplatesOpen(false);
      slashTriggeredRef.current = false;
      return;
    }

    // Send-key handling respecting settings.sendKey ('enter' vs 'ctrl-enter')
    if (e.key === 'Enter') {
      if (sendKey === 'ctrl-enter') {
        if ((e.ctrlKey || e.metaKey) && !e.altKey) {
          e.preventDefault();
          void handleSubmit();
        }
      } else if (!e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        void handleSubmit();
      }
    }
  };

  const handleTemplatePopoverKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (isImeComposing(e)) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      setTemplatesOpen(false);
      slashTriggeredRef.current = false;
      focusComposerEnd();
      return;
    }
    if (showSaveTemplateForm) return;

    if (e.key === 'ArrowDown' && filteredTemplates.length > 0) {
      e.preventDefault();
      setSelectedTemplateIdx((prev) => (prev + 1) % filteredTemplates.length);
    } else if (e.key === 'ArrowUp' && filteredTemplates.length > 0) {
      e.preventDefault();
      setSelectedTemplateIdx(
        (prev) => (prev - 1 + filteredTemplates.length) % filteredTemplates.length,
      );
    } else if (e.key === 'Enter' && filteredTemplates[selectedTemplateIdx]) {
      e.preventDefault();
      handleInsertTemplate(filteredTemplates[selectedTemplateIdx]);
    }
  };

  const handleToggleVoiceDictation = async () => {
    if (sttTranscribing) return;
    if (sttRecording) {
      const transcript = await stopAndTranscribeStt();
      if (transcript) {
        setText(text.trim() ? `${text.trimEnd()} ${transcript}` : transcript);
        focusComposerEnd();
      }
      return;
    }
    await startSttRecording();
  };

  const canSend = text.trim().length > 0 || attachments.length > 0 || pendingImages.length > 0;
  const totalAttachmentCount = attachments.length + pendingImages.length + ephemeralDocs.length;
  const showLocalVisionWarning =
    pendingImages.length > 0 &&
    !useRemoteProvider &&
    Boolean(sidecar?.running) &&
    !sidecar?.mmprojActive;
  const placeholderText =
    sendKey === 'ctrl-enter'
      ? dict.composerPlaceholderCtrlEnter
      : isRtl
        ? 'پیامی بنویسید…'
        : 'Write a message…';

  const canSaveDraftAsTemplate =
    (slashTriggeredRef.current && text === '/' ? '' : text.trim()).length > 0;

  return (
    <div ref={templatesContainerRef} className="studio-composer-wrap relative">
      {/* Prompt Templates Searchable Popover */}
      {templatesOpen && (
        <div
          id="fyby-templates-popover"
          role="dialog"
          aria-label={dict.promptTemplates}
          dir={isRtl ? 'rtl' : 'ltr'}
          onKeyDown={handleTemplatePopoverKeyDown}
          className="fyby-modal-shell wool-host absolute bottom-full start-0 end-0 z-30 mb-2 flex max-h-[360px] flex-col overflow-hidden rounded-2xl text-ink-primary"
        >
          <WoolSurface live />
          {/* Popover Search Header */}
          <div className="fyby-tpl-header relative flex items-center gap-2.5 border-b border-border-subtle px-4 py-3">
            <SearchIcon size={15} className="shrink-0 opacity-85" />
            <div className="fine-stitch min-w-0 flex-1">
              <input
                ref={templatesSearchRef}
                id="fyby-templates-search"
                type="text"
                dir="auto"
                value={templateQuery}
                onChange={(e) => {
                  slashTriggeredRef.current = false;
                  setTemplateQuery(e.target.value);
                  setSelectedTemplateIdx(0);
                }}
                placeholder={dict.promptTemplatesSearch}
                className="fyby-tpl-input w-full rounded-lg px-3 py-2 text-xs text-ink-primary placeholder:text-ink-muted focus:outline-none focus-visible:outline-none"
              />
            </div>
            {canSaveDraftAsTemplate && (
              <button
                type="button"
                onClick={() => setShowSaveTemplateForm((v) => !v)}
                className="fyby-gold-pill inline-flex shrink-0 items-center gap-1 rounded-lg px-2.5 py-1.5 text-ui-10-5 font-semibold"
              >
                {savedTemplateFlash ? <CheckIcon size={12} /> : <PlusIcon size={12} />}
                <span>{dict.saveAsTemplate}</span>
              </button>
            )}
            <button
              type="button"
              onClick={() => {
                setTemplatesOpen(false);
                slashTriggeredRef.current = false;
                focusComposerEnd();
              }}
              aria-label={dict.close}
              className="fyby-ghost-btn inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-ink-secondary"
            >
              <CloseIcon size={13} />
            </button>
          </div>

          {/* Optional inline "Save current draft as template" form */}
          {showSaveTemplateForm && (
            <div className="fyby-tpl-save-bar relative flex items-center gap-2 border-b border-border-subtle bg-inset-well/65 px-4 py-2.5">
              <input
                ref={templateTitleInputRef}
                type="text"
                dir="auto"
                value={newTemplateTitle}
                onChange={(e) => setNewTemplateTitle(e.target.value)}
                onKeyDown={(e) => {
                  if (isImeComposing(e)) return;
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    handleSaveCurrentAsTemplate();
                  }
                }}
                placeholder={dict.templateTitlePlaceholder}
                className="fyby-tpl-input fyby-inset-well flex-1 rounded-lg px-3 py-2 text-xs text-ink-primary placeholder:text-ink-muted focus:outline-none"
              />
              <button
                type="button"
                disabled={!newTemplateTitle.trim()}
                onClick={handleSaveCurrentAsTemplate}
                className="fyby-velvet-btn rounded-lg px-3.5 py-2 text-ui-11 font-semibold disabled:opacity-40"
              >
                {dict.save}
              </button>
            </div>
          )}

          {/* Template List */}
          <div className="relative flex-1 overflow-y-auto p-2.5">
            {filteredTemplates.length === 0 ? (
              <div className="px-4 py-6 text-center text-xs text-ink-muted">
                {dict.noTemplatesMatch}
              </div>
            ) : (
              <div className="space-y-1">
                {filteredTemplates.map((tpl, idx) => {
                  const isSelected = idx === selectedTemplateIdx;
                  const title = isRtl ? tpl.titleFa : tpl.titleEn;
                  const desc = isRtl ? tpl.descriptionFa : tpl.descriptionEn;
                  return (
                    // biome-ignore lint/a11y/noStaticElementInteractions: pointer hover syncs active template highlight; interactive buttons live inside
                    <div
                      key={tpl.id}
                      data-active={isSelected ? 'true' : undefined}
                      onMouseMove={() => {
                        if (selectedTemplateIdx !== idx) {
                          setSelectedTemplateIdx(idx);
                        }
                      }}
                      className="fyby-nav-item fine-stitch group flex items-center gap-2 rounded-xl px-2.5 py-2 text-xs"
                    >
                      <button
                        type="button"
                        onClick={() => handleInsertTemplate(tpl)}
                        className="min-w-0 flex-1 text-start focus-visible:outline-none"
                      >
                        <div className="flex items-center gap-2">
                          <span className="truncate font-semibold text-ink-primary">{title}</span>
                          {!tpl.builtIn && (
                            <span className="fyby-gold-pill shrink-0 rounded-full px-1.5 py-0.5 text-ui-9-5 font-semibold">
                              {dict.customTemplateBadge}
                            </span>
                          )}
                        </div>
                        {desc && (
                          <p className="mt-0.5 truncate text-ui-11 text-ink-muted">{desc}</p>
                        )}
                      </button>

                      {!tpl.builtIn && (
                        <button
                          type="button"
                          onClick={() => handleDeleteCustomTemplate(tpl.id)}
                          aria-label={dict.delete}
                          title={dict.delete}
                          className="fyby-ghost-btn inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-lg text-ink-muted hover:bg-ruby-soft hover:text-ink-primary"
                        >
                          <TrashIcon size={13} />
                        </button>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      )}

      {/* Live Offline Voice Input (whisper.cpp STT) Recording / Transcribing Strip */}
      {(sttRecording || sttTranscribing) && (
        <div
          data-stt-recording-bar=""
          className="fyby-inset-well wool-host relative mb-2 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-ruby-bright/55 px-3 py-2 text-xs text-ink-primary"
        >
          <WoolSurface />
          <div className="relative flex items-center gap-2">
            <span
              className={`h-2.5 w-2.5 rounded-full ${
                sttRecording ? 'animate-pulse bg-ruby-bright' : 'animate-pulse bg-gold'
              }`}
              aria-hidden="true"
            />
            <span className="font-semibold">
              {sttTranscribing
                ? isRtl
                  ? 'در حال تبدیل گفتار به متن (whisper.cpp)…'
                  : 'Transcribing offline (whisper.cpp)…'
                : isRtl
                  ? `در حال ضبط صدا (${sttLanguage === 'fa' ? 'فارسی' : sttLanguage === 'en' ? 'انگلیسی' : 'خودکار'})…`
                  : `Recording voice (${sttLanguage.toUpperCase()})…`}
            </span>
            {sttRecording && (
              <span
                dir="ltr"
                className="fyby-tabular-nums bidi-ltr-isolate font-mono text-ui-11 text-ink-muted"
              >
                {formatDigits(
                  `${Math.floor(sttElapsedSec / 60)}:${String(sttElapsedSec % 60).padStart(2, '0')}`,
                  numerals,
                )}
              </span>
            )}
          </div>
          {sttRecording && (
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                id="fyby-stt-finish-btn"
                onClick={() => void handleToggleVoiceDictation()}
                className="fyby-velvet-btn rounded-lg px-2.5 py-1 text-ui-11 font-semibold"
              >
                {isRtl ? 'تبدیل به متن' : 'Transcribe'}
              </button>
              <button
                type="button"
                id="fyby-stt-cancel-btn"
                onClick={cancelSttRecording}
                className="fyby-ghost-btn rounded-lg px-2 py-1 text-ui-11 text-ink-secondary"
              >
                {dict.cancel}
              </button>
            </div>
          )}
        </div>
      )}

      {/* Explicit Human-in-the-Loop MCP Tool Approval Banner */}
      <McpApprovalBanner conversationId={activeConversationId} />

      {/* Attached Assistant, Web Search, MCP Tools, Knowledge Base, Images & Files */}
      {(activeAssistant ||
        webSearchEnabled ||
        (mcpEnabledInChat && connectedMcpToolCount > 0) ||
        attachedKnowledge ||
        pendingImages.length > 0 ||
        attachments.length > 0 ||
        ephemeralDocs.length > 0 ||
        extractingFiles.length > 0) && (
        <div data-attachments-bar="" className="mb-2 flex flex-wrap items-center gap-2 px-1">
          {activeAssistant && (
            <span
              data-assistant-pill={activeAssistant.id}
              className="fyby-gold-pill inline-flex max-w-full items-center gap-1.5 rounded-xl px-2.5 py-1 text-ui-11 font-semibold"
            >
              <button
                type="button"
                onClick={() => setActiveModal('assistants')}
                className="inline-flex min-w-0 items-center gap-1.5 text-start focus-visible:outline-none"
                title={isRtl ? 'تغییر دستیار فعال' : 'Switch active assistant'}
              >
                <SparkPersonaIcon size={13} className="shrink-0" />
                <span className="max-w-[165px] truncate">
                  {isRtl ? activeAssistant.nameFa : activeAssistant.name}
                </span>
              </button>
              <button
                type="button"
                onClick={() => setActiveAssistantId(null)}
                aria-label={isRtl ? 'بازگشت به دستیار پیش‌فرض' : 'Reset to default assistant'}
                title={isRtl ? 'بازگشت به دستیار پیش‌فرض' : 'Reset to default assistant'}
                className="fyby-ghost-btn ms-0.5 inline-flex h-4 w-4 shrink-0 items-center justify-center rounded opacity-80 hover:opacity-100"
              >
                <CloseIcon size={11} />
              </button>
            </span>
          )}

          {webSearchEnabled && (
            <span
              data-websearch-pill="true"
              className="fyby-teal-pill inline-flex items-center gap-1.5 rounded-xl px-2.5 py-1 text-ui-11 font-semibold"
            >
              <GlobeIcon size={13} className="shrink-0" />
              <span>{isRtl ? 'جستجوی وب فعال' : 'Web Search ON'}</span>
              <button
                type="button"
                onClick={() => setWebSearchEnabled(false)}
                aria-label={isRtl ? 'خاموش کردن جستجوی وب' : 'Disable web search'}
                className="fyby-ghost-btn ms-0.5 inline-flex h-4 w-4 shrink-0 items-center justify-center rounded opacity-80 hover:opacity-100"
              >
                <CloseIcon size={11} />
              </button>
            </span>
          )}

          {mcpEnabledInChat && connectedMcpToolCount > 0 && (
            <span
              data-mcp-pill="true"
              className="fyby-gold-pill inline-flex items-center gap-1.5 rounded-xl px-2.5 py-1 text-ui-11 font-semibold"
            >
              <button
                type="button"
                onClick={() => setActiveModal('mcp')}
                className="inline-flex items-center gap-1.5 focus-visible:outline-none"
              >
                <McpPlugIcon size={13} className="shrink-0" />
                <span>
                  {isRtl
                    ? `MCP · ${formatDigits(connectedMcpToolCount, numerals)} ابزار`
                    : `MCP · ${connectedMcpToolCount} tools`}
                </span>
              </button>
              <button
                type="button"
                onClick={() => setMcpEnabledInChat(false)}
                aria-label={isRtl ? 'غیرفعال‌سازی ابزارهای MCP در چت' : 'Disable MCP tools in chat'}
                className="fyby-ghost-btn ms-0.5 inline-flex h-4 w-4 shrink-0 items-center justify-center rounded opacity-80 hover:opacity-100"
              >
                <CloseIcon size={11} />
              </button>
            </span>
          )}

          {attachedKnowledge && (
            <span
              data-knowledge-pill={attachedKnowledge.id}
              className="fyby-teal-pill inline-flex max-w-full items-center gap-1.5 rounded-xl px-2.5 py-1 text-ui-11 font-semibold"
            >
              <button
                type="button"
                onClick={() => setActiveModal('knowledge')}
                className="inline-flex min-w-0 items-center gap-1.5 text-start focus-visible:outline-none"
                title={isRtl ? 'مدیریت دانش محلی متصل‌شده' : 'Manage attached local knowledge'}
              >
                <KnowledgeBookIcon size={13} className="shrink-0" />
                <span className="max-w-[165px] truncate">{attachedKnowledge.name}</span>
                <span className="fyby-tabular-nums text-ui-10 opacity-80">
                  · {formatDigits(attachedKnowledge.documentCount, numerals)}{' '}
                  {isRtl ? 'سند' : 'docs'}
                </span>
              </button>
              <button
                type="button"
                onClick={() => void setConversationKnowledgeCollection(activeConversationId, null)}
                aria-label={
                  isRtl ? `قطع اتصال ${attachedKnowledge.name}` : `Detach ${attachedKnowledge.name}`
                }
                title={isRtl ? 'قطع اتصال اسناد محلی' : 'Detach knowledge collection'}
                className="fyby-ghost-btn ms-0.5 inline-flex h-4 w-4 shrink-0 items-center justify-center rounded opacity-80 hover:opacity-100"
              >
                <CloseIcon size={11} />
              </button>
            </span>
          )}

          {pendingImages.map((img) => (
            <span
              key={img.id}
              data-image-chip={img.fileName}
              className="fyby-inset-well group inline-flex max-w-full items-center gap-2 rounded-xl border border-gold-hairline/60 p-1 pe-2 text-ui-11 text-ink-primary shadow-sm"
            >
              <img
                src={img.dataUrl}
                alt={img.fileName}
                className="h-10 w-10 shrink-0 rounded-lg border border-border-subtle/80 object-cover"
              />
              <span className="min-w-0 flex flex-col">
                <span
                  dir="ltr"
                  className="bidi-ltr-isolate max-w-[140px] truncate font-mono text-ui-10-5 font-semibold leading-tight"
                  title={img.fileName}
                >
                  {img.fileName}
                </span>
                <span className="fyby-tabular-nums mt-0.5 text-ui-9-5 text-ink-muted">
                  {img.width && img.height
                    ? `${formatDigits(img.width, numerals)}×${formatDigits(img.height, numerals)} · `
                    : ''}
                  {formatAttachmentSize(img.sizeBytes, locale, numerals)}
                </span>
              </span>
              <button
                type="button"
                onClick={() => removePendingImage(img.id)}
                aria-label={`${dict.removeAttachment}: ${img.fileName}`}
                title={dict.removeAttachment}
                className="fyby-ghost-btn ms-0.5 inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-md text-ink-muted hover:text-ink-primary"
              >
                <CloseIcon size={11} />
              </button>
            </span>
          ))}

          {extractingFiles.map((fileName, idx) => (
            <span
              // biome-ignore lint/suspicious/noArrayIndexKey: concurrent extractions may share a basename
              key={`extracting-${fileName}-${idx}`}
              data-extracting-chip={fileName}
              role="status"
              aria-live="polite"
              className="fyby-inset-well inline-flex max-w-full items-center gap-1.5 rounded-xl border border-gold-hairline/55 px-2.5 py-1 text-ui-11 text-ink-secondary"
            >
              <span
                aria-hidden="true"
                className="inline-block h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-gold border-t-transparent"
              />
              <span
                dir="ltr"
                className="bidi-ltr-isolate max-w-[150px] truncate font-mono font-semibold text-ink-primary"
                title={fileName}
              >
                {fileName}
              </span>
              <span className="text-ui-10 text-ink-muted">{dict.extractingDocument}</span>
            </span>
          ))}

          {ephemeralDocs.map((doc) => (
            <span
              key={doc.id}
              data-retrieval-chip={doc.fileName}
              data-doc-mode="retrieval"
              className="fyby-teal-pill inline-flex max-w-full items-center gap-1.5 rounded-xl px-2.5 py-1 text-ui-11 font-semibold"
            >
              <KnowledgeBookIcon size={13} className="shrink-0" />
              <span
                dir="ltr"
                className="bidi-ltr-isolate max-w-[155px] truncate font-mono font-semibold"
                title={doc.fileName}
              >
                {doc.fileName}
              </span>
              <span
                data-doc-mode-badge="retrieval"
                className="rounded-md bg-turquoise/20 px-1.5 py-0.5 text-ui-9-5 font-semibold"
              >
                {dict.documentModeRetrieval}
              </span>
              <span className="fyby-tabular-nums text-ui-10 opacity-80">
                {formatAttachmentSize(doc.sizeBytes, locale, numerals)} ·{' '}
                {formatDigits(doc.sectionCount, numerals)} {dict.sectionsUnit}
              </span>
              <button
                type="button"
                onClick={() => void removeEphemeralDocument(activeConversationId, doc.id)}
                aria-label={`${dict.removeAttachment}: ${doc.fileName}`}
                title={dict.removeAttachment}
                className="fyby-ghost-btn ms-0.5 inline-flex h-4 w-4 shrink-0 items-center justify-center rounded opacity-80 hover:opacity-100"
              >
                <CloseIcon size={11} />
              </button>
            </span>
          ))}

          {attachments.map((file) => (
            <span
              key={file.id}
              data-attachment-chip={file.name}
              data-doc-mode={file.mode}
              data-pasted-chip={file.isPastedText ? 'true' : undefined}
              className="fyby-inset-well inline-flex max-w-full items-center gap-1.5 rounded-xl border border-gold-hairline/55 px-2.5 py-1 text-ui-11 text-ink-primary"
            >
              <PackUiIcon name="attachment" size={12} />
              <span
                dir="ltr"
                className="bidi-ltr-isolate max-w-[160px] truncate font-mono font-semibold"
                title={file.name}
              >
                {file.name}
              </span>
              {file.mode === 'inline' && (
                <span
                  data-doc-mode-badge="inline"
                  className="rounded-md border border-gold-hairline/60 bg-gold-glow px-1.5 py-0.5 text-ui-9-5 font-semibold text-gold"
                >
                  {dict.documentModeFullText}
                </span>
              )}
              <span className="fyby-tabular-nums text-ui-10 text-ink-muted">
                {formatAttachmentSize(file.sizeBytes, locale, numerals)} ·{' '}
                {formatDigits(file.lineCount, numerals)} {dict.linesUnit}
              </span>
              {file.isPastedText && (
                <button
                  type="button"
                  onClick={() => handlePasteInlineAttachment(file)}
                  className="fyby-ghost-btn rounded-md border border-border-subtle px-1.5 py-0.5 text-ui-10 font-semibold text-gold hover:text-gold-bright"
                >
                  {dict.pasteInline}
                </button>
              )}
              <button
                type="button"
                onClick={() => setAttachments((prev) => prev.filter((a) => a.id !== file.id))}
                aria-label={`${dict.removeAttachment}: ${file.name}`}
                title={dict.removeAttachment}
                className="fyby-ghost-btn ms-0.5 inline-flex h-4 w-4 items-center justify-center rounded text-ink-muted hover:text-ink-primary"
              >
                <CloseIcon size={11} />
              </button>
            </span>
          ))}

          {showLocalVisionWarning && (
            <div
              data-vision-warning=""
              className="inline-flex flex-wrap items-center gap-2 rounded-xl border border-gold-active bg-gold-glow px-2.5 py-1 text-ui-10-5 text-ink-primary"
            >
              <span>
                {isRtl
                  ? 'مدل محلی فعلی بدون فایل بینایی (mmproj) بارگذاری شده است.'
                  : 'Active local model has no vision projector (mmproj) loaded.'}
              </span>
              <button
                type="button"
                onClick={() => setActiveModal('models')}
                className="fyby-gold-pill rounded-md px-2 py-0.5 text-ui-10 font-semibold"
              >
                {dict.openModels}
              </button>
            </div>
          )}
        </div>
      )}

      {/* Hidden File Picker for Images + PDF / DOCX + Text / Code / Markdown / JSON / CSV */}
      <input
        ref={fileInputRef}
        id="fyby-attach-input"
        type="file"
        multiple
        accept="image/png,image/jpeg,image/webp,image/gif,application/pdf,application/vnd.openxmlformats-officedocument.wordprocessingml.document,.png,.jpg,.jpeg,.webp,.gif,.pdf,.docx,.txt,.md,.markdown,.json,.jsonl,.csv,.tsv,.yaml,.yml,.toml,.xml,.html,.css,.js,.jsx,.ts,.tsx,.py,.rs,.go,.java,.c,.h,.cpp,.hpp,.cs,.sh,.ps1,.sql,.log,text/*"
        onChange={handleFileInputChange}
        className="hidden"
      />

      {/* Astra Stitched Carpet Composer Deck + Drag-and-Drop Support */}
      {/* biome-ignore lint/a11y/noStaticElementInteractions: drag-and-drop dropzone wrapper; keyboard upload uses the attach button */}
      <div
        onDragEnter={handleDragEnter}
        onDragOver={handleDragOver}
        onDragLeave={handleDragLeave}
        onDrop={handleDrop}
        data-drag-over={isDragOver ? 'true' : undefined}
        className={`studio-composer surface-instrument ${
          isDragOver ? 'ring-2 ring-turquoise-bright/80' : ''
        }`}
      >
        {/* Drag-and-Drop Overlay */}
        {isDragOver && (
          <div className="pointer-events-none absolute inset-0 z-20 flex items-center justify-center rounded-2xl border-2 border-dashed border-turquoise-bright bg-surface/90 backdrop-blur-sm">
            <div className="flex items-center gap-2 text-xs font-bold text-turquoise-bright">
              <PackUiIcon name="attachment" size={16} />
              <span>{dict.dropFilesHere}</span>
            </div>
          </div>
        )}

        <textarea
          id="fyby-composer-input"
          ref={textareaRef}
          dir={text ? 'auto' : isRtl ? 'rtl' : 'ltr'}
          rows={1}
          value={text}
          onChange={(e) => handleTextChange(e.target.value)}
          onKeyDown={handleKeyDown}
          onPaste={handlePaste}
          aria-label={placeholderText}
          placeholder={placeholderText}
          aria-describedby="composer-keys"
        />

        <span id="composer-keys" className="sr-only">
          {sendKey === 'ctrl-enter'
            ? isRtl
              ? 'Ctrl+Enter برای ارسال، Enter برای خط جدید'
              : 'Ctrl+Enter to send. Enter for a new line.'
            : isRtl
              ? 'Enter برای ارسال، Shift+Enter برای خط جدید'
              : 'Enter to send. Shift+Enter for a new line.'}
        </span>

        {/* Compact Unboxed Utility Controls & Context Meter */}
        <div data-composer-tools="" className="flex shrink-0 items-center gap-0.5">
          <button
            type="button"
            id="fyby-templates-btn"
            onClick={() => {
              slashTriggeredRef.current = false;
              setTemplatesOpen((prev) => !prev);
            }}
            aria-expanded={templatesOpen}
            aria-haspopup="dialog"
            aria-controls={templatesOpen ? 'fyby-templates-popover' : undefined}
            data-active={templatesOpen ? 'true' : undefined}
            aria-label={dict.promptTemplates}
            title={`${dict.promptTemplates} (/)`}
            className={`inline-flex h-7 w-7 items-center justify-center rounded-lg transition-opacity ${
              templatesOpen ? 'text-gold opacity-100' : 'opacity-90 hover:opacity-100'
            }`}
          >
            <PackUiIcon name="prompt-template" size={18} />
          </button>

          <button
            type="button"
            id="fyby-mic-btn"
            disabled={sttTranscribing}
            data-recording={sttRecording ? 'true' : undefined}
            onClick={() => void handleToggleVoiceDictation()}
            aria-pressed={sttRecording}
            aria-label={
              sttRecording
                ? isRtl
                  ? 'پایان ضبط و تبدیل به متن'
                  : 'Stop recording and transcribe'
                : isRtl
                  ? 'دیکته صوتی آفلاین (whisper.cpp)'
                  : 'Offline voice input (whisper.cpp)'
            }
            title={
              sttRecording
                ? isRtl
                  ? 'پایان ضبط و تبدیل به متن'
                  : 'Stop recording and transcribe'
                : isRtl
                  ? 'دیکته صوتی آفلاین فارسی (whisper.cpp)'
                  : 'Offline Persian & English voice dictation (whisper.cpp)'
            }
            className={`relative inline-flex h-7 w-7 items-center justify-center rounded-lg transition-opacity ${
              sttRecording
                ? 'text-ruby-bright opacity-100'
                : sttTranscribing
                  ? 'animate-pulse text-gold opacity-100'
                  : 'opacity-90 hover:opacity-100'
            }`}
          >
            <MicIcon size={18} />
          </button>

          <button
            type="button"
            id="fyby-assistants-btn"
            onClick={() => setActiveModal('assistants')}
            data-active={activeAssistant ? 'true' : undefined}
            aria-label={isRtl ? 'دستیارهای تخصصی و سفارشی' : 'Custom Assistants & Personas'}
            title={
              activeAssistant
                ? `${isRtl ? 'دستیار فعال' : 'Active Assistant'}: ${isRtl ? activeAssistant.nameFa : activeAssistant.name}`
                : isRtl
                  ? 'دستیارهای تخصصی و سفارشی (Ctrl+Shift+A)'
                  : 'Custom Assistants & Personas (Ctrl+Shift+A)'
            }
            className={`relative inline-flex h-7 w-7 items-center justify-center rounded-lg transition-opacity ${
              activeAssistant ? 'text-gold opacity-100' : 'opacity-90 hover:opacity-100'
            }`}
          >
            <SparkPersonaIcon size={18} />
            {activeAssistant && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute end-1 top-1 h-2 w-2 rounded-full bg-gold"
              />
            )}
          </button>

          <button
            type="button"
            id="fyby-mcp-btn"
            onClick={() => setActiveModal('mcp')}
            data-active={mcpEnabledInChat && connectedMcpToolCount > 0 ? 'true' : undefined}
            aria-label={isRtl ? 'ابزارهای MCP' : 'MCP Tool Servers'}
            title={
              mcpEnabledInChat && connectedMcpToolCount > 0
                ? isRtl
                  ? `ابزارهای MCP فعال (${formatDigits(connectedMcpToolCount, numerals)} ابزار)`
                  : `MCP Tools Active (${connectedMcpToolCount} tools)`
                : isRtl
                  ? 'مدیریت ابزارهای MCP (Ctrl+Shift+T)'
                  : 'Manage MCP Tool Servers (Ctrl+Shift+T)'
            }
            className={`relative inline-flex h-7 w-7 items-center justify-center rounded-lg transition-opacity ${
              mcpEnabledInChat && connectedMcpToolCount > 0
                ? 'text-gold opacity-100'
                : 'opacity-90 hover:opacity-100'
            }`}
          >
            <McpPlugIcon size={18} />
            {mcpEnabledInChat && connectedMcpToolCount > 0 && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute end-1 top-1 h-2 w-2 rounded-full bg-turquoise-bright"
              />
            )}
          </button>

          <button
            type="button"
            id="fyby-websearch-btn"
            onClick={() => setWebSearchEnabled(!webSearchEnabled)}
            aria-pressed={webSearchEnabled}
            data-active={webSearchEnabled ? 'true' : undefined}
            aria-label={isRtl ? 'جستجوی وب حریم‌خصوصی‌محور (اختیاری)' : 'Privacy Web Search (Opt-In)'}
            title={
              webSearchEnabled
                ? isRtl
                  ? 'جستجوی وب برای این پیام فعال است (کلیک برای خاموش کردن)'
                  : 'Privacy Web Search ON for this message (click to disable)'
                : isRtl
                  ? 'جستجوی وب حریم‌خصوصی‌محور (خاموش — ۱۰۰٪ آفلاین)'
                  : 'Privacy Web Search (OFF — 100% offline)'
            }
            className={`relative inline-flex h-7 w-7 items-center justify-center rounded-lg transition-opacity ${
              webSearchEnabled
                ? 'text-turquoise-bright opacity-100'
                : 'opacity-90 hover:opacity-100'
            }`}
          >
            <GlobeIcon size={18} />
            {webSearchEnabled && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute end-1 top-1 h-2 w-2 rounded-full bg-turquoise-bright"
              />
            )}
          </button>

          <button
            type="button"
            id="fyby-knowledge-btn"
            onClick={() => setActiveModal('knowledge')}
            data-active={attachedKnowledge ? 'true' : undefined}
            aria-label={dict.knowledgeBase}
            title={
              attachedKnowledge
                ? `${dict.knowledgeBase}: ${attachedKnowledge.name}`
                : `${dict.knowledgeBase} (Ctrl+Shift+K)`
            }
            className={`relative inline-flex h-7 w-7 items-center justify-center rounded-lg transition-opacity ${
              attachedKnowledge ? 'text-gold opacity-100' : 'opacity-90 hover:opacity-100'
            }`}
          >
            <KnowledgeBookIcon size={18} />
            {attachedKnowledge && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute end-1 top-1 h-2 w-2 rounded-full bg-turquoise-bright"
              />
            )}
          </button>

          <button
            type="button"
            id="fyby-attach-btn"
            onClick={() => fileInputRef.current?.click()}
            aria-label={dict.attachFile}
            title={dict.attachFile}
            className="relative inline-flex h-7 w-7 items-center justify-center rounded-lg opacity-90 transition-opacity hover:opacity-100"
          >
            <PackUiIcon name="attachment" size={18} />
            {totalAttachmentCount > 0 && (
              <span className="fyby-tabular-nums pointer-events-none absolute -end-0.5 -top-0.5 inline-flex min-w-[15px] items-center justify-center rounded-full bg-gold px-1 text-ui-9 font-bold leading-tight text-canvas">
                {formatDigits(totalAttachmentCount, numerals)}
              </span>
            )}
          </button>

          <div
            id="fyby-context-meter"
            data-context-warning={isContextWarning ? 'true' : undefined}
            title={
              isContextWarning
                ? dict.contextWarning
                : `${dict.contextUsage} (${
                    isRtl ? 'شامل پرامپت سیستمی' : 'includes system prompt'
                  }: ~${formatCompactCount(systemPromptTokens, numerals)})`
            }
            className={`fyby-tabular-nums hidden items-center gap-1 rounded-md px-1.5 py-0.5 text-ui-10-5 font-medium sm:inline-flex ${
              isContextCritical
                ? 'text-ruby-bright'
                : isContextWarning
                  ? 'text-gold-bright'
                  : 'opacity-70'
            }`}
          >
            <span dir="ltr" className="bidi-ltr-isolate">
              ~{formatCompactCount(totalEstimatedTokens, numerals)}/
              {formatCompactCount(ctxLimit, numerals)}
            </span>
          </div>
        </div>

        <button
          className="composer-send"
          type="button"
          id={isStreaming ? 'fyby-stop-btn' : 'fyby-send-btn'}
          aria-label={isStreaming ? dict.stop : dict.send}
          title={isStreaming ? dict.stop : dict.send}
          onClick={isStreaming ? () => void cancelGeneration() : () => void handleSubmit()}
          disabled={!isStreaming && !canSend}
        >
          {isStreaming ? (
            <StopIcon size={plain ? 18 : 30} />
          ) : (
            <ComposerSendIcon size={plain ? 19 : 34} />
          )}
        </button>
      </div>
    </div>
  );
}
