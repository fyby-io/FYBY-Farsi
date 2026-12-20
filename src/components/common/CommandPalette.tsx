import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';

import {
  CheckIcon,
  CloseIcon,
  DatasetExportIcon,
  FolderIcon,
  GirihIcon,
  GlobeIcon,
  ImageStudioIcon,
  KetabIcon,
  KnowledgeBookIcon,
  McpPlugIcon,
  NeyWaveIcon,
  PackArtwork,
  PackUiIcon,
  QalamIcon,
  SearchIcon,
  ServerApiIcon,
  ShamsehIcon,
  SidebarToggleIcon,
  SparkPersonaIcon,
} from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { ICON_PACK_LIST } from '@/lib/iconPacks';
import { formatTimestamp } from '@/lib/jalali';
import { formatDigits, normalizePersianInput } from '@/lib/persian';
import { isImeComposing } from '@/lib/shortcuts';
import { api, extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import { nextTheme, THEME_ICONS, THEME_MODES, THEME_NAMES } from '@/lib/themes';
import { useModalFocusTrap } from '@/lib/useModalFocusTrap';
import { useChatStore } from '@/stores/chatStore';
import { notify } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useTtsStore } from '@/stores/ttsStore';

type PaletteGroup = 'commands' | 'conversations' | 'iconPacks';

interface PaletteItem {
  id: string;
  group: PaletteGroup;
  title: string;
  subtitle?: string;
  keywords: string;
  shortcut?: string;
  badge?: string;
  badgeTone?: 'gold' | 'teal';
  icon: ReactNode;
  onSelect: () => void;
}

function normalizeSearchText(value: string): string {
  return normalizePersianInput(value).toLowerCase().trim();
}

function scoreMatch(item: PaletteItem, normalizedQuery: string): number {
  if (!normalizedQuery) return 1;
  const tokens = normalizedQuery.split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return 1;

  const title = normalizeSearchText(item.title);
  const subtitle = normalizeSearchText(item.subtitle ?? '');
  const keywords = normalizeSearchText(item.keywords);
  const combined = `${title} ${subtitle} ${keywords}`;

  let totalScore = 0;

  for (const token of tokens) {
    if (title.startsWith(token)) {
      totalScore += 100;
    } else if (title.includes(token)) {
      totalScore += 75;
    } else if (subtitle.includes(token)) {
      totalScore += 50;
    } else if (keywords.includes(token)) {
      totalScore += 40;
    } else {
      // Subsequence fuzzy fallback for fast typing (e.g. "mdl" -> "models")
      let qi = 0;
      for (let i = 0; i < combined.length && qi < token.length; i += 1) {
        if (combined[i] === token[qi]) qi += 1;
      }
      if (qi === token.length) {
        totalScore += 20;
      } else {
        return 0;
      }
    }
  }

  return totalScore;
}

export function CommandPalette() {
  const open = useSettingsStore((s) => s.commandPaletteOpen);
  const setOpen = useSettingsStore((s) => s.setCommandPaletteOpen);
  const theme = useSettingsStore((s) => s.theme);
  const setTheme = useSettingsStore((s) => s.setTheme);
  const locale = useSettingsStore((s) => s.locale);
  const setLocale = useSettingsStore((s) => s.setLocale);
  const calendar = useSettingsStore((s) => s.calendar);
  const numerals = useSettingsStore((s) => s.numerals);
  const iconPack = useSettingsStore((s) => s.iconPack);
  const setIconPack = useSettingsStore((s) => s.setIconPack);
  const sidebarOpen = useSettingsStore((s) => s.sidebarOpen);
  const toggleSidebar = useSettingsStore((s) => s.toggleSidebar);
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const openSettingsTab = useSettingsStore((s) => s.openSettingsTab);

  const conversations = useChatStore((s) => s.conversations);
  const activeConversationId = useChatStore((s) => s.activeConversationId);
  const createNewChat = useChatStore((s) => s.createNewChat);
  const selectConversation = useChatStore((s) => s.selectConversation);

  const autoSpeak = useTtsStore((s) => s.autoSpeak);
  const setAutoSpeak = useTtsStore((s) => s.setAutoSpeak);

  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);

  const dialogRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const itemRefs = useRef<Map<string, HTMLButtonElement>>(new Map());

  useModalFocusTrap(dialogRef, open, { initialFocusRef: inputRef });

  const isEn = locale === 'en';

  const closePalette = useCallback(() => {
    setOpen(false);
  }, [setOpen]);

  const handleOpenDataFolder = useCallback(() => {
    if (!isTauriRuntime()) {
      notify({
        message: isEn
          ? 'Opening the data folder is available in the desktop app.'
          : 'باز کردن پوشه داده‌ها در نسخه دسکتاپ فعال است.',
        tone: 'info',
        category: 'system',
      });
      return;
    }
    void api.openDataDir(null).catch((err) => {
      notify({
        message: extractErrorPayload(err).messageFa,
        tone: 'error',
        category: 'system',
      });
    });
  }, [isEn]);

  const allItems = useMemo<PaletteItem[]>(() => {
    const quickCommands: PaletteItem[] = [
      {
        id: 'cmd:new-chat',
        group: 'commands',
        title: isEn ? 'New Chat' : 'گفت‌وگوی جدید',
        subtitle: isEn ? 'Start a fresh local conversation' : 'شروع گفت‌وگوی تازه',
        keywords: 'new chat conversation شروع گفتگوی جدید چت تازه',
        shortcut: 'Ctrl+N',
        icon: <QalamIcon size={17} />,
        onSelect: () => {
          void createNewChat();
        },
      },
      {
        id: 'cmd:toggle-theme',
        group: 'commands',
        title: (() => {
          const next = nextTheme(theme);
          return isEn
            ? `Cycle Theme → ${THEME_NAMES[next].en}`
            : `تغییر پوسته به ${THEME_NAMES[next].fa}`;
        })(),
        subtitle: isEn
          ? `Current: ${THEME_NAMES[theme].en} · Cycle Black carpet / Cream carpet / Plain dark`
          : `فعلی: ${THEME_NAMES[theme].fa} · جابه‌جایی بین فرش مشکی، فرش کرم و تیرهٔ ساده`,
        keywords:
          'theme dark light plain carpet black cream appearance cycle پوسته تم تیره روشن ساده فرش مشکی کرم ظاهر',
        badge: THEME_NAMES[nextTheme(theme)][locale],
        badgeTone: 'gold',
        icon: <PackUiIcon name={THEME_ICONS[nextTheme(theme)]} size={17} />,
        onSelect: () => setTheme(nextTheme(theme)),
      },
      ...THEME_MODES.map<PaletteItem>((mode) => {
        const isCurrent = theme === mode;
        return {
          id: `cmd:theme-${mode}`,
          group: 'commands',
          title: isEn ? `Theme: ${THEME_NAMES[mode].en}` : `پوسته: ${THEME_NAMES[mode].fa}`,
          subtitle:
            mode === 'dark'
              ? isEn
                ? 'Deep woven black Gabbeh carpet & gilded Persian craft'
                : 'فرش گبه مشکی بافته و حکاکی زرین'
              : mode === 'light'
                ? isEn
                  ? 'Undyed cream Gabbeh wool & warm sepia manuscript tones'
                  : 'پشم کرم خام گبه و حروف خوانای گرم'
                : isEn
                  ? 'Minimal distraction-free dark interface without carpet texture'
                  : 'رابط تیرهٔ ساده و خلوت بدون بافت فرش',
          keywords: `theme ${mode} ${THEME_NAMES[mode].en} ${THEME_NAMES[mode].fa} carpet plain dark light پوسته تم فرش ساده`,
          badge: isCurrent ? (isEn ? 'Active' : 'فعال') : undefined,
          badgeTone: 'teal',
          icon: <PackUiIcon name={THEME_ICONS[mode]} size={17} />,
          onSelect: () => setTheme(mode),
        };
      }),
      {
        id: 'cmd:switch-locale',
        group: 'commands',
        title:
          locale === 'fa'
            ? 'Switch Interface Language to English (LTR)'
            : 'تغییر زبان رابط کاربری به فارسی (RTL)',
        subtitle: isEn ? 'Toggle between Farsi and English UI' : 'جابه‌جایی بین فارسی و انگلیسی',
        keywords: 'language locale farsi persian english rtl ltr زبان فارسی انگلیسی',
        badge: locale === 'fa' ? 'FA → EN' : 'EN → FA',
        badgeTone: 'gold',
        icon: <GlobeIcon size={17} />,
        onSelect: () => setLocale(locale === 'fa' ? 'en' : 'fa'),
      },
      {
        id: 'cmd:toggle-sidebar',
        group: 'commands',
        title: sidebarOpen
          ? isEn
            ? 'Hide Sidebar'
            : 'پنهان‌کردن نوار کناری'
          : isEn
            ? 'Show Sidebar'
            : 'نمایش نوار کناری',
        subtitle: isEn ? 'Toggle conversations sidebar' : 'باز یا بسته کردن ستون گفت‌وگوها',
        keywords: 'sidebar drawer panel toggle نوار کناری سایدبار منو',
        shortcut: 'Ctrl+B',
        icon: <SidebarToggleIcon size={17} />,
        onSelect: () => toggleSidebar(),
      },
      {
        id: 'cmd:toggle-autospeak',
        group: 'commands',
        title: autoSpeak
          ? isEn
            ? 'Disable Auto-Speak (Persian TTS)'
            : 'غیرفعال‌سازی خوانش خودکار فارسی'
          : isEn
            ? 'Enable Auto-Speak (Persian TTS)'
            : 'فعال‌سازی خوانش خودکار فارسی',
        subtitle: isEn
          ? 'Read assistant replies aloud automatically'
          : 'خواندن خودکار پاسخ‌ها با موتور گفتار محلی',
        keywords: 'tts voice speak audio auto speak صدا گفتار خوانش خودکار صوتی',
        badge: autoSpeak ? (isEn ? 'ON' : 'فعال') : isEn ? 'OFF' : 'خاموش',
        badgeTone: autoSpeak ? 'teal' : 'gold',
        icon: <NeyWaveIcon size={17} />,
        onSelect: () => setAutoSpeak(!autoSpeak),
      },
      {
        id: 'cmd:open-models',
        group: 'commands',
        title: isEn ? 'Open Models & Hardware' : 'مدیریت مدل‌ها و سخت‌افزار',
        subtitle: isEn
          ? 'Load GGUF models, LoRA adapters & HuggingFace catalog'
          : 'بارگذاری مدل‌های GGUF، آداپتور LoRA و کاتالوگ فارسی',
        keywords: 'models gguf lora catalog gpu vram llama مدل سخت افزار دانلود',
        shortcut: 'Ctrl+Shift+M',
        icon: <ShamsehIcon size={17} />,
        onSelect: () => setActiveModal('models'),
      },
      {
        id: 'cmd:open-voices',
        group: 'commands',
        title: isEn ? 'Open Persian Voices (TTS)' : 'مدیریت صداهای فارسی (TTS)',
        subtitle: isEn
          ? 'Install Piper ONNX voices and tune playback speed'
          : 'نصب صداهای فارسی Piper و تنظیم سرعت خوانش',
        keywords: 'voices tts piper onnx mana speech صدا صوت گفتار فارسی',
        shortcut: 'Ctrl+Shift+V',
        icon: <NeyWaveIcon size={17} />,
        onSelect: () => setActiveModal('voices'),
      },
      {
        id: 'cmd:open-imagegen',
        group: 'commands',
        title: isEn ? 'Open Image Studio (Z-Image-Turbo)' : 'استودیو تولید تصویر (Z-Image-Turbo)',
        subtitle: isEn
          ? 'Offline 8-step image generation, Persian prompt enhancer & local gallery'
          : 'ساخت تصویر آفلاین در ۸ گام، تقویت پرامپت فارسی و نگارخانه محلی',
        keywords:
          'image studio picture art draw generate z-image-turbo diffusion sd-cli gallery تصویر عکس نقاشی نگارخانه ساخت',
        shortcut: 'Ctrl+Shift+I',
        badge: 'Z-Image',
        badgeTone: 'gold',
        icon: <ImageStudioIcon size={17} />,
        onSelect: () => setActiveModal('imagegen'),
      },
      {
        id: 'cmd:open-knowledge',
        group: 'commands',
        title: isEn ? 'Open Local Knowledge Base' : 'دانش محلی و اسناد (بدون امبدینگ)',
        subtitle: isEn
          ? 'Index PDF, DOCX, Markdown & folders with instant Persian FTS5 BM25 search'
          : 'نمایه‌سازی آنی PDF، DOCX، Markdown و پوشه‌ها با جستجوی فارسی FTS5 BM25',
        keywords:
          'knowledge docs pdf docx folder rag fts5 bm25 search دانش محلی اسناد پوشه کتاب مستندات فایل',
        shortcut: 'Ctrl+Shift+K',
        badge: 'FTS5',
        badgeTone: 'teal',
        icon: <KnowledgeBookIcon size={17} />,
        onSelect: () => setActiveModal('knowledge'),
      },
      {
        id: 'cmd:open-mcp',
        group: 'commands',
        title: isEn ? 'Open MCP Tool Servers' : 'ابزارهای MCP (Model Context Protocol)',
        subtitle: isEn
          ? 'Connect stdio/HTTP MCP servers, import mcpServers JSON & approve tool calls'
          : 'اتصال سرورهای ابزار MCP، ورود JSON کلود دسکتاپ و تأیید اجرای ابزارها',
        keywords: 'mcp tools servers stdio http json claude codex protocol ابزار سرور پروتکل',
        shortcut: 'Ctrl+Shift+T',
        badge: 'MCP',
        badgeTone: 'gold',
        icon: <McpPlugIcon size={17} />,
        onSelect: () => setActiveModal('mcp'),
      },
      {
        id: 'cmd:open-assistants',
        group: 'commands',
        title: isEn ? 'Switch or Create Custom Assistants' : 'دستیارهای تخصصی و سفارشی',
        subtitle: isEn
          ? 'Built-in Persian editor, translator, engineer, analyst & custom personas'
          : 'ویراستار فارسی، مترجم تخصصی، مهندس Rust/React، تحلیل‌گر اسناد و ساخت دستیار جدید',
        keywords:
          'assistants personas prompts custom editor translator دستیار سفارشی ویراستار مترجم پرسونال',
        shortcut: 'Ctrl+Shift+A',
        badge: isEn ? 'Personas' : 'دستیارها',
        badgeTone: 'teal',
        icon: <SparkPersonaIcon size={17} />,
        onSelect: () => setActiveModal('assistants'),
      },
      {
        id: 'cmd:open-local-api',
        group: 'commands',
        title: isEn
          ? 'Local OpenAI API Server & Privacy Web Search'
          : 'سرور API محلی OpenAI و جستجوی وب',
        subtitle: isEn
          ? 'Expose loaded local model at 127.0.0.1:1234/v1 or configure opt-in search provider'
          : 'ارائه مدل محلی روی 127.0.0.1:1234/v1 برای ابزارهای خارجی و تنظیم جستجوی وب اختیاری',
        keywords:
          'local api server openai endpoint 1234 web search duckduckgo searxng brave tavily سرور محلی جستجو وب',
        icon: <ServerApiIcon size={17} />,
        onSelect: () => openSettingsTab('hardware'),
      },
      {
        id: 'cmd:open-export',
        group: 'commands',
        title: isEn ? 'Open Export SFT Dataset' : 'خروجی دیتاست آموزش (SFT)',
        subtitle: isEn
          ? 'Export starred chats as ShareGPT or ChatML JSONL'
          : 'ذخیره گفت‌وگوها در قالب JSONL برای آموزش مدل',
        keywords: 'export dataset sft jsonl sharegpt chatml finetune خروجی دیتاست آموزش',
        icon: <DatasetExportIcon size={17} />,
        onSelect: () => setActiveModal('export'),
      },
      {
        id: 'cmd:open-settings',
        group: 'commands',
        title: isEn ? 'Open Settings' : 'باز کردن تنظیمات',
        subtitle: isEn
          ? 'Appearance, materials, chat defaults, hardware, notifications & backup'
          : 'ظاهر، استودیوی مواد، پیش‌فرض‌های گفت‌وگو، سخت‌افزار، اعلان‌ها و پشتیبان‌گیری',
        keywords: 'settings preferences config options تنظیمات پیکربندی',
        shortcut: 'Ctrl+,',
        icon: <GirihIcon size={17} />,
        onSelect: () => openSettingsTab('appearance'),
      },
      {
        id: 'cmd:open-materials',
        group: 'commands',
        title: isEn ? 'Material Studio' : 'استودیوی بافت و مصالح',
        subtitle: isEn
          ? 'Customize carpet pile, tray surface, trim & control finishes'
          : 'تنظیم پرز فرش، سطح سینی، نوار دوز و پرداخت کلیدها',
        keywords:
          'materials studio carpet wool pile tray finish copper silver استودیو بافت مصالح فرش سینی',
        icon: <GirihIcon size={17} />,
        onSelect: () => openSettingsTab('materials'),
      },
      {
        id: 'cmd:open-shortcuts',
        group: 'commands',
        title: isEn ? 'Keyboard Shortcuts & Data' : 'راهنمای میانبرهای صفحه‌کلید و داده‌ها',
        subtitle: isEn
          ? 'View all shortcuts, storage breakdown & backup controls'
          : 'مشاهده میانبرها، فضای ذخیره‌سازی و پشتیبان‌گیری تنظیمات',
        keywords: 'shortcuts keybindings hotkeys help backup storage میانبر کلید راهنما پشتیبان',
        shortcut: 'Ctrl+/',
        icon: <GirihIcon size={17} />,
        onSelect: () => openSettingsTab('data'),
      },
      {
        id: 'cmd:open-data-dir',
        group: 'commands',
        title: isEn ? 'Open Data Folder in Explorer' : 'باز کردن پوشه داده‌های فای بای',
        subtitle: isEn
          ? 'Inspect local SQLite DB, models, TTS voices and exports'
          : 'مشاهده پایگاه‌داده SQLite، مدل‌ها، صداها و خروجی‌ها در فایل‌منیجر',
        keywords: 'open data folder explorer directory appdata local پوشه داده فایل مسیر',
        icon: <FolderIcon size={17} />,
        onSelect: handleOpenDataFolder,
      },
    ];

    const sortedConversations = [...conversations].sort((a, b) => {
      if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
      return b.updatedAt.localeCompare(a.updatedAt);
    });

    const conversationItems: PaletteItem[] = sortedConversations.map((conv) => {
      const formattedDate = formatTimestamp(conv.updatedAt, {
        calendar,
        locale,
        numerals,
      });
      const countText = isEn
        ? `${formatDigits(conv.messageCount, numerals)} msgs`
        : `${formatDigits(conv.messageCount, numerals)} پیام`;
      const parts = [formattedDate, countText].filter(Boolean);
      if (conv.archived) {
        parts.push(isEn ? 'Archived' : 'بایگانی‌شده');
      }
      if (conv.id === activeConversationId) {
        parts.push(isEn ? 'Current' : 'فعال');
      }

      return {
        id: `conv:${conv.id}`,
        group: 'conversations',
        title: conv.title || (isEn ? 'Untitled conversation' : 'گفت‌وگوی بدون عنوان'),
        subtitle: parts.join(' • '),
        keywords: `chat conversation گفتگو چت ${conv.pinned ? 'pinned پین سنجاق' : ''} ${conv.archived ? 'archived بایگانی' : ''}`,
        badge: conv.pinned ? (isEn ? 'Pinned' : 'سنجاق‌شده') : undefined,
        badgeTone: 'gold',
        icon: conv.pinned ? <PackUiIcon name="pin" size={16} /> : <KetabIcon size={16} />,
        onSelect: () => {
          void selectConversation(conv.id);
        },
      };
    });

    const packItems: PaletteItem[] = ICON_PACK_LIST.map((pack) => {
      const isActive = pack.id === iconPack;
      return {
        id: `pack:${pack.id}`,
        group: 'iconPacks',
        title: isEn ? `Icon Pack: ${pack.nameEn}` : `پوسته نمادها: ${pack.nameFa}`,
        subtitle: isEn ? pack.subtitleEn : pack.subtitleFa,
        keywords: `icon pack skin theme ${pack.id} ${pack.nameEn} ${pack.nameFa} ${pack.materialEn} ${pack.materialFa} ${pack.studyCode} پوسته نماد آیکون`,
        badge: isActive ? (isEn ? 'Active' : 'فعال') : pack.studyCode,
        badgeTone: isActive ? 'teal' : 'gold',
        icon: <PackArtwork name="models" packId={pack.id} size={22} />,
        onSelect: () => setIconPack(pack.id),
      };
    });

    return [...quickCommands, ...conversationItems, ...packItems];
  }, [
    activeConversationId,
    autoSpeak,
    calendar,
    conversations,
    createNewChat,
    handleOpenDataFolder,
    iconPack,
    isEn,
    locale,
    numerals,
    openSettingsTab,
    selectConversation,
    setActiveModal,
    setAutoSpeak,
    setIconPack,
    setLocale,
    setTheme,
    sidebarOpen,
    theme,
    toggleSidebar,
  ]);

  const filtered = useMemo(() => {
    const norm = normalizeSearchText(query);
    if (!norm) return allItems;

    const scored = allItems
      .map((item) => ({ item, score: scoreMatch(item, norm) }))
      .filter((entry) => entry.score > 0);

    // Keep clean section grouping while sorting best matches first inside each section
    const groupOrder: Record<PaletteGroup, number> = {
      conversations: 0,
      commands: 1,
      iconPacks: 2,
    };

    scored.sort((a, b) => {
      if (b.score !== a.score) return b.score - a.score;
      return groupOrder[a.item.group] - groupOrder[b.item.group];
    });

    return scored.map((entry) => entry.item);
  }, [allItems, query]);

  const groupedSections = useMemo(() => {
    const order: PaletteGroup[] = query.trim()
      ? ['conversations', 'commands', 'iconPacks']
      : ['commands', 'conversations', 'iconPacks'];

    const labels: Record<PaletteGroup, string> = {
      commands: isEn ? 'Quick Commands' : 'دستورات سریع',
      conversations: isEn ? 'Conversations' : 'گفت‌وگوها',
      iconPacks: isEn ? 'Artisan Icon Packs' : 'بسته‌های نماد هنری',
    };

    const buckets = new Map<PaletteGroup, PaletteItem[]>();
    for (const g of order) buckets.set(g, []);
    for (const item of filtered) {
      buckets.get(item.group)?.push(item);
    }

    const sections: { group: PaletteGroup; label: string; items: PaletteItem[] }[] = [];
    for (const g of order) {
      const items = buckets.get(g) ?? [];
      if (items.length > 0) {
        sections.push({ group: g, label: labels[g], items });
      }
    }
    return sections;
  }, [filtered, isEn, query]);

  const flatItems = useMemo(
    () => groupedSections.flatMap((section) => section.items),
    [groupedSections],
  );

  // Reset search & focus input on open
  useEffect(() => {
    if (!open) return;
    setQuery('');
    setActiveIndex(0);
    const id = requestAnimationFrame(() => {
      inputRef.current?.focus();
    });
    return () => cancelAnimationFrame(id);
  }, [open]);

  // Clamp activeIndex whenever filtered list shrinks
  useEffect(() => {
    if (flatItems.length === 0) {
      setActiveIndex(0);
    } else if (activeIndex >= flatItems.length) {
      setActiveIndex(0);
    }
  }, [activeIndex, flatItems.length]);

  // Scroll active item smoothly into view
  useEffect(() => {
    if (!open) return;
    const current = flatItems[activeIndex];
    if (!current) return;
    const node = itemRefs.current.get(current.id);
    node?.scrollIntoView?.({ block: 'nearest' });
  }, [activeIndex, flatItems, open]);

  const runItem = useCallback(
    (item: PaletteItem | undefined) => {
      if (!item) return;
      closePalette();
      item.onSelect();
    },
    [closePalette],
  );

  // Capture-phase keyboard controls while open
  useEffect(() => {
    if (!open) return;

    const onKeyDown = (e: KeyboardEvent) => {
      if (isImeComposing(e)) return;
      // Yield to ConfirmDialog if it sits above us
      if (useSettingsStore.getState().confirmDialog) return;

      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopImmediatePropagation();
        closePalette();
        return;
      }

      if (e.key === 'ArrowDown') {
        e.preventDefault();
        e.stopImmediatePropagation();
        if (flatItems.length > 0) {
          setActiveIndex((prev) => (prev + 1) % flatItems.length);
        }
        return;
      }

      if (e.key === 'ArrowUp') {
        e.preventDefault();
        e.stopImmediatePropagation();
        if (flatItems.length > 0) {
          setActiveIndex((prev) => (prev - 1 + flatItems.length) % flatItems.length);
        }
        return;
      }

      if (e.key === 'Enter') {
        e.preventDefault();
        e.stopImmediatePropagation();
        runItem(flatItems[activeIndex]);
      }
    };

    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [activeIndex, closePalette, flatItems, open, runItem]);

  if (!open) return null;

  const activeItem = flatItems[activeIndex];
  let runningIdx = -1;

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: backdrop click dismisses palette; Escape is handled globally
    // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard dismissal is handled by the window keydown listener
    <div
      id="fyby-command-palette-backdrop"
      className="fyby-modal-backdrop fixed inset-0 z-[55] flex items-start justify-center p-4 pt-[10vh]"
      onClick={(e) => {
        if (e.target === e.currentTarget) closePalette();
      }}
    >
      <div
        ref={dialogRef}
        id="fyby-command-palette"
        role="dialog"
        aria-modal="true"
        aria-label={isEn ? 'Command Palette' : 'پالت دستورات سریع'}
        className="fyby-modal-shell wool-host flex max-h-[72vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl"
      >
        <WoolSurface live />
        <div className="relative z-[1] flex min-h-0 flex-1 flex-col">
          {/* Search Input Header */}
          <div className="fyby-cmd-header flex items-center gap-2.5 border-b border-gold-hairline/40 px-4 py-3">
            <SearchIcon size={18} className="shrink-0 opacity-85" />
            <div className="fine-stitch min-w-0 flex-1">
              <input
                ref={inputRef}
                id="fyby-command-palette-input"
                type="text"
                dir="auto"
                role="combobox"
                aria-expanded="true"
                aria-controls="fyby-command-palette-list"
                aria-activedescendant={activeItem ? `fyby-cmd-opt-${activeItem.id}` : undefined}
                aria-autocomplete="list"
                value={query}
                onChange={(e) => {
                  setQuery(e.target.value);
                  setActiveIndex(0);
                }}
                placeholder={
                  isEn
                    ? 'Search conversations, commands, icon packs…'
                    : 'جستجو در گفت‌وگوها، دستورات سریع و پوسته نمادها…'
                }
                className="fyby-cmd-input w-full rounded-lg bg-transparent px-3 py-2 text-sm text-ink-primary placeholder:text-ink-muted focus:outline-none focus-visible:outline-none"
              />
            </div>
            {query && (
              <button
                type="button"
                onClick={() => {
                  setQuery('');
                  setActiveIndex(0);
                  inputRef.current?.focus();
                }}
                aria-label={isEn ? 'Clear search' : 'پاک کردن جستجو'}
                className="fyby-ghost-btn flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-ink-muted hover:text-ink-primary"
              >
                <CloseIcon size={14} />
              </button>
            )}
            <kbd
              dir="ltr"
              className="fyby-cmd-kbd bidi-ltr-isolate hidden shrink-0 rounded-md border border-border-subtle bg-inset-well px-1.5 py-0.5 font-mono text-ui-10 text-ink-muted sm:inline-block"
            >
              Esc
            </kbd>
          </div>

          {/* Results List */}
          <div
            id="fyby-command-palette-list"
            role="listbox"
            aria-label={isEn ? 'Command results' : 'نتایج دستورات'}
            className="flex-1 overflow-y-auto px-3 py-2.5"
          >
            {flatItems.length === 0 ? (
              <div className="flex flex-col items-center justify-center px-4 py-10 text-center text-xs text-ink-muted">
                <PackArtwork name="search" size={44} aura className="mb-3 opacity-85" />
                <p className="font-semibold text-ink-secondary">
                  {isEn ? 'No matching commands or conversations.' : 'نتیجه‌ای یافت نشد.'}
                </p>
                <p className="mt-1 text-ui-11 text-ink-muted">
                  {isEn
                    ? 'Try searching for a chat title, "theme", "models", or an icon pack.'
                    : 'عنوان گفت‌وگو، «پوسته»، «مدل‌ها» یا نام یک بسته نماد را جستجو کنید.'}
                </p>
              </div>
            ) : (
              <div className="space-y-3">
                {groupedSections.map((section) => (
                  <div key={section.group}>
                    <div className="mb-1 flex items-center gap-2 px-2">
                      <span className="text-ui-10-5 font-bold tracking-wide text-gold">
                        {section.label}
                      </span>
                      <span className="fyby-gold-rule-start opacity-70" aria-hidden="true" />
                      <span className="fyby-tabular-nums text-ui-10 text-ink-muted">
                        {formatDigits(section.items.length, numerals)}
                      </span>
                    </div>

                    <div className="space-y-0.5">
                      {section.items.map((item) => {
                        runningIdx += 1;
                        const idx = runningIdx;
                        const isSelected = idx === activeIndex;

                        return (
                          <button
                            key={item.id}
                            id={`fyby-cmd-opt-${item.id}`}
                            ref={(el) => {
                              if (el) {
                                itemRefs.current.set(item.id, el);
                              } else {
                                itemRefs.current.delete(item.id);
                              }
                            }}
                            type="button"
                            role="option"
                            aria-selected={isSelected}
                            data-command-id={item.id}
                            data-active={isSelected ? 'true' : undefined}
                            onMouseMove={() => {
                              if (activeIndex !== idx) setActiveIndex(idx);
                            }}
                            onClick={() => runItem(item)}
                            className="fyby-nav-item fine-stitch flex w-full items-center gap-3 rounded-xl px-3 py-2 text-start text-xs"
                          >
                            <span className="flex h-7 w-7 shrink-0 items-center justify-center">
                              {item.icon}
                            </span>

                            <div className="min-w-0 flex-1">
                              <div className="truncate font-semibold text-ink-primary">
                                {item.title}
                              </div>
                              {item.subtitle && (
                                <div className="mt-0.5 truncate text-ui-11 text-ink-muted">
                                  {item.subtitle}
                                </div>
                              )}
                            </div>

                            <div className="flex shrink-0 items-center gap-1.5">
                              {item.badge && (
                                <span
                                  className={`${
                                    item.badgeTone === 'teal' ? 'fyby-teal-pill' : 'fyby-gold-pill'
                                  } inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-ui-10 font-semibold`}
                                >
                                  {item.badgeTone === 'teal' && item.group === 'iconPacks' && (
                                    <CheckIcon size={11} />
                                  )}
                                  <span>{item.badge}</span>
                                </span>
                              )}
                              {item.shortcut && (
                                <kbd
                                  dir="ltr"
                                  className="fyby-cmd-kbd bidi-ltr-isolate rounded-md border border-border-subtle bg-inset-well px-1.5 py-0.5 font-mono text-ui-10 text-ink-secondary"
                                >
                                  {item.shortcut}
                                </kbd>
                              )}
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* Keyboard Footer Hints */}
          <div className="fyby-cmd-footer flex flex-wrap items-center justify-between gap-2 border-t border-gold-hairline/35 bg-inset-well/55 px-4 py-2 text-ui-10-5 text-ink-muted">
            <div className="flex items-center gap-3">
              <span className="inline-flex items-center gap-1">
                <kbd
                  dir="ltr"
                  className="fyby-cmd-kbd bidi-ltr-isolate rounded border border-border-subtle bg-surface px-1 py-0.2 font-mono text-ui-10 text-ink-secondary"
                >
                  ↑↓
                </kbd>
                <span>{isEn ? 'Navigate' : 'جابه‌جایی'}</span>
              </span>
              <span className="inline-flex items-center gap-1">
                <kbd
                  dir="ltr"
                  className="fyby-cmd-kbd bidi-ltr-isolate rounded border border-border-subtle bg-surface px-1 py-0.2 font-mono text-ui-10 text-ink-secondary"
                >
                  Enter
                </kbd>
                <span>{isEn ? 'Run' : 'اجرا'}</span>
              </span>
              <span className="inline-flex items-center gap-1">
                <kbd
                  dir="ltr"
                  className="fyby-cmd-kbd bidi-ltr-isolate rounded border border-border-subtle bg-surface px-1 py-0.2 font-mono text-ui-10 text-ink-secondary"
                >
                  Esc
                </kbd>
                <span>{isEn ? 'Close' : 'بستن'}</span>
              </span>
            </div>

            <span className="fyby-tabular-nums">
              {formatDigits(flatItems.length, numerals)} {isEn ? 'items' : 'مورد'}
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}
