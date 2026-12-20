// @vitest-environment jsdom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  classifyHfError,
  detectDirectHfRepoId,
  HF_SEARCH_DEBOUNCE_MS,
  isOptionInstalled,
} from '@/components/models/HfCatalogueSection';
import { ModelManagerModal } from '@/components/models/ModelManagerModal';
import * as tauriMod from '@/lib/tauri';
import type {
  DownloadProgressEvent,
  HfModelSummary,
  HfRepoInspection,
  ModelProfile,
} from '@/lib/types';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';

function mockHardware(vramTotalMb: number) {
  return {
    os: 'windows',
    arch: 'x86_64',
    cpuName: 'Test CPU',
    cpuCoresPhysical: 8,
    cpuCoresLogical: 16,
    ramTotalMb: 32_768,
    ramAvailableMb: 24_000,
    gpus:
      vramTotalMb > 0
        ? [
            {
              name: 'NVIDIA RTX 4060',
              vendor: 'nvidia' as const,
              vramTotalMb,
              vramFreeMb: vramTotalMb - 512,
              driverVersion: '555.0',
              cudaCapable: true,
              computeCapability: '8.9',
              pciVendorId: 0x10de,
              source: 'nvml',
            },
          ]
        : [],
    primaryGpu:
      vramTotalMb > 0
        ? {
            name: 'NVIDIA RTX 4060',
            vendor: 'nvidia' as const,
            vramTotalMb,
            vramFreeMb: vramTotalMb - 512,
            driverVersion: '555.0',
            cudaCapable: true,
            computeCapability: '8.9',
            pciVendorId: 0x10de,
            source: 'nvml',
          }
        : null,
    recommendedBackend: vramTotalMb > 0 ? ('cuda' as const) : ('cpu' as const),
    nvidiaDetected: vramTotalMb > 0,
    cudaPackInstalled: true,
    cudaPackDir: '',
    defaultRecommendation: {
      recommendedQuant: 'Q4_K_M',
      nGpuLayers: 999,
      ctxSize: 4096,
      flashAttn: true,
      kvCacheType: 'q8_0',
      threads: 8,
      estimatedVramMb: 4096,
      fitStatus: 'full_gpu' as const,
      summaryFa: 'آماده اجرا',
    },
  };
}

function setInputValue(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set;
  setter?.call(input, value);
  input.dispatchEvent(new Event('input', { bubbles: true }));
}

describe('HuggingFace GGUF search, repo inspector, and quantization picker', () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
      true;
    container = document.createElement('div');
    document.body.appendChild(container);
    root = createRoot(container);

    // jsdom lacks HTMLDialogElement.prototype.showModal
    if (!HTMLDialogElement.prototype.showModal) {
      HTMLDialogElement.prototype.showModal = function () {
        this.setAttribute('open', '');
      };
    }
    if (!HTMLDialogElement.prototype.close) {
      HTMLDialogElement.prototype.close = function () {
        this.removeAttribute('open');
      };
    }

    vi.spyOn(tauriMod, 'isTauriRuntime').mockReturnValue(true);
    vi.spyOn(tauriMod.api, 'getSidecarStatus').mockResolvedValue({
      running: false,
      ready: false,
      pid: null,
      port: null,
      backend: null,
      activeBackendVerified: null,
      binaryFound: true,
      binaryPath: '/bin/llama-server',
      modelProfileId: null,
      modelName: null,
      nGpuLayers: null,
      ctxSize: null,
      kvCacheType: null,
      loraActive: false,
      mmprojActive: false,
      lastError: null,
      oomDetected: false,
      suggestedOomNgl: null,
      suggestedOomCtx: null,
      recentLogs: [],
    });
    vi.spyOn(tauriMod.api, 'listPartialDownloads').mockResolvedValue([]);

    useSettingsStore.setState({
      activeModal: 'models',
      locale: 'en',
      numerals: 'latin',
      hfToken: 'hf_test_token',
      hfMirror: 'https://hf-mirror.com',
      hardware: mockHardware(8192),
    });

    useModelStore.setState({
      catalog: [
        {
          id: 'qwen2.5-7b-instruct-q4_k_m',
          name: 'Qwen2.5-7B-Instruct',
          displayNameFa: 'کوئن ۲.۵ — ۷ میلیارد',
          family: 'Qwen2.5',
          quantization: 'Q4_K_M',
          paramsB: 7.6,
          sizeBytes: 4_683_075_232,
          minVramMb: 6144,
          recommendedRamMb: 16384,
          farsiRating: 5,
          descriptionFa: 'توضیح فارسی',
          descriptionEn: 'Balanced all-rounder with strong Persian fluency.',
          hfRepo: 'bartowski/Qwen2.5-7B-Instruct-GGUF',
          filename: 'Qwen2.5-7B-Instruct-Q4_K_M.gguf',
          downloadUrl: '',
          sha256: null,
          tags: ['پیشنهادی'],
        },
      ],
      profiles: [],
      downloads: {},
      partialDownloads: [],
    });
  });

  afterEach(async () => {
    await act(async () => {
      root.unmount();
    });
    container.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('detects direct owner/repo identifiers and HuggingFace/mirror URLs accurately', () => {
    expect(detectDirectHfRepoId('bartowski/Qwen2.5-7B-Instruct-GGUF')).toBe(
      'bartowski/Qwen2.5-7B-Instruct-GGUF',
    );
    expect(
      detectDirectHfRepoId('https://huggingface.co/unsloth/gemma-3-4b-it-GGUF/tree/main'),
    ).toBe('unsloth/gemma-3-4b-it-GGUF');
    expect(
      detectDirectHfRepoId(
        'https://hf-mirror.com/Qwen/Qwen2.5-7B-Instruct-GGUF',
        'https://hf-mirror.com',
      ),
    ).toBe('Qwen/Qwen2.5-7B-Instruct-GGUF');
    expect(detectDirectHfRepoId('qwen 2.5')).toBeNull();
    expect(detectDirectHfRepoId('https://example.com/owner/repo')).toBeNull();
    expect(detectDirectHfRepoId('../etc/passwd')).toBeNull();
  });

  it('classifies HTTP 401/403, 404, 429, and offline errors for localized UI', () => {
    expect(
      classifyHfError({
        code: 'DOWNLOAD_FAILED',
        message: 'Download failed: HTTP 403 forbidden',
        messageFa: '',
        recoverable: true,
      }),
    ).toBe('gated');
    expect(
      classifyHfError({
        code: 'DOWNLOAD_FAILED',
        message: 'Download failed: HTTP 404 not found',
        messageFa: '',
        recoverable: true,
      }),
    ).toBe('not_found');
    expect(
      classifyHfError({
        code: 'DOWNLOAD_FAILED',
        message: 'Download failed: HTTP 429 rate limit',
        messageFa: '',
        recoverable: true,
      }),
    ).toBe('rate_limited');
    expect(
      classifyHfError({
        code: 'DOWNLOAD_FAILED',
        message: 'Download failed: dns error: failed to lookup address',
        messageFa: '',
        recoverable: true,
      }),
    ).toBe('offline');
  });

  it('keeps curated Farsi picks as default offline-safe view and debounces HF search while discarding stale responses', async () => {
    vi.useFakeTimers();

    let resolveFirst!: (v: HfModelSummary[]) => void;
    let resolveSecond!: (v: HfModelSummary[]) => void;
    const firstPromise = new Promise<HfModelSummary[]>((r) => {
      resolveFirst = r;
    });
    const secondPromise = new Promise<HfModelSummary[]>((r) => {
      resolveSecond = r;
    });

    const searchSpy = vi
      .spyOn(tauriMod.api, 'searchHfModels')
      .mockReturnValueOnce(firstPromise)
      .mockReturnValueOnce(secondPromise);

    await act(async () => {
      root.render(<ModelManagerModal />);
    });

    // Switch to Catalogue tab
    const catalogTabBtn = container.querySelector<HTMLButtonElement>('#fyby-model-tabs-catalog');
    expect(catalogTabBtn).not.toBeNull();
    await act(async () => {
      catalogTabBtn!.click();
    });

    // Default curated view shows curated Farsi model without calling HF search
    expect(container.textContent).toContain('Qwen2.5-7B-Instruct');
    expect(searchSpy).not.toHaveBeenCalled();

    const searchInput = container.querySelector<HTMLInputElement>('#fyby-hf-search-input');
    expect(searchInput).not.toBeNull();

    // First query: "gemma"
    await act(async () => {
      setInputValue(searchInput!, 'gemma');
      vi.advanceTimersByTime(HF_SEARCH_DEBOUNCE_MS + 10);
    });
    expect(searchSpy).toHaveBeenCalledTimes(1);
    expect(searchSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({
        query: 'gemma',
        hfToken: 'hf_test_token',
        hfMirror: 'https://hf-mirror.com',
      }),
    );

    // Second query before first resolves: "qwen3"
    await act(async () => {
      setInputValue(searchInput!, 'qwen3');
      vi.advanceTimersByTime(HF_SEARCH_DEBOUNCE_MS + 10);
    });
    expect(searchSpy).toHaveBeenCalledTimes(2);

    // Resolve second (newer) query first
    await act(async () => {
      resolveSecond([
        {
          repoId: 'Qwen/Qwen3-8B-GGUF',
          author: 'Qwen',
          name: 'Qwen3-8B-GGUF',
          downloads: 50_000,
          likes: 300,
          lastModified: null,
          gated: false,
          private: false,
          tags: ['gguf'],
          pipelineTag: 'text-generation',
        },
      ]);
      await Promise.resolve();
    });
    expect(container.textContent).toContain('Qwen/Qwen3-8B-GGUF');

    // Now resolve first (stale) query — it must NOT overwrite newer results
    await act(async () => {
      resolveFirst([
        {
          repoId: 'google/stale-gemma-GGUF',
          author: 'google',
          name: 'stale-gemma-GGUF',
          downloads: 100,
          likes: 5,
          lastModified: null,
          gated: false,
          private: false,
          tags: ['gguf'],
          pipelineTag: 'text-generation',
        },
      ]);
      await Promise.resolve();
    });
    expect(container.textContent).toContain('Qwen/Qwen3-8B-GGUF');
    expect(container.textContent).not.toContain('google/stale-gemma-GGUF');
  });

  it('pasting a HuggingFace URL directly inspects the repo and renders quantizations, GPU fit badges, split shards, and partial download badges', async () => {
    const inspection: HfRepoInspection = {
      repoId: 'bartowski/Qwen2.5-14B-Instruct-GGUF',
      files: [
        {
          id: 'Qwen2.5-14B-Q3_K_M.gguf',
          filename: 'Qwen2.5-14B-Q3_K_M.gguf',
          rfilename: 'Qwen2.5-14B-Q3_K_M.gguf',
          displayName: 'Qwen2.5-14B-Q3_K_M.gguf',
          quantization: 'Q3_K_M',
          sizeBytes: 5_000_000_000,
          minVramMb: 6_500, // fits 8192 MB GPU -> 'full'
          isMmproj: false,
          shardCount: 1,
          shards: [
            {
              rfilename: 'Qwen2.5-14B-Q3_K_M.gguf',
              filename: 'Qwen2.5-14B-Q3_K_M.gguf',
              sizeBytes: 5_000_000_000,
              sha256: null,
            },
          ],
          sha256: null,
        },
        {
          id: 'Q6_K/Qwen2.5-14B-Q6_K-00001-of-00002.gguf',
          filename: 'Qwen2.5-14B-Q6_K-00001-of-00002.gguf',
          rfilename: 'Q6_K/Qwen2.5-14B-Q6_K-00001-of-00002.gguf',
          displayName: 'Qwen2.5-14B-Q6_K.gguf',
          quantization: 'Q6_K',
          sizeBytes: 12_000_000_000,
          minVramMb: 15_000, // exceeds 8192 MB GPU -> 'partial'
          isMmproj: false,
          shardCount: 2,
          shards: [
            {
              rfilename: 'Q6_K/Qwen2.5-14B-Q6_K-00001-of-00002.gguf',
              filename: 'Qwen2.5-14B-Q6_K-00001-of-00002.gguf',
              sizeBytes: 6_000_000_000,
              sha256: null,
            },
            {
              rfilename: 'Q6_K/Qwen2.5-14B-Q6_K-00002-of-00002.gguf',
              filename: 'Qwen2.5-14B-Q6_K-00002-of-00002.gguf',
              sizeBytes: 6_000_000_000,
              sha256: null,
            },
          ],
          sha256: null,
        },
      ],
    };

    const mockPartials = [
      {
        filename: 'Qwen2.5-14B-Q3_K_M.gguf.part',
        path: '/models/Qwen2.5-14B-Q3_K_M.gguf.part',
        bytes: 1_500_000_000,
        kind: 'model' as const,
      },
    ];
    vi.spyOn(tauriMod.api, 'listPartialDownloads').mockResolvedValue(mockPartials);
    useModelStore.setState({ partialDownloads: mockPartials });

    const inspectSpy = vi.spyOn(tauriMod.api, 'inspectHfRepo').mockResolvedValue(inspection);

    await act(async () => {
      root.render(<ModelManagerModal />);
    });

    await act(async () => {
      container.querySelector<HTMLButtonElement>('#fyby-model-tabs-catalog')!.click();
    });

    const searchInput = container.querySelector<HTMLInputElement>('#fyby-hf-search-input')!;
    await act(async () => {
      setInputValue(
        searchInput,
        'https://huggingface.co/bartowski/Qwen2.5-14B-Instruct-GGUF/tree/main',
      );
    });

    expect(inspectSpy).toHaveBeenCalledWith(
      'bartowski/Qwen2.5-14B-Instruct-GGUF',
      expect.objectContaining({
        hfToken: 'hf_test_token',
        hfMirror: 'https://hf-mirror.com',
      }),
    );

    expect(
      container.querySelector('[data-hf-direct-repo="bartowski/Qwen2.5-14B-Instruct-GGUF"]'),
    ).not.toBeNull();
    expect(container.querySelector('[data-gpu-fit="full"]')).not.toBeNull();
    expect(container.querySelector('[data-gpu-fit="partial"]')).not.toBeNull();
    expect(container.querySelector('[data-partial-badge="true"]')).not.toBeNull();
    expect(container.textContent).toContain('2 shards');
    expect(container.textContent).toContain('Resume');
  });

  it('shows actionable HTTP 401/403 gated error pointing to HF Token settings', async () => {
    vi.spyOn(tauriMod.api, 'inspectHfRepo').mockRejectedValue({
      code: 'DOWNLOAD_FAILED',
      message: 'Download failed: HTTP 403 forbidden',
      messageFa: 'دسترسی محدود است (HTTP 401/403)',
      recoverable: true,
    });

    const openSettingsSpy = vi.spyOn(useSettingsStore.getState(), 'openSettingsTab');

    await act(async () => {
      root.render(<ModelManagerModal />);
    });
    await act(async () => {
      container.querySelector<HTMLButtonElement>('#fyby-model-tabs-catalog')!.click();
    });
    const searchInput = container.querySelector<HTMLInputElement>('#fyby-hf-search-input')!;
    await act(async () => {
      setInputValue(searchInput, 'meta-llama/Llama-3.1-8B-GGUF');
    });

    const errBanner = container.querySelector('[data-hf-error-kind="gated"]');
    expect(errBanner).not.toBeNull();
    expect(errBanner!.textContent).toContain('HF Token');

    const tokenBtn = Array.from(errBanner!.querySelectorAll('button')).find((b) =>
      b.textContent?.includes('Configure HF Token'),
    );
    expect(tokenBtn).not.toBeNull();
    await act(async () => {
      tokenBtn!.click();
    });
    expect(openSettingsSpy).toHaveBeenCalledWith('hardware');
  });

  it('streams downloadHfModel progress in modelStore and registers the created profile', async () => {
    const createdProfile: ModelProfile = {
      id: 'prof-hf-1',
      name: 'Qwen3-8B (Q4_K_M)',
      displayNameFa: 'Qwen3-8B (Q4_K_M)',
      filePath: '/models/Qwen3-8B-Q4_K_M.gguf',
      catalogId: null,
      sizeBytes: 4_800_000_000,
      quantization: 'Q4_K_M',
      architecture: 'qwen3',
      paramsB: 8.0,
      systemPrompt: '',
      chatTemplate: null,
      temperature: 0.7,
      topP: 0.9,
      repeatPenalty: 1.1,
      ctxSize: 4096,
      nGpuLayers: 999,
      flashAttn: true,
      kvCacheType: 'q8_0',
      mmprojPath: null,
      loraPath: null,
      loraScale: 1,
      isCustom: false,
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
    };

    const progressEvents: DownloadProgressEvent[] = [];
    vi.spyOn(tauriMod.api, 'downloadHfModel').mockImplementation(async (req, onProgress) => {
      const ev: DownloadProgressEvent = {
        downloadId: req.downloadId,
        filename: 'Qwen3-8B-Q4_K_M.gguf',
        stage: 'downloading',
        downloadedBytes: 2_400_000_000,
        totalBytes: 4_800_000_000,
        percent: 50,
        speedBytesPerSec: 12_000_000,
        etaSeconds: 200,
      };
      onProgress(ev);
      progressEvents.push(ev);
      return createdProfile;
    });

    const profile = await useModelStore.getState().downloadHfModel({
      downloadId: 'hf:Qwen/Qwen3-8B-GGUF:Qwen3-8B-Q4_K_M.gguf',
      repoId: 'Qwen/Qwen3-8B-GGUF',
      rfilename: 'Qwen3-8B-Q4_K_M.gguf',
      sizeBytes: 4_800_000_000,
    });

    expect(profile?.id).toBe('prof-hf-1');
    expect(progressEvents).toHaveLength(1);
    expect(useModelStore.getState().profiles.some((p) => p.id === 'prof-hf-1')).toBe(true);
    expect(
      useModelStore.getState().downloads['hf:Qwen/Qwen3-8B-GGUF:Qwen3-8B-Q4_K_M.gguf'],
    ).toBeUndefined();
  });

  it('deduplicates inspectHfRepo when pasting a URL from Curated tab, resets selectedMmproj across repos, and disables standalone mmproj downloads', async () => {
    let resolveRepoA!: (v: HfRepoInspection) => void;
    const repoAPromise = new Promise<HfRepoInspection>((res) => {
      resolveRepoA = res;
    });
    const repoBInspection: HfRepoInspection = {
      repoId: 'orgB/VisionModelB-GGUF',
      files: [
        {
          id: 'model-00001-of-00002.gguf',
          filename: 'model-00001-of-00002.gguf',
          rfilename: 'model-00001-of-00002.gguf',
          displayName: 'model.gguf',
          quantization: 'Q4_K_M',
          sizeBytes: 4_000_000_000,
          minVramMb: 5_000,
          isMmproj: false,
          shardCount: 2,
          shards: [],
          sha256: null,
        },
        {
          id: 'mmproj-F16.gguf',
          filename: 'mmproj-F16.gguf',
          rfilename: 'mmproj-F16.gguf',
          displayName: 'mmproj-F16.gguf',
          quantization: 'F16',
          sizeBytes: 600_000_000,
          minVramMb: 1_200,
          isMmproj: true,
          shardCount: 1,
          shards: [],
          sha256: null,
        },
      ],
    };

    const inspectSpy = vi
      .spyOn(tauriMod.api, 'inspectHfRepo')
      .mockReturnValueOnce(repoAPromise)
      .mockResolvedValueOnce(repoBInspection);

    // Repo A already installed under repo-scoped /hf/orga--visionmodela-gguf/
    const repoAProfile: ModelProfile = {
      id: 'prof-a',
      name: 'VisionModelA',
      displayNameFa: 'VisionModelA',
      filePath: '/models/hf/orgA--VisionModelA-GGUF/model-00001-of-00002.gguf',
      catalogId: null,
      sizeBytes: 4_000_000_000,
      quantization: 'Q4_K_M',
      architecture: 'qwen2vl',
      paramsB: 7,
      systemPrompt: '',
      chatTemplate: null,
      temperature: 0.7,
      topP: 0.9,
      repeatPenalty: 1.1,
      ctxSize: 4096,
      nGpuLayers: 999,
      flashAttn: true,
      kvCacheType: 'q8_0',
      mmprojPath: '/models/hf/orgA--VisionModelA-GGUF/mmproj-F16.gguf',
      loraPath: null,
      loraScale: 1,
      isCustom: false,
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
    };
    useModelStore.setState({ profiles: [repoAProfile] });

    // Repo-scoped isOptionInstalled must NOT falsely mark orgB's generic filenames installed
    expect(
      isOptionInstalled('orgA/VisionModelA-GGUF', repoBInspection.files[0], [repoAProfile]),
    ).toBe(true);
    expect(
      isOptionInstalled('orgB/VisionModelB-GGUF', repoBInspection.files[0], [repoAProfile]),
    ).toBe(false);
    expect(
      isOptionInstalled('orgA/VisionModelA-GGUF', repoBInspection.files[1], [repoAProfile]),
    ).toBe(true);
    expect(
      isOptionInstalled('orgB/VisionModelB-GGUF', repoBInspection.files[1], [repoAProfile]),
    ).toBe(false);

    await act(async () => {
      root.render(<ModelManagerModal />);
    });
    await act(async () => {
      container.querySelector<HTMLButtonElement>('#fyby-model-tabs-catalog')!.click();
    });

    // Paste URL while on Curated tab -> sourceFilter switches to huggingface,
    // yet inspectHfRepo MUST be called ONLY ONCE (no double concurrent request!)
    const searchInput = container.querySelector<HTMLInputElement>('#fyby-hf-search-input')!;
    await act(async () => {
      setInputValue(searchInput, 'https://huggingface.co/orgA/VisionModelA-GGUF');
    });
    expect(inspectSpy).toHaveBeenCalledTimes(1);

    await act(async () => {
      resolveRepoA({
        repoId: 'orgA/VisionModelA-GGUF',
        files: [
          {
            id: 'model-a-Q4_K_M.gguf',
            filename: 'model-a-Q4_K_M.gguf',
            rfilename: 'model-a-Q4_K_M.gguf',
            displayName: 'model-a-Q4_K_M.gguf',
            quantization: 'Q4_K_M',
            sizeBytes: 3_000_000_000,
            minVramMb: 4_000,
            isMmproj: false,
            shardCount: 1,
            shards: [],
            sha256: null,
          },
          {
            id: 'mmproj-a-F16.gguf',
            filename: 'mmproj-a-F16.gguf',
            rfilename: 'mmproj-a-F16.gguf',
            displayName: 'mmproj-a-F16.gguf',
            quantization: 'F16',
            sizeBytes: 500_000_000,
            minVramMb: 1_000,
            isMmproj: true,
            shardCount: 1,
            shards: [],
            sha256: null,
          },
        ],
      });
      await Promise.resolve();
    });
    expect(inspectSpy).toHaveBeenCalledTimes(1);

    // Standalone mmproj row must NOT render a Download button
    const mmprojRow = container.querySelector('[data-hf-mmproj-row="mmproj-a-F16.gguf"]');
    expect(mmprojRow).not.toBeNull();
    expect(mmprojRow!.querySelector('button')).toBeNull();

    // Select mmproj-a-F16.gguf in repo A's bundle dropdown
    const selectA = container.querySelector<HTMLSelectElement>(
      '#fyby-mmproj-select-orgA\\/VisionModelA-GGUF',
    );
    expect(selectA).not.toBeNull();
    await act(async () => {
      selectA!.value = 'mmproj-a-F16.gguf';
      selectA!.dispatchEvent(new Event('change', { bubbles: true }));
    });
    expect(selectA!.value).toBe('mmproj-a-F16.gguf');

    // Paste repo B -> QuantizationPicker keyed by directRepoId must reset selectedMmprojRfile to ''
    await act(async () => {
      setInputValue(searchInput, 'orgB/VisionModelB-GGUF');
    });
    expect(inspectSpy).toHaveBeenCalledTimes(2);
    const selectB = container.querySelector<HTMLSelectElement>(
      '#fyby-mmproj-select-orgB\\/VisionModelB-GGUF',
    );
    expect(selectB).not.toBeNull();
    expect(selectB!.value).toBe('');
  });
});
