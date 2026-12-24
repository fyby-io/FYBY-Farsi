import { type ChangeEvent, useEffect, useMemo, useRef, useState } from 'react';
import { SwitchField } from '@/components/brand/SwitchField';
import { DialogTabs } from '@/components/dialogs/DialogTabs';
import { desktopActionAvailable } from '@/components/dialogs/desktopAction';
import { PackSelect } from '@/components/dialogs/PackFormControls';
import { StudioDialog, useDialogPresence } from '@/components/dialogs/StudioDialog';
import {
  CheckIcon,
  ChevronRightIcon,
  CloseIcon,
  CopyIcon,
  DatasetExportIcon,
  DownloadIcon,
  FolderIcon,
  GirihIcon,
  GlobeIcon,
  KetabIcon,
  LachakCorner,
  McpPlugIcon,
  NeyWaveIcon,
  PackArtwork,
  PackUiIcon,
  RefreshIcon,
  ServerApiIcon,
  ShamsehIcon,
  StopIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { TraySurface } from '@/components/materials/TraySurface';
import { WoolSurface } from '@/components/materials/WoolSurface';
import {
  type ArtworkIconName,
  getIconPack,
  ICON_PACK_LIST,
  type UiIconName,
} from '@/lib/iconPacks';
import { getTrayFinishLabel } from '@/lib/materials';
import { formatBytes, formatDigits } from '@/lib/persian';
import { getDisplayShortcutKeys, SHORTCUTS } from '@/lib/shortcuts';
import {
  api,
  extractErrorPayload,
  isTauriRuntime,
  pickBackupJsonOpenPath,
  pickBackupJsonSavePath,
  pickSqliteBackupSavePath,
} from '@/lib/tauri';
import { THEME_ICONS, THEME_MODES, THEME_NAMES } from '@/lib/themes';
import type {
  BackendPreference,
  DataSubdir,
  PartialDownloadInfo,
  RemoteProviderConfig,
} from '@/lib/types';
import { useAssistantStore } from '@/stores/assistantStore';
import { useChatStore } from '@/stores/chatStore';
import { useMcpStore } from '@/stores/mcpStore';
import { useModelStore } from '@/stores/modelStore';
import {
  type DesktopNotificationPermission,
  getDesktopNotificationPermission,
  notify,
  notifyErrorPayload,
  requestDesktopNotificationPermission,
} from '@/stores/notificationStore';
import {
  type FontScale,
  previewRemoteChatEndpoint,
  type SettingsTab,
  TOAST_DURATION_OPTIONS,
  useSettingsStore,
} from '@/stores/settingsStore';

import { MaterialStudio } from './MaterialStudio';

const PREVIEW_ARTWORKS: readonly ArtworkIconName[] = ['app-mark', 'new-chat', 'models', 'voice'];

const PREVIEW_UI_ICONS: readonly UiIconName[] = [
  'send',
  'conversations',
  'search',
  'favorite',
  'copy',
  'regenerate',
  'export',
];

const MAX_TOKEN_PRESETS: readonly (number | null)[] = [null, 512, 1024, 2048, 4096];

const MIN_CUDA_12_4_DRIVER = 550.54;
const LOW_DISK_WARNING_BYTES = 5 * 1024 * 1024 * 1024;

interface RemotePreset {
  id: string;
  label: string;
  baseUrl: string;
  defaultModel: string;
  format: RemoteProviderConfig['format'];
  sampleModels: readonly string[];
}

const REMOTE_PROVIDER_PRESETS: readonly RemotePreset[] = [
  {
    id: 'ollama',
    label: 'Ollama',
    baseUrl: 'http://127.0.0.1:11434',
    defaultModel: 'qwen2.5:7b',
    format: 'open_ai_compatible',
    sampleModels: ['qwen2.5:7b', 'gemma3:12b', 'deepseek-r1:8b'],
  },
  {
    id: 'lm-studio',
    label: 'LM Studio',
    baseUrl: 'http://127.0.0.1:1234',
    defaultModel: 'local-model',
    format: 'open_ai_compatible',
    sampleModels: ['qwen2.5-7b-instruct', 'aya-expanse-8b', 'llama-3.1-8b'],
  },
  {
    id: 'openai',
    label: 'OpenAI',
    baseUrl: 'https://api.openai.com',
    defaultModel: 'gpt-4o-mini',
    format: 'open_ai_compatible',
    sampleModels: ['gpt-4o-mini', 'gpt-4o', 'o3-mini'],
  },
  {
    id: 'anthropic',
    label: 'Anthropic',
    baseUrl: 'https://api.anthropic.com',
    defaultModel: 'claude-sonnet-4-5',
    format: 'anthropic_messages',
    sampleModels: ['claude-sonnet-4-5', 'claude-3-5-haiku-latest', 'claude-opus-4-1'],
  },
  {
    id: 'openrouter',
    label: 'OpenRouter',
    baseUrl: 'https://openrouter.ai/api',
    defaultModel: 'qwen/qwen-2.5-72b-instruct',
    format: 'open_ai_compatible',
    sampleModels: [
      'qwen/qwen-2.5-72b-instruct',
      'anthropic/claude-3.5-sonnet',
      'google/gemini-2.5-pro',
    ],
  },
];

function parseNvidiaDriverVersion(raw: string | null | undefined): number | null {
  if (!raw) return null;
  const match = raw.trim().match(/^(\d+(?:\.\d+)?)/);
  if (!match) return null;
  const num = Number.parseFloat(match[1]);
  return Number.isFinite(num) ? num : null;
}

export function SettingsModal() {
  const activeModal = useSettingsStore((s) => s.activeModal);
  const present = useDialogPresence(activeModal, 'settings');
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const settingsInitialTab = useSettingsStore((s) => s.settingsInitialTab);
  const setSettingsInitialTab = useSettingsStore((s) => s.setSettingsInitialTab);

  // Appearance & Localization
  const theme = useSettingsStore((s) => s.theme);
  const setTheme = useSettingsStore((s) => s.setTheme);
  const materials = useSettingsStore((s) => s.materials);
  const setMaterials = useSettingsStore((s) => s.setMaterials);
  const iconPack = useSettingsStore((s) => s.iconPack);
  const setIconPack = useSettingsStore((s) => s.setIconPack);
  const locale = useSettingsStore((s) => s.locale);
  const setLocale = useSettingsStore((s) => s.setLocale);
  const calendar = useSettingsStore((s) => s.calendar);
  const setCalendar = useSettingsStore((s) => s.setCalendar);
  const numerals = useSettingsStore((s) => s.numerals);
  const setNumerals = useSettingsStore((s) => s.setNumerals);
  const fontScale = useSettingsStore((s) => s.fontScale);
  const setFontScale = useSettingsStore((s) => s.setFontScale);

  // Chat & Generation
  const sendKey = useSettingsStore((s) => s.sendKey);
  const setSendKey = useSettingsStore((s) => s.setSendKey);
  const autoScroll = useSettingsStore((s) => s.autoScroll);
  const setAutoScroll = useSettingsStore((s) => s.setAutoScroll);
  const showTokenMetrics = useSettingsStore((s) => s.showTokenMetrics);
  const setShowTokenMetrics = useSettingsStore((s) => s.setShowTokenMetrics);
  const confirmBeforeDelete = useSettingsStore((s) => s.confirmBeforeDelete);
  const setConfirmBeforeDelete = useSettingsStore((s) => s.setConfirmBeforeDelete);
  const singleDollarMath = useSettingsStore((s) => s.singleDollarMath);
  const setSingleDollarMath = useSettingsStore((s) => s.setSingleDollarMath);
  const defaultSystemPrompt = useSettingsStore((s) => s.defaultSystemPrompt);
  const setDefaultSystemPrompt = useSettingsStore((s) => s.setDefaultSystemPrompt);
  const defaultTemperature = useSettingsStore((s) => s.defaultTemperature);
  const setDefaultTemperature = useSettingsStore((s) => s.setDefaultTemperature);
  const defaultTopP = useSettingsStore((s) => s.defaultTopP);
  const setDefaultTopP = useSettingsStore((s) => s.setDefaultTopP);
  const defaultRepeatPenalty = useSettingsStore((s) => s.defaultRepeatPenalty);
  const setDefaultRepeatPenalty = useSettingsStore((s) => s.setDefaultRepeatPenalty);
  const defaultMaxTokens = useSettingsStore((s) => s.defaultMaxTokens);
  const setDefaultMaxTokens = useSettingsStore((s) => s.setDefaultMaxTokens);
  const resetGenerationDefaults = useSettingsStore((s) => s.resetGenerationDefaults);

  // Hardware, Engine & Remote
  const backendPreference = useSettingsStore((s) => s.backendPreference);
  const setBackendPreference = useSettingsStore((s) => s.setBackendPreference);
  const preferredGpuIndex = useSettingsStore((s) => s.preferredGpuIndex);
  const setPreferredGpuIndex = useSettingsStore((s) => s.setPreferredGpuIndex);
  const noMmap = useSettingsStore((s) => s.noMmap);
  const setNoMmap = useSettingsStore((s) => s.setNoMmap);
  const hfToken = useSettingsStore((s) => s.hfToken);
  const setHfToken = useSettingsStore((s) => s.setHfToken);
  const hfMirror = useSettingsStore((s) => s.hfMirror);
  const setHfMirror = useSettingsStore((s) => s.setHfMirror);
  const llamaBinaryOverride = useSettingsStore((s) => s.llamaBinaryOverride);
  const setLlamaBinaryOverride = useSettingsStore((s) => s.setLlamaBinaryOverride);
  const piperBinaryOverride = useSettingsStore((s) => s.piperBinaryOverride);
  const setPiperBinaryOverride = useSettingsStore((s) => s.setPiperBinaryOverride);
  const sdBinaryOverride = useSettingsStore((s) => s.sdBinaryOverride);
  const setSdBinaryOverride = useSettingsStore((s) => s.setSdBinaryOverride);
  const autoLoadLastModel = useSettingsStore((s) => s.autoLoadLastModel);
  const setAutoLoadLastModel = useSettingsStore((s) => s.setAutoLoadLastModel);
  const lastLoadedModelProfileId = useSettingsStore((s) => s.lastLoadedModelProfileId);
  const useRemoteProvider = useSettingsStore((s) => s.useRemoteProvider);
  const setUseRemoteProvider = useSettingsStore((s) => s.setUseRemoteProvider);
  const remoteProvider = useSettingsStore((s) => s.remoteProvider);
  const setRemoteProvider = useSettingsStore((s) => s.setRemoteProvider);
  const flushRemoteProviderSave = useSettingsStore((s) => s.flushRemoteProviderSave);
  const remoteProviders = useSettingsStore((s) => s.remoteProviders);
  const activeRemoteProviderId = useSettingsStore((s) => s.activeRemoteProviderId);
  const selectRemoteProviderProfile = useSettingsStore((s) => s.selectRemoteProviderProfile);
  const saveRemoteProviderProfile = useSettingsStore((s) => s.saveRemoteProviderProfile);
  const deleteRemoteProviderProfile = useSettingsStore((s) => s.deleteRemoteProviderProfile);
  const hardware = useSettingsStore((s) => s.hardware);
  const cudaStatus = useSettingsStore((s) => s.cudaStatus);
  const cudaDownloadProgress = useSettingsStore((s) => s.cudaDownloadProgress);
  const installCudaPack = useSettingsStore((s) => s.installCudaPack);
  const cancelCudaPackDownload = useSettingsStore((s) => s.cancelCudaPackDownload);
  const uninstallCudaPack = useSettingsStore((s) => s.uninstallCudaPack);

  // Notifications & Sound
  const notificationsEnabled = useSettingsStore((s) => s.notificationsEnabled);
  const setNotificationsEnabled = useSettingsStore((s) => s.setNotificationsEnabled);
  const notifyOnGenerationComplete = useSettingsStore((s) => s.notifyOnGenerationComplete);
  const setNotifyOnGenerationComplete = useSettingsStore((s) => s.setNotifyOnGenerationComplete);
  const notifyOnDownloadComplete = useSettingsStore((s) => s.notifyOnDownloadComplete);
  const setNotifyOnDownloadComplete = useSettingsStore((s) => s.setNotifyOnDownloadComplete);
  const notificationSound = useSettingsStore((s) => s.notificationSound);
  const setNotificationSound = useSettingsStore((s) => s.setNotificationSound);
  const toastDurationMs = useSettingsStore((s) => s.toastDurationMs);
  const setToastDurationMs = useSettingsStore((s) => s.setToastDurationMs);

  // Data, Backup & Safety
  const appDataDir = useSettingsStore((s) => s.appDataDir);
  const storageStats = useSettingsStore((s) => s.storageStats);
  const refreshStorageStats = useSettingsStore((s) => s.refreshStorageStats);
  const exportSettingsJson = useSettingsStore((s) => s.exportSettingsJson);
  const importSettingsJson = useSettingsStore((s) => s.importSettingsJson);
  const resetAllSettings = useSettingsStore((s) => s.resetAllSettings);
  const requestConfirm = useSettingsStore((s) => s.requestConfirm);

  // Cross-store live diagnostics & preview counts
  const sidecar = useModelStore((s) => s.sidecar);
  const profiles = useModelStore((s) => s.profiles);
  const refreshSidecar = useModelStore((s) => s.refreshSidecar);
  const conversations = useChatStore((s) => s.conversations);
  const messagesByConv = useChatStore((s) => s.messagesByConv);

  // Local OpenAI API Server, Privacy Web Search & MCP Quick Status
  const localApiStatus = useAssistantStore((s) => s.localApiStatus);
  const localApiBusy = useAssistantStore((s) => s.localApiBusy);
  const startLocalApi = useAssistantStore((s) => s.startLocalApi);
  const stopLocalApi = useAssistantStore((s) => s.stopLocalApi);
  const refreshLocalApiStatus = useAssistantStore((s) => s.refreshLocalApiStatus);
  const webSearchConfig = useAssistantStore((s) => s.webSearchConfig);
  const updateWebSearchConfig = useAssistantStore((s) => s.updateWebSearchConfig);
  const mcpServers = useMcpStore((s) => s.servers);
  const mcpRuntimes = useMcpStore((s) => s.runtimes);

  const [localApiPortInput, setLocalApiPortInput] = useState(String(localApiStatus.port || 1234));
  const [copiedLocalApi, setCopiedLocalApi] = useState(false);

  useEffect(() => {
    if (activeModal === 'settings') {
      void refreshLocalApiStatus();
    }
  }, [activeModal, refreshLocalApiStatus]);

  const [requestedTab, setRequestedTab] = useState<SettingsTab>(settingsInitialTab);
  const [testingRemote, setTestingRemote] = useState(false);
  const [fetchedRemoteModels, setFetchedRemoteModels] = useState<string[]>([]);
  const [remoteModelDropdownOpen, setRemoteModelDropdownOpen] = useState(false);
  const [showRemoteApiKey, setShowRemoteApiKey] = useState(false);
  const [showHfToken, setShowHfToken] = useState(false);

  const [logsExpanded, setLogsExpanded] = useState(false);
  const [copiedLogs, setCopiedLogs] = useState(false);
  const [refreshingLogs, setRefreshingLogs] = useState(false);

  const [refreshingStats, setRefreshingStats] = useState(false);
  const [partialDownloads, setPartialDownloads] = useState<PartialDownloadInfo[]>([]);
  const [cleaningPartials, setCleaningPartials] = useState(false);
  const [backingUpDb, setBackingUpDb] = useState(false);
  const [exportingFullBackup, setExportingFullBackup] = useState(false);
  const [importingFullBackup, setImportingFullBackup] = useState(false);

  const [desktopPermission, setDesktopPermission] =
    useState<DesktopNotificationPermission>('default');
  const [importPanelOpen, setImportPanelOpen] = useState(false);
  const [importDraft, setImportDraft] = useState('');

  const fileInputRef = useRef<HTMLInputElement>(null);

  const isOpen = activeModal === 'settings';
  const plain = theme === 'plain';
  const activeTab: SettingsTab =
    plain && requestedTab === 'materials' ? 'appearance' : requestedTab;

  // Sync active tab whenever modal opens or settingsInitialTab changes (e.g. Ctrl+/)
  useEffect(() => {
    if (isOpen) {
      setRequestedTab(settingsInitialTab);
    }
  }, [isOpen, settingsInitialTab]);

  // Flush any pending debounced remote provider draft when modal closes or unmounts
  useEffect(() => {
    if (!isOpen) {
      void flushRemoteProviderSave();
    }
    return () => {
      void flushRemoteProviderSave();
    };
  }, [isOpen, flushRemoteProviderSave]);

  // Refresh contextual diagnostics when switching into relevant tabs
  useEffect(() => {
    if (!isOpen) return;
    if (activeTab === 'data') {
      void refreshStorageStats();
      if (isTauriRuntime()) {
        void api
          .listPartialDownloads()
          .then(setPartialDownloads)
          .catch(() => {});
      }
    } else if (activeTab === 'hardware') {
      void refreshSidecar();
    } else if (activeTab === 'notifications') {
      setDesktopPermission(getDesktopNotificationPermission());
    }
  }, [isOpen, activeTab, refreshSidecar, refreshStorageStats]);

  const filteredRemoteModels = useMemo(() => {
    const q = remoteProvider.defaultModel.trim().toLowerCase();
    if (!q) return fetchedRemoteModels;
    const matches = fetchedRemoteModels.filter((m) => m.toLowerCase().includes(q));
    return matches.length > 0 ? matches : fetchedRemoteModels;
  }, [fetchedRemoteModels, remoteProvider.defaultModel]);

  if (!present) return null;

  const isEn = locale === 'en';
  const isMac = hardware?.os === 'macos';
  const llamaBinName = isMac ? 'llama-server' : 'llama-server.exe';
  const piperBinName = isMac ? 'piper' : 'piper.exe';
  const sdBinName = isMac ? 'sd-cli' : 'sd-cli.exe';
  const activePackMeta = getIconPack(iconPack);
  const recentLogs = sidecar?.recentLogs ?? [];
  const lastModelProfile = lastLoadedModelProfileId
    ? profiles.find((p) => p.id === lastLoadedModelProfileId)
    : null;

  const endpointPreview = previewRemoteChatEndpoint(remoteProvider.baseUrl, remoteProvider.format);

  // Detect NVIDIA driver < 550.54 for CUDA 12.4 compatibility warning
  const nvidiaDriverNumber =
    hardware?.primaryGpu?.vendor === 'nvidia'
      ? parseNvidiaDriverVersion(hardware.primaryGpu.driverVersion)
      : null;
  const nvidiaDriverOutdated =
    nvidiaDriverNumber !== null && nvidiaDriverNumber < MIN_CUDA_12_4_DRIVER;

  const verifiedBackendMismatch = Boolean(
    sidecar?.running &&
      sidecar.backend &&
      sidecar.activeBackendVerified &&
      sidecar.backend.toLowerCase() !== sidecar.activeBackendVerified.toLowerCase(),
  );

  // In non-Tauri preview, enrich storage counts dynamically from live chatStore
  const previewMessageCount = Object.values(messagesByConv).reduce(
    (sum, list) => sum + list.length,
    0,
  );
  const previewStarredCount = conversations.reduce((sum, c) => sum + c.starredCount, 0);
  const displayStats = {
    dataDir:
      storageStats?.dataDir ||
      appDataDir ||
      (isMac ? '~/Library/Application Support/FYBY' : '%LOCALAPPDATA%\\FYBY'),
    dbBytes: storageStats?.dbBytes ?? 0,
    modelsBytes: (storageStats?.modelsBytes ?? 0) + (storageStats?.lorasBytes ?? 0),
    ttsBytes: storageStats?.ttsBytes ?? 0,
    exportsBytes: storageStats?.exportsBytes ?? 0,
    totalBytes: storageStats?.totalBytes ?? 0,
    freeDiskBytes: storageStats?.freeDiskBytes ?? 0,
    partialDownloadBytes:
      storageStats?.partialDownloadBytes ??
      partialDownloads.reduce((acc, item) => acc + item.bytes, 0),
    conversationCount: isTauriRuntime()
      ? (storageStats?.conversationCount ?? conversations.length)
      : conversations.length,
    messageCount: isTauriRuntime()
      ? (storageStats?.messageCount ?? previewMessageCount)
      : previewMessageCount,
    starredCount: isTauriRuntime()
      ? (storageStats?.starredCount ?? previewStarredCount)
      : previewStarredCount,
  };

  const lowFreeDiskSpace =
    displayStats.freeDiskBytes > 0 && displayStats.freeDiskBytes < LOW_DISK_WARNING_BYTES;

  const selectTab = (tab: SettingsTab) => {
    setRequestedTab(tab);
    setSettingsInitialTab(tab);
  };

  const activeRemoteProfile = remoteProviders.find((p) => p.id === activeRemoteProviderId) ?? null;

  const handleSelectRemoteProfile = (profileId: string) => {
    selectRemoteProviderProfile(profileId);
    setShowRemoteApiKey(false);
    setFetchedRemoteModels([]);
    setRemoteModelDropdownOpen(false);
  };

  const handleCreateCustomProfile = () => {
    const nextIndex = remoteProviders.length + 1;
    const label = isEn
      ? `Custom Provider ${nextIndex}`
      : `ارائه‌دهنده سفارشی ${formatDigits(nextIndex, numerals)}`;
    void saveRemoteProviderProfile(
      {
        label,
        presetId: null,
        baseUrl: 'https://api.openai.com',
        defaultModel: '',
        format: 'open_ai_compatible',
        apiKey: null,
      },
      { activate: true },
    );
    setShowRemoteApiKey(false);
    setFetchedRemoteModels([]);
    setRemoteModelDropdownOpen(false);
  };

  const handleDeleteRemoteProfile = (profileId: string) => {
    const target = remoteProviders.find((p) => p.id === profileId);
    const label = target?.label ?? profileId;

    const runDelete = async () => {
      try {
        await deleteRemoteProviderProfile(profileId);
        setShowRemoteApiKey(false);
        setFetchedRemoteModels([]);
        setRemoteModelDropdownOpen(false);
        notify({
          message: isEn ? `Removed profile "${label}".` : `پروفایل «${label}» حذف شد.`,
          tone: 'info',
          category: 'system',
        });
      } catch (err) {
        notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
      }
    };

    if (confirmBeforeDelete) {
      requestConfirm({
        title: isEn ? `Delete "${label}"?` : `حذف پروفایل «${label}»؟`,
        description: isEn
          ? 'This permanently removes the saved remote provider profile and its stored API key from this device.'
          : 'این کار پروفایل ارائه‌دهنده خارجی و کلید API ذخیره‌شده آن را به‌طور دائمی از این دستگاه حذف می‌کند.',
        confirmLabel: isEn ? 'Delete Profile' : 'حذف پروفایل',
        cancelLabel: isEn ? 'Cancel' : 'انصراف',
        tone: 'danger',
        onConfirm: runDelete,
      });
    } else {
      void runDelete();
    }
  };

  const handleApplyRemotePreset = (preset: RemotePreset) => {
    const existing = remoteProviders.find(
      (p) => p.presetId === preset.id || p.id === `remote-${preset.id}`,
    );
    if (existing) {
      selectRemoteProviderProfile(existing.id);
    } else {
      // Never copy apiKey from the previously active profile into a new vendor preset
      void saveRemoteProviderProfile(
        {
          id: `remote-${preset.id}`,
          presetId: preset.id,
          label: preset.label,
          baseUrl: preset.baseUrl,
          defaultModel: preset.defaultModel,
          format: preset.format,
          apiKey: null,
        },
        { activate: true },
      );
    }
    setShowRemoteApiKey(false);
    setRemoteModelDropdownOpen(false);
    setFetchedRemoteModels([...preset.sampleModels]);
  };

  const handleTestRemote = async () => {
    await flushRemoteProviderSave();
    if (!endpointPreview.valid) {
      notify({
        message: isEn
          ? 'Please enter a valid http:// or https:// Base URL first.'
          : 'لطفاً ابتدا یک آدرس معتبر http:// یا https:// وارد کنید.',
        tone: 'error',
        category: 'system',
      });
      return;
    }

    if (!isTauriRuntime()) {
      const matchedPreset = REMOTE_PROVIDER_PRESETS.find(
        (p) =>
          p.format === remoteProvider.format &&
          remoteProvider.baseUrl
            .toLowerCase()
            .includes(p.baseUrl.replace(/^https?:\/\//, '').split('/')[0]),
      );
      const previewModels = matchedPreset
        ? [...matchedPreset.sampleModels]
        : [remoteProvider.defaultModel || 'qwen2.5:7b', 'gemma3:12b', 'deepseek-r1:8b'];
      setFetchedRemoteModels(previewModels);
      setRemoteModelDropdownOpen(true);
      notify({
        message: isEn
          ? `Preview mode: loaded ${formatDigits(previewModels.length, numerals)} sample models (live network checks run in desktop Tauri).`
          : `حالت پیش‌نمایش: ${formatDigits(previewModels.length, numerals)} مدل نمونه بارگذاری شد (تست واقعی در نسخه دسکتاپ فعال است).`,
        tone: 'info',
        category: 'system',
      });
      return;
    }

    setTestingRemote(true);
    try {
      const [health, models] = await api.testRemoteProvider(remoteProvider);
      if (health.ok) {
        const ids = models.map((m) => m.id).filter(Boolean);
        setFetchedRemoteModels(ids);
        if (ids.length > 0) {
          setRemoteModelDropdownOpen(true);
          if (!remoteProvider.defaultModel.trim()) {
            setRemoteProvider({ ...remoteProvider, defaultModel: ids[0] });
            void flushRemoteProviderSave();
          }
        }
        notify({
          message: isEn
            ? `Connected (${formatDigits(ids.length, numerals)} models fetched).`
            : `اتصال برقرار شد (${formatDigits(ids.length, numerals)} مدل دریافت شد).`,
          tone: 'success',
          category: 'system',
        });
      } else {
        setFetchedRemoteModels([]);
        notify({
          message: isEn ? `Connection failed: ${health.detail}` : `پاسخ ناموفق: ${health.detail}`,
          tone: 'error',
          category: 'system',
        });
      }
    } catch (err) {
      setFetchedRemoteModels([]);
      notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
    } finally {
      setTestingRemote(false);
    }
  };

  const handleCopyLogs = async () => {
    const text = recentLogs.join('\n');
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setCopiedLogs(true);
      setTimeout(() => setCopiedLogs(false), 1800);
      notify({
        message: isEn ? 'Sidecar logs copied to clipboard.' : 'لاگ‌های موتور در حافظه کپی شد.',
        tone: 'success',
        category: 'system',
      });
    } catch {
      notify({
        message: isEn ? 'Failed to copy logs.' : 'امکان کپی کردن لاگ‌ها وجود نداشت.',
        tone: 'error',
        category: 'system',
      });
    }
  };

  const handleRefreshLogs = async () => {
    setRefreshingLogs(true);
    try {
      await refreshSidecar();
    } finally {
      setRefreshingLogs(false);
    }
  };

  const handleRefreshStats = async () => {
    setRefreshingStats(true);
    try {
      await refreshStorageStats();
      if (isTauriRuntime()) {
        const list = await api.listPartialDownloads().catch(() => []);
        setPartialDownloads(list);
      }
    } finally {
      setRefreshingStats(false);
    }
  };

  const handleOpenDataDir = async (subdir: DataSubdir | null = null) => {
    if (!desktopActionAvailable()) return;
    try {
      await api.openDataDir(subdir);
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
    }
  };

  const handleCleanupPartials = () => {
    const runCleanup = async () => {
      if (!isTauriRuntime()) {
        notify({
          message: isEn
            ? 'No incomplete .part downloads to clean in browser preview.'
            : 'در پیش‌نمایش مرورگر فایل نیمه‌تمامی برای پاک‌سازی وجود ندارد.',
          tone: 'info',
          category: 'system',
        });
        return;
      }
      setCleaningPartials(true);
      try {
        const res = await api.cleanupPartialDownloads(null);
        await handleRefreshStats();
        if (res.filesRemoved > 0) {
          notify({
            message: isEn
              ? `Removed ${formatDigits(res.filesRemoved, numerals)} incomplete file(s), freeing ${formatBytes(res.bytesFreed, locale, numerals)}.`
              : `${formatDigits(res.filesRemoved, numerals)} فایل نیمه‌تمام پاک شد و ${formatBytes(res.bytesFreed, locale, numerals)} فضا آزاد گردید.`,
            tone: 'success',
            category: 'system',
          });
        } else {
          notify({
            message: isEn
              ? 'No incomplete (.part) downloads found.'
              : 'هیچ فایل دانلود نیمه‌تمام (.part) یافت نشد.',
            tone: 'info',
            category: 'system',
          });
        }
      } catch (err) {
        notifyErrorPayload(extractErrorPayload(err), { category: 'download' });
      } finally {
        setCleaningPartials(false);
      }
    };

    if (
      confirmBeforeDelete &&
      (displayStats.partialDownloadBytes > 0 || partialDownloads.length > 0)
    ) {
      requestConfirm({
        title: isEn ? 'Clean Incomplete Downloads (.part)?' : 'پاک‌سازی دانلودهای نیمه‌تمام (.part)؟',
        description: isEn
          ? `This deletes ${formatBytes(displayStats.partialDownloadBytes, locale, numerals)} of paused/incomplete download fragments. Completed models and conversations are untouched.`
          : `این کار ${formatBytes(displayStats.partialDownloadBytes, locale, numerals)} از فایل‌های نیمه‌تمام دانلود را حذف می‌کند. مدل‌های کامل و گفت‌وگوها دست‌نخورده می‌مانند.`,
        confirmLabel: isEn ? 'Clean Files' : 'پاک‌سازی فایل‌ها',
        tone: 'danger',
        onConfirm: runCleanup,
      });
    } else {
      void runCleanup();
    }
  };

  const handleHotSqliteBackup = async () => {
    if (!desktopActionAvailable()) return;
    const defaultName = `fyby-backup-${new Date().toISOString().slice(0, 10)}.db`;
    const outputPath = await pickSqliteBackupSavePath(defaultName);
    if (!outputPath) return;

    setBackingUpDb(true);
    try {
      const savedPath = await api.backupDatabase(outputPath);
      notify({
        message: isEn
          ? `Hot SQLite backup saved to ${savedPath}`
          : `نسخه پشتیبان SQLite با موفقیت ذخیره شد: ${savedPath}`,
        tone: 'success',
        category: 'system',
      });
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
    } finally {
      setBackingUpDb(false);
    }
  };

  const handleExportFullBackupJson = async () => {
    const defaultName = `fyby-full-backup-${new Date().toISOString().slice(0, 10)}.json`;
    if (!isTauriRuntime()) {
      try {
        const snapshot = {
          app: 'FYBY',
          schemaVersion: 1,
          exportedAt: new Date().toISOString(),
          conversations,
          messagesByConv,
          settings: JSON.parse(exportSettingsJson()).settings,
        };
        const blob = new Blob([JSON.stringify(snapshot, null, 2)], {
          type: 'application/json;charset=utf-8',
        });
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = defaultName;
        document.body.appendChild(a);
        a.click();
        document.body.removeChild(a);
        URL.revokeObjectURL(url);
        notify({
          message: isEn
            ? `Exported ${formatDigits(conversations.length, numerals)} conversations to full JSON backup.`
            : `${formatDigits(conversations.length, numerals)} گفت‌وگو در پشتیبان کامل JSON ذخیره شد.`,
          tone: 'success',
          category: 'system',
        });
      } catch {
        notify({
          message: isEn ? 'Failed to export backup JSON.' : 'خطا در ذخیره پشتیبان کامل JSON.',
          tone: 'error',
          category: 'system',
        });
      }
      return;
    }

    const outputPath = await pickBackupJsonSavePath(defaultName);
    if (!outputPath) return;

    setExportingFullBackup(true);
    try {
      const res = await api.exportFullBackupJson(outputPath);
      notify({
        message: isEn
          ? `Exported ${formatDigits(res.conversations, numerals)} chats & ${formatDigits(res.messages, numerals)} messages.`
          : `${formatDigits(res.conversations, numerals)} گفت‌وگو و ${formatDigits(res.messages, numerals)} پیام با موفقیت پشتیبان‌گیری شد.`,
        tone: 'success',
        category: 'system',
      });
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
    } finally {
      setExportingFullBackup(false);
    }
  };

  const handleImportFullBackupJson = async () => {
    if (!desktopActionAvailable()) return;

    const inputPath = await pickBackupJsonOpenPath();
    if (!inputPath) return;

    setImportingFullBackup(true);
    try {
      const res = await api.importFullBackupJson(inputPath);
      await Promise.all([
        useChatStore.getState().refreshConversations(),
        useSettingsStore.getState().hydrate(),
        handleRefreshStats(),
      ]);
      notify({
        message: isEn
          ? `Restored ${formatDigits(res.conversationsImported, numerals)} chats (${formatDigits(res.conversationsSkipped, numerals)} skipped) & ${formatDigits(res.messagesImported, numerals)} messages.`
          : `${formatDigits(res.conversationsImported, numerals)} گفت‌وگو (${formatDigits(res.conversationsSkipped, numerals)} تکراری رد شد) و ${formatDigits(res.messagesImported, numerals)} پیام بازیابی شد.`,
        tone: 'success',
        category: 'system',
      });
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
    } finally {
      setImportingFullBackup(false);
    }
  };

  const handleRequestDesktopPermission = async () => {
    const result = await requestDesktopNotificationPermission();
    setDesktopPermission(result);
    if (result === 'granted') {
      notify({
        message: isEn
          ? 'Desktop notifications enabled.'
          : 'مجوز اعلان‌های دسکتاپ با موفقیت فعال شد.',
        tone: 'success',
        category: 'system',
      });
    } else if (result === 'denied') {
      notify({
        message: isEn
          ? 'Desktop notifications are blocked by the OS or browser.'
          : 'اعلان‌های دسکتاپ توسط سیستم‌عامل یا مرورگر مسدود شده است.',
        tone: 'warning',
        category: 'system',
      });
    } else if (result === 'unsupported') {
      notify({
        message: isEn
          ? 'Desktop Notification API is unavailable in this environment.'
          : 'اعلان‌های سیستمی در این محیط پشتیبانی نمی‌شوند.',
        tone: 'info',
        category: 'system',
      });
    }
  };

  const handleSendTestNotification = () => {
    notify({
      title: isEn ? 'FYBY Notification Preview' : 'پیش‌نمایش اعلان فای بای',
      message: isEn
        ? 'Notifications, countdown progress, pause-on-hover, and chime sound are working smoothly.'
        : 'سیستم اعلان، نوار زمان‌بندی، توقف با نشانگر و صدای زنگوله به‌درستی کار می‌کنند.',
      tone: 'success',
      category: 'system',
      playSound: true,
      force: true,
    });
  };

  const handleExportSettings = () => {
    const json = exportSettingsJson();
    try {
      const blob = new Blob([json], { type: 'application/json;charset=utf-8' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = `fyby-settings-${new Date().toISOString().slice(0, 10)}.json`;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
      URL.revokeObjectURL(url);
      notify({
        message: isEn
          ? 'Settings exported as JSON backup (API keys redacted for safety).'
          : 'فایل پشتیبان تنظیمات با فرمت JSON ذخیره شد (کلیدهای محرمانه حذف شدند).',
        tone: 'success',
        category: 'system',
      });
    } catch {
      notify({
        message: isEn ? 'Could not download settings file.' : 'خطا در ذخیره فایل تنظیمات.',
        tone: 'error',
        category: 'system',
      });
    }
  };

  const handleImportFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = '';
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      const raw = typeof reader.result === 'string' ? reader.result : '';
      const res = importSettingsJson(raw);
      if (res.ok) {
        notify({
          message: isEn
            ? `Imported ${formatDigits(res.importedCount, numerals)} settings cleanly (saved API keys preserved).`
            : `${formatDigits(res.importedCount, numerals)} تنظیم با موفقیت بازیابی شد (کلیدهای محرمانه قبلی حفظ شدند).`,
          tone: 'success',
          category: 'system',
        });
      } else {
        notify({
          message: res.error ?? (isEn ? 'Import failed.' : 'ورود تنظیمات ناموفق بود.'),
          tone: 'error',
          category: 'system',
        });
      }
    };
    reader.readAsText(file, 'utf-8');
  };

  const handleImportPastedJson = () => {
    if (!importDraft.trim()) return;
    const res = importSettingsJson(importDraft);
    if (res.ok) {
      setImportDraft('');
      setImportPanelOpen(false);
      notify({
        message: isEn
          ? `Imported ${formatDigits(res.importedCount, numerals)} settings cleanly (saved API keys preserved).`
          : `${formatDigits(res.importedCount, numerals)} تنظیم با موفقیت بازیابی شد (کلیدهای محرمانه قبلی حفظ شدند).`,
        tone: 'success',
        category: 'system',
      });
    } else {
      notify({
        message: res.error ?? (isEn ? 'Import failed.' : 'ورود تنظیمات ناموفق بود.'),
        tone: 'error',
        category: 'system',
      });
    }
  };

  const handleRequestResetAll = () => {
    requestConfirm({
      title: isEn ? 'Reset All FYBY Settings?' : 'بازنشانی همه تنظیمات فای بای؟',
      description: isEn
        ? 'This restores theme, icon pack, materials, localization, chat generation defaults, notification settings, and remote provider settings to factory defaults. Your conversations and downloaded models will NOT be deleted.'
        : 'این عملیات پوسته، بسته نمادها، متریال‌ها، زبان، تنظیمات گفت‌وگو و تولید، اعلان‌ها و سرور خارجی را به حالت پیش‌فرض کارخانه برمی‌گرداند. گفت‌وگوها و مدل‌های دانلودشده شما حذف نخواهند شد.',
      confirmLabel: isEn ? 'Reset Settings' : 'بازنشانی تنظیمات',
      cancelLabel: isEn ? 'Cancel' : 'انصراف',
      tone: 'danger',
      onConfirm: async () => {
        try {
          await resetAllSettings();
          notify({
            message: isEn
              ? 'All settings have been restored to defaults.'
              : 'همه تنظیمات به حالت پیش‌فرض بازنشانی شد.',
            tone: 'success',
            category: 'system',
          });
        } catch (err) {
          notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
        }
      },
    });
  };

  const permissionBadge = (() => {
    switch (desktopPermission) {
      case 'granted':
        return {
          text: isEn ? 'Allowed' : 'فعال و مجاز',
          cls: 'fyby-teal-pill',
        };
      case 'denied':
        return {
          text: isEn ? 'Blocked' : 'مسدودشده',
          cls: 'border border-ruby-bright/55 bg-ruby-soft text-ink-primary',
        };
      case 'default':
        return {
          text: isEn ? 'Not Requested' : 'درخواست نشده',
          cls: 'fyby-gold-pill',
        };
      case 'unsupported':
        return {
          text: isEn ? 'Unsupported' : 'پشتیبانی‌نشده',
          cls: 'border border-border-subtle bg-inset-well text-ink-muted',
        };
    }
  })();

  const composerSendShortcutKeys =
    sendKey === 'enter' ? ['Enter'] : getDisplayShortcutKeys(['Ctrl', 'Enter'], isMac);
  const composerNewlineShortcutKeys = sendKey === 'enter' ? ['Shift', 'Enter'] : ['Enter'];

  const effectiveBackendSelectValue: BackendPreference = isMac
    ? backendPreference === 'metal' || backendPreference === 'cpu'
      ? backendPreference
      : 'auto'
    : backendPreference === 'metal'
      ? 'auto'
      : backendPreference;

  const dialogTabs = [
    {
      value: 'appearance' as const,
      label: isEn ? 'Appearance' : 'ظاهر و زبان',
    },
    ...(!plain
      ? [
          {
            value: 'materials' as const,
            label: isEn ? 'Materials' : 'متریال‌ها',
          },
        ]
      : []),
    {
      value: 'chat' as const,
      label: isEn ? 'Chat' : 'گفت‌وگو',
    },
    {
      value: 'hardware' as const,
      label: isEn ? 'Hardware & Remote' : 'سخت‌افزار و سرور',
    },
    {
      value: 'notifications' as const,
      label: isEn ? 'Notifications' : 'اعلان‌ها',
    },
    {
      value: 'data' as const,
      label: isEn ? 'Data & Shortcuts' : 'داده و میانبرها',
    },
  ];

  const handleCloseModal = () => {
    void flushRemoteProviderSave();
    setActiveModal(null);
  };

  return (
    <StudioDialog
      titleId="fyby-settings-modal-title"
      width="wide"
      trapFocus
      guardOverlayDismiss
      guardImeEscape
      onDismiss={handleCloseModal}
    >
      <LachakCorner
        className="pointer-events-none absolute start-2.5 top-2.5 text-gold/35"
        size={34}
      />

      {/* Modal Header */}
      <div className="fyby-dialog-heading flex items-center justify-between gap-4 px-6 py-4">
        <div className="flex min-w-0 items-center gap-3.5">
          <PackArtwork name="settings" size={44} framed rounded="2xl" />
          <div className="min-w-0">
            <h2
              tabIndex={-1}
              id="fyby-settings-modal-title"
              className="text-base font-bold tracking-tight text-ink-primary"
            >
              {isEn ? 'Settings' : 'تنظیمات'}
            </h2>
            <p
              dir="ltr"
              className="bidi-ltr-isolate mt-0.5 truncate font-mono text-ui-11 text-ink-secondary/85"
            >
              {displayStats.dataDir}
            </p>
          </div>
        </div>

        <button
          type="button"
          onClick={handleCloseModal}
          aria-label={isEn ? 'Close settings' : 'بستن تنظیمات'}
          className="fyby-ghost-btn shrink-0 rounded-xl p-2 text-ink-secondary"
        >
          <CloseIcon size={18} />
        </button>
      </div>

      <div className="fyby-gold-rule shrink-0" />

      <DialogTabs<SettingsTab>
        id="fyby-settings-tabs"
        label={isEn ? 'Settings sections' : 'بخش‌های تنظیمات'}
        selected={activeTab}
        onChange={selectTab}
        tabs={dialogTabs}
      />

      {!plain && <MaterialStudio visible={activeTab === 'materials'} />}

      {activeTab !== 'materials' && (
        <div
          key={activeTab}
          role="tabpanel"
          id="fyby-settings-tabs-panel"
          aria-labelledby={`fyby-settings-tabs-${activeTab}`}
          // biome-ignore lint/a11y/noNoninteractiveTabindex: scrollable tabpanel needs keyboard focus for scrolling
          tabIndex={0}
          className="flex-1 space-y-5 overflow-y-auto px-6 py-5 text-xs"
        >
          {/* ================================================================
              TAB 1: APPEARANCE & LOCALIZATION
              ================================================================ */}
          {activeTab === 'appearance' && (
            <>
              {/* Theme, Language, Calendar, Numerals & Font Size */}
              <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                <div className="flex items-center gap-2.5">
                  <PackUiIcon name={THEME_ICONS[theme]} size={16} />
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn
                      ? 'Display, Typography & Persian Localization'
                      : 'تنظیمات نمایش، خوانایی و بومی‌سازی فارسی'}
                  </h3>
                  <div className="fyby-gold-rule-start" />
                </div>

                <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
                  {/* Astra 3-Theme Picker */}
                  <fieldset className="theme-picker sm:col-span-2">
                    <legend className="mb-1.5 font-medium text-ink-secondary">
                      {isEn ? 'Theme' : 'پوسته'}
                    </legend>
                    <div className="theme-picker__options">
                      {THEME_MODES.map((mode) => (
                        <label
                          className="theme-choice"
                          key={mode}
                          data-active={mode === theme || undefined}
                        >
                          <input
                            type="radio"
                            name="fyby-theme"
                            value={mode}
                            checked={mode === theme}
                            onChange={() => setTheme(mode)}
                          />
                          <span
                            className="theme-choice__sample"
                            data-sample={mode}
                            aria-hidden="true"
                          />
                          <span>{THEME_NAMES[mode][locale]}</span>
                          <span className="theme-choice__check" aria-hidden="true">
                            <CheckIcon size={13} />
                          </span>
                        </label>
                      ))}
                    </div>
                  </fieldset>

                  {!plain && (
                    <div
                      className="appearance-tray-picker sm:col-span-2"
                      role="radiogroup"
                      aria-labelledby="fyby-appearance-tray-label"
                    >
                      <div className="appearance-tray-picker__header">
                        <span
                          id="fyby-appearance-tray-label"
                          className="font-medium text-ink-secondary"
                        >
                          {isEn ? 'Sidebar Surface' : 'روکش نوار کناری'}
                        </span>
                        <button
                          type="button"
                          onClick={() => selectTab('materials')}
                          className="fyby-ghost-btn inline-flex items-center gap-1 rounded-lg px-2 py-1 text-ui-11 font-semibold text-gold"
                        >
                          <span>{isEn ? 'Open Material Studio' : 'کارگاه متریال'}</span>
                          <ChevronRightIcon size={13} className="rtl:rotate-180" />
                        </button>
                      </div>
                      <div className="appearance-tray-picker__options">
                        {(
                          ['carpet', 'blackened-copper', 'smoked-chrome', 'black-chrome'] as const
                        ).map((trayOption) => {
                          const selected = materials.tray === trayOption;
                          return (
                            <label
                              key={trayOption}
                              className="appearance-tray-choice"
                              data-active={selected || undefined}
                            >
                              <input
                                type="radio"
                                name="fyby-appearance-tray"
                                value={trayOption}
                                checked={selected}
                                onChange={() => setMaterials({ tray: trayOption })}
                              />
                              <span
                                className="material-swatch"
                                data-swatch={trayOption}
                                data-pile={trayOption === 'carpet' ? materials.pile : undefined}
                                aria-hidden="true"
                              >
                                {trayOption !== 'carpet' && (
                                  <TraySurface finish={trayOption} live={false} />
                                )}
                              </span>
                              <span className="appearance-tray-choice__label">
                                {getTrayFinishLabel(trayOption, theme, locale)}
                              </span>
                              <span className="appearance-tray-choice__check" aria-hidden="true">
                                <CheckIcon size={13} />
                              </span>
                            </label>
                          );
                        })}
                      </div>
                    </div>
                  )}

                  <div>
                    <span className="mb-1.5 block font-medium text-ink-secondary">
                      {isEn ? 'Interface Language' : 'زبان رابط کاربری'}
                    </span>
                    <div className="fyby-segmented-control grid w-full grid-cols-2 rounded-xl">
                      <button
                        type="button"
                        aria-pressed={locale === 'fa'}
                        data-active={locale === 'fa' ? 'true' : undefined}
                        onClick={() => setLocale('fa')}
                        className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                      >
                        فارسی (RTL)
                      </button>
                      <button
                        type="button"
                        aria-pressed={locale === 'en'}
                        data-active={locale === 'en' ? 'true' : undefined}
                        onClick={() => setLocale('en')}
                        className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                      >
                        English (LTR)
                      </button>
                    </div>
                  </div>

                  <div>
                    <span className="mb-1.5 block font-medium text-ink-secondary">
                      {isEn ? 'Default Calendar' : 'تقویم پیش‌فرض'}
                    </span>
                    <div className="fyby-segmented-control grid w-full grid-cols-2 rounded-xl">
                      <button
                        type="button"
                        aria-pressed={calendar === 'jalali'}
                        data-active={calendar === 'jalali' ? 'true' : undefined}
                        onClick={() => setCalendar('jalali')}
                        className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                      >
                        {isEn ? 'Solar Hijri (Jalali)' : 'هجری شمسی (جلالی)'}
                      </button>
                      <button
                        type="button"
                        aria-pressed={calendar === 'gregorian'}
                        data-active={calendar === 'gregorian' ? 'true' : undefined}
                        onClick={() => setCalendar('gregorian')}
                        className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                      >
                        {isEn ? 'Gregorian' : 'میلادی'}
                      </button>
                    </div>
                  </div>

                  <div>
                    <span className="mb-1.5 block font-medium text-ink-secondary">
                      {isEn
                        ? 'UI Numerals (Code & math always remain Latin)'
                        : 'اعداد رابط کاربری (کد و ریاضی همیشه لاتین می‌ماند)'}
                    </span>
                    <div className="fyby-segmented-control grid w-full grid-cols-2 rounded-xl">
                      <button
                        type="button"
                        aria-pressed={numerals === 'persian'}
                        data-active={numerals === 'persian' ? 'true' : undefined}
                        onClick={() => setNumerals('persian')}
                        className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                      >
                        {isEn ? 'Persian (۰۱۲۳)' : 'فارسی (۰۱۲۳)'}
                      </button>
                      <button
                        type="button"
                        aria-pressed={numerals === 'latin'}
                        data-active={numerals === 'latin' ? 'true' : undefined}
                        onClick={() => setNumerals('latin')}
                        className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                      >
                        {isEn ? 'Latin (0123)' : 'لاتین (0123)'}
                      </button>
                    </div>
                  </div>

                  {/* Font Scale Selector */}
                  <div>
                    <div className="mb-1.5 flex items-center justify-between gap-2">
                      <span className="font-medium text-ink-secondary">
                        {isEn ? 'Reading & UI Font Size' : 'اندازه فونت متن و رابط کاربری'}
                      </span>
                      <span className="fyby-gold-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                        {fontScale === 'sm'
                          ? isEn
                            ? 'Compact (92%)'
                            : 'کوچک (۹۲٪)'
                          : fontScale === 'lg'
                            ? isEn
                              ? 'Large (112%)'
                              : 'بزرگ (۱۱۲٪)'
                            : isEn
                              ? 'Standard (100%)'
                              : 'متوسط (۱۰۰٪)'}
                      </span>
                    </div>
                    <div className="fyby-segmented-control grid w-full grid-cols-3 rounded-xl">
                      {(
                        [
                          { id: 'sm', fa: 'کوچک', en: 'Small' },
                          { id: 'md', fa: 'متوسط', en: 'Medium' },
                          { id: 'lg', fa: 'بزرگ', en: 'Large' },
                        ] as const satisfies readonly {
                          id: FontScale;
                          fa: string;
                          en: string;
                        }[]
                      ).map((opt) => (
                        <button
                          key={opt.id}
                          type="button"
                          data-font-scale-option={opt.id}
                          data-active={fontScale === opt.id ? 'true' : undefined}
                          aria-pressed={fontScale === opt.id}
                          onClick={() => setFontScale(opt.id)}
                          className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                        >
                          {isEn ? opt.en : opt.fa}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="fyby-inset-well rounded-xl px-3.5 py-2.5 text-ink-secondary sm:col-span-2">
                    <p className="fyby-prose !my-0">
                      {isEn
                        ? 'Preview: FYBY renders crisp bilingual Persian & English prose at your preferred reading scale.'
                        : 'پیش‌نمایش: فای بای متون دوزبانه فارسی و انگلیسی را با مقیاس خوانش دلخواه شما نمایش می‌دهد.'}
                    </p>
                  </div>
                </div>
              </section>

              {/* Artisan icon pack picker */}
              <section
                aria-label={isEn ? 'FYBY Icon Packs' : 'بسته نمادهای هنری فای بای'}
                className="fyby-card space-y-3.5 rounded-2xl p-4"
              >
                <div className="flex flex-wrap items-center gap-2.5">
                  <PackUiIcon name="app-mark" size={18} />
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn ? 'Icon collection' : 'مجموعهٔ نمادها'}
                  </h3>
                  <div className="fyby-gold-rule-start hidden sm:block" />
                  <span className="fyby-gold-pill inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-ui-11 font-medium">
                    <span>{isEn ? activePackMeta.nameEn : activePackMeta.nameFa}</span>
                    <span className="opacity-55">•</span>
                    <span dir="ltr" className="bidi-ltr-isolate font-mono text-ui-10">
                      {activePackMeta.studyCode}
                    </span>
                  </span>
                </div>

                {plain && (
                  <p className="text-ui-11 leading-relaxed text-ink-secondary">
                    {isEn
                      ? 'Plain dark uses clean vector glyphs. Selected icon packs apply immediately when using Black carpet or Cream carpet themes.'
                      : 'پوستهٔ تیرهٔ ساده از آیکون‌های برداری ساده استفاده می‌کند؛ بستهٔ نماد انتخابی در پوسته‌های فرش مشکی و فرش کرم نمایش داده می‌شود.'}
                  </p>
                )}

                <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                  {ICON_PACK_LIST.map((pack) => {
                    const isActive = iconPack === pack.id;
                    return (
                      <button
                        key={pack.id}
                        type="button"
                        data-icon-pack-option={pack.id}
                        data-active={isActive ? 'true' : undefined}
                        aria-pressed={isActive}
                        onClick={() => setIconPack(pack.id)}
                        className="fyby-card-interactive group flex flex-col gap-2.5 rounded-2xl p-3 text-start"
                      >
                        {/* Pack Header: Name, Study Code & Status Pills */}
                        <div className="flex items-start justify-between gap-2">
                          <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span
                                dir="ltr"
                                className="bidi-ltr-isolate fyby-tabular-nums rounded-md border border-gold-hairline/70 bg-inset-well px-1.5 py-0.5 font-mono text-ui-10 font-semibold text-gold"
                              >
                                {pack.studyCode}
                              </span>
                              <span className="text-ui-13 font-bold text-ink-primary">
                                <span className="brand-heading">
                                  {isEn ? pack.nameEn : pack.nameFa}
                                </span>
                              </span>
                              <span className="text-ui-11 text-ink-muted">
                                {isEn ? pack.nameFa : pack.nameEn}
                              </span>
                            </div>
                            <p className="mt-0.5 truncate text-ui-11 text-ink-secondary">
                              {isEn ? pack.subtitleEn : pack.subtitleFa}
                            </p>
                          </div>

                          <div className="flex shrink-0 items-center gap-1.5">
                            {pack.isDefault && (
                              <span className="fyby-teal-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                                {isEn ? 'Default' : 'پیش‌فرض'}
                              </span>
                            )}
                            {isActive && (
                              <span className="fyby-gold-pill inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                                <CheckIcon size={12} packId={pack.id} />
                                <span>{isEn ? 'Active' : 'فعال'}</span>
                              </span>
                            )}
                          </div>
                        </div>

                        {/* 4 Illustrated Artwork Tiles Showcase */}
                        <div className="grid grid-cols-4 gap-2 py-2">
                          {PREVIEW_ARTWORKS.map((artName) => (
                            <div
                              key={artName}
                              className="flex aspect-square items-center justify-center p-0.5 transition-transform duration-200 group-hover:scale-[1.03]"
                            >
                              <PackArtwork
                                name={artName}
                                packId={pack.id}
                                size={64}
                                rounded="md"
                                style={{ width: '100%', height: '100%' }}
                              />
                            </div>
                          ))}
                        </div>

                        {/* Live UI Controls Sample Strip + Material Swatches */}
                        <div className="flex items-center justify-between gap-2 rounded-xl border border-border-subtle/80 bg-inset-well/70 px-2.5 py-1.5">
                          <div className="flex items-center gap-2">
                            {PREVIEW_UI_ICONS.map((uiName) => (
                              <PackUiIcon key={uiName} name={uiName} packId={pack.id} size={16} />
                            ))}
                          </div>

                          <div className="flex shrink-0 items-center gap-1" aria-hidden="true">
                            <span
                              className="h-3 w-3 rounded-full border border-white/25 shadow-xs"
                              style={{ backgroundColor: pack.swatches.primary }}
                            />
                            <span
                              className="h-3 w-3 rounded-full border border-white/25 shadow-xs"
                              style={{ backgroundColor: pack.swatches.secondary }}
                            />
                            <span
                              className="h-3 w-3 rounded-full border border-white/25 shadow-xs"
                              style={{ backgroundColor: pack.swatches.highlight }}
                            />
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>
              </section>
            </>
          )}

          {/* ================================================================
              TAB 3: CHAT & GENERATION
              ================================================================ */}
          {activeTab === 'chat' && (
            <>
              {/* Interaction & Timeline Behavior */}
              <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                <div className="flex items-center gap-2.5">
                  <KetabIcon size={17} />
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn ? 'Chat Experience & Safety' : 'رفتار گفت‌وگو و ایمنی'}
                  </h3>
                  <div className="fyby-gold-rule-start" />
                </div>

                {/* Send-Key Mode */}
                <div>
                  <span className="mb-1.5 block font-medium text-ink-secondary">
                    {isEn ? 'Send Message Shortcut' : 'کلید ارسال پیام در کادر متن'}
                  </span>
                  <div className="fyby-segmented-control grid w-full grid-cols-2 rounded-xl">
                    <button
                      type="button"
                      data-send-key-option="enter"
                      data-active={sendKey === 'enter' ? 'true' : undefined}
                      aria-pressed={sendKey === 'enter'}
                      onClick={() => setSendKey('enter')}
                      className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                    >
                      {isEn
                        ? 'Enter to Send (Shift+Enter newline)'
                        : 'Enter برای ارسال (Shift+Enter خط جدید)'}
                    </button>
                    <button
                      type="button"
                      data-send-key-option="ctrl-enter"
                      data-active={sendKey === 'ctrl-enter' ? 'true' : undefined}
                      aria-pressed={sendKey === 'ctrl-enter'}
                      onClick={() => setSendKey('ctrl-enter')}
                      className="fyby-segmented-tab rounded-lg px-3 py-2 font-medium"
                    >
                      {isMac
                        ? isEn
                          ? '⌘+Enter to Send (Enter newline)'
                          : '⌘+Enter برای ارسال (Enter خط جدید)'
                        : isEn
                          ? 'Ctrl+Enter to Send (Enter newline)'
                          : 'Ctrl+Enter برای ارسال (Enter خط جدید)'}
                    </button>
                  </div>
                </div>

                <div className="space-y-2.5">
                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={isEn ? 'Auto-Scroll While Streaming' : 'اسکرول خودکار هنگام نگارش پاسخ'}
                    description={
                      isEn
                        ? 'Follow incoming tokens smoothly unless you manually scroll up to read earlier messages.'
                        : 'همگام با تولید توکن‌ها به پایین صفحه حرکت می‌کند؛ در صورت بالا رفتن دستی، مزاحم مطالعه شما نمی‌شود.'
                    }
                    checked={autoScroll}
                    onCheckedChange={setAutoScroll}
                  />

                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={isEn ? 'Show Token & Speed Metrics' : 'نمایش آمار توکن و سرعت (tok/s)'}
                    description={
                      isEn
                        ? 'Display token count, generation speed, and live streaming telemetry badges on assistant replies.'
                        : 'تعداد توکن‌ها، سرعت تولید در ثانیه و آمار زنده استریم را در کارت پاسخ‌ها نمایش می‌دهد.'
                    }
                    checked={showTokenMetrics}
                    onCheckedChange={setShowTokenMetrics}
                  />

                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={
                      isEn
                        ? 'Confirm Before Deleting Chats or Messages'
                        : 'درخواست تأیید پیش از حذف گفت‌وگو یا پیام'
                    }
                    description={
                      isEn
                        ? 'Show a confirmation dialog before destructive deletes. When off, deleting chats uses an instant 6-second Undo toast.'
                        : 'پیش از حذف پنجره تأیید نمایش می‌دهد. در حالت خاموش، حذف گفت‌وگو با اعلان «بازگردانی (۶ ثانیه)» انجام می‌شود.'
                    }
                    checked={confirmBeforeDelete}
                    onCheckedChange={setConfirmBeforeDelete}
                  />

                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={
                      isEn ? (
                        <>
                          Render Single-$ Inline Math (<bdi dir="ltr">$x^2$</bdi>)
                        </>
                      ) : (
                        <>
                          رندر فرمول ریاضی تک‌دلار (<bdi dir="ltr">$x^2$</bdi>)
                        </>
                      )
                    }
                    description={
                      isEn ? (
                        <>
                          Disable if you frequently discuss dollar prices (
                          <bdi dir="ltr">$100–$200</bdi>). Block math (<bdi dir="ltr">$$...$$</bdi>)
                          and <bdi dir="ltr">{'\\(...\\)'}</bdi> always remain active.
                        </>
                      ) : (
                        <>
                          در صورت کار زیاد با مبالغ دلاری (<bdi dir="ltr">$100–$200</bdi>) می‌توانید
                          غیرفعال کنید؛ فرمول‌های <bdi dir="ltr">$$...$$</bdi> و{' '}
                          <bdi dir="ltr">{'\\(...\\)'}</bdi> همواره فعال‌اند.
                        </>
                      )
                    }
                    checked={singleDollarMath}
                    onCheckedChange={setSingleDollarMath}
                  />
                </div>
              </section>

              {/* Global Default Persian System Prompt */}
              <section className="fyby-card space-y-3 rounded-2xl p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <h3 className="text-ui-13 font-bold text-gold">
                      {isEn ? 'Global Default System Prompt' : 'پرامپت سیستمی پیش‌فرض سراسری'}
                    </h3>
                    <span
                      className={`${
                        defaultSystemPrompt.trim() ? 'fyby-teal-pill' : 'fyby-gold-pill'
                      } rounded-full px-2 py-0.5 text-ui-10 font-semibold`}
                    >
                      {defaultSystemPrompt.trim()
                        ? isEn
                          ? 'Custom Active'
                          : 'پرامپت سفارشی فعال'
                        : isEn
                          ? 'Built-in English Default'
                          : 'پیش‌فرض فارسی داخلی'}
                    </span>
                  </div>

                  <button
                    type="button"
                    disabled={!defaultSystemPrompt}
                    onClick={() => setDefaultSystemPrompt('')}
                    className="fyby-ghost-btn inline-flex items-center gap-1 rounded-lg border border-border-subtle px-2.5 py-1 text-ui-11 font-medium text-ink-secondary disabled:opacity-40"
                  >
                    <RefreshIcon size={13} />
                    <span>{isEn ? 'Reset to Built-in' : 'بازگشت به پیش‌فرض'}</span>
                  </button>
                </div>

                <p className="text-ui-11 leading-relaxed text-ink-secondary">
                  {isEn
                    ? 'Leave empty to use FYBY’s built-in system prompt (automatically follows EN / FA language with FYBY identity). Precedence: Per-chat override > Custom model profile > Global default > Built-in prompt.'
                    : 'اگر خالی بماند از پرامپت داخلی فای بای (متناسب با زبان فعال فارسی/انگلیسی و هویت فای بای) استفاده می‌شود. اولویت: پرامپت گفت‌وگو > پرامپت اختصاصی مدل > پیش‌فرض سراسری > پرامپت داخلی.'}
                </p>

                <textarea
                  id="fyby-default-system-prompt"
                  dir="auto"
                  rows={4}
                  value={defaultSystemPrompt}
                  onChange={(e) => setDefaultSystemPrompt(e.target.value)}
                  placeholder={
                    isEn
                      ? 'Optional custom instructions for all chats… (leave empty to use FYBY’s built-in EN/FA system prompt)'
                      : 'دستورالعمل اختصاصی برای همهٔ گفت‌وگوها… (خالی = پرامپت داخلی فارسی/انگلیسی فای بای)'
                  }
                  className="fyby-inset-well w-full resize-y rounded-xl p-3 text-xs leading-6 text-ink-primary placeholder:text-ink-muted/80 outline-none"
                />

                <div className="fyby-tabular-nums flex items-center justify-between text-ui-10-5 text-ink-muted">
                  <span>
                    {isEn
                      ? 'Applies to local llama-server & remote providers.'
                      : 'برای موتور محلی llama-server و سرورهای خارجی اعمال می‌شود.'}
                  </span>
                  <span>
                    {formatDigits(defaultSystemPrompt.length, numerals)} {isEn ? 'chars' : 'نویسه'}
                  </span>
                </div>
              </section>

              {/* Global Sampling Defaults */}
              <section className="fyby-card space-y-4 rounded-2xl p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <h3 className="text-ui-13 font-bold text-gold">
                      {isEn
                        ? 'Global Sampling & Generation Defaults'
                        : 'تنظیمات پیش‌فرض نمونه‌برداری و تولید'}
                    </h3>
                  </div>

                  <button
                    type="button"
                    onClick={resetGenerationDefaults}
                    className="fyby-ghost-btn inline-flex items-center gap-1 rounded-lg border border-border-subtle px-2.5 py-1 text-ui-11 font-medium text-ink-secondary"
                  >
                    <RefreshIcon size={13} />
                    <span>{isEn ? 'Reset Defaults' : 'بازنشانی مقادیر'}</span>
                  </button>
                </div>

                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                  {/* Temperature */}
                  <div className="fyby-inset-well space-y-2 rounded-xl p-3.5">
                    <div className="flex items-center justify-between gap-2">
                      <label
                        htmlFor="fyby-setting-temperature"
                        className="font-semibold text-ink-primary"
                      >
                        {isEn ? 'Temperature' : 'دمای خلاقیت (Temperature)'}
                      </label>
                      <input
                        type="number"
                        dir="ltr"
                        min={0}
                        max={2}
                        step={0.05}
                        value={defaultTemperature}
                        onChange={(e) => {
                          const parsed = Number.parseFloat(e.target.value);
                          if (Number.isFinite(parsed)) setDefaultTemperature(parsed);
                        }}
                        className="bidi-ltr-isolate fyby-tabular-nums w-16 rounded-lg border border-border-subtle bg-surface px-2 py-0.5 text-center font-mono text-ui-11 font-semibold text-gold outline-none"
                      />
                    </div>
                    <input
                      id="fyby-setting-temperature"
                      type="range"
                      min={0}
                      max={2}
                      step={0.05}
                      value={defaultTemperature}
                      onChange={(e) => {
                        const parsed = Number.parseFloat(e.target.value);
                        if (Number.isFinite(parsed)) setDefaultTemperature(parsed);
                      }}
                      className="w-full cursor-pointer"
                    />
                    <p className="text-ui-10-5 text-ink-muted">
                      {isEn
                        ? 'Lower = deterministic & factual; higher = more creative.'
                        : 'کمتر = دقیق‌تر و منظم‌تر؛ بیشتر = خلاقانه‌تر و متنوع‌تر.'}
                    </p>
                  </div>

                  {/* Top-P */}
                  <div className="fyby-inset-well space-y-2 rounded-xl p-3.5">
                    <div className="flex items-center justify-between gap-2">
                      <label
                        htmlFor="fyby-setting-top-p"
                        className="font-semibold text-ink-primary"
                      >
                        {isEn ? 'Top-P (Nucleus)' : 'احتمال تجمعی (Top-P)'}
                      </label>
                      <input
                        type="number"
                        dir="ltr"
                        min={0.05}
                        max={1}
                        step={0.05}
                        value={defaultTopP}
                        onChange={(e) => {
                          const parsed = Number.parseFloat(e.target.value);
                          if (Number.isFinite(parsed)) setDefaultTopP(parsed);
                        }}
                        className="bidi-ltr-isolate fyby-tabular-nums w-16 rounded-lg border border-border-subtle bg-surface px-2 py-0.5 text-center font-mono text-ui-11 font-semibold text-gold outline-none"
                      />
                    </div>
                    <input
                      id="fyby-setting-top-p"
                      type="range"
                      min={0.05}
                      max={1}
                      step={0.05}
                      value={defaultTopP}
                      onChange={(e) => {
                        const parsed = Number.parseFloat(e.target.value);
                        if (Number.isFinite(parsed)) setDefaultTopP(parsed);
                      }}
                      className="w-full cursor-pointer"
                    />
                    <p className="text-ui-10-5 text-ink-muted">
                      {isEn
                        ? 'Samples from the smallest token set covering this probability mass.'
                        : 'نمونه‌برداری از محتمل‌ترین توکن‌ها تا سقف این درصد.'}
                    </p>
                  </div>

                  {/* Repeat Penalty */}
                  <div className="fyby-inset-well space-y-2 rounded-xl p-3.5">
                    <div className="flex items-center justify-between gap-2">
                      <label
                        htmlFor="fyby-setting-repeat-penalty"
                        className="font-semibold text-ink-primary"
                      >
                        {isEn ? 'Repeat Penalty' : 'جریمه تکرار (Repeat Penalty)'}
                      </label>
                      <input
                        type="number"
                        dir="ltr"
                        min={0.8}
                        max={2}
                        step={0.05}
                        value={defaultRepeatPenalty}
                        onChange={(e) => {
                          const parsed = Number.parseFloat(e.target.value);
                          if (Number.isFinite(parsed)) setDefaultRepeatPenalty(parsed);
                        }}
                        className="bidi-ltr-isolate fyby-tabular-nums w-16 rounded-lg border border-border-subtle bg-surface px-2 py-0.5 text-center font-mono text-ui-11 font-semibold text-gold outline-none"
                      />
                    </div>
                    <input
                      id="fyby-setting-repeat-penalty"
                      type="range"
                      min={0.8}
                      max={2}
                      step={0.05}
                      value={defaultRepeatPenalty}
                      onChange={(e) => {
                        const parsed = Number.parseFloat(e.target.value);
                        if (Number.isFinite(parsed)) setDefaultRepeatPenalty(parsed);
                      }}
                      className="w-full cursor-pointer"
                    />
                    <p className="text-ui-10-5 text-ink-muted">
                      {isEn
                        ? 'Discourages repetitive phrasing in long Persian answers (1.05–1.15 recommended).'
                        : 'از تکرار جملات در پاسخ‌های طولانی فارسی جلوگیری می‌کند (۱.۰۵ تا ۱.۱۵ پیشنهادی).'}
                    </p>
                  </div>

                  {/* Max Tokens */}
                  <div className="fyby-inset-well space-y-2 rounded-xl p-3.5">
                    <div className="flex items-center justify-between gap-2">
                      <label
                        htmlFor="fyby-setting-max-tokens"
                        className="font-semibold text-ink-primary"
                      >
                        {isEn ? 'Max Reply Tokens' : 'سقف توکن هر پاسخ'}
                      </label>
                      <input
                        id="fyby-setting-max-tokens"
                        type="number"
                        dir="ltr"
                        min={64}
                        max={131072}
                        step={64}
                        placeholder={isEn ? 'Unlimited' : 'نامحدود'}
                        value={defaultMaxTokens ?? ''}
                        onChange={(e) => {
                          const v = e.target.value.trim();
                          setDefaultMaxTokens(v ? Number(v) : null);
                        }}
                        className="bidi-ltr-isolate fyby-tabular-nums w-24 rounded-lg border border-border-subtle bg-surface px-2 py-0.5 text-center font-mono text-ui-11 font-semibold text-gold placeholder:font-sans placeholder:text-ink-muted outline-none"
                      />
                    </div>
                    <div className="flex flex-wrap gap-1.5 pt-1">
                      {MAX_TOKEN_PRESETS.map((preset) => {
                        const isSelected = defaultMaxTokens === preset;
                        return (
                          <button
                            key={String(preset)}
                            type="button"
                            aria-pressed={isSelected}
                            data-active={isSelected ? 'true' : undefined}
                            onClick={() => setDefaultMaxTokens(preset)}
                            className={`rounded-lg px-2 py-1 text-ui-10-5 font-semibold transition-colors ${
                              isSelected
                                ? 'fyby-teal-pill'
                                : 'border border-border-subtle bg-surface text-ink-secondary hover:text-ink-primary'
                            }`}
                          >
                            {preset === null
                              ? isEn
                                ? 'Unlimited'
                                : 'نامحدود'
                              : formatDigits(preset, numerals)}
                          </button>
                        );
                      })}
                    </div>
                    <p className="text-ui-10-5 text-ink-muted">
                      {isEn
                        ? 'Leave blank for unlimited output up to the model context window.'
                        : 'در حالت نامحدود تا سقف پنجره زمینه مدل ادامه می‌یابد.'}
                    </p>
                  </div>
                </div>
              </section>
            </>
          )}

          {/* ================================================================
              TAB 4: HARDWARE, ENGINE & REMOTE
              ================================================================ */}
          {activeTab === 'hardware' && (
            <>
              {/* Hardware Probe & Accelerator Backend */}
              <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <h3 className="flex items-center gap-2 text-ui-13 font-bold text-gold">
                    <ShamsehIcon size={17} />
                    <span>
                      {isMac
                        ? isEn
                          ? 'Detected Hardware (Apple Metal)'
                          : 'سخت‌افزار شناسایی‌شده (Apple Metal)'
                        : isEn
                          ? 'Detected Hardware (DXGI + NVML)'
                          : 'سخت‌افزار شناسایی‌شده (DXGI + NVML)'}
                    </span>
                  </h3>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="fyby-teal-pill fyby-tabular-nums rounded-full px-2.5 py-0.5 text-ui-11 font-semibold">
                      {isEn ? 'Recommended: ' : 'پیشنهاد سیستم: '}
                      {hardware?.recommendedBackend?.toUpperCase() ?? (isMac ? 'METAL' : 'VULKAN')}
                    </span>
                    {sidecar?.running && (
                      <span
                        data-verified-backend={
                          sidecar.activeBackendVerified ?? sidecar.backend ?? ''
                        }
                        className={`${
                          verifiedBackendMismatch
                            ? 'border border-ruby-bright/65 bg-ruby-soft text-ink-primary'
                            : 'fyby-gold-pill'
                        } inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-ui-10-5 font-semibold`}
                      >
                        <CheckIcon size={11} />
                        <span>
                          {sidecar.activeBackendVerified
                            ? isEn
                              ? `Active (Verified): ${sidecar.activeBackendVerified.toUpperCase()}`
                              : `بک‌اند فعال (تأییدشده): ${sidecar.activeBackendVerified.toUpperCase()}`
                            : isEn
                              ? `Active: ${(sidecar.backend ?? 'CPU').toUpperCase()}`
                              : `بک‌اند فعال: ${(sidecar.backend ?? 'CPU').toUpperCase()}`}
                        </span>
                      </span>
                    )}
                  </div>
                </div>

                {/* Verified backend mismatch notice */}
                {verifiedBackendMismatch && sidecar?.activeBackendVerified && (
                  <div
                    role="alert"
                    className="fyby-danger-card rounded-xl px-3.5 py-2.5 text-ui-11 leading-5 text-ink-primary"
                  >
                    {isMac
                      ? isEn
                        ? `Notice: Requested ${sidecar.backend?.toUpperCase()} backend, but llama-server logs verified ${sidecar.activeBackendVerified.toUpperCase()} execution. Check Metal support or custom llama-server binary.`
                        : `توجه: بک‌اند درخواستی ${sidecar.backend?.toUpperCase()} بود اما موتور عملاً روی ${sidecar.activeBackendVerified.toUpperCase()} اجرا شده است. پشتیبانی Metal یا فایل اجرایی llama-server را بررسی کنید.`
                      : isEn
                        ? `Notice: Requested ${sidecar.backend?.toUpperCase()} backend, but llama-server logs verified ${sidecar.activeBackendVerified.toUpperCase()} execution. Check CUDA pack installation or GPU drivers.`
                        : `توجه: بک‌اند درخواستی ${sidecar.backend?.toUpperCase()} بود اما موتور عملاً روی ${sidecar.activeBackendVerified.toUpperCase()} اجرا شده است. نصب بسته CUDA یا نسخه درایور گرافیک را بررسی کنید.`}
                  </div>
                )}

                {/* NVIDIA Driver < 550.54 warning for CUDA 12.4 */}
                {!isMac && nvidiaDriverOutdated && hardware?.primaryGpu?.driverVersion && (
                  <div
                    id="fyby-nvidia-driver-warning"
                    role="alert"
                    className="fyby-danger-card rounded-xl px-3.5 py-2.5 text-ui-11 leading-5 text-ink-primary"
                  >
                    {isEn
                      ? `Outdated NVIDIA driver detected (${hardware.primaryGpu.driverVersion}). CUDA 12.4 requires driver ≥ 550.54 — please update your NVIDIA driver or use Vulkan GPU backend.`
                      : `درایور NVIDIA شما قدیمی است (${hardware.primaryGpu.driverVersion}). شتاب‌دهنده CUDA 12.4 نیازمند نسخه ۵۵۰.۵۴ یا جدیدتر است؛ لطفاً درایور را به‌روزرسانی کنید یا از Vulkan استفاده نمایید.`}
                  </div>
                )}

                {hardware && (
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    <div className="fyby-inset-well rounded-xl p-3.5">
                      <h4 className="text-ui-11 font-semibold">
                        {isEn ? 'Processor & System Memory' : 'پردازنده و حافظه رم'}
                      </h4>
                      <div
                        dir="ltr"
                        className="bidi-ltr-isolate mt-1 font-mono text-ui-11 font-medium text-ink-primary"
                      >
                        {hardware.cpuName}
                      </div>
                      <div className="fyby-tabular-nums mt-1 text-ink-secondary">
                        {formatDigits(hardware.cpuCoresPhysical, numerals)}{' '}
                        {isEn ? 'physical cores' : 'هسته فیزیکی'} •{' '}
                        {formatDigits((hardware.ramTotalMb / 1024).toFixed(1), numerals)}{' '}
                        {isEn ? 'GB RAM' : 'گیگابایت RAM'}
                      </div>
                    </div>

                    <div className="fyby-inset-well rounded-xl p-3.5">
                      <h4 className="text-ui-11 font-semibold">
                        {isEn ? 'Primary Graphics Card' : 'کارت گرافیک اصلی'}
                      </h4>
                      {hardware.primaryGpu ? (
                        <>
                          <div
                            dir="ltr"
                            className="bidi-ltr-isolate mt-1 font-mono text-ui-11 font-medium text-ink-primary"
                          >
                            {hardware.primaryGpu.name}
                          </div>
                          <div className="fyby-tabular-nums mt-1 text-ink-secondary">
                            {hardware.primaryGpu.vendor === 'apple'
                              ? isEn
                                ? 'Unified Memory: '
                                : 'حافظه یکپارچه: '
                              : 'VRAM: '}
                            {formatDigits(
                              (hardware.primaryGpu.vramTotalMb / 1024).toFixed(1),
                              numerals,
                            )}{' '}
                            {isEn ? 'GB' : 'گیگابایت'} ({hardware.primaryGpu.source.toUpperCase()})
                            {hardware.primaryGpu.driverVersion
                              ? ` • ${isEn ? 'Driver' : 'درایور'} ${hardware.primaryGpu.driverVersion}`
                              : ''}
                          </div>
                        </>
                      ) : (
                        <div className="mt-1 text-ink-secondary">
                          {isMac
                            ? isEn
                              ? 'No discrete GPU detected (optimized for CPU/Metal execution)'
                              : 'کارت گرافیک مجزا شناسایی نشد (اجرای بهینه روی CPU/Metal)'
                            : isEn
                              ? 'No discrete GPU detected (optimized for CPU/Vulkan execution)'
                              : 'کارت گرافیک مجزا شناسایی نشد (اجرای بهینه روی CPU/Vulkan)'}
                        </div>
                      )}
                    </div>
                  </div>
                )}

                {/* Accelerator Card: Apple Metal built-in note on macOS vs NVIDIA CUDA 12.4 pack on Windows/Linux */}
                {isMac ? (
                  <div className="rounded-xl border border-gold-hairline bg-surface-elevated/90 p-3.5 shadow-sm">
                    <div className="flex flex-col items-start gap-2.5 sm:flex-row sm:items-center sm:justify-between">
                      <div className="min-w-0 flex-1">
                        <div className="brand-heading font-semibold text-ink-primary">
                          {isEn
                            ? 'Apple Metal Unified-Memory Acceleration'
                            : 'شتاب‌دهنده داخلی Apple Metal (حافظه یکپارچه)'}
                        </div>
                        <div className="mt-0.5 text-ui-11 leading-relaxed text-ink-secondary">
                          {isEn
                            ? 'Built-in Metal GPU acceleration is enabled automatically on macOS with unified memory and requires no extra downloads.'
                            : 'شتاب‌دهنده گرافیکی Apple Metal با حافظه یکپارچه به‌طور خودکار در macOS فعال است و نیازی به دانلود بسته جداگانه ندارد.'}
                        </div>
                      </div>
                      <span className="fyby-teal-pill shrink-0 rounded-full px-2.5 py-1 text-ui-10-5 font-semibold">
                        {isEn ? 'Built-in • Metal' : 'داخلی • Metal'}
                      </span>
                    </div>
                  </div>
                ) : (
                  <div className="rounded-xl border border-gold-hairline bg-surface-elevated/90 p-3.5 shadow-sm">
                    <div className="flex flex-col items-start gap-3 sm:flex-row sm:items-center sm:justify-between">
                      <div className="min-w-0 flex-1">
                        <div className="brand-heading font-semibold text-ink-primary">
                          {isEn
                            ? 'NVIDIA CUDA Accelerator Pack (No CUDA Toolkit needed)'
                            : 'بسته شتاب‌دهنده NVIDIA CUDA (بدون نیاز به CUDA Toolkit)'}
                        </div>
                        <div className="mt-0.5 text-ui-11 leading-relaxed text-ink-secondary">
                          {cudaStatus?.installed
                            ? isEn
                              ? `Installed in ${cudaStatus.installDir} (SHA-256 verified)`
                              : `نصب‌شده در ${cudaStatus.installDir} (SHA-256 تأییدشده)`
                            : isEn
                              ? 'Base bundle includes CPU + Vulkan. NVIDIA users (driver ≥ 550.54) can install CUDA on demand.'
                              : 'باندل پایه شامل CPU + Vulkan است. کاربران NVIDIA (درایور ۵۵۰.۵۴ یا جدیدتر) می‌توانند بسته CUDA را نصب کنند.'}
                        </div>
                      </div>

                      {cudaStatus?.installed ? (
                        <button
                          type="button"
                          onClick={() => {
                            if (!desktopActionAvailable()) return;
                            if (confirmBeforeDelete) {
                              requestConfirm({
                                title: isEn
                                  ? 'Remove NVIDIA CUDA Pack?'
                                  : 'حذف بسته شتاب‌دهنده NVIDIA CUDA؟',
                                description: isEn
                                  ? 'The downloaded CUDA runtime DLLs will be removed. FYBY will fall back to Vulkan/CPU until reinstalled.'
                                  : 'فایل‌های کتابخانه CUDA حذف می‌شوند و فای بای تا زمان نصب مجدد از Vulkan یا CPU استفاده خواهد کرد.',
                                confirmLabel: isEn ? 'Remove Pack' : 'حذف بسته',
                                tone: 'danger',
                                onConfirm: () => uninstallCudaPack(),
                              });
                            } else {
                              void uninstallCudaPack();
                            }
                          }}
                          className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-ruby-hover/70 px-3 py-1.5 text-xs font-medium text-ink-primary hover:bg-ruby-soft"
                        >
                          <TrashIcon size={14} />
                          <span>{isEn ? 'Remove CUDA Pack' : 'حذف بسته CUDA'}</span>
                        </button>
                      ) : cudaDownloadProgress ? (
                        <div className="flex items-center gap-2">
                          <span className="fyby-gold-pill fyby-tabular-nums rounded-xl px-3 py-1.5 text-ui-11 font-semibold">
                            {cudaDownloadProgress.stage} (
                            {formatDigits(cudaDownloadProgress.percent.toFixed(0), numerals)}
                            %)
                          </span>
                          <button
                            id="fyby-cancel-cuda-download-btn"
                            type="button"
                            onClick={() => void cancelCudaPackDownload()}
                            className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/65 bg-ruby-soft/65 px-3 py-1.5 text-xs font-semibold text-ink-primary hover:bg-ruby hover:text-ink-on-accent"
                          >
                            <StopIcon size={13} />
                            <span>{isEn ? 'Cancel' : 'لغو دانلود'}</span>
                          </button>
                        </div>
                      ) : (
                        <button
                          type="button"
                          onClick={() => {
                            if (desktopActionAvailable()) void installCudaPack();
                          }}
                          className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-4 py-2 text-xs font-semibold"
                        >
                          <DownloadIcon size={14} />
                          <span>{isEn ? 'Download CUDA Pack' : 'دانلود بسته شتاب‌دهنده CUDA'}</span>
                        </button>
                      )}
                    </div>
                    {cudaDownloadProgress && (
                      <div className="fyby-progress-track mt-3 h-1.5 w-full overflow-hidden rounded-full">
                        <div
                          className="fyby-progress-fill h-full rounded-full transition-all"
                          style={{ width: `${cudaDownloadProgress.percent}%` }}
                        />
                      </div>
                    )}
                  </div>
                )}

                {/* Startup & Memory Engine Toggles */}
                <div className="space-y-2.5">
                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={
                      isEn
                        ? 'Auto-Load Last Model on Startup'
                        : 'بارگذاری خودکار آخرین مدل هنگام شروع برنامه'
                    }
                    description={
                      lastModelProfile
                        ? isEn
                          ? `Last loaded model: ${lastModelProfile.name}`
                          : `آخرین مدل بارگذاری‌شده: ${lastModelProfile.displayNameFa}`
                        : isEn
                          ? 'Automatically spin up your most recently loaded local GGUF model when FYBY opens.'
                          : 'پس از باز شدن فای بای، آخرین مدل GGUF محلی شما را به‌طور خودکار آماده می‌کند.'
                    }
                    checked={autoLoadLastModel}
                    onCheckedChange={setAutoLoadLastModel}
                  />

                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={
                      isEn ? (
                        <>
                          Disable Memory-Mapped Loading (<bdi dir="ltr">--no-mmap</bdi>)
                        </>
                      ) : (
                        <>
                          غیرفعال‌سازی بارگذاری mmap (<bdi dir="ltr">--no-mmap</bdi>)
                        </>
                      )
                    }
                    description={
                      isEn
                        ? 'Recommended if models hang at 100% CPU on external/exFAT drives or tight-RAM laptops. Uses slightly more RAM upfront.'
                        : 'در صورت کندی شدید یا قفل‌شدن روی هارد اکسترنال/exFAT یا لپ‌تاپ‌های کم‌رم فعال کنید.'
                    }
                    checked={noMmap}
                    onCheckedChange={setNoMmap}
                  />
                </div>

                {/* Backend preference & optional binary overrides */}
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div>
                    <label
                      htmlFor="fyby-settings-backend"
                      className="mb-1.5 block font-medium text-ink-secondary"
                    >
                      {isEn ? 'Local Inference Backend' : 'بک‌اند موتور محلی'}
                    </label>
                    <PackSelect
                      id="fyby-settings-backend"
                      value={effectiveBackendSelectValue}
                      onChange={(e) => setBackendPreference(e.target.value as BackendPreference)}
                      className="fyby-inset-well w-full rounded-xl px-3 py-2 text-ink-primary outline-none"
                    >
                      <option value="auto" className="bg-surface text-ink-primary">
                        {isEn ? 'Auto (Recommended)' : 'خودکار (پیشنهادی)'}
                      </option>
                      {isMac ? (
                        <option value="metal" className="bg-surface text-ink-primary">
                          Apple Metal GPU
                        </option>
                      ) : (
                        <>
                          <option value="cuda" className="bg-surface text-ink-primary">
                            NVIDIA CUDA
                          </option>
                          <option value="vulkan" className="bg-surface text-ink-primary">
                            Vulkan GPU
                          </option>
                        </>
                      )}
                      <option value="cpu" className="bg-surface text-ink-primary">
                        {isEn ? 'CPU Only' : 'فقط پردازنده (CPU)'}
                      </option>
                    </PackSelect>
                  </div>
                  <div>
                    <label
                      htmlFor="fyby-settings-llama"
                      className="mb-1.5 block font-medium text-ink-secondary"
                    >
                      {isEn
                        ? `Custom ${llamaBinName} Path (Optional)`
                        : `مسیر دلخواه ${llamaBinName} (اختیاری)`}
                    </label>
                    <input
                      id="fyby-settings-llama"
                      type="text"
                      dir={llamaBinaryOverride ? 'ltr' : isEn ? 'ltr' : 'rtl'}
                      value={llamaBinaryOverride}
                      onChange={(e) => setLlamaBinaryOverride(e.target.value)}
                      placeholder={
                        isEn
                          ? `Auto (${llamaBinName} from bin)`
                          : `خودکار (${llamaBinName} از پوشه bin)`
                      }
                      className={`fyby-inset-well w-full rounded-xl px-3 py-2 text-ui-11 text-ink-primary placeholder:font-sans placeholder:text-ink-muted outline-none ${
                        llamaBinaryOverride ? 'bidi-ltr-isolate font-mono' : ''
                      }`}
                    />
                  </div>
                  <div>
                    <label
                      htmlFor="fyby-settings-piper"
                      className="mb-1.5 block font-medium text-ink-secondary"
                    >
                      {isEn
                        ? `Custom ${piperBinName} TTS Path (Optional)`
                        : `مسیر دلخواه ${piperBinName} TTS (اختیاری)`}
                    </label>
                    <input
                      id="fyby-settings-piper"
                      type="text"
                      dir={piperBinaryOverride ? 'ltr' : isEn ? 'ltr' : 'rtl'}
                      value={piperBinaryOverride}
                      onChange={(e) => setPiperBinaryOverride(e.target.value)}
                      placeholder={
                        isEn
                          ? `Auto (${piperBinName} from bin)`
                          : `خودکار (${piperBinName} از پوشه bin)`
                      }
                      className={`fyby-inset-well w-full rounded-xl px-3 py-2 text-ui-11 text-ink-primary placeholder:font-sans placeholder:text-ink-muted outline-none ${
                        piperBinaryOverride ? 'bidi-ltr-isolate font-mono' : ''
                      }`}
                    />
                  </div>
                  <div>
                    <label
                      htmlFor="fyby-settings-sd"
                      className="mb-1.5 block font-medium text-ink-secondary"
                    >
                      {isEn
                        ? `Custom ${sdBinName} Image Engine Path (Optional)`
                        : `مسیر دلخواه موتور تصویر ${sdBinName} (اختیاری)`}
                    </label>
                    <input
                      id="fyby-settings-sd"
                      type="text"
                      dir={sdBinaryOverride ? 'ltr' : isEn ? 'ltr' : 'rtl'}
                      value={sdBinaryOverride}
                      onChange={(e) => setSdBinaryOverride(e.target.value)}
                      placeholder={
                        isEn
                          ? `Auto (${sdBinName} from backends/sd)`
                          : `خودکار (${sdBinName} از پوشه backends/sd)`
                      }
                      className={`fyby-inset-well w-full rounded-xl px-3 py-2 text-ui-11 text-ink-primary placeholder:font-sans placeholder:text-ink-muted outline-none ${
                        sdBinaryOverride ? 'bidi-ltr-isolate font-mono' : ''
                      }`}
                    />
                  </div>
                </div>

                {/* Multi-GPU Adapter Selector (shown when system has >1 GPU) */}
                {hardware && hardware.gpus.length > 1 && (
                  <div>
                    <label
                      htmlFor="fyby-preferred-gpu-select"
                      className="mb-1.5 block font-medium text-ink-secondary"
                    >
                      {isEn
                        ? 'Preferred GPU Adapter (Multi-GPU Pinning)'
                        : 'کارت گرافیک ترجیحی (سیستم‌های چندگرافیکه)'}
                    </label>
                    <PackSelect
                      id="fyby-preferred-gpu-select"
                      value={preferredGpuIndex === null ? '' : String(preferredGpuIndex)}
                      onChange={(e) => {
                        const v = e.target.value;
                        setPreferredGpuIndex(v === '' ? null : Number(v));
                      }}
                      className="fyby-inset-well w-full rounded-xl px-3 py-2 text-ink-primary outline-none"
                    >
                      <option value="" className="bg-surface text-ink-primary">
                        {isEn
                          ? 'Auto (Highest-VRAM Discrete GPU)'
                          : 'خودکار (کارت گرافیک مجزا با بیشترین VRAM)'}
                      </option>
                      {hardware.gpus.map((gpu, idx) => (
                        <option
                          // biome-ignore lint/suspicious/noArrayIndexKey: multi-GPU rigs with identical cards share gpu.name
                          key={`${gpu.name}-${idx}`}
                          value={String(idx)}
                          className="bg-surface text-ink-primary"
                        >
                          {`#${idx}: ${gpu.name} (${(gpu.vramTotalMb / 1024).toFixed(1)} GB)`}
                        </option>
                      ))}
                    </PackSelect>
                  </div>
                )}
              </section>

              {/* HuggingFace Download Token & Mirror */}
              <section className="fyby-card space-y-3 rounded-2xl p-4">
                <div className="flex items-center gap-2">
                  <DownloadIcon size={16} />
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn
                      ? 'HuggingFace Downloads (Token & Mirror)'
                      : 'دانلود مدل‌ها از HuggingFace (توکن و میرور)'}
                  </h3>
                  <div className="fyby-gold-rule-start" />
                </div>

                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div>
                    <label
                      htmlFor="fyby-hf-token-input"
                      className="mb-1.5 block font-medium text-ink-secondary"
                    >
                      {isEn
                        ? 'HuggingFace Token (Optional — for gated models)'
                        : 'توکن HuggingFace (اختیاری — برای مدل‌های محدود)'}
                    </label>
                    <div className="flex items-center gap-1.5">
                      <input
                        id="fyby-hf-token-input"
                        type={showHfToken ? 'text' : 'password'}
                        dir="ltr"
                        value={hfToken}
                        onChange={(e) => setHfToken(e.target.value)}
                        placeholder="hf_..."
                        className="fyby-inset-well bidi-ltr-isolate min-w-0 flex-1 rounded-xl px-3 py-2 font-mono text-ui-11 text-ink-primary placeholder:text-ink-muted outline-none"
                      />
                      <button
                        type="button"
                        onClick={() => setShowHfToken((prev) => !prev)}
                        className="fyby-ghost-btn shrink-0 rounded-xl border border-border-subtle px-2.5 py-2 text-ui-11 font-medium text-ink-secondary"
                      >
                        {showHfToken ? (isEn ? 'Hide' : 'مخفی') : isEn ? 'Show' : 'نمایش'}
                      </button>
                      {hfToken && (
                        <button
                          type="button"
                          onClick={() => setHfToken('')}
                          className="fyby-ghost-btn shrink-0 rounded-xl border border-ruby-bright/50 px-2.5 py-2 text-ui-11 font-medium text-ink-secondary hover:bg-ruby-soft"
                        >
                          {isEn ? 'Clear' : 'پاک'}
                        </button>
                      )}
                    </div>
                  </div>

                  <div>
                    <label
                      htmlFor="fyby-hf-mirror-input"
                      className="mb-1.5 block font-medium text-ink-secondary"
                    >
                      {isEn
                        ? 'HuggingFace Mirror Base URL (Optional)'
                        : 'آدرس میرور HuggingFace (اختیاری)'}
                    </label>
                    <input
                      id="fyby-hf-mirror-input"
                      type="text"
                      dir="ltr"
                      value={hfMirror}
                      onChange={(e) => setHfMirror(e.target.value)}
                      placeholder="https://hf-mirror.com"
                      className="fyby-inset-well bidi-ltr-isolate w-full rounded-xl px-3 py-2 font-mono text-ui-11 text-ink-primary placeholder:text-ink-muted outline-none"
                    />
                    <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                      <button
                        type="button"
                        aria-pressed={!hfMirror}
                        onClick={() => setHfMirror('')}
                        className={`rounded-md px-2 py-0.5 text-ui-10 font-semibold ${
                          !hfMirror
                            ? 'fyby-teal-pill'
                            : 'border border-border-subtle bg-surface text-ink-secondary hover:text-ink-primary'
                        }`}
                      >
                        {isEn ? 'Official (huggingface.co)' : 'رسمی (huggingface.co)'}
                      </button>
                      <button
                        type="button"
                        aria-pressed={hfMirror === 'https://hf-mirror.com'}
                        onClick={() => setHfMirror('https://hf-mirror.com')}
                        dir="ltr"
                        className={`bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono text-ui-10 font-semibold ${
                          hfMirror === 'https://hf-mirror.com'
                            ? 'fyby-teal-pill'
                            : 'border border-border-subtle bg-surface text-ink-secondary hover:text-ink-primary'
                        }`}
                      >
                        hf-mirror.com
                      </button>
                    </div>
                  </div>
                </div>
              </section>

              {/* Pluggable External InferenceProvider */}
              <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                <SwitchField
                  className="gap-3"
                  labelClassName="brand-heading text-ui-13 text-gold"
                  label={
                    isEn
                      ? 'Optional External Provider (Ollama / LM Studio / OpenAI / Anthropic / OpenRouter)'
                      : 'اتصال اختیاری به سرور خارجی (Ollama / LM Studio / OpenAI / Anthropic / OpenRouter)'
                  }
                  description={
                    isEn
                      ? `By default FYBY runs 100% offline using local ${llamaBinName}.`
                      : `به صورت پیش‌فرض فای بای کاملاً آفلاین با ${llamaBinName} کار می‌کند.`
                  }
                  checked={useRemoteProvider}
                  onCheckedChange={setUseRemoteProvider}
                />

                {useRemoteProvider && (
                  <>
                    <div className="fyby-gold-rule" />

                    {/* Saved Provider Profiles Registry */}
                    <div data-remote-profiles-section="" className="space-y-2">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <span className="text-ui-11 font-medium text-ink-secondary">
                            {isEn ? 'Saved Provider Profiles' : 'پروفایل‌های ذخیره‌شده'}
                          </span>
                          <span className="rounded-full bg-surface-subtle px-2 py-0.5 text-ui-10 font-semibold text-ink-muted">
                            {formatDigits(remoteProviders.length, numerals)}
                          </span>
                        </div>
                        <button
                          id="fyby-new-remote-profile-btn"
                          type="button"
                          onClick={handleCreateCustomProfile}
                          className="fyby-card-interactive rounded-xl px-2.5 py-1 text-ui-11 font-semibold text-turquoise-bright hover:text-ink-primary"
                        >
                          {isEn ? '+ New Custom Profile' : '+ پروفایل سفارشی جدید'}
                        </button>
                      </div>

                      {remoteProviders.length === 0 ? (
                        <div
                          data-remote-profiles-empty=""
                          className="fyby-inset-well rounded-xl px-3 py-2.5 text-ui-11 text-ink-muted"
                        >
                          {isEn
                            ? 'No saved provider profiles yet. Pick a preset below or create a custom profile with isolated credentials.'
                            : 'هنوز پروفایلی ذخیره نشده است. یکی از پیش‌تنظیم‌های زیر را انتخاب کنید یا یک پروفایل سفارشی با کلید مجزا بسازید.'}
                        </div>
                      ) : (
                        <div
                          data-remote-profiles-list=""
                          className="grid grid-cols-1 gap-2 sm:grid-cols-2"
                        >
                          {remoteProviders.map((profile) => {
                            const isActive = profile.id === activeRemoteProviderId;
                            const hasKey = Boolean(profile.apiKey?.trim());
                            return (
                              <div
                                key={profile.id}
                                data-remote-profile={profile.id}
                                data-active={isActive ? 'true' : undefined}
                                className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2 transition-colors ${
                                  isActive
                                    ? 'border-turquoise-bright/50 bg-turquoise-soft/30'
                                    : 'border-border-subtle bg-surface-subtle/40 hover:border-border-strong'
                                }`}
                              >
                                <button
                                  type="button"
                                  data-select-remote-profile={profile.id}
                                  aria-current={isActive ? 'true' : undefined}
                                  onClick={() => handleSelectRemoteProfile(profile.id)}
                                  className="min-w-0 flex-1 text-start outline-none"
                                >
                                  <div className="flex items-center gap-1.5">
                                    <span className="truncate text-xs font-semibold text-ink-primary">
                                      {profile.label ||
                                        (isEn ? 'Unnamed Profile' : 'پروفایل بدون نام')}
                                    </span>
                                    {isActive && (
                                      <span className="shrink-0 rounded-full bg-turquoise-soft px-1.5 py-0.5 text-ui-10 font-semibold text-turquoise-bright">
                                        {isEn ? 'Active' : 'فعال'}
                                      </span>
                                    )}
                                  </div>
                                  <div className="mt-0.5 flex items-center gap-2 text-ui-10 text-ink-muted">
                                    <span dir="ltr" className="bidi-ltr-isolate truncate font-mono">
                                      {profile.defaultModel || profile.baseUrl}
                                    </span>
                                    <span className="shrink-0">•</span>
                                    <span
                                      className={`shrink-0 ${
                                        hasKey ? 'text-turquoise-bright' : 'text-ink-muted'
                                      }`}
                                    >
                                      {hasKey
                                        ? isEn
                                          ? 'Key saved'
                                          : 'کلید ذخیره شده'
                                        : isEn
                                          ? 'No key'
                                          : 'بدون کلید'}
                                    </span>
                                  </div>
                                </button>
                                <button
                                  type="button"
                                  data-delete-remote-profile={profile.id}
                                  onClick={() => handleDeleteRemoteProfile(profile.id)}
                                  aria-label={
                                    isEn
                                      ? `Delete profile ${profile.label}`
                                      : `حذف پروفایل ${profile.label}`
                                  }
                                  title={isEn ? 'Delete profile' : 'حذف پروفایل'}
                                  className="fyby-ghost-btn shrink-0 rounded-lg p-1.5 text-ink-muted hover:bg-ruby-soft hover:text-ruby-bright"
                                >
                                  <TrashIcon size={13} />
                                </button>
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </div>

                    {/* 1-Click Provider Presets */}
                    <div>
                      <div className="mb-1.5 text-ui-11 font-medium text-ink-secondary">
                        {isEn
                          ? 'Quick Presets (Select or Add Profile)'
                          : 'پیش‌تنظیم‌های آماده (انتخاب یا افزودن پروفایل)'}
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {REMOTE_PROVIDER_PRESETS.map((preset) => {
                          const isMatch = activeRemoteProfile
                            ? activeRemoteProfile.presetId === preset.id ||
                              activeRemoteProfile.id === `remote-${preset.id}`
                            : remoteProvider.baseUrl.trim().replace(/\/+$/, '') ===
                                preset.baseUrl && remoteProvider.format === preset.format;
                          return (
                            <button
                              key={preset.id}
                              type="button"
                              data-remote-preset={preset.id}
                              data-active={isMatch ? 'true' : undefined}
                              aria-pressed={isMatch}
                              onClick={() => handleApplyRemotePreset(preset)}
                              className={`rounded-xl px-3 py-1.5 text-ui-11 font-semibold transition-colors ${
                                isMatch
                                  ? 'fyby-teal-pill'
                                  : 'fyby-card-interactive text-ink-secondary hover:text-ink-primary'
                              }`}
                            >
                              {preset.label}
                            </button>
                          );
                        })}
                      </div>
                    </div>

                    <div className="grid grid-cols-1 gap-3 pt-1 sm:grid-cols-2">
                      <div className="sm:col-span-2">
                        <label
                          htmlFor="fyby-remote-label-input"
                          className="mb-1.5 block font-medium text-ink-secondary"
                        >
                          {isEn ? 'Profile Name' : 'نام پروفایل'}
                        </label>
                        <input
                          id="fyby-remote-label-input"
                          type="text"
                          value={remoteProvider.label}
                          onChange={(e) =>
                            setRemoteProvider({
                              ...remoteProvider,
                              label: e.target.value,
                            })
                          }
                          onBlur={() => {
                            void flushRemoteProviderSave();
                          }}
                          placeholder={
                            isEn
                              ? 'e.g. Personal OpenAI, Work Gateway'
                              : 'مثلاً OpenAI شخصی یا گیت‌وی شرکت'
                          }
                          className="fyby-inset-well w-full rounded-xl px-3 py-2 text-xs text-ink-primary outline-none"
                        />
                      </div>

                      <div>
                        <label
                          htmlFor="fyby-settings-protocol"
                          className="mb-1.5 block font-medium text-ink-secondary"
                        >
                          {isEn ? 'Protocol' : 'پروتکل'}
                        </label>
                        <PackSelect
                          id="fyby-settings-protocol"
                          value={remoteProvider.format}
                          onChange={(e) => {
                            setRemoteProvider({
                              ...remoteProvider,
                              format: e.target.value as 'open_ai_compatible' | 'anthropic_messages',
                            });
                            void flushRemoteProviderSave();
                          }}
                          className="fyby-inset-well w-full rounded-xl px-3 py-2 text-ink-primary outline-none"
                        >
                          <option
                            value="open_ai_compatible"
                            className="bg-surface text-ink-primary"
                          >
                            OpenAI Compatible (Ollama / LM Studio / OpenRouter)
                          </option>
                          <option
                            value="anthropic_messages"
                            className="bg-surface text-ink-primary"
                          >
                            Anthropic Messages API
                          </option>
                        </PackSelect>
                      </div>

                      {/* Searchable Model Picker Combobox */}
                      <div className="relative">
                        <div className="mb-1.5 flex items-center justify-between gap-2">
                          <label
                            htmlFor="fyby-remote-model-input"
                            className="font-medium text-ink-secondary"
                          >
                            {isEn ? 'Model Name' : 'نام مدل'}
                          </label>
                          {fetchedRemoteModels.length > 0 && (
                            <button
                              type="button"
                              onClick={() => setRemoteModelDropdownOpen((prev) => !prev)}
                              className="text-ui-10-5 font-semibold text-turquoise-bright hover:underline"
                            >
                              {isEn
                                ? `${formatDigits(fetchedRemoteModels.length, numerals)} available`
                                : `${formatDigits(fetchedRemoteModels.length, numerals)} مدل دریافتی`}
                            </button>
                          )}
                        </div>
                        <input
                          id="fyby-remote-model-input"
                          type="text"
                          dir="ltr"
                          list="fyby-remote-models-datalist"
                          value={remoteProvider.defaultModel}
                          onFocus={() => {
                            if (fetchedRemoteModels.length > 0) {
                              setRemoteModelDropdownOpen(true);
                            }
                          }}
                          onChange={(e) =>
                            setRemoteProvider({
                              ...remoteProvider,
                              defaultModel: e.target.value,
                            })
                          }
                          onBlur={() => {
                            void flushRemoteProviderSave();
                          }}
                          placeholder="qwen2.5:7b"
                          className="fyby-inset-well bidi-ltr-isolate w-full rounded-xl px-3 py-2 font-mono text-xs text-ink-primary outline-none"
                        />
                        <datalist id="fyby-remote-models-datalist">
                          {fetchedRemoteModels.map((modelId) => (
                            <option key={modelId} value={modelId} />
                          ))}
                        </datalist>

                        {remoteModelDropdownOpen && filteredRemoteModels.length > 0 && (
                          <div
                            id="fyby-remote-model-picker"
                            role="listbox"
                            aria-label={isEn ? 'Fetched remote models' : 'مدل‌های دریافت‌شده'}
                            className="fyby-modal-shell wool-host absolute inset-x-0 top-full z-20 mt-1 max-h-40 overflow-y-auto rounded-xl p-1.5"
                          >
                            <WoolSurface />
                            <div className="relative flex items-center justify-between px-2 py-1 text-ui-10 text-ink-muted">
                              <span>{isEn ? 'Select fetched model' : 'انتخاب از مدل‌های سرور'}</span>
                              <button
                                type="button"
                                onClick={() => setRemoteModelDropdownOpen(false)}
                                className="text-ink-secondary hover:text-ink-primary"
                                aria-label={isEn ? 'Close model list' : 'بستن فهرست مدل'}
                              >
                                <CloseIcon size={12} />
                              </button>
                            </div>
                            {filteredRemoteModels.map((modelId) => {
                              const active = remoteProvider.defaultModel === modelId;
                              return (
                                <button
                                  key={modelId}
                                  type="button"
                                  role="option"
                                  aria-selected={active}
                                  dir="ltr"
                                  onClick={() => {
                                    setRemoteProvider({
                                      ...remoteProvider,
                                      defaultModel: modelId,
                                    });
                                    void flushRemoteProviderSave();
                                    setRemoteModelDropdownOpen(false);
                                  }}
                                  className={`bidi-ltr-isolate flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left font-mono text-ui-11 ${
                                    active
                                      ? 'bg-turquoise-soft text-turquoise-bright'
                                      : 'text-ink-primary hover:bg-surface-hover'
                                  }`}
                                >
                                  <span className="truncate">{modelId}</span>
                                  {active && <CheckIcon size={12} />}
                                </button>
                              );
                            })}
                          </div>
                        )}
                      </div>

                      {/* Base URL + Normalized Endpoint Preview */}
                      <div>
                        <label
                          htmlFor="fyby-remote-baseurl-input"
                          className="mb-1.5 block font-medium text-ink-secondary"
                        >
                          {isEn ? 'Base URL' : 'آدرس Base URL'}
                        </label>
                        <input
                          id="fyby-remote-baseurl-input"
                          type="text"
                          dir="ltr"
                          value={remoteProvider.baseUrl}
                          onChange={(e) =>
                            setRemoteProvider({
                              ...remoteProvider,
                              baseUrl: e.target.value,
                            })
                          }
                          onBlur={() => {
                            void flushRemoteProviderSave();
                          }}
                          placeholder="http://127.0.0.1:11434"
                          className="fyby-inset-well bidi-ltr-isolate w-full rounded-xl px-3 py-2 font-mono text-xs text-ink-primary outline-none"
                        />
                        <div className="mt-1 text-ui-10-5">
                          {endpointPreview.valid ? (
                            <span
                              id="fyby-remote-endpoint-preview"
                              dir="ltr"
                              className="bidi-ltr-isolate flex min-w-0 items-center gap-1 font-mono text-turquoise-bright/90"
                              title={endpointPreview.url}
                            >
                              <ChevronRightIcon size={12} />
                              <span className="truncate">{endpointPreview.url}</span>
                            </span>
                          ) : (
                            <span id="fyby-remote-endpoint-error" className="text-ruby-bright">
                              {isEn
                                ? 'Enter a valid http:// or https:// URL'
                                : 'آدرس باید با http:// یا https:// شروع شود'}
                            </span>
                          )}
                        </div>
                      </div>

                      {/* API Key with Show/Hide + Clear */}
                      <div>
                        <label
                          htmlFor="fyby-remote-apikey-input"
                          className="mb-1.5 block font-medium text-ink-secondary"
                        >
                          {isEn ? 'API Key (Optional)' : 'کلید API (اختیاری)'}
                        </label>
                        <div className="flex items-center gap-1.5">
                          <input
                            id="fyby-remote-apikey-input"
                            type={showRemoteApiKey ? 'text' : 'password'}
                            dir={remoteProvider.apiKey ? 'ltr' : isEn ? 'ltr' : 'rtl'}
                            value={remoteProvider.apiKey ?? ''}
                            onChange={(e) =>
                              setRemoteProvider({
                                ...remoteProvider,
                                apiKey: e.target.value || null,
                              })
                            }
                            onBlur={() => {
                              void flushRemoteProviderSave();
                            }}
                            placeholder={
                              isEn
                                ? 'Stored locally in SQLite only'
                                : 'فقط در SQLite محلی ذخیره می‌شود'
                            }
                            className={`fyby-inset-well min-w-0 flex-1 rounded-xl px-3 py-2 text-xs text-ink-primary placeholder:font-sans placeholder:text-ui-11 placeholder:text-ink-muted outline-none ${
                              remoteProvider.apiKey ? 'bidi-ltr-isolate font-mono' : ''
                            }`}
                          />
                          <button
                            id="fyby-remote-apikey-toggle"
                            type="button"
                            onClick={() => setShowRemoteApiKey((prev) => !prev)}
                            className="fyby-ghost-btn shrink-0 rounded-xl border border-border-subtle px-2.5 py-2 text-ui-11 font-medium text-ink-secondary"
                          >
                            {showRemoteApiKey ? (isEn ? 'Hide' : 'مخفی') : isEn ? 'Show' : 'نمایش'}
                          </button>
                          {remoteProvider.apiKey && (
                            <button
                              id="fyby-remote-apikey-clear"
                              type="button"
                              onClick={() => {
                                setRemoteProvider({ ...remoteProvider, apiKey: null });
                                void flushRemoteProviderSave();
                              }}
                              className="fyby-ghost-btn shrink-0 rounded-xl border border-ruby-bright/50 px-2.5 py-2 text-ui-11 font-medium text-ink-secondary hover:bg-ruby-soft"
                            >
                              {isEn ? 'Clear' : 'پاک'}
                            </button>
                          )}
                        </div>
                        <p className="mt-1 text-ui-10 text-ink-muted">
                          {isEn
                            ? 'Never written to browser localStorage or exported JSON backups.'
                            : 'هرگز در localStorage مرورگر یا فایل خروجی JSON ذخیره نمی‌شود.'}
                        </p>
                      </div>

                      <div className="flex justify-end gap-2 sm:col-span-2">
                        <button
                          id="fyby-test-remote-btn"
                          type="button"
                          disabled={testingRemote || !endpointPreview.valid}
                          onClick={() => void handleTestRemote()}
                          className="fyby-teal-btn rounded-xl px-4 py-2 text-xs font-semibold"
                        >
                          {testingRemote
                            ? isEn
                              ? 'Testing & Fetching…'
                              : 'در حال بررسی و دریافت مدل‌ها…'
                            : isEn
                              ? 'Test Connection & Fetch Models'
                              : 'تست اتصال و دریافت فهرست مدل‌ها'}
                        </button>
                      </div>
                    </div>
                  </>
                )}
              </section>

              {/* Opt-In Local OpenAI-Compatible API Server (`127.0.0.1:<port>/v1`) */}
              <section data-local-api-card="" className="fyby-card space-y-3.5 rounded-2xl p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <ServerApiIcon size={16} />
                    <h3 className="text-ui-13 font-bold text-gold">
                      {isEn
                        ? 'Local OpenAI-Compatible API Server'
                        : 'سرور API محلی (سازگار با OpenAI)'}
                    </h3>
                    <span
                      className={`${
                        localApiStatus.running ? 'fyby-teal-pill' : 'fyby-gold-pill'
                      } rounded-full px-2 py-0.5 text-ui-10 font-semibold`}
                    >
                      {localApiStatus.running
                        ? isEn
                          ? `Listening · ${localApiStatus.host}:${localApiStatus.port}`
                          : `فعال · ${localApiStatus.host}:${formatDigits(localApiStatus.port, numerals)}`
                        : isEn
                          ? 'Off (Loopback Only)'
                          : 'خاموش (فقط محلی)'}
                    </span>
                  </div>

                  <button
                    id="fyby-local-api-toggle"
                    type="button"
                    disabled={localApiBusy}
                    onClick={() => {
                      if (localApiStatus.running) {
                        void stopLocalApi();
                      } else {
                        const p = Number.parseInt(localApiPortInput, 10);
                        void startLocalApi(
                          Number.isFinite(p) && p >= 1024 && p <= 65535 ? p : 1234,
                        );
                      }
                    }}
                    className={`${
                      localApiStatus.running
                        ? 'fyby-ghost-btn border border-ruby-bright/50 text-ruby-bright'
                        : 'fyby-teal-btn'
                    } rounded-xl px-3.5 py-1.5 text-ui-11 font-semibold`}
                  >
                    {localApiBusy
                      ? isEn
                        ? 'Working…'
                        : 'در حال اجرا…'
                      : localApiStatus.running
                        ? isEn
                          ? 'Stop Server'
                          : 'توقف سرور'
                        : isEn
                          ? 'Start Server'
                          : 'راه‌اندازی سرور'}
                  </button>
                </div>

                <p className="text-ui-11 leading-relaxed text-ink-secondary">
                  {isEn
                    ? 'Reuse your loaded local model from VS Code, Continue, OpenCode, or scripts via 127.0.0.1 with zero duplicate VRAM usage.'
                    : 'مدل محلی بارگذاری‌شده در فای بای را با صفر مصرف VRAM اضافی در اختیار ابزارهایی مانند VS Code، Continue و اسکریپت‌های محلی قرار دهید.'}
                </p>

                <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                  <div>
                    <label
                      htmlFor="fyby-local-api-port"
                      className="mb-1 block text-ui-11 font-medium text-ink-secondary"
                    >
                      {isEn ? 'Loopback Port' : 'پورت محلی'}
                    </label>
                    <input
                      id="fyby-local-api-port"
                      type="number"
                      dir="ltr"
                      min={1024}
                      max={65535}
                      disabled={localApiStatus.running}
                      value={localApiPortInput}
                      onChange={(e) => setLocalApiPortInput(e.target.value)}
                      className="fyby-inset-well bidi-ltr-isolate w-full rounded-xl px-3 py-2 font-mono text-xs text-ink-primary outline-none disabled:opacity-60"
                    />
                  </div>

                  <div className="sm:col-span-2">
                    <label
                      htmlFor="fyby-local-api-base-url"
                      className="mb-1 block text-ui-11 font-medium text-ink-secondary"
                    >
                      {isEn ? 'OpenAI Base URL' : 'نشانی Base URL'}
                    </label>
                    <div className="flex items-center gap-1.5">
                      <input
                        id="fyby-local-api-base-url"
                        type="text"
                        dir="ltr"
                        readOnly
                        value={
                          localApiStatus.running
                            ? localApiStatus.baseUrl
                            : `http://127.0.0.1:${localApiPortInput || '1234'}/v1`
                        }
                        className="fyby-inset-well bidi-ltr-isolate min-w-0 flex-1 rounded-xl px-3 py-2 font-mono text-ui-11 text-ink-primary outline-none"
                      />
                      <button
                        type="button"
                        onClick={() => {
                          const base = localApiStatus.running
                            ? localApiStatus.baseUrl
                            : `http://127.0.0.1:${localApiPortInput || '1234'}/v1`;
                          void navigator.clipboard?.writeText(base);
                          setCopiedLocalApi(true);
                          window.setTimeout(() => setCopiedLocalApi(false), 1800);
                        }}
                        className="fyby-ghost-btn inline-flex shrink-0 items-center gap-1 rounded-xl border border-border-subtle px-2.5 py-2 text-ui-11 font-medium text-ink-secondary"
                      >
                        {copiedLocalApi ? <CheckIcon size={12} /> : <CopyIcon size={12} />}
                        <span>
                          {copiedLocalApi ? (isEn ? 'Copied' : 'کپی شد') : isEn ? 'Copy' : 'کپی'}
                        </span>
                      </button>
                    </div>
                  </div>
                </div>

                {localApiStatus.running && localApiStatus.apiKey && (
                  <div className="fyby-inset-well space-y-1.5 rounded-xl p-3 text-ui-11">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="font-medium text-ink-secondary">
                        {isEn ? 'Bearer API Key (ephemeral):' : 'کلید Bearer (جلسه‌ای):'}
                      </span>
                      <code dir="ltr" className="bidi-ltr-isolate font-mono text-gold-bright">
                        {localApiStatus.apiKey}
                      </code>
                    </div>
                    <pre
                      dir="ltr"
                      className="bidi-ltr-isolate overflow-x-auto rounded-lg border border-border-subtle/75 bg-surface/80 p-2 font-mono text-ui-10-5 text-ink-primary"
                    >{`curl ${localApiStatus.baseUrl}/chat/completions -H "Authorization: Bearer ${localApiStatus.apiKey}" -H "Content-Type: application/json" -d '{"model":"local","messages":[{"role":"user","content":"سلام"}]}'`}</pre>
                  </div>
                )}
              </section>

              {/* Optional Privacy-First Web Search (Strictly OFF by Default) */}
              <section
                data-websearch-settings-card=""
                className="fyby-card space-y-3 rounded-2xl p-4"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <GlobeIcon size={16} />
                    <h3 className="text-ui-13 font-bold text-gold">
                      {isEn
                        ? 'Privacy-First Web Search (Opt-In)'
                        : 'جستجوی وب حریم‌خصوصی‌محور (اختیاری)'}
                    </h3>
                  </div>
                  <span className="fyby-teal-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                    {isEn ? '100% Offline Until Toggled' : '۱۰۰٪ آفلاین تا زمان فعال‌سازی'}
                  </span>
                </div>

                <p className="text-ui-11 leading-relaxed text-ink-secondary">
                  {isEn
                    ? 'FYBY never touches the internet unless you explicitly click the Globe button in the composer for a message.'
                    : 'فای بای هیچ درخواستی به اینترنت ارسال نمی‌کند مگر اینکه دکمه کره زمین در کادر پیام را به‌صورت دستی روشن کنید.'}
                </p>

                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div>
                    <label
                      htmlFor="fyby-websearch-provider"
                      className="mb-1 block text-ui-11 font-medium text-ink-secondary"
                    >
                      {isEn ? 'Search Engine Provider' : 'موتور جستجوی وب'}
                    </label>
                    <PackSelect
                      id="fyby-websearch-provider"
                      value={webSearchConfig.provider}
                      onChange={(e) => updateWebSearchConfig({ provider: e.target.value })}
                      className="fyby-inset-well w-full rounded-xl px-3 py-2 text-xs text-ink-primary outline-none"
                    >
                      <option value="duckduckgo" className="bg-surface text-ink-primary">
                        Open Zero-Key (DuckDuckGo + Wikipedia)
                      </option>
                      <option value="searxng" className="bg-surface text-ink-primary">
                        SearXNG (Self-Hosted)
                      </option>
                      <option value="brave" className="bg-surface text-ink-primary">
                        Brave Search API
                      </option>
                      <option value="tavily" className="bg-surface text-ink-primary">
                        Tavily AI Search API
                      </option>
                    </PackSelect>
                  </div>

                  <div>
                    <label
                      htmlFor="fyby-websearch-limit"
                      className="mb-1 block text-ui-11 font-medium text-ink-secondary"
                    >
                      {isEn ? 'Max Results per Query' : 'حداکثر نتایج هر جستجو'}
                    </label>
                    <PackSelect
                      id="fyby-websearch-limit"
                      value={String(webSearchConfig.maxResults ?? 5)}
                      onChange={(e) =>
                        updateWebSearchConfig({
                          maxResults: Number.parseInt(e.target.value, 10) || 5,
                        })
                      }
                      className="fyby-inset-well w-full rounded-xl px-3 py-2 text-xs text-ink-primary outline-none"
                    >
                      <option value="3" className="bg-surface text-ink-primary">
                        {isEn ? '3 sources (fast)' : '۳ منبع (سریع)'}
                      </option>
                      <option value="5" className="bg-surface text-ink-primary">
                        {isEn ? '5 sources (balanced)' : '۵ منبع (متعادل)'}
                      </option>
                      <option value="8" className="bg-surface text-ink-primary">
                        {isEn ? '8 sources (deep)' : '۸ منبع (عمیق)'}
                      </option>
                    </PackSelect>
                  </div>

                  {webSearchConfig.provider === 'searxng' && (
                    <div className="sm:col-span-2">
                      <label
                        htmlFor="fyby-websearch-searxng-url"
                        className="mb-1 block text-ui-11 font-medium text-ink-secondary"
                      >
                        {isEn ? 'Self-Hosted SearXNG Base URL' : 'نشانی سرور SearXNG'}
                      </label>
                      <input
                        id="fyby-websearch-searxng-url"
                        type="url"
                        dir="ltr"
                        value={webSearchConfig.searxngUrl ?? ''}
                        onChange={(e) => updateWebSearchConfig({ searxngUrl: e.target.value })}
                        placeholder="http://127.0.0.1:8080"
                        className="fyby-inset-well bidi-ltr-isolate w-full rounded-xl px-3 py-2 font-mono text-xs text-ink-primary outline-none"
                      />
                    </div>
                  )}

                  {(webSearchConfig.provider === 'brave' ||
                    webSearchConfig.provider === 'tavily') && (
                    <div className="sm:col-span-2">
                      <label
                        htmlFor="fyby-websearch-apikey"
                        className="mb-1 block text-ui-11 font-medium text-ink-secondary"
                      >
                        {isEn ? 'Search Provider API Key' : 'کلید API موتور جستجو'}
                      </label>
                      <input
                        id="fyby-websearch-apikey"
                        type="password"
                        dir="ltr"
                        value={webSearchConfig.apiKey ?? ''}
                        onChange={(e) => updateWebSearchConfig({ apiKey: e.target.value })}
                        placeholder="API key..."
                        className="fyby-inset-well bidi-ltr-isolate w-full rounded-xl px-3 py-2 font-mono text-xs text-ink-primary outline-none"
                      />
                    </div>
                  )}
                </div>
              </section>

              {/* MCP Tool Servers Quick Launcher */}
              <section
                data-mcp-settings-card=""
                className="fyby-card flex flex-wrap items-center justify-between gap-3 rounded-2xl p-4"
              >
                <div className="flex min-w-0 flex-1 items-start gap-2.5">
                  <McpPlugIcon size={17} className="mt-0.5 shrink-0 text-gold" />
                  <div className="min-w-0">
                    <h3 className="text-ui-13 font-bold text-gold">
                      {isEn ? 'MCP Tool Servers' : 'سرورهای ابزار MCP'}
                    </h3>
                    <p className="mt-0.5 text-ui-11 text-ink-secondary">
                      {isEn
                        ? `${mcpServers.length} configured · ${Object.values(mcpRuntimes).filter((r) => r.connected).length} connected`
                        : `${formatDigits(mcpServers.length, numerals)} سرور ثبت‌شده · ${formatDigits(Object.values(mcpRuntimes).filter((r) => r.connected).length, numerals)} متصل`}
                    </p>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => setActiveModal('mcp')}
                  className="fyby-teal-btn rounded-xl px-3.5 py-1.5 text-ui-11 font-semibold"
                >
                  {isEn ? 'Manage MCP Tools' : 'مدیریت ابزارهای MCP'}
                </button>
              </section>

              {/* Collapsible Live Sidecar Logs / Diagnostics Viewer */}
              <section className="fyby-card overflow-hidden rounded-2xl">
                <button
                  id="fyby-sidecar-logs-toggle"
                  type="button"
                  aria-expanded={logsExpanded}
                  onClick={() => setLogsExpanded((prev) => !prev)}
                  className="flex w-full items-center justify-between gap-3 px-4 py-3 text-start transition-colors hover:bg-surface-hover/40"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <ChevronRightIcon
                      size={14}
                      className={`transition-transform duration-150 ${
                        logsExpanded ? 'rotate-90' : 'rtl:rotate-180'
                      }`}
                    />
                    <span className="brand-heading text-ui-13 font-bold text-gold">
                      {isEn
                        ? 'Live Sidecar Logs & Diagnostics'
                        : 'گزارش زنده موتور محلی (Sidecar Logs)'}
                    </span>
                    <span
                      className={`${
                        sidecar?.running ? 'fyby-teal-pill' : 'fyby-gold-pill'
                      } rounded-full px-2 py-0.5 text-ui-10 font-semibold`}
                    >
                      {sidecar?.running
                        ? isEn
                          ? `Running • Port ${sidecar.port ?? '—'}`
                          : `فعال • پورت ${formatDigits(sidecar.port ?? '—', numerals)}`
                        : isEn
                          ? 'Idle'
                          : 'آماده‌باش'}
                    </span>
                  </div>

                  <span className="fyby-tabular-nums text-ui-11 text-ink-muted">
                    {formatDigits(recentLogs.length, numerals)} {isEn ? 'lines' : 'خط'}
                  </span>
                </button>

                {logsExpanded && (
                  <div className="space-y-2.5 border-t border-gold-hairline/35 p-4">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2 text-ui-11 text-ink-secondary">
                        {sidecar?.pid && (
                          <span
                            dir="ltr"
                            className="bidi-ltr-isolate fyby-inset-well rounded-lg px-2 py-0.5 font-mono text-ui-10-5"
                          >
                            PID {sidecar.pid}
                          </span>
                        )}
                        {sidecar?.backend && (
                          <span
                            dir="ltr"
                            className="bidi-ltr-isolate fyby-inset-well rounded-lg px-2 py-0.5 font-mono text-ui-10-5 uppercase"
                          >
                            {sidecar.backend}
                          </span>
                        )}
                        {sidecar?.lastError && (
                          <span className="rounded-lg border border-ruby-bright/50 bg-ruby-soft px-2 py-0.5 text-ui-10-5 text-ink-primary">
                            {sidecar.lastError}
                          </span>
                        )}
                      </div>

                      <div className="flex items-center gap-1.5">
                        <button
                          type="button"
                          disabled={refreshingLogs}
                          onClick={() => void handleRefreshLogs()}
                          className="fyby-ghost-btn inline-flex items-center gap-1 rounded-lg border border-border-subtle px-2.5 py-1 text-ui-11 font-medium text-ink-secondary"
                        >
                          <RefreshIcon size={13} />
                          <span>{isEn ? 'Refresh' : 'بروزرسانی'}</span>
                        </button>
                        <button
                          type="button"
                          disabled={recentLogs.length === 0}
                          onClick={() => void handleCopyLogs()}
                          className="fyby-ghost-btn inline-flex items-center gap-1 rounded-lg border border-border-subtle px-2.5 py-1 text-ui-11 font-medium text-ink-secondary disabled:opacity-40"
                        >
                          {copiedLogs ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
                          <span>
                            {copiedLogs
                              ? isEn
                                ? 'Copied'
                                : 'کپی شد'
                              : isEn
                                ? 'Copy Logs'
                                : 'کپی لاگ‌ها'}
                          </span>
                        </button>
                      </div>
                    </div>

                    <div className="fyby-inset-well max-h-56 overflow-auto rounded-xl p-3">
                      {recentLogs.length === 0 ? (
                        <p className="py-4 text-center text-ui-11 text-ink-muted">
                          {isEn
                            ? 'No sidecar logs captured yet. Load a local GGUF model to inspect llama-server output here.'
                            : 'هنوز لاگی از موتور ثبت نشده است. پس از بارگذاری مدل محلی، خروجی llama-server اینجا نمایش داده می‌شود.'}
                        </p>
                      ) : (
                        <pre
                          dir="ltr"
                          className="bidi-ltr-isolate whitespace-pre-wrap break-all font-mono text-ui-10-5 leading-5 text-ink-secondary"
                        >
                          {recentLogs.join('\n')}
                        </pre>
                      )}
                    </div>
                  </div>
                )}
              </section>
            </>
          )}

          {/* ================================================================
              TAB 5: NOTIFICATIONS & SOUND
              ================================================================ */}
          {activeTab === 'notifications' && (
            <>
              <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                <div className="flex items-center gap-2.5">
                  <NeyWaveIcon size={17} />
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn
                      ? 'Notifications, Alerts & Sound Chimes'
                      : 'اعلان‌ها، هشدارها و صدای زنگوله'}
                  </h3>
                  <div className="fyby-gold-rule-start" />
                </div>

                <div className="space-y-2.5">
                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={isEn ? 'Enable In-App Notifications' : 'فعال‌سازی اعلان‌های برنامه'}
                    description={
                      isEn
                        ? 'Show floating toast alerts for downloads, background replies, and system events.'
                        : 'نمایش اعلان‌های شناور برای اتمام دانلودها، پاسخ‌های پس‌زمینه و رویدادهای سیستم.'
                    }
                    checked={notificationsEnabled}
                    onCheckedChange={setNotificationsEnabled}
                  />

                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={
                      isEn
                        ? 'Notify When Background Generation Completes'
                        : 'اعلان هنگام اتمام پاسخ در پس‌زمینه'
                    }
                    description={
                      isEn
                        ? 'Alert with a 1-click "Switch to chat" button when a reply finishes in another conversation or unfocused window.'
                        : 'هنگام تکمیل پاسخ در گفت‌وگوی دیگر یا پنجره غیرفعال، اعلان همراه با دکمه پرش مستقیم نمایش می‌دهد.'
                    }
                    checked={notifyOnGenerationComplete}
                    onCheckedChange={setNotifyOnGenerationComplete}
                    disabled={!notificationsEnabled}
                  />

                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={
                      isEn
                        ? 'Notify When Model / Voice Download Completes'
                        : 'اعلان هنگام اتمام دانلود مدل یا صدای فارسی'
                    }
                    description={
                      isEn
                        ? 'Fire an actionable alert and optional OS notification when multi-GB GGUF, CUDA, or Piper downloads finish.'
                        : 'پس از پایان دانلود فایل‌های حجیم GGUF، بسته CUDA یا صداهای فارسی اعلان می‌دهد.'
                    }
                    checked={notifyOnDownloadComplete}
                    onCheckedChange={setNotifyOnDownloadComplete}
                    disabled={!notificationsEnabled}
                  />

                  <SwitchField
                    className="fyby-inset-well gap-4 rounded-xl px-3.5 py-2.5"
                    label={isEn ? 'Subtle Harmonic Chime Sound' : 'صدای زنگوله ملایم (WebAudio)'}
                    description={
                      isEn
                        ? 'Play a gentle synthesized chime for key completions (100% offline, respects reduced-motion preferences).'
                        : 'پخش صدای کوتاه و آرام هنگام رویدادهای مهم (کاملاً آفلاین و سازگار با حالت کاهش حرکت).'
                    }
                    checked={notificationSound}
                    onCheckedChange={setNotificationSound}
                    disabled={!notificationsEnabled}
                  />
                </div>

                {/* Toast Duration */}
                <div className="pt-1">
                  <span className="mb-1.5 block font-medium text-ink-secondary">
                    {isEn
                      ? 'Toast Auto-Dismiss Duration (Hovering always pauses countdown)'
                      : 'مدت زمان نمایش اعلان (نگه‌داشتن ماوس شمارش را متوقف می‌کند)'}
                  </span>
                  <div className="fyby-segmented-control grid w-full grid-cols-3 rounded-xl">
                    {TOAST_DURATION_OPTIONS.map((ms) => {
                      const seconds = ms / 1000;
                      const isSelected = toastDurationMs === ms;
                      return (
                        <button
                          key={ms}
                          type="button"
                          data-toast-duration-option={ms}
                          data-active={isSelected ? 'true' : undefined}
                          aria-pressed={isSelected}
                          onClick={() => setToastDurationMs(ms)}
                          className="fyby-segmented-tab fyby-tabular-nums rounded-lg px-3 py-2 font-medium"
                        >
                          {isEn
                            ? `${formatDigits(seconds, numerals)} seconds`
                            : `${formatDigits(seconds, numerals)} ثانیه`}
                        </button>
                      );
                    })}
                  </div>
                </div>
              </section>

              {/* Desktop OS Permission & Live Preview */}
              <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <h4 className="text-ui-13 font-bold text-ink-primary">
                        {isEn
                          ? 'Desktop OS Notification Permission'
                          : 'مجوز اعلان‌های دسکتاپ سیستم‌عامل'}
                      </h4>
                      <span
                        className={`${permissionBadge.cls} rounded-full px-2.5 py-0.5 text-ui-10 font-semibold`}
                      >
                        {permissionBadge.text}
                      </span>
                    </div>
                    <p className="mt-1 text-ui-11 leading-relaxed text-ink-secondary">
                      {isEn
                        ? 'Used only when FYBY is minimized or unfocused and a background reply or model download finishes.'
                        : 'تنها زمانی استفاده می‌شود که پنجره فای بای در پس‌زمینه باشد و پاسخ یا دانلودی به پایان برسد.'}
                    </p>
                  </div>

                  <button
                    type="button"
                    disabled={
                      desktopPermission === 'granted' || desktopPermission === 'unsupported'
                    }
                    onClick={() => void handleRequestDesktopPermission()}
                    className="fyby-ghost-btn rounded-xl border border-gold-hairline/70 px-3.5 py-2 text-xs font-semibold text-ink-primary disabled:opacity-45"
                  >
                    {desktopPermission === 'granted'
                      ? isEn
                        ? 'Permission Granted'
                        : 'مجوز تأیید شده'
                      : isEn
                        ? 'Request Permission'
                        : 'درخواست مجوز'}
                  </button>
                </div>

                <div className="fyby-gold-rule opacity-65" aria-hidden="true" />

                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div>
                    <div className="font-semibold text-ink-primary">
                      {isEn ? 'Preview Alert & Sound' : 'آزمایش اعلان و صدا'}
                    </div>
                    <p className="mt-0.5 text-ui-11 text-ink-secondary">
                      {isEn
                        ? 'Send a sample notification right now to test your duration, chime, and pause-on-hover behavior.'
                        : 'یک اعلان آزمایشی ارسال کنید تا زمان‌بندی، صدا و توقف شمارشگر را بررسی کنید.'}
                    </p>
                  </div>

                  <button
                    id="fyby-test-notification-btn"
                    type="button"
                    onClick={handleSendTestNotification}
                    className="fyby-teal-btn inline-flex items-center gap-2 rounded-xl px-4 py-2 text-xs font-semibold"
                  >
                    <NeyWaveIcon size={15} />
                    <span>{isEn ? 'Send Test Notification' : 'ارسال اعلان آزمایشی'}</span>
                  </button>
                </div>
              </section>
            </>
          )}

          {/* ================================================================
              TAB 6: DATA, BACKUP & SHORTCUTS
              ================================================================ */}
          {activeTab === 'data' && (
            <>
              {/* Live Storage Breakdown + Free Disk + Incomplete Downloads */}
              <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <FolderIcon size={17} />
                    <h3 className="text-ui-13 font-bold text-gold">
                      {isEn ? 'Local Storage & Disk Health' : 'فضای ذخیره‌سازی و سلامت دیسک'}
                    </h3>
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5">
                    <button
                      type="button"
                      disabled={refreshingStats}
                      onClick={() => void handleRefreshStats()}
                      className="fyby-ghost-btn inline-flex items-center gap-1 rounded-xl border border-border-subtle px-2.5 py-1.5 text-ui-11 font-medium text-ink-secondary"
                    >
                      <RefreshIcon size={13} />
                      <span>{isEn ? 'Refresh' : 'بروزرسانی'}</span>
                    </button>
                    <button
                      id="fyby-open-data-dir-btn"
                      type="button"
                      onClick={() => void handleOpenDataDir(null)}
                      className="fyby-teal-btn inline-flex items-center gap-1.5 rounded-xl px-3.5 py-1.5 text-ui-11 font-semibold"
                    >
                      <FolderIcon size={14} />
                      <span>
                        {isMac
                          ? isEn
                            ? 'Open Data Folder in Finder'
                            : 'باز کردن پوشه داده‌ها در Finder'
                          : isEn
                            ? 'Open Data Folder in Explorer'
                            : 'باز کردن پوشه داده‌ها'}
                      </span>
                    </button>
                  </div>
                </div>

                {/* Data Path & Quick Subfolders */}
                <div className="fyby-inset-well flex flex-wrap items-center justify-between gap-2 rounded-xl px-3.5 py-2.5">
                  <span
                    dir="ltr"
                    className="bidi-ltr-isolate truncate font-mono text-ui-11 text-ink-secondary"
                  >
                    {displayStats.dataDir}
                  </span>
                  <div className="flex flex-wrap items-center gap-1.5">
                    {(['models', 'image-models', 'images', 'tts', 'exports'] as const).map(
                      (sub) => (
                        <button
                          key={sub}
                          type="button"
                          onClick={() => void handleOpenDataDir(sub)}
                          dir="ltr"
                          className="bidi-ltr-isolate rounded-md border border-border-subtle bg-surface px-2 py-0.5 font-mono text-ui-10 text-ink-secondary transition-colors hover:border-gold-hairline hover:text-gold"
                        >
                          {sub}/
                        </button>
                      ),
                    )}
                  </div>
                </div>

                {/* Bytes Grid including Free Disk Space */}
                <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-3 lg:grid-cols-6">
                  {[
                    {
                      id: 'db',
                      label: isEn ? (
                        <>
                          SQLite (<bdi dir="ltr">fyby.db</bdi>)
                        </>
                      ) : (
                        <>
                          پایگاه‌داده (<bdi dir="ltr">fyby.db</bdi>)
                        </>
                      ),
                      bytes: displayStats.dbBytes,
                      accent: 'text-ink-primary',
                    },
                    {
                      id: 'models',
                      label: isEn ? (
                        'Models & LoRA'
                      ) : (
                        <>
                          مدل‌ها (<bdi dir="ltr">models/</bdi>)
                        </>
                      ),
                      bytes: displayStats.modelsBytes,
                      accent: 'text-gold',
                    },
                    {
                      id: 'tts',
                      label: isEn ? (
                        'Persian TTS'
                      ) : (
                        <>
                          صداهای فارسی (<bdi dir="ltr">tts/</bdi>)
                        </>
                      ),
                      bytes: displayStats.ttsBytes,
                      accent: 'text-turquoise-bright',
                    },
                    {
                      id: 'exports',
                      label: isEn ? (
                        'Exports'
                      ) : (
                        <>
                          خروجی‌ها (<bdi dir="ltr">exports/</bdi>)
                        </>
                      ),
                      bytes: displayStats.exportsBytes,
                      accent: 'text-ink-primary',
                    },
                    {
                      id: 'total',
                      label: isEn ? 'FYBY Footprint' : 'حجم کل فای بای',
                      bytes: displayStats.totalBytes,
                      accent: 'text-gold-bright',
                    },
                    {
                      id: 'free',
                      label: isEn ? 'Free Disk Space' : 'فضای آزاد دیسک',
                      bytes: displayStats.freeDiskBytes,
                      accent: lowFreeDiskSpace ? 'text-ruby-bright' : 'text-turquoise-bright',
                    },
                  ].map((item) => (
                    <div
                      key={item.id}
                      data-storage-metric={item.id}
                      className="fyby-inset-well rounded-xl p-3 text-center"
                    >
                      <div className="truncate text-ui-10-5 text-ink-muted">{item.label}</div>
                      <div className={`fyby-tabular-nums mt-1 text-xs font-bold ${item.accent}`}>
                        {formatBytes(item.bytes, locale, numerals)}
                      </div>
                    </div>
                  ))}
                </div>

                {/* Live DB Counts */}
                <div className="grid grid-cols-3 gap-2.5">
                  <div className="fyby-inset-well flex items-center justify-between rounded-xl px-3.5 py-2.5">
                    <span className="text-ui-11 text-ink-secondary">
                      {isEn ? 'Conversations' : 'گفت‌وگوها'}
                    </span>
                    <span className="fyby-gold-pill fyby-tabular-nums rounded-full px-2.5 py-0.5 text-ui-11 font-bold">
                      {formatDigits(displayStats.conversationCount, numerals)}
                    </span>
                  </div>
                  <div className="fyby-inset-well flex items-center justify-between rounded-xl px-3.5 py-2.5">
                    <span className="text-ui-11 text-ink-secondary">
                      {isEn ? 'Messages' : 'پیام‌ها'}
                    </span>
                    <span className="fyby-teal-pill fyby-tabular-nums rounded-full px-2.5 py-0.5 text-ui-11 font-bold">
                      {formatDigits(displayStats.messageCount, numerals)}
                    </span>
                  </div>
                  <div className="fyby-inset-well flex items-center justify-between rounded-xl px-3.5 py-2.5">
                    <span className="text-ui-11 text-ink-secondary">
                      {isEn ? 'Starred (SFT)' : 'نشان‌دار (SFT)'}
                    </span>
                    <span className="fyby-gold-pill fyby-tabular-nums rounded-full px-2.5 py-0.5 text-ui-11 font-bold">
                      {formatDigits(displayStats.starredCount, numerals)}
                    </span>
                  </div>
                </div>

                {/* Clean Incomplete Downloads (.part) */}
                <div className="fyby-inset-well flex flex-wrap items-center justify-between gap-3 rounded-xl px-3.5 py-2.5">
                  <div className="min-w-0 flex-1">
                    <div className="font-semibold text-ink-primary">
                      {isEn ? (
                        <>
                          Incomplete Downloads (<bdi dir="ltr">.part</bdi>)
                        </>
                      ) : (
                        <>
                          فایل‌های دانلود نیمه‌تمام (<bdi dir="ltr">.part</bdi>)
                        </>
                      )}
                    </div>
                    <div className="fyby-tabular-nums mt-0.5 text-ui-11 text-ink-secondary">
                      {displayStats.partialDownloadBytes > 0
                        ? isEn
                          ? `${formatDigits(partialDownloads.length || 1, numerals)} partial file(s) occupying ${formatBytes(displayStats.partialDownloadBytes, locale, numerals)}.`
                          : `${formatDigits(partialDownloads.length || 1, numerals)} فایل نیمه‌تمام به حجم ${formatBytes(displayStats.partialDownloadBytes, locale, numerals)}.`
                        : isEn
                          ? 'No stale incomplete downloads occupying disk space.'
                          : 'هیچ فایل دانلود نیمه‌تمامی فضای دیسک را اشغال نکرده است.'}
                    </div>
                  </div>
                  <button
                    id="fyby-clean-partials-btn"
                    type="button"
                    disabled={cleaningPartials}
                    onClick={handleCleanupPartials}
                    className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-gold-hairline/60 px-3 py-1.5 text-ui-11 font-semibold text-ink-primary hover:bg-ruby-soft"
                  >
                    <TrashIcon size={13} />
                    <span>
                      {cleaningPartials ? (
                        isEn ? (
                          'Cleaning…'
                        ) : (
                          'در حال پاک‌سازی…'
                        )
                      ) : isEn ? (
                        <>
                          Clean Incomplete Downloads (<bdi dir="ltr">.part</bdi>)
                        </>
                      ) : (
                        <>
                          پاک‌سازی دانلودهای نیمه‌تمام (<bdi dir="ltr">.part</bdi>)
                        </>
                      )}
                    </span>
                  </button>
                </div>
              </section>

              {/* Database & Full Chat History Backup / Restore */}
              <section className="fyby-card space-y-3 rounded-2xl p-4">
                <div className="flex items-center gap-2">
                  <DatasetExportIcon size={17} />
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn
                      ? 'Database & Full Chat History Backup'
                      : 'پشتیبان‌گیری کامل پایگاه‌داده و تاریخچه گفت‌وگوها'}
                  </h3>
                  <div className="fyby-gold-rule-start" />
                </div>

                <p className="text-ui-11 leading-relaxed text-ink-secondary">
                  {isEn
                    ? 'Create a WAL-safe hot SQLite copy (VACUUM INTO) or export/import a portable JSON archive preserving all conversations, message branches, pins, stars, and timestamps.'
                    : 'یک نسخه سالم و زنده از پایگاه‌داده SQLite تهیه کنید یا کل تاریخچه گفت‌وگوها، شاخه‌ها، پین‌ها و نشان‌دارها را در قالب JSON ذخیره و بازیابی نمایید.'}
                </p>

                <div className="flex flex-wrap items-center gap-2.5">
                  <button
                    id="fyby-backup-sqlite-btn"
                    type="button"
                    disabled={backingUpDb}
                    onClick={() => void handleHotSqliteBackup()}
                    className="fyby-teal-btn inline-flex items-center gap-2 rounded-xl px-3.5 py-2 text-xs font-semibold"
                  >
                    <DownloadIcon size={15} />
                    <span>
                      {backingUpDb ? (
                        isEn ? (
                          'Backing up…'
                        ) : (
                          'در حال پشتیبان‌گیری…'
                        )
                      ) : isEn ? (
                        <>
                          Hot SQLite Backup (<bdi dir="ltr">.db</bdi>)
                        </>
                      ) : (
                        <>
                          پشتیبان زنده SQLite (<bdi dir="ltr">.db</bdi>)
                        </>
                      )}
                    </span>
                  </button>

                  <button
                    id="fyby-export-full-backup-btn"
                    type="button"
                    disabled={exportingFullBackup}
                    onClick={() => void handleExportFullBackupJson()}
                    className="fyby-card-interactive inline-flex items-center gap-2 rounded-xl px-3.5 py-2 text-xs font-semibold text-ink-primary"
                  >
                    <DatasetExportIcon size={15} />
                    <span>
                      {exportingFullBackup
                        ? isEn
                          ? 'Exporting…'
                          : 'در حال خروجی…'
                        : isEn
                          ? 'Export Full History (JSON)'
                          : 'خروجی کامل تاریخچه (JSON)'}
                    </span>
                  </button>

                  <button
                    id="fyby-import-full-backup-btn"
                    type="button"
                    disabled={importingFullBackup}
                    onClick={() => void handleImportFullBackupJson()}
                    className="fyby-card-interactive inline-flex items-center gap-2 rounded-xl px-3.5 py-2 text-xs font-semibold text-ink-primary"
                  >
                    <FolderIcon size={15} />
                    <span>
                      {importingFullBackup
                        ? isEn
                          ? 'Importing…'
                          : 'در حال بازیابی…'
                        : isEn
                          ? 'Import Full History (JSON)'
                          : 'بازیابی تاریخچه کامل (JSON)'}
                    </span>
                  </button>
                </div>
              </section>

              {/* Settings Backup, Import & Reset */}
              <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                <div className="flex items-center gap-2">
                  <GirihIcon size={17} />
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn ? 'Settings Backup & Reset' : 'پشتیبان‌گیری و بازنشانی تنظیمات'}
                  </h3>
                  <div className="fyby-gold-rule-start" />
                </div>

                <div className="flex flex-wrap items-center gap-2.5">
                  <button
                    id="fyby-export-settings-btn"
                    type="button"
                    onClick={handleExportSettings}
                    className="fyby-card-interactive inline-flex items-center gap-2 rounded-xl px-3.5 py-2 text-xs font-semibold text-ink-primary"
                  >
                    <DownloadIcon size={15} />
                    <span>{isEn ? 'Export Settings JSON' : 'خروجی JSON تنظیمات'}</span>
                  </button>

                  <input
                    ref={fileInputRef}
                    type="file"
                    accept=".json,application/json"
                    onChange={handleImportFileChange}
                    className="hidden"
                  />
                  <button
                    id="fyby-import-settings-file-btn"
                    type="button"
                    onClick={() => fileInputRef.current?.click()}
                    className="fyby-card-interactive inline-flex items-center gap-2 rounded-xl px-3.5 py-2 text-xs font-semibold text-ink-primary"
                  >
                    <FolderIcon size={15} />
                    <span>{isEn ? 'Import JSON File' : 'ورود فایل JSON'}</span>
                  </button>

                  <button
                    type="button"
                    onClick={() => setImportPanelOpen((prev) => !prev)}
                    className="fyby-ghost-btn rounded-xl border border-border-subtle px-3 py-2 text-xs font-medium text-ink-secondary"
                  >
                    {importPanelOpen
                      ? isEn
                        ? 'Hide JSON Paste'
                        : 'بستن کادر جای‌گذاری'
                      : isEn
                        ? 'Paste JSON'
                        : 'جای‌گذاری JSON'}
                  </button>

                  <div className="ms-auto">
                    <button
                      id="fyby-reset-settings-btn"
                      type="button"
                      onClick={handleRequestResetAll}
                      className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/65 bg-ruby-soft/60 px-3.5 py-2 text-xs font-semibold text-ink-primary hover:bg-ruby hover:text-ink-on-accent"
                    >
                      <TrashIcon size={14} />
                      <span>{isEn ? 'Reset All Settings' : 'بازنشانی همه تنظیمات'}</span>
                    </button>
                  </div>
                </div>

                {importPanelOpen && (
                  <div className="fyby-inset-well space-y-2.5 rounded-xl p-3">
                    <label
                      htmlFor="fyby-import-json-textarea"
                      className="block text-ui-11 font-medium text-ink-secondary"
                    >
                      {isEn
                        ? 'Paste exported FYBY settings JSON (existing API keys are preserved automatically):'
                        : 'متن JSON تنظیمات فای بای را جای‌گذاری کنید (کلیدهای API فعلی به‌طور خودکار حفظ می‌شوند):'}
                    </label>
                    <textarea
                      id="fyby-import-json-textarea"
                      dir="ltr"
                      rows={4}
                      value={importDraft}
                      onChange={(e) => setImportDraft(e.target.value)}
                      placeholder='{"settings": {"theme": "dark", "fontScale": "md"}}'
                      className="bidi-ltr-isolate w-full resize-y rounded-lg border border-border-subtle bg-surface p-2.5 font-mono text-ui-11 text-ink-primary outline-none"
                    />
                    <div className="flex justify-end gap-2">
                      <button
                        type="button"
                        onClick={() => {
                          setImportDraft('');
                          setImportPanelOpen(false);
                        }}
                        className="fyby-ghost-btn rounded-lg px-3 py-1.5 text-ui-11 text-ink-secondary"
                      >
                        {isEn ? 'Cancel' : 'انصراف'}
                      </button>
                      <button
                        type="button"
                        disabled={!importDraft.trim()}
                        onClick={handleImportPastedJson}
                        className="fyby-teal-btn rounded-lg px-3.5 py-1.5 text-ui-11 font-semibold"
                      >
                        {isEn ? 'Apply JSON Settings' : 'اعمال تنظیمات JSON'}
                      </button>
                    </div>
                  </div>
                )}
              </section>

              {/* Keyboard Shortcuts Reference Table */}
              <section
                id="fyby-shortcuts-reference"
                className="fyby-card space-y-3 rounded-2xl p-4"
              >
                <div className="flex items-center gap-2">
                  <GirihIcon size={17} />
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn ? 'Keyboard Shortcuts Reference' : 'راهنمای میانبرهای صفحه‌کلید'}
                  </h3>
                  <div className="fyby-gold-rule-start" />
                </div>

                <div className="overflow-hidden rounded-xl border border-border-subtle">
                  <table className="w-full border-collapse text-xs">
                    <thead>
                      <tr className="border-b border-border-subtle bg-surface-elevated/80 text-ui-11 text-gold">
                        <th className="px-3.5 py-2 text-start font-bold">
                          {isEn ? 'Action' : 'عملیات'}
                        </th>
                        <th className="hidden px-3.5 py-2 text-start font-bold sm:table-cell">
                          {isEn ? 'Description' : 'توضیح'}
                        </th>
                        <th className="px-3.5 py-2 text-end font-bold">
                          {isEn ? 'Shortcut' : 'میانبر'}
                        </th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-border-subtle/70">
                      {SHORTCUTS.map((sc) => (
                        <tr key={sc.id} className="hover:bg-surface-hover/35">
                          <td className="px-3.5 py-2.5 font-semibold text-ink-primary">
                            {isEn ? sc.labelEn : sc.labelFa}
                          </td>
                          <td className="hidden px-3.5 py-2.5 text-ui-11 text-ink-secondary sm:table-cell">
                            {isEn ? sc.descriptionEn : sc.descriptionFa}
                          </td>
                          <td className="px-3.5 py-2.5 text-end">
                            <span
                              dir="ltr"
                              className="bidi-ltr-isolate inline-flex items-center gap-1"
                            >
                              {getDisplayShortcutKeys(sc.keys, isMac).map((keyCap) => (
                                <kbd
                                  key={keyCap}
                                  className="rounded-md border border-gold-hairline/60 bg-inset-well px-1.5 py-0.5 font-mono text-ui-10-5 font-semibold text-gold-bright"
                                >
                                  {keyCap}
                                </kbd>
                              ))}
                            </span>
                          </td>
                        </tr>
                      ))}

                      {/* Composer Context-Aware Shortcuts */}
                      <tr className="hover:bg-surface-hover/35">
                        <td className="px-3.5 py-2.5 font-semibold text-ink-primary">
                          {isEn ? 'Send Message' : 'ارسال پیام'}
                        </td>
                        <td className="hidden px-3.5 py-2.5 text-ui-11 text-ink-secondary sm:table-cell">
                          {isEn
                            ? 'Configurable under Chat & Generation tab'
                            : 'قابل تغییر در تب گفت‌وگو و تولید'}
                        </td>
                        <td className="px-3.5 py-2.5 text-end">
                          <span
                            dir="ltr"
                            className="bidi-ltr-isolate inline-flex items-center gap-1"
                          >
                            {composerSendShortcutKeys.map((keyCap) => (
                              <kbd
                                key={keyCap}
                                className="rounded-md border border-gold-hairline/60 bg-inset-well px-1.5 py-0.5 font-mono text-ui-10-5 font-semibold text-gold-bright"
                              >
                                {keyCap}
                              </kbd>
                            ))}
                          </span>
                        </td>
                      </tr>

                      <tr className="hover:bg-surface-hover/35">
                        <td className="px-3.5 py-2.5 font-semibold text-ink-primary">
                          {isEn ? 'Insert Newline' : 'رفتن به خط جدید'}
                        </td>
                        <td className="hidden px-3.5 py-2.5 text-ui-11 text-ink-secondary sm:table-cell">
                          {isEn
                            ? 'Add a line break inside the composer without sending'
                            : 'ایجاد خط جدید در کادر پیام بدون ارسال'}
                        </td>
                        <td className="px-3.5 py-2.5 text-end">
                          <span
                            dir="ltr"
                            className="bidi-ltr-isolate inline-flex items-center gap-1"
                          >
                            {composerNewlineShortcutKeys.map((keyCap) => (
                              <kbd
                                key={keyCap}
                                className="rounded-md border border-gold-hairline/60 bg-inset-well px-1.5 py-0.5 font-mono text-ui-10-5 font-semibold text-gold-bright"
                              >
                                {keyCap}
                              </kbd>
                            ))}
                          </span>
                        </td>
                      </tr>

                      <tr className="hover:bg-surface-hover/35">
                        <td className="px-3.5 py-2.5 font-semibold text-ink-primary">
                          {isEn ? 'Prompt Templates Menu' : 'منوی قالب‌های آماده'}
                        </td>
                        <td className="hidden px-3.5 py-2.5 text-ui-11 text-ink-secondary sm:table-cell">
                          {isEn
                            ? 'Type / on an empty composer to search & insert Persian/English templates'
                            : 'تایپ / در کادر خالی پیام برای باز کردن قالب‌های آماده فارسی و انگلیسی'}
                        </td>
                        <td className="px-3.5 py-2.5 text-end">
                          <kbd
                            dir="ltr"
                            className="bidi-ltr-isolate rounded-md border border-gold-hairline/60 bg-inset-well px-1.5 py-0.5 font-mono text-ui-10-5 font-semibold text-gold-bright"
                          >
                            /
                          </kbd>
                        </td>
                      </tr>

                      <tr className="hover:bg-surface-hover/35">
                        <td className="px-3.5 py-2.5 font-semibold text-ink-primary">
                          {isEn ? 'Recall Last Prompt' : 'فراخوانی آخرین پیام شما'}
                        </td>
                        <td className="hidden px-3.5 py-2.5 text-ui-11 text-ink-secondary sm:table-cell">
                          {isEn
                            ? 'Press ArrowUp in an empty composer to edit and resend your last prompt'
                            : 'فشار دادن کلید بالا در کادر خالی پیام برای ویرایش و ارسال مجدد آخرین پیام'}
                        </td>
                        <td className="px-3.5 py-2.5 text-end">
                          <kbd
                            dir="ltr"
                            className="bidi-ltr-isolate rounded-md border border-gold-hairline/60 bg-inset-well px-1.5 py-0.5 font-mono text-ui-10-5 font-semibold text-gold-bright"
                          >
                            ↑
                          </kbd>
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
              </section>
            </>
          )}
        </div>
      )}
    </StudioDialog>
  );
}
