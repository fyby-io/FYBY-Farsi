import { create } from 'zustand';

import { api, extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import type {
  AssistantPersona,
  LocalApiServerStatus,
  WebSearchConfig,
} from '@/lib/types';

import { notify, notifyErrorPayload } from './notificationStore';
import { useSettingsStore } from './settingsStore';

const WEB_SEARCH_CFG_STORAGE_KEY = 'fyby:websearch_config';

export const PREVIEW_BUILTIN_ASSISTANTS: AssistantPersona[] = [
  {
    id: 'builtin-persian-editor',
    name: 'Persian Literary Editor',
    nameFa: 'ویراستار ادبی فارسی',
    description: 'Polishes Persian prose, enforces ZWNJ (نیم‌فاصله), punctuation, and clear register.',
    descriptionFa: 'ویرایش دقیق نثر فارسی، رعایت نیم‌فاصله، نشانه‌گذاری استاندارد و خوش‌آهنگی جمله.',
    icon: 'quill',
    systemPrompt:
      'تو یک ویراستار ارشد زبان و ادبیات فارسی هستی. متن کاربر را با حفظ معنا و لحن، از نظر املایی، نیم‌فاصله، نشانه‌گذاری فارسی و شیوایی جمله بازنویسی و صیقل بده.',
    modelProfileId: null,
    temperature: 0.35,
    topP: 0.85,
    knowledgeCollectionId: null,
    allowedMcpServers: [],
    isBuiltin: true,
    createdAt: '2026-01-01T00:00:00Z',
    updatedAt: '2026-01-01T00:00:00Z',
  },
  {
    id: 'builtin-translator-fa-en',
    name: 'Academic Translator (FA ↔ EN)',
    nameFa: 'مترجم تخصصی فارسی ↔ انگلیسی',
    description: 'Faithful bilingual technical and academic translation with terminology preservation.',
    descriptionFa: 'ترجمه دقیق و روان علمی و فنی میان فارسی و انگلیسی با حفظ اصطلاحات تخصصی.',
    icon: 'translate',
    systemPrompt:
      'تو یک مترجم تخصصی دوزبانه (فارسی ↔ انگلیسی) هستی. هر متن انگلیسی را به فارسی طبیعی و دقیق و هر متن فارسی را به انگلیسی حرفه‌ای برگردان.',
    modelProfileId: null,
    temperature: 0.25,
    topP: 0.85,
    knowledgeCollectionId: null,
    allowedMcpServers: [],
    isBuiltin: true,
    createdAt: '2026-01-01T00:00:00Z',
    updatedAt: '2026-01-01T00:00:00Z',
  },
  {
    id: 'builtin-rust-react-dev',
    name: 'Rust & React Engineer',
    nameFa: 'مهندس Rust و React',
    description: 'Pragmatic systems & frontend engineer focused on clean, safe, idiomatic code.',
    descriptionFa: 'برنامه‌نویس ارشد Rust، TypeScript و React با تمرکز بر کد تمیز، امن و قابل آزمون.',
    icon: 'code',
    systemPrompt:
      'تو یک مهندس نرم‌افزار ارشد مسلط به Rust، TypeScript و React هستی. راه‌حل‌های دقیق، امن و قابل آزمون ارائه بده.',
    modelProfileId: null,
    temperature: 0.2,
    topP: 0.9,
    knowledgeCollectionId: null,
    allowedMcpServers: [],
    isBuiltin: true,
    createdAt: '2026-01-01T00:00:00Z',
    updatedAt: '2026-01-01T00:00:00Z',
  },
  {
    id: 'builtin-doc-analyst',
    name: 'Document & Research Analyst',
    nameFa: 'تحلیل‌گر اسناد و پژوهش',
    description: 'Grounded analysis, structured synthesis, and citation-first answers from local documents.',
    descriptionFa: 'تحلیل دقیق اسناد محلی و پژوهش‌های علمی با ارجاع شفاف به منبع و خلاصه‌سازی ساختارمند.',
    icon: 'book',
    systemPrompt:
      'تو یک تحلیل‌گر دقیق اسناد و پژوهشگر هستی. پاسخ را بر پایه شواهد موجود در اسناد محلی یا منابع جستجو بنویس و نام سند یا بخش مربوط را ذکر کن.',
    modelProfileId: null,
    temperature: 0.3,
    topP: 0.85,
    knowledgeCollectionId: null,
    allowedMcpServers: [],
    isBuiltin: true,
    createdAt: '2026-01-01T00:00:00Z',
    updatedAt: '2026-01-01T00:00:00Z',
  },
];

const DEFAULT_WEB_SEARCH_CONFIG: WebSearchConfig = {
  provider: 'duckduckgo',
  searxngUrl: '',
  apiKey: '',
  maxResults: 5,
};

function loadWebSearchConfig(): WebSearchConfig {
  if (typeof localStorage === 'undefined') return DEFAULT_WEB_SEARCH_CONFIG;
  try {
    const raw = localStorage.getItem(WEB_SEARCH_CFG_STORAGE_KEY);
    if (!raw) return DEFAULT_WEB_SEARCH_CONFIG;
    const parsed = JSON.parse(raw) as Partial<WebSearchConfig>;
    return {
      provider: parsed.provider || 'duckduckgo',
      searxngUrl: parsed.searxngUrl ?? '',
      apiKey: parsed.apiKey ?? '',
      maxResults: parsed.maxResults ?? 5,
    };
  } catch {
    return DEFAULT_WEB_SEARCH_CONFIG;
  }
}

interface AssistantWorkstationState {
  assistants: AssistantPersona[];
  activeAssistantId: string | null;
  loadingAssistants: boolean;

  /** Strictly OFF by default so FYBY makes zero outbound web search calls unless explicitly toggled ON! */
  webSearchEnabled: boolean;
  webSearchConfig: WebSearchConfig;

  /** Opt-in Local OpenAI-Compatible API Server (`127.0.0.1:<port>/v1`) */
  localApiStatus: LocalApiServerStatus;
  localApiBusy: boolean;

  hydrate: () => Promise<void>;
  setActiveAssistantId: (id: string | null) => void;
  getActiveAssistant: () => AssistantPersona | null;
  saveAssistant: (payload: {
    id?: string | null;
    name: string;
    nameFa: string;
    description?: string;
    descriptionFa?: string;
    icon?: string;
    systemPrompt?: string;
    modelProfileId?: string | null;
    temperature?: number | null;
    topP?: number | null;
    knowledgeCollectionId?: string | null;
    allowedMcpServers?: string[];
  }) => Promise<AssistantPersona | null>;
  deleteAssistant: (id: string) => Promise<void>;

  setWebSearchEnabled: (enabled: boolean) => void;
  updateWebSearchConfig: (patch: Partial<WebSearchConfig>) => void;

  refreshLocalApiStatus: () => Promise<void>;
  startLocalApi: (port?: number, apiKey?: string | null) => Promise<void>;
  stopLocalApi: () => Promise<void>;
}

export const useAssistantStore = create<AssistantWorkstationState>((set, get) => ({
  assistants: PREVIEW_BUILTIN_ASSISTANTS,
  activeAssistantId: null,
  loadingAssistants: false,

  webSearchEnabled: false,
  webSearchConfig: loadWebSearchConfig(),

  localApiStatus: {
    running: false,
    host: '127.0.0.1',
    port: 1234,
    baseUrl: 'http://127.0.0.1:1234/v1',
    apiKey: '',
    activeModelName: null,
  },
  localApiBusy: false,

  hydrate: async () => {
    set({ loadingAssistants: true });
    if (!isTauriRuntime()) {
      set({ loadingAssistants: false });
      return;
    }
    try {
      const [assistants, localApiStatus] = await Promise.all([
        api.listAssistants(),
        api.getLocalApiStatus(),
      ]);
      set({ assistants, localApiStatus, loadingAssistants: false });
    } catch {
      set({ loadingAssistants: false });
    }
  },

  setActiveAssistantId: (id) => set({ activeAssistantId: id }),

  getActiveAssistant: () => {
    const { assistants, activeAssistantId } = get();
    if (!activeAssistantId) return null;
    return assistants.find((a) => a.id === activeAssistantId) ?? null;
  },

  saveAssistant: async (payload) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (!isTauriRuntime()) {
      const now = new Date().toISOString();
      const created: AssistantPersona = {
        id: payload.id || `custom-${Date.now()}`,
        name: payload.name.trim() || payload.nameFa.trim(),
        nameFa: payload.nameFa.trim() || payload.name.trim(),
        description: payload.description?.trim() ?? '',
        descriptionFa: payload.descriptionFa?.trim() ?? '',
        icon: payload.icon || 'spark',
        systemPrompt: payload.systemPrompt?.trim() ?? '',
        modelProfileId: payload.modelProfileId ?? null,
        temperature: payload.temperature ?? null,
        topP: payload.topP ?? null,
        knowledgeCollectionId: payload.knowledgeCollectionId ?? null,
        allowedMcpServers: payload.allowedMcpServers ?? [],
        isBuiltin: false,
        createdAt: now,
        updatedAt: now,
      };
      set((s) => ({
        assistants: [
          ...s.assistants.filter((a) => a.id !== created.id),
          created,
        ],
      }));
      notify({
        tone: 'success',
        message: isEn
          ? `Saved assistant "${created.name}".`
          : `دستیار «${created.nameFa}» ذخیره شد.`,
      });
      return created;
    }
    try {
      const saved = await api.saveAssistant(payload);
      await get().hydrate();
      notify({
        tone: 'success',
        message: isEn
          ? `Saved assistant "${saved.name}".`
          : `دستیار «${saved.nameFa}» ذخیره شد.`,
      });
      return saved;
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err));
      return null;
    }
  },

  deleteAssistant: async (id) => {
    if (!isTauriRuntime()) {
      set((s) => ({
        assistants: s.assistants.filter((a) => a.id !== id || a.isBuiltin),
        activeAssistantId: s.activeAssistantId === id ? null : s.activeAssistantId,
      }));
      return;
    }
    try {
      await api.deleteAssistant(id);
      set((s) => ({
        activeAssistantId: s.activeAssistantId === id ? null : s.activeAssistantId,
      }));
      await get().hydrate();
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err));
    }
  },

  setWebSearchEnabled: (webSearchEnabled) => set({ webSearchEnabled }),

  updateWebSearchConfig: (patch) =>
    set((s) => {
      const next: WebSearchConfig = { ...s.webSearchConfig, ...patch };
      if (typeof localStorage !== 'undefined') {
        try {
          localStorage.setItem(WEB_SEARCH_CFG_STORAGE_KEY, JSON.stringify(next));
        } catch {
          // ignore storage quota errors
        }
      }
      return { webSearchConfig: next };
    }),

  refreshLocalApiStatus: async () => {
    if (!isTauriRuntime()) return;
    try {
      const status = await api.getLocalApiStatus();
      set({ localApiStatus: status });
    } catch {
      // ignore
    }
  },

  startLocalApi: async (port = 1234, apiKey = null) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    set({ localApiBusy: true });
    if (!isTauriRuntime()) {
      const generatedKey = apiKey || `fyby-${Math.random().toString(36).slice(2, 14)}`;
      set({
        localApiBusy: false,
        localApiStatus: {
          running: true,
          host: '127.0.0.1',
          port,
          baseUrl: `http://127.0.0.1:${port}/v1`,
          apiKey: generatedKey,
          activeModelName: 'local-gguf-preview',
        },
      });
      notify({
        tone: 'success',
        message: isEn
          ? `Local OpenAI API listening on 127.0.0.1:${port}/v1`
          : `سرور API محلی روی \u2066http://127.0.0.1:${port}/v1\u2069 فعال شد.`,
      });
      return;
    }
    try {
      const status = await api.startLocalApiServer(port, apiKey);
      set({ localApiStatus: status, localApiBusy: false });
      notify({
        tone: 'success',
        message: isEn
          ? `Local OpenAI API listening on ${status.baseUrl}`
          : `سرور API محلی روی \u2066${status.baseUrl}\u2069 فعال شد.`,
      });
    } catch (err) {
      set({ localApiBusy: false });
      notifyErrorPayload(extractErrorPayload(err));
    }
  },

  stopLocalApi: async () => {
    set({ localApiBusy: true });
    if (!isTauriRuntime()) {
      set((s) => ({
        localApiBusy: false,
        localApiStatus: {
          ...s.localApiStatus,
          running: false,
          apiKey: '',
        },
      }));
      return;
    }
    try {
      const status = await api.stopLocalApiServer();
      set({ localApiStatus: status, localApiBusy: false });
    } catch (err) {
      set({ localApiBusy: false });
      notifyErrorPayload(extractErrorPayload(err));
    }
  },
}));
