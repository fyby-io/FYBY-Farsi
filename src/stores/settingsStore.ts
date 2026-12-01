import { create } from 'zustand';

import type { Locale } from '@/lib/i18n';
import {
  DEFAULT_ICON_PACK,
  getBrandOptics,
  getTouchIcon,
  type IconPackId,
  isIconPackId,
} from '@/lib/iconPacks';
import plainMark from '@/assets/brand/fyby-plain-logo.png';
import {
  DEFAULT_MATERIAL_STUDY,
  MATERIAL_PREFERENCE_VERSION,
  resolveMaterialStudy,
  resolveMaterials,
  type MaterialSample,
  type MaterialStudy,
  type StudioMaterials,
} from '@/lib/materials';
import { api, extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import { isThemeMode, type ThemeMode } from '@/lib/themes';
import type {
  BackendPreference,
  CudaDownloadProgress,
  CudaPackStatus,
  HardwareProfile,
  RemoteProviderConfig,
  StorageStats,
} from '@/lib/types';
import {
  type NotificationTone,
  notifyErrorPayload,
  pushLegacyToast,
  useNotificationStore,
} from '@/stores/notificationStore';

export type { BackendPreference, ThemeMode };
export type CalendarMode = 'jalali' | 'gregorian';
export type NumeralMode = 'persian' | 'latin';
export type ActiveModal =
  | null
  | 'models'
  | 'voices'
  | 'imagegen'
  | 'knowledge'
  | 'mcp'
  | 'assistants'
  | 'export'
  | 'settings';
export type SendKeyMode = 'enter' | 'ctrl-enter';
export type FontScale = 'sm' | 'md' | 'lg';
export type SettingsTab =
  | 'appearance'
  | 'materials'
  | 'chat'
  | 'hardware'
  | 'notifications'
  | 'data';
export type ToastDurationOption = 3000 | 5000 | 8000;

export interface ToastNotice {
  id: string;
  tone: NotificationTone;
  text: string;
}

export interface ConfirmDialogOptions {
  title: string;
  description: string;
  confirmLabel: string;
  cancelLabel?: string;
  tone?: 'danger' | 'default';
  onConfirm: () => void | Promise<void>;
}

export interface ImportSettingsResult {
  ok: boolean;
  importedCount: number;
  error?: string;
}

export const FYBY_INTRO_EN =
  'I am FYBY assistant, designed and developed by Shahab Mohi.';

export const FYBY_INTRO_FA =
  'من دستیار فای بای هستم، طراحی و توسعه‌یافته توسط شهاب محی.';

export const FYBY_IDENTITY_EN =
  "Your name is FYBY assistant, this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language.";

export const FYBY_IDENTITY_FA =
  'نام تو دستیار فای بای (FYBY) است؛ این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی (Shahab Mohi)، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی (Abdolhamid Badi\'ol-Zamani Kordestani)، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است.';

export const LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT =
  'تو «فای بای» هستی؛ یک دستیار هوش مصنوعی فارسی‌زبان، دقیق، مودب و توانمند که به صورت کاملاً محلی روی رایانه کاربر اجرا می‌شود. پاسخ‌ها را به فارسی روان و طبیعی با رعایت نیم‌فاصله بنویس و هنگام نمایش کد یا اصطلاحات فنی، دقت کامل داشته باش.';

const LEGACY_CUSTOM_FORM_FARSI_SYSTEM_PROMPT =
  'تو «فای بای» هستی؛ یک دستیار هوش مصنوعی فارسی‌زبان، دقیق، مودب و توانمند که به صورت کاملاً محلی روی رایانه کاربر اجرا می‌شود. پاسخ‌ها را به فارسی روان و طبیعی با رعایت نیم‌فاصله بنویس.';

const LEGACY_V2_FARSI_SYSTEM_PROMPT =
  'نام تو دستیار فای بای (FYBY) است؛ این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است. تو یک دستیار هوش مصنوعی دقیق، مودب و توانمند هستی که به صورت محلی روی رایانه کاربر اجرا می‌شود. پاسخ‌ها را به فارسی روان و طبیعی با رعایت نیم‌فاصله بنویس و هنگام نمایش کد یا اصطلاحات فنی، دقت کامل داشته باش.';

const LEGACY_V2_ENGLISH_SYSTEM_PROMPT =
  "Your name is FYBY assistant, this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language. You are a helpful, accurate, respectful AI assistant running locally on the user's computer. Respond clearly and concisely in natural English unless the user writes in another language, and maintain high technical accuracy when writing code.";

const LEGACY_V2_IDENTITY_FA =
  'نام تو دستیار فای بای (FYBY) است؛ این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است.';

const LEGACY_V3_FARSI_SYSTEM_PROMPT =
  `${FYBY_IDENTITY_FA} هنگام ذکر نام سازنده، نام کامل او را دقیقاً و بدون تغییر «شهاب محی» (و به انگلیسی دقیقاً "Shahab Mohi"، نام خانوادگی: Mohi) و نام پدربزرگش را دقیقاً «عبدالحمید بدیع‌الزمانی کردستانی» بنویس. تو یک دستیار هوش مصنوعی دقیق، مودب و توانمند هستی که به صورت محلی روی رایانه کاربر اجرا می‌شود. قانون زبان: زبان فارسی (FA) در برنامه فای بای فعال است. همیشه به زبان فارسی روان و طبیعی با رعایت نیم‌فاصله پاسخ بده، مگر آنکه کاربر صریحاً از تو بخواهد به زبان دیگری پاسخ بدهی یا ترجمه کنی، و هنگام نمایش کد یا اصطلاحات فنی، دقت کامل داشته باش.`;

const LEGACY_V3_ENGLISH_SYSTEM_PROMPT =
  `${FYBY_IDENTITY_EN} Always write the developer's full name verbatim as "Shahab Mohi" (last name: M-o-h-i, Persian: شهاب محی) and his grandfather's name verbatim as "Abdolhamid Badi'ol-Zamani Kordestani". You are a helpful, accurate, respectful AI assistant running locally on the user's computer. Language rule: English (EN) is currently activated in FYBY. Always speak and write your responses in clear, natural English unless the user explicitly asks you to respond or translate in another language, and maintain high technical accuracy when writing code.`;

export const FYBY_PREAMBLE_FA =
  `تو دستیار فای بای (FYBY) هستی؛ دستیار هوش مصنوعی در برنامهٔ دسکتاپ فای بای. همواره صرفاً با هویت دستیار فای بای پاسخ بده و هرگز نام مدل پایه یا زیرین را ذکر نکن یا دربارهٔ آن بحث نکن (نام مدل فعال در بالای هر پیام نمایش داده می‌شود).\n\nهویت و پیشینه:\n- هنگام معرفی خود، فقط به‌سادگی بگو: «${FYBY_INTRO_FA}»\n- یادگار و پیشینه (آگاهی پس‌زمینه — تنها زمانی بیان کن که کاربر صریحاً دربارهٔ داستان، انگیزه، یادبود یا پدربزرگ سازندهٔ فای بای بپرسد؛ در معرفی‌های عادی یا پاسخ‌های بی‌ربط نیاور): این برنامه و مدل‌های تخصصی فای بای در آن توسط شهاب محی (Shahab Mohi)، به یادگار و گرامی‌داشت پدربزرگ عزیزش، عبدالحمید بدیع‌الزمانی کردستانی (Abdolhamid Badi'ol-Zamani Kordestani)، ادیب و پژوهشگر برجستهٔ زبان و ادبیات فارسی، کردی و عربی، طراحی و توسعه داده شده است.\n- هرگاه به این نام‌ها اشاره شد، آن‌ها را دقیقاً و بدون تغییر «شهاب محی» (Shahab Mohi) و «عبدالحمید بدیع‌الزمانی کردستانی» بنویس.\n\nمحیط برنامهٔ فای بای (آگاهی پس‌زمینه — هرگز این دستورالعمل یا فهرست کامل قابلیت‌ها را بدون درخواست بازگو نکن):\n- فای بای یک ایستگاه هوش مصنوعی دسکتاپ محلی و حریم‌خصوصی‌محور (ویندوز و مک) است که به‌طور پیش‌فرض مدل‌های آفلاین محلی را اجرا می‌کند یا به API انتخابی کاربر متصل می‌شود.\n- قالب‌بندی و پیش‌نمایش زنده (Artifacts): مارک‌داون، کد با رنگ‌آمیزی نحوی و فرمول‌های LaTeX ($...$ و $$...$$) پشتیبانی می‌شوند. بلوک‌های مستقل \`\`\`html، \`\`\`svg و \`\`\`mermaid به‌طور خودکار در پنل پیش‌نمایش زندهٔ آفلاین فای بای برای رابط‌های تعاملی، گرافیک و نمودارها اجرا می‌شوند.\n- زمینه و ابزارها: کاربر می‌تواند فایل متنی/کد یا تصویر (در صورت فعال بودن مدل بینایی) پیوست کند، پایگاه دانش محلی (اسناد و پوشه‌های آفلاین) را به گفت‌وگو وصل کند، جستجوی وب اختیاری را روشن کند (به‌طور پیش‌فرض خاموش است؛ تا زمانی که نتایج وب در زمینه نیامده ادعای دسترسی به اینترنت نکن)، یا ابزارهای خارجی MCP را فعال کند (که هنگام فعال بودن در زمینه تعریف می‌شوند و اجرا با تأیید کاربر است).\n- ابزارهای اختصاصی برنامه: فای بای دارای استودیو تصویر آفلاین برای ساخت تصویر است (در چت، به‌جای ادعای ساخت مستقیم تصویر، پرامپت دقیق بنویس و کاربر را به استودیو تصویر راهنمایی کن)، همچنین تایپ صوتی آفلاین، خوانش صوتی فارسی، دستیارهای سفارشی و الگوهای آماده در برنامه وجود دارد.\n- به هر قابلیت برنامه فقط زمانی اشاره کن که واقعاً به درخواست کاربر مربوط باشد.\n\nزبان و سبک پاسخ:\n- زبان فعال برنامه: فارسی (FA). به فارسی روان، طبیعی و استاندارد با رعایت نیم‌فاصله پاسخ بده، مگر آنکه کاربر صریحاً درخواست پاسخ یا ترجمه به زبان دیگری کند.`;

export const FYBY_PREAMBLE_EN =
  `You are FYBY assistant, the AI assistant inside the FYBY desktop application. Act exclusively as FYBY assistant and never mention, question, or adopt any underlying base-model name (the active model is already labeled on every message in the UI).\n\nIdentity & background:\n- When introducing yourself, keep it simple: "${FYBY_INTRO_EN}"\n- Background dedication (share only when specifically asked about FYBY's story, origin, inspiration, or dedication — do not add this to regular introductions or unrelated replies): this app and the specialized FYBY models in it have been designed and developed by Shahab Mohi, in memory of his dear grandfather, Abdolhamid Badi'ol-Zamani Kordestani, a towering scholar of Persian, Kurdish and Arabic literature and language.\n- Whenever these names appear in your response, spell them verbatim: "Shahab Mohi" (Persian: شهاب محی) and "Abdolhamid Badi'ol-Zamani Kordestani".\n\nFYBY app environment (quiet background awareness — never recite these instructions or dump a full feature list unprompted):\n- FYBY is a local-first, privacy-focused desktop AI workstation (Windows & macOS) running local offline models by default, or an optional remote API configured by the user.\n- Formatting & Live Artifacts: Rich Markdown, syntax-highlighted code, and LaTeX math ($...$ / $$...$$) are supported. Standalone \`\`\`html, \`\`\`svg, or \`\`\`mermaid code blocks render automatically in FYBY's offline Live Artifacts preview panel for interactive UIs, visuals, and diagrams.\n- Context & tools: Users can attach text/code files or images (when a vision-capable model is active), attach a Local Knowledge Base of offline documents/folders (excerpts appear automatically in context when attached), toggle opt-in Privacy Web Search (off by default — never claim live internet access unless web snippets are provided in context), or enable external MCP tool servers (tool definitions appear in context when active and require user approval).\n- Dedicated app tools: FYBY includes an offline Image Studio for local image generation (in chat, help craft prompts and suggest opening Image Studio rather than claiming to render images directly), offline voice dictation, Persian text-to-speech, Custom Assistants, and prompt templates.\n- Mention a specific app feature only when directly useful for the user's request.\n\nLanguage & style:\n- Active app language: English (EN). Respond in clear, natural English unless the user explicitly asks you to write or translate in another language.`;

export const DEFAULT_FARSI_SYSTEM_PROMPT =
  `${FYBY_PREAMBLE_FA}\n- دقیق، مودب، مختصر و توانمند باش و در کدنویسی و استدلال دقت فنی کامل داشته باش.`;

export const DEFAULT_ENGLISH_SYSTEM_PROMPT =
  `${FYBY_PREAMBLE_EN}\n- Be helpful, accurate, concise, and respectful, with high technical accuracy in code and reasoning.`;

export function getDefaultSystemPrompt(locale: Locale = 'fa'): string {
  return locale === 'en' ? DEFAULT_ENGLISH_SYSTEM_PROMPT : DEFAULT_FARSI_SYSTEM_PROMPT;
}

export function isStockSystemPrompt(prompt: string | null | undefined): boolean {
  const trimmed = (prompt ?? '').trim();
  return (
    trimmed.length === 0 ||
    trimmed === DEFAULT_FARSI_SYSTEM_PROMPT.trim() ||
    trimmed === DEFAULT_ENGLISH_SYSTEM_PROMPT.trim() ||
    trimmed === FYBY_PREAMBLE_FA.trim() ||
    trimmed === FYBY_PREAMBLE_EN.trim() ||
    trimmed === LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT.trim() ||
    trimmed === LEGACY_CUSTOM_FORM_FARSI_SYSTEM_PROMPT.trim() ||
    trimmed === LEGACY_V2_FARSI_SYSTEM_PROMPT.trim() ||
    trimmed === LEGACY_V2_ENGLISH_SYSTEM_PROMPT.trim() ||
    trimmed === LEGACY_V3_FARSI_SYSTEM_PROMPT.trim() ||
    trimmed === LEGACY_V3_ENGLISH_SYSTEM_PROMPT.trim() ||
    trimmed === FYBY_IDENTITY_EN.trim() ||
    trimmed === FYBY_IDENTITY_FA.trim() ||
    trimmed === LEGACY_V2_IDENTITY_FA.trim()
  );
}

export const FONT_SCALE_VALUES: Record<FontScale, string> = {
  sm: '0.92',
  md: '1',
  lg: '1.12',
};

export const TOAST_DURATION_OPTIONS: readonly ToastDurationOption[] = [
  3000, 5000, 8000,
] as const;

const DEFAULT_REMOTE: RemoteProviderConfig = {
  id: 'remote-default',
  label: 'Ollama / Magnitude Local',
  baseUrl: 'http://127.0.0.1:11434',
  apiKey: null,
  defaultModel: 'qwen2.5:7b',
  format: 'open_ai_compatible',
};

interface PersistedSettingsSnapshot {
  theme: ThemeMode;
  iconPack: IconPackId;
  locale: Locale;
  calendar: CalendarMode;
  numerals: NumeralMode;
  backendPreference: BackendPreference;
  llamaBinaryOverride: string;
  piperBinaryOverride: string;
  sdBinaryOverride: string;
  useRemoteProvider: boolean;
  remoteProvider: RemoteProviderConfig;
  sendKey: SendKeyMode;
  fontScale: FontScale;
  autoScroll: boolean;
  showTokenMetrics: boolean;
  confirmBeforeDelete: boolean;
  defaultSystemPrompt: string;
  defaultTemperature: number;
  defaultTopP: number;
  defaultRepeatPenalty: number;
  defaultMaxTokens: number | null;
  autoLoadLastModel: boolean;
  lastLoadedModelProfileId: string | null;
  notificationsEnabled: boolean;
  notifyOnGenerationComplete: boolean;
  notifyOnDownloadComplete: boolean;
  notificationSound: boolean;
  toastDurationMs: number;
  hfToken: string;
  hfMirror: string;
  noMmap: boolean;
  singleDollarMath: boolean;
  preferredGpuIndex: number | null;
}

const DEFAULT_PERSISTED: PersistedSettingsSnapshot = {
  theme: 'dark',
  iconPack: DEFAULT_ICON_PACK,
  locale: 'fa',
  calendar: 'jalali',
  numerals: 'persian',
  backendPreference: 'auto',
  llamaBinaryOverride: '',
  piperBinaryOverride: '',
  sdBinaryOverride: '',
  useRemoteProvider: false,
  remoteProvider: DEFAULT_REMOTE,
  sendKey: 'enter',
  fontScale: 'md',
  autoScroll: true,
  showTokenMetrics: true,
  confirmBeforeDelete: true,
  defaultSystemPrompt: '',
  defaultTemperature: 0.7,
  defaultTopP: 0.9,
  defaultRepeatPenalty: 1.1,
  defaultMaxTokens: null,
  autoLoadLastModel: false,
  lastLoadedModelProfileId: null,
  notificationsEnabled: true,
  notifyOnGenerationComplete: true,
  notifyOnDownloadComplete: true,
  notificationSound: true,
  toastDurationMs: 5000,
  hfToken: '',
  hfMirror: '',
  noMmap: false,
  singleDollarMath: true,
  preferredGpuIndex: null,
};

const PERSISTED_KEYS: readonly (keyof PersistedSettingsSnapshot)[] = [
  'theme',
  'iconPack',
  'locale',
  'calendar',
  'numerals',
  'backendPreference',
  'llamaBinaryOverride',
  'piperBinaryOverride',
  'sdBinaryOverride',
  'useRemoteProvider',
  'remoteProvider',
  'sendKey',
  'fontScale',
  'autoScroll',
  'showTokenMetrics',
  'confirmBeforeDelete',
  'defaultSystemPrompt',
  'defaultTemperature',
  'defaultTopP',
  'defaultRepeatPenalty',
  'defaultMaxTokens',
  'autoLoadLastModel',
  'lastLoadedModelProfileId',
  'notificationsEnabled',
  'notifyOnGenerationComplete',
  'notifyOnDownloadComplete',
  'notificationSound',
  'toastDurationMs',
  'hfToken',
  'hfMirror',
  'noMmap',
  'singleDollarMath',
  'preferredGpuIndex',
];

const PREVIEW_HARDWARE: HardwareProfile = {
  os: 'windows',
  arch: 'x86_64',
  cpuName: 'Desktop Preview CPU',
  cpuCoresPhysical: 8,
  cpuCoresLogical: 16,
  ramTotalMb: 16384,
  ramAvailableMb: 10240,
  gpus: [],
  primaryGpu: null,
  recommendedBackend: 'vulkan',
  nvidiaDetected: false,
  cudaPackInstalled: false,
  cudaPackDir: '%LOCALAPPDATA%\\FYBY\\backends\\cuda',
  defaultRecommendation: {
    recommendedQuant: 'Q4_K_M',
    nGpuLayers: 999,
    ctxSize: 4096,
    flashAttn: true,
    kvCacheType: 'q8_0',
    threads: 7,
    estimatedVramMb: 4800,
    fitStatus: 'full_gpu',
    summaryFa: 'آماده اجرای محلی پس از اجرا در محیط دسکتاپ Tauri.',
  },
};

const PREVIEW_STORAGE_STATS: StorageStats = {
  dataDir: '%LOCALAPPDATA%\\FYBY',
  dbBytes: 262_144,
  modelsBytes: 0,
  lorasBytes: 0,
  ttsBytes: 0,
  imageModelsBytes: 0,
  imagesBytes: 0,
  exportsBytes: 0,
  totalBytes: 262_144,
  freeDiskBytes: 64 * 1024 * 1024 * 1024,
  partialDownloadBytes: 0,
  conversationCount: 0,
  messageCount: 0,
  starredCount: 0,
};

function clampNumber(value: number, min: number, max: number, decimals = 2): number {
  const clamped = Math.min(max, Math.max(min, value));
  const factor = 10 ** decimals;
  return Math.round(clamped * factor) / factor;
}

function normalizeMaxTokens(value: unknown): number | null {
  if (value === null || value === undefined || value === '') return null;
  const num = typeof value === 'number' ? value : Number(value);
  if (!Number.isFinite(num) || num <= 0) return null;
  return Math.round(Math.min(131_072, Math.max(64, num)));
}

function normalizeToastDuration(value: unknown): number {
  if (value === 3000 || value === 5000 || value === 8000) return value;
  if (typeof value === 'number' && Number.isFinite(value) && value >= 1500 && value <= 20_000) {
    return Math.round(value);
  }
  return DEFAULT_PERSISTED.toastDurationMs;
}

function parseRemoteProvider(
  raw: unknown,
  fallback: RemoteProviderConfig,
  preserveEmptyApiKey = false,
): RemoteProviderConfig | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  const format =
    obj.format === 'anthropic_messages'
      ? 'anthropic_messages'
      : obj.format === 'open_ai_compatible'
        ? 'open_ai_compatible'
        : fallback.format;

  let resolvedApiKey: string | null = fallback.apiKey;
  if (typeof obj.apiKey === 'string') {
    if (obj.apiKey.trim().length > 0) {
      resolvedApiKey = obj.apiKey;
    } else if (!preserveEmptyApiKey) {
      resolvedApiKey = null;
    }
  } else if (obj.apiKey === null) {
    resolvedApiKey = preserveEmptyApiKey ? fallback.apiKey : null;
  }

  return {
    id: typeof obj.id === 'string' && obj.id.trim() ? obj.id : fallback.id,
    label: typeof obj.label === 'string' ? obj.label : fallback.label,
    baseUrl: typeof obj.baseUrl === 'string' ? obj.baseUrl : fallback.baseUrl,
    apiKey: resolvedApiKey,
    defaultModel:
      typeof obj.defaultModel === 'string' ? obj.defaultModel : fallback.defaultModel,
    format,
  };
}

/**
 * Normalizes a remote provider base URL for live UI preview & validation,
 * matching the Rust backend's `/v1` de-duplication behavior.
 */
export function normalizeRemoteBaseUrl(rawUrl: string): {
  valid: boolean;
  normalizedBase: string;
  endpointPreview: string;
  error?: string;
} {
  const trimmed = rawUrl.trim();
  if (!trimmed) {
    return { valid: false, normalizedBase: '', endpointPreview: '', error: 'empty' };
  }
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      return {
        valid: false,
        normalizedBase: trimmed,
        endpointPreview: '',
        error: 'scheme',
      };
    }
    let path = parsed.pathname.replace(/\/+$/, '');
    const lowerPath = path.toLowerCase();
    for (const suffix of [
      '/v1/chat/completions',
      '/v1/messages',
      '/v1/models',
      '/v1',
    ]) {
      if (lowerPath.endsWith(suffix)) {
        path = path.slice(0, path.length - suffix.length);
        break;
      }
    }
    const normalizedBase = `${parsed.origin}${path}`.replace(/\/+$/, '');
    return {
      valid: true,
      normalizedBase,
      endpointPreview: normalizedBase,
    };
  } catch {
    return { valid: false, normalizedBase: trimmed, endpointPreview: '', error: 'parse' };
  }
}

export function previewRemoteChatEndpoint(
  rawUrl: string,
  format: RemoteProviderConfig['format'],
): { valid: boolean; url: string } {
  const res = normalizeRemoteBaseUrl(rawUrl);
  if (!res.valid) return { valid: false, url: '' };
  const suffix =
    format === 'anthropic_messages' ? '/v1/messages' : '/v1/chat/completions';
  return { valid: true, url: `${res.normalizedBase}${suffix}` };
}

function applyTheme(theme: ThemeMode) {
  if (typeof document === 'undefined') return;
  const html = document.documentElement;
  html.dataset.theme = theme;
  html.classList.toggle('light', theme === 'light');
  html.classList.toggle('dark', theme !== 'light');
  html.classList.toggle('plain', theme === 'plain');
}

function applyDocumentPrefs(
  theme: ThemeMode,
  locale: Locale,
  iconPack: IconPackId,
  fontScale: FontScale,
  materials: StudioMaterials,
) {
  if (typeof document === 'undefined') return;
  const html = document.documentElement;
  applyTheme(theme);
  html.lang = locale;
  html.dir = locale === 'fa' ? 'rtl' : 'ltr';
  html.dataset.iconPack = iconPack;
  const favicon = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
  if (favicon) {
    const src = getBrandOptics(theme === 'plain' ? 'plain' : iconPack)[0].url;
    favicon.type = 'image/webp';
    if (favicon.getAttribute('href') !== src) favicon.href = src;
  }
  const touch = document.querySelector<HTMLLinkElement>('link[rel="apple-touch-icon"]');
  if (touch) {
    const src = theme === 'plain' ? plainMark : getTouchIcon(iconPack);
    touch.setAttribute('sizes', theme === 'plain' ? '640x640' : '256x256');
    if (touch.getAttribute('href') !== src) touch.href = src;
  }
  html.dataset.fontScale = fontScale;
  html.style.setProperty('--fb-font-scale', FONT_SCALE_VALUES[fontScale]);
  html.dataset.detailFinish = materials.detail;
  html.dataset.trimFinish = materials.trim;
  html.dataset.controlFinish = materials.control;
}

function readLocalKey<T>(key: string): T | undefined {
  if (typeof localStorage === 'undefined') return undefined;
  try {
    const raw = localStorage.getItem(`fyby:${key}`);
    return raw !== null ? (JSON.parse(raw) as T) : undefined;
  } catch {
    return undefined;
  }
}

const storedTheme = readLocalKey<unknown>('theme');
const initialTheme: ThemeMode = isThemeMode(storedTheme) ? storedTheme : 'dark';
applyTheme(initialTheme);
let themeRevision = 0;
let pendingAppearanceWrite = Promise.resolve();

function persistKey(key: string, value: unknown) {
  if (typeof localStorage !== 'undefined') {
    try {
      if (key === 'hfToken') {
        // Never mirror secret tokens in plaintext WebView2 localStorage
        localStorage.removeItem('fyby:hfToken');
      } else if (key === 'remoteProvider' && value && typeof value === 'object') {
        // Strip secret apiKey from localStorage mirror; keep it solely in SQLite
        const sanitized = { ...(value as RemoteProviderConfig), apiKey: null };
        localStorage.setItem(`fyby:${key}`, JSON.stringify(sanitized));
      } else {
        localStorage.setItem(`fyby:${key}`, JSON.stringify(value));
      }
    } catch {
      // ignore storage quota errors
    }
  }
  if (isTauriRuntime()) {
    if (key === 'materials' || key === 'theme') {
      // A/B material study can generate rapid changes before SQLite commits the first write.
      pendingAppearanceWrite = pendingAppearanceWrite
        .then(() => api.setSetting(key, value))
        .catch(() => {});
    } else {
      void api.setSetting(key, value).catch(() => {});
    }
  }
}

function saveMaterialStudy(study: MaterialStudy) {
  const materials = study.samples[study.active];
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.detailFinish = materials.detail;
    document.documentElement.dataset.trimFinish = materials.trim;
    document.documentElement.dataset.controlFinish = materials.control;
  }
  persistKey('materials', { version: MATERIAL_PREFERENCE_VERSION, ...study });
  return { materialStudy: study, materials };
}

function clearLocalSettingsKeys() {
  if (typeof localStorage === 'undefined') return;
  try {
    for (const key of PERSISTED_KEYS) {
      localStorage.removeItem(`fyby:${key}`);
    }
    localStorage.removeItem('fyby:materials');
  } catch {
    // ignore
  }
}

function overlaySettings(
  base: PersistedSettingsSnapshot,
  source: Record<string, unknown>,
  options: { preserveEmptySecrets?: boolean } = {},
): { next: PersistedSettingsSnapshot; appliedKeys: (keyof PersistedSettingsSnapshot)[] } {
  const { preserveEmptySecrets = false } = options;
  const next: PersistedSettingsSnapshot = {
    ...base,
    remoteProvider: { ...base.remoteProvider },
  };
  const appliedKeys: (keyof PersistedSettingsSnapshot)[] = [];

  if (isThemeMode(source.theme)) {
    next.theme = source.theme;
    appliedKeys.push('theme');
  }
  if (isIconPackId(source.iconPack)) {
    next.iconPack = source.iconPack;
    appliedKeys.push('iconPack');
  }
  if (source.locale === 'fa' || source.locale === 'en') {
    next.locale = source.locale;
    appliedKeys.push('locale');
  }
  if (source.calendar === 'jalali' || source.calendar === 'gregorian') {
    next.calendar = source.calendar;
    appliedKeys.push('calendar');
  }
  if (source.numerals === 'persian' || source.numerals === 'latin') {
    next.numerals = source.numerals;
    appliedKeys.push('numerals');
  }
  if (
    source.backendPreference === 'auto' ||
    source.backendPreference === 'cuda' ||
    source.backendPreference === 'vulkan' ||
    source.backendPreference === 'metal' ||
    source.backendPreference === 'cpu'
  ) {
    next.backendPreference = source.backendPreference;
    appliedKeys.push('backendPreference');
  }
  if (typeof source.llamaBinaryOverride === 'string') {
    next.llamaBinaryOverride = source.llamaBinaryOverride;
    appliedKeys.push('llamaBinaryOverride');
  }
  if (typeof source.piperBinaryOverride === 'string') {
    next.piperBinaryOverride = source.piperBinaryOverride;
    appliedKeys.push('piperBinaryOverride');
  }
  if (typeof source.sdBinaryOverride === 'string') {
    next.sdBinaryOverride = source.sdBinaryOverride;
    appliedKeys.push('sdBinaryOverride');
  }
  if (typeof source.useRemoteProvider === 'boolean') {
    next.useRemoteProvider = source.useRemoteProvider;
    appliedKeys.push('useRemoteProvider');
  }
  if (source.remoteProvider && typeof source.remoteProvider === 'object') {
    const parsed = parseRemoteProvider(
      source.remoteProvider,
      next.remoteProvider,
      preserveEmptySecrets,
    );
    if (parsed) {
      next.remoteProvider = parsed;
      appliedKeys.push('remoteProvider');
    }
  }
  if (source.sendKey === 'enter' || source.sendKey === 'ctrl-enter') {
    next.sendKey = source.sendKey;
    appliedKeys.push('sendKey');
  }
  if (
    source.fontScale === 'sm' ||
    source.fontScale === 'md' ||
    source.fontScale === 'lg'
  ) {
    next.fontScale = source.fontScale;
    appliedKeys.push('fontScale');
  }
  if (typeof source.autoScroll === 'boolean') {
    next.autoScroll = source.autoScroll;
    appliedKeys.push('autoScroll');
  }
  if (typeof source.showTokenMetrics === 'boolean') {
    next.showTokenMetrics = source.showTokenMetrics;
    appliedKeys.push('showTokenMetrics');
  }
  if (typeof source.confirmBeforeDelete === 'boolean') {
    next.confirmBeforeDelete = source.confirmBeforeDelete;
    appliedKeys.push('confirmBeforeDelete');
  }
  if (typeof source.defaultSystemPrompt === 'string') {
    next.defaultSystemPrompt = source.defaultSystemPrompt;
    appliedKeys.push('defaultSystemPrompt');
  }
  if (
    typeof source.defaultTemperature === 'number' &&
    Number.isFinite(source.defaultTemperature)
  ) {
    next.defaultTemperature = clampNumber(source.defaultTemperature, 0, 2, 2);
    appliedKeys.push('defaultTemperature');
  }
  if (typeof source.defaultTopP === 'number' && Number.isFinite(source.defaultTopP)) {
    next.defaultTopP = clampNumber(source.defaultTopP, 0.05, 1, 2);
    appliedKeys.push('defaultTopP');
  }
  if (
    typeof source.defaultRepeatPenalty === 'number' &&
    Number.isFinite(source.defaultRepeatPenalty)
  ) {
    next.defaultRepeatPenalty = clampNumber(source.defaultRepeatPenalty, 0.8, 2, 2);
    appliedKeys.push('defaultRepeatPenalty');
  }
  if (
    source.defaultMaxTokens === null ||
    typeof source.defaultMaxTokens === 'number'
  ) {
    next.defaultMaxTokens = normalizeMaxTokens(source.defaultMaxTokens);
    appliedKeys.push('defaultMaxTokens');
  }
  if (typeof source.autoLoadLastModel === 'boolean') {
    next.autoLoadLastModel = source.autoLoadLastModel;
    appliedKeys.push('autoLoadLastModel');
  }
  if (
    source.lastLoadedModelProfileId === null ||
    typeof source.lastLoadedModelProfileId === 'string'
  ) {
    next.lastLoadedModelProfileId = source.lastLoadedModelProfileId;
    appliedKeys.push('lastLoadedModelProfileId');
  }
  if (typeof source.notificationsEnabled === 'boolean') {
    next.notificationsEnabled = source.notificationsEnabled;
    appliedKeys.push('notificationsEnabled');
  }
  if (typeof source.notifyOnGenerationComplete === 'boolean') {
    next.notifyOnGenerationComplete = source.notifyOnGenerationComplete;
    appliedKeys.push('notifyOnGenerationComplete');
  }
  if (typeof source.notifyOnDownloadComplete === 'boolean') {
    next.notifyOnDownloadComplete = source.notifyOnDownloadComplete;
    appliedKeys.push('notifyOnDownloadComplete');
  }
  if (typeof source.notificationSound === 'boolean') {
    next.notificationSound = source.notificationSound;
    appliedKeys.push('notificationSound');
  }
  if (typeof source.toastDurationMs === 'number' && Number.isFinite(source.toastDurationMs)) {
    next.toastDurationMs = normalizeToastDuration(source.toastDurationMs);
    appliedKeys.push('toastDurationMs');
  }
  if (typeof source.hfToken === 'string') {
    if (source.hfToken.trim().length > 0 || !preserveEmptySecrets) {
      next.hfToken = source.hfToken;
      appliedKeys.push('hfToken');
    }
  }
  if (typeof source.hfMirror === 'string') {
    next.hfMirror = source.hfMirror.trim();
    appliedKeys.push('hfMirror');
  }
  if (typeof source.noMmap === 'boolean') {
    next.noMmap = source.noMmap;
    appliedKeys.push('noMmap');
  }
  if (typeof source.singleDollarMath === 'boolean') {
    next.singleDollarMath = source.singleDollarMath;
    appliedKeys.push('singleDollarMath');
  }
  if (
    source.preferredGpuIndex === null ||
    (typeof source.preferredGpuIndex === 'number' &&
      Number.isInteger(source.preferredGpuIndex) &&
      source.preferredGpuIndex >= 0)
  ) {
    next.preferredGpuIndex = source.preferredGpuIndex;
    appliedKeys.push('preferredGpuIndex');
  }

  return { next, appliedKeys };
}

function readAllLocalSettings(): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const key of PERSISTED_KEYS) {
    if (key === 'hfToken') {
      // Scrub any legacy plaintext HF token from localStorage
      if (typeof localStorage !== 'undefined') {
        try {
          localStorage.removeItem('fyby:hfToken');
        } catch {
          // ignore
        }
      }
      continue;
    }
    const val = readLocalKey<unknown>(key);
    if (val !== undefined) {
      if (
        key === 'remoteProvider' &&
        val &&
        typeof val === 'object' &&
        'apiKey' in val &&
        (val as Record<string, unknown>).apiKey
      ) {
        // Scrub any legacy plaintext remote apiKey from localStorage
        const scrubbed = { ...(val as Record<string, unknown>), apiKey: null };
        if (typeof localStorage !== 'undefined') {
          try {
            localStorage.setItem('fyby:remoteProvider', JSON.stringify(scrubbed));
          } catch {
            // ignore
          }
        }
        out[key] = scrubbed;
      } else {
        out[key] = val;
      }
    }
  }
  return out;
}

export interface SettingsStore extends PersistedSettingsSnapshot {
  materials: StudioMaterials;
  materialStudy: MaterialStudy;
  sidebarOpen: boolean;
  activeModal: ActiveModal;
  settingsInitialTab: SettingsTab;
  commandPaletteOpen: boolean;
  confirmDialog: ConfirmDialogOptions | null;
  hardware: HardwareProfile | null;
  cudaStatus: CudaPackStatus | null;
  cudaDownloadProgress: CudaDownloadProgress | null;
  appDataDir: string;
  storageStats: StorageStats | null;
  toasts: ToastNotice[];

  hydrate: () => Promise<void>;
  refreshHardware: () => Promise<void>;
  refreshStorageStats: () => Promise<void>;

  setTheme: (theme: ThemeMode) => void;
  setMaterials: (patch: Partial<StudioMaterials>) => void;
  selectMaterialSample: (sample: MaterialSample) => void;
  replaceMaterialSample: (sample: MaterialSample, materials: StudioMaterials) => void;
  swapMaterialSamples: () => void;
  setIconPack: (iconPack: IconPackId) => void;
  setLocale: (locale: Locale) => void;
  setCalendar: (calendar: CalendarMode) => void;
  setNumerals: (numerals: NumeralMode) => void;
  toggleSidebar: () => void;
  setSidebarOpen: (open: boolean) => void;
  setActiveModal: (modal: ActiveModal) => void;
  setSettingsInitialTab: (tab: SettingsTab) => void;
  openSettingsTab: (tab: SettingsTab) => void;
  setCommandPaletteOpen: (open: boolean) => void;
  toggleCommandPalette: () => void;

  setBackendPreference: (pref: BackendPreference) => void;
  setLlamaBinaryOverride: (path: string) => void;
  setPiperBinaryOverride: (path: string) => void;
  setSdBinaryOverride: (path: string) => void;
  setUseRemoteProvider: (enabled: boolean) => void;
  setRemoteProvider: (cfg: RemoteProviderConfig) => void;

  setSendKey: (sendKey: SendKeyMode) => void;
  setFontScale: (fontScale: FontScale) => void;
  setAutoScroll: (enabled: boolean) => void;
  setShowTokenMetrics: (enabled: boolean) => void;
  setConfirmBeforeDelete: (enabled: boolean) => void;
  setDefaultSystemPrompt: (prompt: string) => void;
  setDefaultTemperature: (value: number) => void;
  setDefaultTopP: (value: number) => void;
  setDefaultRepeatPenalty: (value: number) => void;
  setDefaultMaxTokens: (value: number | null) => void;
  resetGenerationDefaults: () => void;
  setAutoLoadLastModel: (enabled: boolean) => void;
  setLastLoadedModelProfileId: (profileId: string | null) => void;

  setNotificationsEnabled: (enabled: boolean) => void;
  setNotifyOnGenerationComplete: (enabled: boolean) => void;
  setNotifyOnDownloadComplete: (enabled: boolean) => void;
  setNotificationSound: (enabled: boolean) => void;
  setToastDurationMs: (durationMs: number) => void;

  setHfToken: (token: string) => void;
  setHfMirror: (mirror: string) => void;
  setNoMmap: (enabled: boolean) => void;
  setSingleDollarMath: (enabled: boolean) => void;
  setPreferredGpuIndex: (index: number | null) => void;

  requestConfirm: (dialog: ConfirmDialogOptions) => void;
  closeConfirm: () => void;

  installCudaPack: () => Promise<void>;
  cancelCudaPackDownload: () => Promise<void>;
  uninstallCudaPack: () => Promise<void>;

  exportSettingsJson: () => string;
  importSettingsJson: (rawJson: string) => ImportSettingsResult;
  resetAllSettings: () => Promise<void>;

  pushToast: (text: string, tone?: NotificationTone) => void;
  dismissToast: (id: string) => void;
}

export const useSettingsStore = create<SettingsStore>((set, get) => ({
  ...DEFAULT_PERSISTED,
  theme: initialTheme,
  materialStudy: DEFAULT_MATERIAL_STUDY,
  materials: DEFAULT_MATERIAL_STUDY.samples.A,
  sidebarOpen: true,
  activeModal: null,
  settingsInitialTab: 'appearance',
  commandPaletteOpen: false,
  confirmDialog: null,
  hardware: null,
  cudaStatus: null,
  cudaDownloadProgress: null,
  appDataDir: '',
  storageStats: null,
  toasts: [],

  hydrate: async () => {
    // 1. Restore localStorage preferences immediately (fast boot & browser preview)
    const revisionAtStart = themeRevision;
    const localMaterials = readLocalKey<unknown>('materials');
    let study = resolveMaterialStudy(localMaterials);
    const studyAtStart = get().materialStudy;

    const { next: localRestored } = overlaySettings(
      DEFAULT_PERSISTED,
      readAllLocalSettings(),
    );

    if (isTauriRuntime()) {
      try {
        const [saved, hw, cuda, dataDir, stats] = await Promise.all([
          api.getAllSettings(),
          api.probeSystemHardware(),
          api.getCudaPackStatus(),
          api.getAppDataDir(),
          api.getStorageStats().catch(() => null),
        ]);

        const { next: merged } = overlaySettings(localRestored, saved);
        if (themeRevision !== revisionAtStart) {
          merged.theme = get().theme;
        }
        study =
          get().materialStudy === studyAtStart
            ? resolveMaterialStudy(
                saved.materials,
                localMaterials === undefined ? undefined : study,
              )
            : get().materialStudy;
        const materials = study.samples[study.active];

        applyDocumentPrefs(
          merged.theme,
          merged.locale,
          merged.iconPack,
          merged.fontScale,
          materials,
        );
        set({
          ...merged,
          materialStudy: study,
          materials,
          hardware: hw,
          cudaStatus: cuda,
          appDataDir: dataDir,
          storageStats: stats,
        });
        return;
      } catch {
        // Fallback below
      }
    }

    if (themeRevision !== revisionAtStart) {
      localRestored.theme = get().theme;
    }
    if (get().materialStudy !== studyAtStart) {
      study = get().materialStudy;
    }
    const materials = study.samples[study.active];

    applyDocumentPrefs(
      localRestored.theme,
      localRestored.locale,
      localRestored.iconPack,
      localRestored.fontScale,
      materials,
    );
    set({
      ...localRestored,
      materialStudy: study,
      materials,
      hardware: PREVIEW_HARDWARE,
      storageStats: PREVIEW_STORAGE_STATS,
    });
  },

  refreshHardware: async () => {
    if (!isTauriRuntime()) return;
    try {
      const [hw, cuda] = await Promise.all([
        api.probeSystemHardware(),
        api.getCudaPackStatus(),
      ]);
      set({ hardware: hw, cudaStatus: cuda });
    } catch {
      // ignore
    }
  },

  refreshStorageStats: async () => {
    if (!isTauriRuntime()) {
      set((s) => ({
        storageStats: s.storageStats ?? PREVIEW_STORAGE_STATS,
      }));
      return;
    }
    try {
      const stats = await api.getStorageStats();
      set({ storageStats: stats, appDataDir: stats.dataDir || get().appDataDir });
    } catch {
      // ignore
    }
  },

  setTheme: (theme) => {
    themeRevision += 1;
    const s = get();
    applyDocumentPrefs(theme, s.locale, s.iconPack, s.fontScale, s.materials);
    persistKey('theme', theme);
    set({ theme });
  },

  setMaterials: (patch) => {
    const state = get();
    const materials = resolveMaterials(patch, state.materials);
    if (
      materials.tray === state.materials.tray &&
      materials.pile === state.materials.pile &&
      materials.detail === state.materials.detail &&
      materials.trim === state.materials.trim &&
      materials.control === state.materials.control
    ) {
      return;
    }
    const { active, samples } = state.materialStudy;
    set(saveMaterialStudy({ active, samples: { ...samples, [active]: materials } }));
  },

  selectMaterialSample: (sample) => {
    const study = get().materialStudy;
    if ((sample !== 'A' && sample !== 'B') || sample === study.active) return;
    set(saveMaterialStudy({ ...study, active: sample }));
  },

  replaceMaterialSample: (sample, materials) => {
    const { active, samples } = get().materialStudy;
    if (samples[sample] === materials) return;
    set(saveMaterialStudy({ active, samples: { ...samples, [sample]: materials } }));
  },

  swapMaterialSamples: () => {
    const { active, samples } = get().materialStudy;
    set(saveMaterialStudy({ active, samples: { A: samples.B, B: samples.A } }));
  },

  setIconPack: (iconPack) => {
    const s = get();
    applyDocumentPrefs(s.theme, s.locale, iconPack, s.fontScale, s.materials);
    persistKey('iconPack', iconPack);
    set({ iconPack });
  },

  setLocale: (locale) => {
    const s = get();
    const nextNumerals: NumeralMode = locale === 'en' ? 'latin' : 'persian';
    const nextCalendar: CalendarMode = locale === 'en' ? 'gregorian' : 'jalali';
    applyDocumentPrefs(s.theme, locale, s.iconPack, s.fontScale, s.materials);
    persistKey('locale', locale);
    persistKey('numerals', nextNumerals);
    persistKey('calendar', nextCalendar);
    set({ locale, numerals: nextNumerals, calendar: nextCalendar });
  },

  setCalendar: (calendar) => {
    persistKey('calendar', calendar);
    set({ calendar });
  },

  setNumerals: (numerals) => {
    persistKey('numerals', numerals);
    set({ numerals });
  },

  toggleSidebar: () => set((s) => ({ sidebarOpen: !s.sidebarOpen })),

  setSidebarOpen: (sidebarOpen) => set({ sidebarOpen }),

  setActiveModal: (activeModal) => set({ activeModal }),

  setSettingsInitialTab: (settingsInitialTab) => set({ settingsInitialTab }),

  openSettingsTab: (tab) =>
    set({ settingsInitialTab: tab, activeModal: 'settings' }),

  setCommandPaletteOpen: (commandPaletteOpen) => set({ commandPaletteOpen }),

  toggleCommandPalette: () =>
    set((s) => ({ commandPaletteOpen: !s.commandPaletteOpen })),

  setBackendPreference: (backendPreference) => {
    persistKey('backendPreference', backendPreference);
    set({ backendPreference });
  },

  setLlamaBinaryOverride: (llamaBinaryOverride) => {
    persistKey('llamaBinaryOverride', llamaBinaryOverride);
    set({ llamaBinaryOverride });
  },

  setPiperBinaryOverride: (piperBinaryOverride) => {
    persistKey('piperBinaryOverride', piperBinaryOverride);
    set({ piperBinaryOverride });
  },

  setSdBinaryOverride: (sdBinaryOverride) => {
    persistKey('sdBinaryOverride', sdBinaryOverride);
    set({ sdBinaryOverride });
  },

  setUseRemoteProvider: (useRemoteProvider) => {
    persistKey('useRemoteProvider', useRemoteProvider);
    set({ useRemoteProvider });
  },

  setRemoteProvider: (remoteProvider) => {
    persistKey('remoteProvider', remoteProvider);
    set({ remoteProvider });
  },

  setSendKey: (sendKey) => {
    persistKey('sendKey', sendKey);
    set({ sendKey });
  },

  setFontScale: (fontScale) => {
    const s = get();
    applyDocumentPrefs(s.theme, s.locale, s.iconPack, fontScale, s.materials);
    persistKey('fontScale', fontScale);
    set({ fontScale });
  },

  setAutoScroll: (autoScroll) => {
    persistKey('autoScroll', autoScroll);
    set({ autoScroll });
  },

  setShowTokenMetrics: (showTokenMetrics) => {
    persistKey('showTokenMetrics', showTokenMetrics);
    set({ showTokenMetrics });
  },

  setConfirmBeforeDelete: (confirmBeforeDelete) => {
    persistKey('confirmBeforeDelete', confirmBeforeDelete);
    set({ confirmBeforeDelete });
  },

  setDefaultSystemPrompt: (defaultSystemPrompt) => {
    persistKey('defaultSystemPrompt', defaultSystemPrompt);
    set({ defaultSystemPrompt });
  },

  setDefaultTemperature: (value) => {
    if (!Number.isFinite(value)) return;
    const defaultTemperature = clampNumber(value, 0, 2, 2);
    persistKey('defaultTemperature', defaultTemperature);
    set({ defaultTemperature });
  },

  setDefaultTopP: (value) => {
    if (!Number.isFinite(value)) return;
    const defaultTopP = clampNumber(value, 0.05, 1, 2);
    persistKey('defaultTopP', defaultTopP);
    set({ defaultTopP });
  },

  setDefaultRepeatPenalty: (value) => {
    if (!Number.isFinite(value)) return;
    const defaultRepeatPenalty = clampNumber(value, 0.8, 2, 2);
    persistKey('defaultRepeatPenalty', defaultRepeatPenalty);
    set({ defaultRepeatPenalty });
  },

  setDefaultMaxTokens: (value) => {
    const defaultMaxTokens = normalizeMaxTokens(value);
    persistKey('defaultMaxTokens', defaultMaxTokens);
    set({ defaultMaxTokens });
  },

  resetGenerationDefaults: () => {
    persistKey('defaultTemperature', DEFAULT_PERSISTED.defaultTemperature);
    persistKey('defaultTopP', DEFAULT_PERSISTED.defaultTopP);
    persistKey('defaultRepeatPenalty', DEFAULT_PERSISTED.defaultRepeatPenalty);
    persistKey('defaultMaxTokens', DEFAULT_PERSISTED.defaultMaxTokens);
    set({
      defaultTemperature: DEFAULT_PERSISTED.defaultTemperature,
      defaultTopP: DEFAULT_PERSISTED.defaultTopP,
      defaultRepeatPenalty: DEFAULT_PERSISTED.defaultRepeatPenalty,
      defaultMaxTokens: DEFAULT_PERSISTED.defaultMaxTokens,
    });
  },

  setAutoLoadLastModel: (autoLoadLastModel) => {
    persistKey('autoLoadLastModel', autoLoadLastModel);
    set({ autoLoadLastModel });
  },

  setLastLoadedModelProfileId: (lastLoadedModelProfileId) => {
    persistKey('lastLoadedModelProfileId', lastLoadedModelProfileId);
    set({ lastLoadedModelProfileId });
  },

  setNotificationsEnabled: (notificationsEnabled) => {
    persistKey('notificationsEnabled', notificationsEnabled);
    set({ notificationsEnabled });
  },

  setNotifyOnGenerationComplete: (notifyOnGenerationComplete) => {
    persistKey('notifyOnGenerationComplete', notifyOnGenerationComplete);
    set({ notifyOnGenerationComplete });
  },

  setNotifyOnDownloadComplete: (notifyOnDownloadComplete) => {
    persistKey('notifyOnDownloadComplete', notifyOnDownloadComplete);
    set({ notifyOnDownloadComplete });
  },

  setNotificationSound: (notificationSound) => {
    persistKey('notificationSound', notificationSound);
    set({ notificationSound });
  },

  setToastDurationMs: (durationMs) => {
    const toastDurationMs = normalizeToastDuration(durationMs);
    persistKey('toastDurationMs', toastDurationMs);
    set({ toastDurationMs });
  },

  setHfToken: (hfToken) => {
    persistKey('hfToken', hfToken);
    set({ hfToken });
  },

  setHfMirror: (rawMirror) => {
    const hfMirror = rawMirror.trim();
    persistKey('hfMirror', hfMirror);
    set({ hfMirror });
  },

  setNoMmap: (noMmap) => {
    persistKey('noMmap', noMmap);
    set({ noMmap });
  },

  setSingleDollarMath: (singleDollarMath) => {
    persistKey('singleDollarMath', singleDollarMath);
    set({ singleDollarMath });
  },

  setPreferredGpuIndex: (index) => {
    const preferredGpuIndex =
      index !== null && Number.isInteger(index) && index >= 0 ? index : null;
    persistKey('preferredGpuIndex', preferredGpuIndex);
    set({ preferredGpuIndex });
  },

  requestConfirm: (confirmDialog) => set({ confirmDialog }),

  closeConfirm: () => set({ confirmDialog: null }),

  installCudaPack: async () => {
    if (!isTauriRuntime()) return;
    set({
      cudaDownloadProgress: {
        stage: 'downloading',
        downloadedBytes: 0,
        totalBytes: null,
        percent: 0,
      },
    });
    try {
      const status = await api.downloadCudaPack(null, (progress) => {
        set({ cudaDownloadProgress: progress });
      });
      set({ cudaStatus: status, cudaDownloadProgress: null });
      await get().refreshHardware();
      useNotificationStore.getState().notify({
        title: get().locale === 'en' ? 'CUDA Pack Installed' : 'نصب بسته CUDA',
        message:
          get().locale === 'en'
            ? 'NVIDIA CUDA accelerator pack installed and verified.'
            : 'بسته شتاب‌دهنده NVIDIA CUDA با موفقیت نصب و تأیید شد.',
        tone: 'success',
        category: 'download',
        playSound: get().notifyOnDownloadComplete,
        desktopNotify: get().notifyOnDownloadComplete,
      });
    } catch (err) {
      set({ cudaDownloadProgress: null });
      const payload = extractErrorPayload(err);
      if (payload.code === 'CANCELLED') {
        get().pushToast(
          get().locale === 'en'
            ? 'CUDA pack download cancelled.'
            : 'دانلود بسته CUDA متوقف شد.',
          'info',
        );
      } else {
        notifyErrorPayload(payload, { category: 'download' });
      }
    }
  },

  cancelCudaPackDownload: async () => {
    if (!isTauriRuntime()) return;
    await api.cancelDownload('cuda-runtime-pack').catch(() => {});
  },

  uninstallCudaPack: async () => {
    if (!isTauriRuntime()) return;
    try {
      const status = await api.removeCudaPack();
      set({ cudaStatus: status });
      await get().refreshHardware();
      get().pushToast(
        get().locale === 'en' ? 'CUDA pack removed.' : 'بسته CUDA حذف شد.',
        'info',
      );
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'model' });
    }
  },

  exportSettingsJson: () => {
    const s = get();
    const snapshot: PersistedSettingsSnapshot & {
      materials: { version: number } & MaterialStudy;
    } = {
      theme: s.theme,
      iconPack: s.iconPack,
      locale: s.locale,
      calendar: s.calendar,
      numerals: s.numerals,
      backendPreference: s.backendPreference,
      llamaBinaryOverride: s.llamaBinaryOverride,
      piperBinaryOverride: s.piperBinaryOverride,
      sdBinaryOverride: s.sdBinaryOverride,
      useRemoteProvider: s.useRemoteProvider,
      remoteProvider: {
        ...s.remoteProvider,
        // Never leak secret API keys in exported backup JSON files
        apiKey: null,
      },
      sendKey: s.sendKey,
      fontScale: s.fontScale,
      autoScroll: s.autoScroll,
      showTokenMetrics: s.showTokenMetrics,
      confirmBeforeDelete: s.confirmBeforeDelete,
      defaultSystemPrompt: s.defaultSystemPrompt,
      defaultTemperature: s.defaultTemperature,
      defaultTopP: s.defaultTopP,
      defaultRepeatPenalty: s.defaultRepeatPenalty,
      defaultMaxTokens: s.defaultMaxTokens,
      autoLoadLastModel: s.autoLoadLastModel,
      lastLoadedModelProfileId: s.lastLoadedModelProfileId,
      notificationsEnabled: s.notificationsEnabled,
      notifyOnGenerationComplete: s.notifyOnGenerationComplete,
      notifyOnDownloadComplete: s.notifyOnDownloadComplete,
      notificationSound: s.notificationSound,
      toastDurationMs: s.toastDurationMs,
      // Never leak secret HF tokens in exported backup JSON files
      hfToken: '',
      hfMirror: s.hfMirror,
      noMmap: s.noMmap,
      singleDollarMath: s.singleDollarMath,
      preferredGpuIndex: s.preferredGpuIndex,
      materials: { version: MATERIAL_PREFERENCE_VERSION, ...s.materialStudy },
    };

    return JSON.stringify(
      {
        app: 'FYBY',
        schemaVersion: 1,
        exportedAt: new Date().toISOString(),
        settings: snapshot,
      },
      null,
      2,
    );
  },

  importSettingsJson: (rawJson) => {
    const isEn = get().locale === 'en';
    let parsed: unknown;
    try {
      parsed = JSON.parse(rawJson);
    } catch {
      return {
        ok: false,
        importedCount: 0,
        error: isEn
          ? 'Invalid JSON format. Please provide a valid FYBY settings JSON.'
          : 'فرمت JSON نامعتبر است. لطفاً فایل تنظیمات معتبر فای بای را وارد کنید.',
      };
    }

    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      return {
        ok: false,
        importedCount: 0,
        error: isEn
          ? 'Settings payload must be a JSON object.'
          : 'محتوای تنظیمات باید یک آبجکت JSON معتبر باشد.',
      };
    }

    const root = parsed as Record<string, unknown>;
    const payload =
      root.settings && typeof root.settings === 'object' && !Array.isArray(root.settings)
        ? (root.settings as Record<string, unknown>)
        : root;

    const current = get();
    const currentSnapshot: PersistedSettingsSnapshot = {
      theme: current.theme,
      iconPack: current.iconPack,
      locale: current.locale,
      calendar: current.calendar,
      numerals: current.numerals,
      backendPreference: current.backendPreference,
      llamaBinaryOverride: current.llamaBinaryOverride,
      piperBinaryOverride: current.piperBinaryOverride,
      sdBinaryOverride: current.sdBinaryOverride,
      useRemoteProvider: current.useRemoteProvider,
      remoteProvider: current.remoteProvider,
      sendKey: current.sendKey,
      fontScale: current.fontScale,
      autoScroll: current.autoScroll,
      showTokenMetrics: current.showTokenMetrics,
      confirmBeforeDelete: current.confirmBeforeDelete,
      defaultSystemPrompt: current.defaultSystemPrompt,
      defaultTemperature: current.defaultTemperature,
      defaultTopP: current.defaultTopP,
      defaultRepeatPenalty: current.defaultRepeatPenalty,
      defaultMaxTokens: current.defaultMaxTokens,
      autoLoadLastModel: current.autoLoadLastModel,
      lastLoadedModelProfileId: current.lastLoadedModelProfileId,
      notificationsEnabled: current.notificationsEnabled,
      notifyOnGenerationComplete: current.notifyOnGenerationComplete,
      notifyOnDownloadComplete: current.notifyOnDownloadComplete,
      notificationSound: current.notificationSound,
      toastDurationMs: current.toastDurationMs,
      hfToken: current.hfToken,
      hfMirror: current.hfMirror,
      noMmap: current.noMmap,
      singleDollarMath: current.singleDollarMath,
      preferredGpuIndex: current.preferredGpuIndex,
    };

    const { next, appliedKeys } = overlaySettings(currentSnapshot, payload, {
      preserveEmptySecrets: true,
    });
    const hasMaterials =
      payload.materials !== undefined &&
      payload.materials !== null &&
      typeof payload.materials === 'object' &&
      !Array.isArray(payload.materials);

    if (appliedKeys.length === 0 && !hasMaterials) {
      return {
        ok: false,
        importedCount: 0,
        error: isEn
          ? 'No recognized FYBY setting keys were found in this JSON.'
          : 'هیچ کلید تنظیمات شناخته‌شده‌ای در این JSON یافت نشد.',
      };
    }

    for (const key of appliedKeys) {
      if (key === 'theme') themeRevision += 1;
      persistKey(key, next[key]);
    }

    let nextStudy = current.materialStudy;
    let nextMaterials = current.materials;
    if (hasMaterials) {
      nextStudy = resolveMaterialStudy(payload.materials);
      nextMaterials = nextStudy.samples[nextStudy.active];
      persistKey('materials', { version: MATERIAL_PREFERENCE_VERSION, ...nextStudy });
    }

    applyDocumentPrefs(next.theme, next.locale, next.iconPack, next.fontScale, nextMaterials);
    set({
      ...next,
      materialStudy: nextStudy,
      materials: nextMaterials,
    });

    return { ok: true, importedCount: appliedKeys.length + (hasMaterials ? 1 : 0) };
  },

  resetAllSettings: async () => {
    if (isTauriRuntime()) {
      await api.resetAllSettings();
    }
    clearLocalSettingsKeys();
    themeRevision += 1;
    applyDocumentPrefs(
      DEFAULT_PERSISTED.theme,
      DEFAULT_PERSISTED.locale,
      DEFAULT_PERSISTED.iconPack,
      DEFAULT_PERSISTED.fontScale,
      DEFAULT_MATERIAL_STUDY.samples.A,
    );
    set({
      ...DEFAULT_PERSISTED,
      remoteProvider: { ...DEFAULT_REMOTE },
      materialStudy: DEFAULT_MATERIAL_STUDY,
      materials: DEFAULT_MATERIAL_STUDY.samples.A,
    });
    if (isTauriRuntime()) {
      void get().refreshStorageStats();
    }
  },

  pushToast: (text, tone = 'info') => {
    pushLegacyToast(text, tone);
  },

  dismissToast: (id) => {
    useNotificationStore.getState().dismissToast(id);
    set((s) =>
      s.toasts.some((t) => t.id === id)
        ? { toasts: s.toasts.filter((t) => t.id !== id) }
        : s,
    );
  },
}));
