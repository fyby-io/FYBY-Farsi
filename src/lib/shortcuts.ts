import { useEffect, useRef } from 'react';

export type ShortcutId =
  | 'commandPalette'
  | 'newChat'
  | 'toggleSidebar'
  | 'openSettings'
  | 'openModels'
  | 'openVoices'
  | 'openImageStudio'
  | 'openKnowledge'
  | 'openMcpTools'
  | 'openAssistants'
  | 'focusSearch'
  | 'openShortcuts'
  | 'escape';

export type ShortcutCategory = 'navigation' | 'chat' | 'modals';

export interface ShortcutDefinition {
  id: ShortcutId;
  category: ShortcutCategory;
  /** Lowercase KeyboardEvent.key value (e.g. 'k', ',', '/', 'escape') */
  key: string;
  /** Physical KeyboardEvent.code fallback so shortcuts still work on Persian keyboard layout */
  code: string;
  ctrlOrMeta: boolean;
  shift: boolean;
  alt: boolean;
  /** If false, shortcut is suppressed while focus is inside an input/textarea/contenteditable */
  allowInInput: boolean;
  /** Keycap tokens for UI display in Settings & Command Palette */
  keys: readonly string[];
  labelFa: string;
  labelEn: string;
  descriptionFa: string;
  descriptionEn: string;
}

export const SHORTCUTS: readonly ShortcutDefinition[] = [
  {
    id: 'commandPalette',
    category: 'navigation',
    key: 'k',
    code: 'KeyK',
    ctrlOrMeta: true,
    shift: false,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'K'],
    labelFa: 'پالت فرمان سریع',
    labelEn: 'Command Palette',
    descriptionFa: 'جستجو و اجرای سریع دستورات و پرش به گفت‌وگوها',
    descriptionEn: 'Search and run commands or jump to any conversation',
  },
  {
    id: 'newChat',
    category: 'chat',
    key: 'n',
    code: 'KeyN',
    ctrlOrMeta: true,
    shift: false,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'N'],
    labelFa: 'گفت‌وگوی جدید',
    labelEn: 'New Chat',
    descriptionFa: 'شروع یک گفت‌وگوی تازه و تمرکز روی کادر پیام',
    descriptionEn: 'Start a fresh chat and focus the composer',
  },
  {
    id: 'toggleSidebar',
    category: 'navigation',
    key: 'b',
    code: 'KeyB',
    ctrlOrMeta: true,
    shift: false,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'B'],
    labelFa: 'نمایش / مخفی نوار کناری',
    labelEn: 'Toggle Sidebar',
    descriptionFa: 'باز یا بسته کردن فهرست گفت‌وگوها',
    descriptionEn: 'Show or hide the conversations sidebar',
  },
  {
    id: 'focusSearch',
    category: 'navigation',
    key: 'f',
    code: 'KeyF',
    ctrlOrMeta: true,
    shift: false,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'F'],
    labelFa: 'جستجو در گفت‌وگوها',
    labelEn: 'Search Conversations',
    descriptionFa: 'تمرکز روی کادر جستجوی سریع در همه پیام‌ها',
    descriptionEn: 'Focus the sidebar full-text message search',
  },
  {
    id: 'openSettings',
    category: 'modals',
    key: ',',
    code: 'Comma',
    ctrlOrMeta: true,
    shift: false,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', ','],
    labelFa: 'تنظیمات برنامه',
    labelEn: 'Open Settings',
    descriptionFa: 'باز کردن پنجره تنظیمات، ظاهر، موتور و اعلان‌ها',
    descriptionEn: 'Open appearance, generation, engine, and notification settings',
  },
  {
    id: 'openModels',
    category: 'modals',
    key: 'm',
    code: 'KeyM',
    ctrlOrMeta: true,
    shift: true,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'Shift', 'M'],
    labelFa: 'مدل‌ها و سخت‌افزار',
    labelEn: 'Models & Hardware',
    descriptionFa: 'مدیریت مدل‌های محلی GGUF، آداپتور LoRA و VRAM',
    descriptionEn: 'Manage local GGUF models, LoRA adapters, and GPU settings',
  },
  {
    id: 'openVoices',
    category: 'modals',
    key: 'v',
    code: 'KeyV',
    ctrlOrMeta: true,
    shift: true,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'Shift', 'V'],
    labelFa: 'گفتار فارسی (TTS)',
    labelEn: 'Persian Voices (TTS)',
    descriptionFa: 'انتخاب و مدیریت صداهای فارسی آفلاین Piper/ONNX',
    descriptionEn: 'Configure and manage offline Persian Piper/ONNX voices',
  },
  {
    id: 'openImageStudio',
    category: 'modals',
    key: 'i',
    code: 'KeyI',
    ctrlOrMeta: true,
    shift: true,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'Shift', 'I'],
    labelFa: 'استودیو تولید تصویر',
    labelEn: 'Image Studio',
    descriptionFa: 'ساخت تصویر آفلاین با Z-Image-Turbo و مدیریت نگارخانه محلی',
    descriptionEn: 'Generate images offline with Z-Image-Turbo and browse local gallery',
  },
  {
    id: 'openKnowledge',
    category: 'modals',
    key: 'k',
    code: 'KeyK',
    ctrlOrMeta: true,
    shift: true,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'Shift', 'K'],
    labelFa: 'دانش محلی و اسناد',
    labelEn: 'Local Knowledge Base',
    descriptionFa: 'جستجو و اتصال پوشه‌ها و اسناد محلی (PDF، DOCX، Markdown، کد) بدون امبدینگ',
    descriptionEn: 'Index, search, and attach local folders & docs (PDF, DOCX, Markdown, code)',
  },
  {
    id: 'openMcpTools',
    category: 'modals',
    key: 't',
    code: 'KeyT',
    ctrlOrMeta: true,
    shift: true,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'Shift', 'T'],
    labelFa: 'ابزارهای MCP',
    labelEn: 'MCP Tool Servers',
    descriptionFa: 'مدیریت سرورهای ابزار MCP (stdio و HTTP)، ورود JSON و مجوز اجرا',
    descriptionEn: 'Manage MCP tool servers (stdio & HTTP), import JSON, and tool approvals',
  },
  {
    id: 'openAssistants',
    category: 'modals',
    key: 'a',
    code: 'KeyA',
    ctrlOrMeta: true,
    shift: true,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', 'Shift', 'A'],
    labelFa: 'دستیارهای سفارشی',
    labelEn: 'Custom Assistants',
    descriptionFa: 'انتخاب یا ساخت دستیارهای تخصصی فارسی و دوزبانه با پرامپت و دانش اختصاصی',
    descriptionEn: 'Switch or create custom Persian/bilingual personas with prompts & docs',
  },
  {
    id: 'openShortcuts',
    category: 'navigation',
    key: '/',
    code: 'Slash',
    ctrlOrMeta: true,
    shift: false,
    alt: false,
    allowInInput: true,
    keys: ['Ctrl', '/'],
    labelFa: 'راهنمای میانبرها',
    labelEn: 'Keyboard Shortcuts',
    descriptionFa: 'نمایش فهرست کامل کلیدهای میانبر در تنظیمات',
    descriptionEn: 'Jump directly to the keyboard shortcuts reference',
  },
  {
    id: 'escape',
    category: 'chat',
    key: 'escape',
    code: 'Escape',
    ctrlOrMeta: false,
    shift: false,
    alt: false,
    allowInInput: true,
    keys: ['Esc'],
    labelFa: 'بستن پنجره یا توقف پاسخ',
    labelEn: 'Close Overlay / Stop Generation',
    descriptionFa: 'بستن پنجره‌های باز یا متوقف کردن تولید پاسخ فعال',
    descriptionEn: 'Dismiss active modal/palette or stop live streaming',
  },
] as const;

export const SHORTCUT_MAP: Record<ShortcutId, ShortcutDefinition> = SHORTCUTS.reduce(
  (acc, item) => {
    acc[item.id] = item;
    return acc;
  },
  {} as Record<ShortcutId, ShortcutDefinition>,
);

/**
 * Detects whether the active browser/WebView runtime is macOS.
 * Matches standard WebKit/Chromium macOS tokens (`Mac*` platform, `Macintosh`, `Mac OS X`)
 * so Node/jsdom unit test environments stay deterministic unless explicitly overridden.
 */
export function isMacPlatform(
  nav: Pick<Navigator, 'platform' | 'userAgent'> | undefined =
    typeof navigator !== 'undefined' ? navigator : undefined,
): boolean {
  if (!nav) return false;
  const platform = (nav.platform || '').toLowerCase();
  const ua = (nav.userAgent || '').toLowerCase();
  return platform.includes('mac') || ua.includes('macintosh') || ua.includes('mac os x');
}

/**
 * Returns display keycap tokens adapted for the current OS (`Ctrl` -> `⌘` on macOS).
 */
export function getDisplayShortcutKeys(
  keys: readonly string[],
  mac: boolean = isMacPlatform(),
): string[] {
  if (!mac) return [...keys];
  return keys.map((key) => (key === 'Ctrl' ? '⌘' : key));
}

/**
 * Formats a `ShortcutDefinition` or raw keycap list into a display string (`Ctrl+K` / `⌘+K`).
 */
export function formatShortcutKeys(
  defOrKeys: ShortcutDefinition | readonly string[],
  mac: boolean = isMacPlatform(),
): string {
  const rawKeys = Array.isArray(defOrKeys)
    ? defOrKeys
    : (defOrKeys as ShortcutDefinition).keys;
  return getDisplayShortcutKeys(rawKeys, mac).join('+');
}

export interface ImeKeyEventLike {
  isComposing?: boolean;
  keyCode?: number;
  nativeEvent?: {
    isComposing?: boolean;
    keyCode?: number;
  };
}

/**
 * Shared IME composition guard covering both `event.isComposing` and the legacy
 * WebView2/Windows `keyCode === 229` signal for native & React keyboard events.
 */
export function isImeComposing(event: ImeKeyEventLike): boolean {
  return Boolean(
    event.isComposing ||
      event.keyCode === 229 ||
      event.nativeEvent?.isComposing ||
      event.nativeEvent?.keyCode === 229,
  );
}

export function isEditableTarget(target: EventTarget | null): boolean {
  if (!target || typeof target !== 'object') return false;
  const el = target as Partial<HTMLElement>;
  const tag = typeof el.tagName === 'string' ? el.tagName.toUpperCase() : '';
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') {
    return true;
  }
  if (el.isContentEditable === true) {
    return true;
  }
  if (typeof el.closest === 'function') {
    return el.closest('[contenteditable="true"], [contenteditable=""]') !== null;
  }
  return false;
}

export type ShortcutKeyEventLike = Pick<
  KeyboardEvent,
  'key' | 'ctrlKey' | 'metaKey' | 'shiftKey' | 'altKey'
> & {
  code?: string;
  target?: EventTarget | null;
};

/**
 * Matches a keyboard event against the global shortcuts registry,
 * honoring modifier keys, Persian keyboard layout (`event.code` fallback),
 * and the input-focus guard.
 */
export function matchShortcutEvent(
  event: ShortcutKeyEventLike,
  definitions: readonly ShortcutDefinition[] = SHORTCUTS,
): ShortcutDefinition | null {
  const hasCtrlOrMeta = Boolean(event.ctrlKey || event.metaKey);
  const hasShift = Boolean(event.shiftKey);
  const hasAlt = Boolean(event.altKey);
  const normalizedKey = (event.key || '').toLowerCase();
  const code = event.code || '';
  const inEditable = isEditableTarget(event.target ?? null);

  for (const def of definitions) {
    if (def.ctrlOrMeta !== hasCtrlOrMeta) continue;
    if (def.shift !== hasShift) continue;
    if (def.alt !== hasAlt) continue;

    // Never hijack plain typing inside inputs/textareas for non-Ctrl shortcuts
    if (inEditable && !def.allowInInput) continue;

    const keyMatches = normalizedKey === def.key;
    const codeMatches = Boolean(code && def.code && code === def.code);

    if (keyMatches || codeMatches) {
      return def;
    }
  }

  return null;
}

export type ShortcutHandlers = Partial<Record<ShortcutId, (event: KeyboardEvent) => void>>;

export interface UseGlobalShortcutsOptions {
  enabled?: boolean;
}

/**
 * Attaches a single global keydown listener for all registered FYBY shortcuts.
 * Uses a ref for handler stability and respects already-handled (`defaultPrevented`) events.
 */
export function useGlobalShortcuts(
  handlers: ShortcutHandlers,
  options: UseGlobalShortcutsOptions = {},
): void {
  const { enabled = true } = options;
  const handlersRef = useRef<ShortcutHandlers>(handlers);
  handlersRef.current = handlers;

  useEffect(() => {
    if (!enabled || typeof window === 'undefined') return;

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      // Ignore IME composition events so Persian/CJK input methods are never interrupted
      if (isImeComposing(event)) return;

      const matched = matchShortcutEvent(event);
      if (!matched) return;

      const handler = handlersRef.current[matched.id];
      if (!handler) return;

      event.preventDefault();
      handler(event);
    };

    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [enabled]);
}
