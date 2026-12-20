import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { App } from '@/App';
import { AppShell } from '@/components/layout/AppShell';
import * as tauriMod from '@/lib/tauri';
import type {
  Conversation,
  CudaPackStatus,
  HardwareProfile,
  Message,
  RemoteProviderProfile,
  StorageStats,
  TtsRuntimeStatus,
} from '@/lib/types';
import { useAssistantStore } from '@/stores/assistantStore';
import { useChatStore } from '@/stores/chatStore';
import { useKnowledgeStore } from '@/stores/knowledgeStore';
import { useMcpStore } from '@/stores/mcpStore';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useStreamStore } from '@/stores/streamStore';
import { useTtsStore } from '@/stores/ttsStore';

function createDeferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeConv(id: string, updatedAt: string): Conversation {
  return {
    id,
    title: `گفت‌وگو ${id}`,
    modelProfileId: null,
    systemPromptOverride: null,
    activeLeafId: null,
    pinned: false,
    archived: false,
    createdAt: updatedAt,
    updatedAt,
    messageCount: 1,
    starredCount: 0,
  };
}

function makeAssistantMsg(convId: string, id: string, content: string): Message {
  const now = new Date().toISOString();
  return {
    id,
    conversationId: convId,
    parentId: null,
    role: 'assistant',
    content,
    modelId: null,
    starred: false,
    edited: false,
    tokenCount: 4,
    tokensPerSec: 12,
    createdAt: now,
    updatedAt: now,
    siblingIds: [],
    siblingIndex: 0,
  };
}

const MOCK_HW: HardwareProfile = {
  os: 'windows',
  arch: 'x86_64',
  cpuName: 'Test CPU',
  cpuCoresPhysical: 8,
  cpuCoresLogical: 16,
  ramTotalMb: 32768,
  ramAvailableMb: 20480,
  gpus: [],
  primaryGpu: null,
  recommendedBackend: 'vulkan',
  nvidiaDetected: false,
  cudaPackInstalled: false,
  cudaPackDir: 'C:\\FYBY\\backends\\cuda',
  defaultRecommendation: {
    recommendedQuant: 'Q4_K_M',
    nGpuLayers: 999,
    ctxSize: 4096,
    flashAttn: true,
    kvCacheType: 'q8_0',
    threads: 7,
    estimatedVramMb: 4800,
    fitStatus: 'full_gpu',
    summaryFa: 'آماده',
  },
};

const MOCK_CUDA: CudaPackStatus = {
  installed: false,
  installDir: 'C:\\FYBY\\backends\\cuda',
  manifest: null,
  availablePack: {
    id: 'cuda-12.4',
    label: 'CUDA 12.4',
    cudaVersion: '12.4',
    llamaCppRelease: 'b12867',
    downloadUrl: '',
    sha256: null,
    approxSizeMb: 230,
  },
  dllFiles: [],
};

const MOCK_STORAGE: StorageStats = {
  dataDir: 'C:\\FYBY',
  dbBytes: 1024,
  modelsBytes: 4096,
  lorasBytes: 0,
  ttsBytes: 512,
  imageModelsBytes: 0,
  imagesBytes: 0,
  exportsBytes: 0,
  totalBytes: 5632,
  freeDiskBytes: 50_000_000_000,
  partialDownloadBytes: 0,
  conversationCount: 1,
  messageCount: 1,
  starredCount: 0,
};

const MOCK_TTS_STATUS: TtsRuntimeStatus = {
  binaryFound: true,
  binaryPath: '/custom/piper',
  engineName: 'piper-onnx',
  ttsDir: 'C:\\FYBY\\tts',
  voices: [],
};

const MOCK_REMOTE_PROFILE: RemoteProviderProfile = {
  id: 'remote-openai',
  presetId: 'openai',
  label: 'OpenAI',
  baseUrl: 'https://api.openai.com',
  apiKey: 'sk-startup-secret',
  defaultModel: 'gpt-4o',
  format: 'open_ai_compatible',
};

async function flushMicrotasks(ticks = 6) {
  for (let i = 0; i < ticks; i += 1) {
    await Promise.resolve();
  }
}

describe('Startup hydration split and non-blocking diagnostics', () => {
  let container: HTMLDivElement;
  let root: Root | null = null;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
      true;
    localStorage.clear();
    container = document.createElement('div');
    document.body.appendChild(container);
    useSettingsStore.setState({
      hardware: null,
      cudaStatus: null,
      storageStats: null,
      appDataDir: '',
      settingsHydrated: false,
      remoteProviders: [],
      activeRemoteProviderId: null,
      autoLoadLastModel: false,
      lastLoadedModelProfileId: null,
      piperBinaryOverride: '',
      theme: 'dark',
    });
    useChatStore.setState({
      conversations: [],
      activeConversationId: null,
      messagesByConv: {},
    });
    useModelStore.setState({
      profiles: [],
      sidecar: null,
      hydrated: false,
      loadingModelId: null,
      downloads: {},
      partialDownloads: [],
    });
    useTtsStore.setState({
      status: null,
      selectedVoiceId: 'fa_IR-mana-medium',
      speed: 1.0,
      autoSpeak: false,
    });
    useStreamStore.setState({ streams: {} });
  });

  afterEach(async () => {
    if (root) {
      await act(async () => {
        root?.unmount();
      });
      root = null;
    }
    container.remove();
    const win = window as unknown as Record<string, unknown>;
    delete win.__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it('starts model, TTS, remote providers, and chat hydration before background hardware/CUDA/storage probes resolve', async () => {
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    const hwDeferred = createDeferred<HardwareProfile>();
    const cudaDeferred = createDeferred<CudaPackStatus>();
    const storageDeferred = createDeferred<StorageStats>();

    const getAllSettingsSpy = vi.spyOn(tauriMod.api, 'getAllSettings').mockResolvedValue({
      theme: 'dark',
      activeRemoteProviderId: 'remote-openai',
      ttsVoiceId: 'fa_IR-custom-voice',
      ttsSpeed: 1.2,
      ttsAutoSpeak: true,
      piperBinaryOverride: '/custom/piper',
    });
    const listRemoteProvidersSpy = vi
      .spyOn(tauriMod.api, 'listRemoteProviders')
      .mockResolvedValue([MOCK_REMOTE_PROFILE]);
    vi.spyOn(tauriMod.api, 'getAppDataDir').mockResolvedValue('C:\\FYBY');
    const probeHwSpy = vi
      .spyOn(tauriMod.api, 'probeSystemHardware')
      .mockReturnValue(hwDeferred.promise);
    const cudaSpy = vi
      .spyOn(tauriMod.api, 'getCudaPackStatus')
      .mockReturnValue(cudaDeferred.promise);
    const storageSpy = vi
      .spyOn(tauriMod.api, 'getStorageStats')
      .mockReturnValue(storageDeferred.promise);

    vi.spyOn(tauriMod.api, 'getModelCatalog').mockResolvedValue([]);
    vi.spyOn(tauriMod.api, 'listModelProfiles').mockResolvedValue([]);
    vi.spyOn(tauriMod.api, 'getSidecarStatus').mockResolvedValue({
      running: false,
      ready: false,
      pid: null,
      port: null,
      backend: 'vulkan',
      activeBackendVerified: null,
      binaryFound: false,
      binaryPath: null,
      modelProfileId: null,
      modelName: null,
      nGpuLayers: 0,
      ctxSize: 4096,
      kvCacheType: 'q8_0',
      loraActive: false,
      mmprojActive: false,
      lastError: null,
      oomDetected: false,
      suggestedOomNgl: null,
      suggestedOomCtx: null,
      recentLogs: [],
    });
    vi.spyOn(tauriMod.api, 'listPartialDownloads').mockResolvedValue([]);
    const ttsStatusSpy = vi.spyOn(tauriMod.api, 'getTtsStatus').mockResolvedValue(MOCK_TTS_STATUS);
    vi.spyOn(tauriMod.api, 'listConversations').mockResolvedValue([
      makeConv('conv-1', '2026-04-01T10:00:00Z'),
    ]);
    vi.spyOn(tauriMod.api, 'activeGenerationIds').mockResolvedValue([]);
    vi.spyOn(tauriMod.api, 'getConversationMessages').mockResolvedValue([
      makeAssistantMsg('conv-1', 'msg-1', 'سلام از چت سریع'),
    ]);
    vi.spyOn(useKnowledgeStore.getState(), 'hydrate').mockResolvedValue();
    vi.spyOn(useMcpStore.getState(), 'hydrate').mockResolvedValue();
    vi.spyOn(useAssistantStore.getState(), 'hydrate').mockResolvedValue();

    await act(async () => {
      root = createRoot(container);
      root.render(<App />);
      await flushMicrotasks(12);
    });

    // Critical settings, remote providers, modelStore, TTS, and chat are ALREADY hydrated while diagnostics are pending
    expect(useSettingsStore.getState().settingsHydrated).toBe(true);
    expect('rawSettings' in useSettingsStore.getState()).toBe(false);
    expect(useSettingsStore.getState().appDataDir).toBe('C:\\FYBY');
    expect(useSettingsStore.getState().hardware).toBeNull();
    expect(useSettingsStore.getState().cudaStatus).toBeNull();
    expect(useSettingsStore.getState().storageStats).toBeNull();

    // Remote providers stay in critical hydrate() (ready before first-message send)
    expect(listRemoteProvidersSpy).toHaveBeenCalledTimes(1);
    expect(useSettingsStore.getState().remoteProviders).toHaveLength(1);
    expect(useSettingsStore.getState().activeRemoteProviderId).toBe('remote-openai');
    expect(useSettingsStore.getState().remoteProvider.apiKey).toBe('sk-startup-secret');

    expect(useModelStore.getState().hydrated).toBe(true);
    expect(useChatStore.getState().conversations).toHaveLength(1);
    expect(useChatStore.getState().activeConversationId).toBe('conv-1');
    expect(useChatStore.getState().messagesByConv['conv-1']).toHaveLength(1);

    // ttsStore received resolved settings from App without a second getAllSettings IPC call
    expect(getAllSettingsSpy).toHaveBeenCalledTimes(1);
    expect(ttsStatusSpy).toHaveBeenCalledWith('/custom/piper');
    expect(useTtsStore.getState().selectedVoiceId).toBe('fa_IR-custom-voice');
    expect(useTtsStore.getState().speed).toBe(1.2);
    expect(useTtsStore.getState().autoSpeak).toBe(true);

    // Diagnostics were kicked off in the background
    expect(probeHwSpy).toHaveBeenCalledTimes(1);
    expect(cudaSpy).toHaveBeenCalledTimes(1);
    expect(storageSpy).toHaveBeenCalledTimes(1);

    // Resolving diagnostics fills hardware, cudaStatus, and storageStats asynchronously
    await act(async () => {
      hwDeferred.resolve(MOCK_HW);
      cudaDeferred.resolve(MOCK_CUDA);
      storageDeferred.resolve(MOCK_STORAGE);
      await flushMicrotasks(6);
    });

    expect(useSettingsStore.getState().hardware).toEqual(MOCK_HW);
    expect(useSettingsStore.getState().cudaStatus).toEqual(MOCK_CUDA);
    expect(useSettingsStore.getState().storageStats).toEqual(MOCK_STORAGE);
  });

  it('reconciles uncached and empty-cached activeGenIds in parallel without re-fetching non-empty selected conversation', async () => {
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    const c2Deferred = createDeferred<Message[]>();
    const c3Deferred = createDeferred<Message[]>();

    // Pre-populate c3 with an empty cached array: must still be fetched rather than treated as complete
    useChatStore.setState({ messagesByConv: { c3: [] } });

    vi.spyOn(tauriMod.api, 'listConversations').mockResolvedValue([
      makeConv('c1', '2026-04-01T12:00:00Z'),
      makeConv('c2', '2026-04-01T11:00:00Z'),
      makeConv('c3', '2026-04-01T10:00:00Z'),
    ]);
    vi.spyOn(tauriMod.api, 'activeGenerationIds').mockResolvedValue(['c1', 'c2', 'c3']);

    const fetchMsgSpy = vi
      .spyOn(tauriMod.api, 'getConversationMessages')
      .mockImplementation((cid) => {
        if (cid === 'c1') {
          return Promise.resolve([makeAssistantMsg('c1', 'm1', 'پاسخ اول')]);
        }
        if (cid === 'c2') return c2Deferred.promise;
        if (cid === 'c3') return c3Deferred.promise;
        return Promise.resolve([]);
      });

    const hydratePromise = useChatStore.getState().hydrate();
    await flushMicrotasks(8);

    // c1 was fetched once by selectConversation and NOT fetched a second time;
    // c2 (uncached) and c3 (empty [] cache) were BOTH dispatched concurrently
    expect(fetchMsgSpy.mock.calls.map((c) => c[0])).toEqual(['c1', 'c2', 'c3']);

    c2Deferred.resolve([makeAssistantMsg('c2', 'm2', 'پاسخ دوم')]);
    c3Deferred.resolve([makeAssistantMsg('c3', 'm3', 'پاسخ سوم')]);
    await hydratePromise;

    const streams = useStreamStore.getState().streams;
    expect(streams.c1?.text).toBe('پاسخ اول');
    expect(streams.c2?.text).toBe('پاسخ دوم');
    expect(streams.c3?.text).toBe('پاسخ سوم');
  });

  it('gates AppShell autoLoadSavedModel on BOTH settingsHydrated and modelStore.hydrated (never racing modelStore.hydrate)', async () => {
    vi.spyOn(useKnowledgeStore.getState(), 'hydrate').mockResolvedValue();
    vi.spyOn(useMcpStore.getState(), 'hydrate').mockResolvedValue();
    vi.spyOn(useAssistantStore.getState(), 'hydrate').mockResolvedValue();
    const autoLoadSpy = vi
      .spyOn(useModelStore.getState(), 'autoLoadSavedModel')
      .mockResolvedValue(true);

    useSettingsStore.setState({
      settingsHydrated: false,
      hardware: null,
      autoLoadLastModel: true,
      lastLoadedModelProfileId: 'prof-1',
    });
    useModelStore.setState({ hydrated: false });

    await act(async () => {
      root = createRoot(container);
      root.render(<AppShell />);
      await flushMicrotasks(4);
    });

    expect(autoLoadSpy).not.toHaveBeenCalled();

    // Flipping ONLY settingsHydrated must NOT trigger autoLoadSavedModel while modelStore is unhydrated
    await act(async () => {
      useSettingsStore.setState({ settingsHydrated: true });
      await flushMicrotasks(4);
    });
    expect(autoLoadSpy).not.toHaveBeenCalled();

    // Once modelStore.hydrated flips true (even while hardware is STILL null), autoLoadSavedModel fires once
    await act(async () => {
      useModelStore.setState({ hydrated: true });
      await flushMicrotasks(4);
    });
    expect(autoLoadSpy).toHaveBeenCalledTimes(1);
  });

  it('supports ttsStore.hydrate() with passed settings (0 extra IPC) AND standalone fallback via api.getAllSettings()', async () => {
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};

    const getAllSettingsSpy = vi.spyOn(tauriMod.api, 'getAllSettings').mockResolvedValue({
      ttsVoiceId: 'fa_IR-fallback-voice',
      ttsSpeed: 1.35,
      ttsAutoSpeak: true,
    });
    const ttsStatusSpy = vi.spyOn(tauriMod.api, 'getTtsStatus').mockResolvedValue(MOCK_TTS_STATUS);

    // 1. Passing saved settings skips api.getAllSettings() completely
    await useTtsStore.getState().hydrate({
      ttsVoiceId: 'fa_IR-passed-voice',
      ttsSpeed: 1.15,
      ttsAutoSpeak: false,
    });
    expect(getAllSettingsSpy).not.toHaveBeenCalled();
    expect(ttsStatusSpy).toHaveBeenCalledTimes(1);
    expect(useTtsStore.getState().selectedVoiceId).toBe('fa_IR-passed-voice');
    expect(useTtsStore.getState().speed).toBe(1.15);
    expect(useTtsStore.getState().autoSpeak).toBe(false);

    // 2. Standalone call (or after settingsStore.hydrate() fallback returned null) fetches api.getAllSettings()
    await useTtsStore.getState().hydrate();
    expect(getAllSettingsSpy).toHaveBeenCalledTimes(1);
    expect(useTtsStore.getState().selectedVoiceId).toBe('fa_IR-fallback-voice');
    expect(useTtsStore.getState().speed).toBe(1.35);
    expect(useTtsStore.getState().autoSpeak).toBe(true);
  });

  it('preserves browser preview fallbacks and themeRevision race guard during hydrate', async () => {
    // Browser preview (no __TAURI_INTERNALS__)
    const previewSaved = await useSettingsStore.getState().hydrate();
    expect(previewSaved).toBeNull();
    expect(useSettingsStore.getState().settingsHydrated).toBe(true);
    expect(useSettingsStore.getState().hardware?.cpuName).toBe('Desktop Preview CPU');
    expect(useSettingsStore.getState().storageStats?.dbBytes).toBe(262_144);

    // Tauri runtime race guard: user changes theme while getAllSettings is in flight
    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};
    const settingsDeferred = createDeferred<Record<string, unknown>>();
    vi.spyOn(tauriMod.api, 'getAllSettings').mockReturnValue(settingsDeferred.promise);
    vi.spyOn(tauriMod.api, 'listRemoteProviders').mockResolvedValue([]);
    vi.spyOn(tauriMod.api, 'getAppDataDir').mockResolvedValue('C:\\FYBY');
    vi.spyOn(tauriMod.api, 'setSetting').mockResolvedValue(undefined);

    const hydratePromise = useSettingsStore.getState().hydrate();
    useSettingsStore.getState().setTheme('plain');
    settingsDeferred.resolve({ theme: 'dark' });
    const returnedSaved = await hydratePromise;

    expect(returnedSaved).toEqual({ theme: 'dark' });
    expect(useSettingsStore.getState().theme).toBe('plain');
    expect(useSettingsStore.getState().settingsHydrated).toBe(true);
  });
});
