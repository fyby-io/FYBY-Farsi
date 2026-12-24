// @vitest-environment jsdom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { DownloadProgressBar } from '@/components/models/DownloadProgressBar';
import * as tauriMod from '@/lib/tauri';
import type { DownloadProgressEvent, ModelProfile } from '@/lib/types';
import { useModelStore } from '@/stores/modelStore';
import { useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function makeProfile(overrides?: Partial<ModelProfile>): ModelProfile {
  const now = new Date().toISOString();
  return {
    id: 'prof-test-1',
    name: 'Qwen2.5-7B-Instruct',
    displayNameFa: 'کوئن ۲.۵ — ۷ میلیارد',
    filePath: '/models/Qwen2.5-7B-Instruct-Q4_K_M.gguf',
    catalogId: 'qwen2.5-7b-instruct-q4_k_m',
    sizeBytes: 4_683_075_232,
    quantization: 'Q4_K_M',
    architecture: 'qwen2',
    paramsB: 7.6,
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
    createdAt: now,
    updatedAt: now,
    ...overrides,
  };
}

describe('modelStore download lifecycle consolidation', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.spyOn(tauriMod, 'isTauriRuntime').mockReturnValue(true);
    vi.spyOn(tauriMod.api, 'listPartialDownloads').mockResolvedValue([]);
    useSettingsStore.setState({
      locale: 'en',
      numerals: 'latin',
      hfToken: '  hf_secret_token  ',
      hfMirror: '  https://hf-mirror.example  ',
      notifyOnDownloadComplete: true,
    });
    useModelStore.setState({
      profiles: [],
      downloads: {},
      partialDownloads: [],
    });
    useNotificationStore.setState({
      toasts: [],
      history: [],
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('downloadCatalogModel streams progress, forwards HF options, registers profile, and returns void', async () => {
    const profile = makeProfile({ id: 'prof-cat-1' });
    let capturedInitial: DownloadProgressEvent | undefined;
    let capturedOptions: { hfToken?: string | null; hfMirror?: string | null } | undefined;

    vi.spyOn(tauriMod.api, 'downloadCatalogModel').mockImplementation(
      async (catalogId, onProgress, options) => {
        capturedInitial = useModelStore.getState().downloads[catalogId];
        capturedOptions = options;
        onProgress({
          downloadId: catalogId,
          filename: 'Qwen2.5-7B-Instruct-Q4_K_M.gguf',
          stage: 'verifying',
          downloadedBytes: 4_683_075_232,
          totalBytes: 4_683_075_232,
          percent: 100,
          speedBytesPerSec: 0,
          etaSeconds: null,
        });
        expect(useModelStore.getState().downloads[catalogId]?.stage).toBe('verifying');
        return profile;
      },
    );

    const result = await useModelStore
      .getState()
      .downloadCatalogModel('qwen2.5-7b-instruct-q4_k_m');
    expect(result).toBeUndefined();
    expect(capturedInitial).toMatchObject({
      downloadId: 'qwen2.5-7b-instruct-q4_k_m',
      filename: 'qwen2.5-7b-instruct-q4_k_m',
      totalBytes: null,
      stage: 'downloading',
    });
    expect(capturedOptions).toEqual({
      hfToken: 'hf_secret_token',
      hfMirror: 'https://hf-mirror.example',
    });
    expect(useModelStore.getState().downloads['qwen2.5-7b-instruct-q4_k_m']).toBeUndefined();
    expect(useModelStore.getState().profiles.map((p) => p.id)).toEqual(['prof-cat-1']);

    const notif = useNotificationStore
      .getState()
      .history.find((n) => n.dedupeKey === 'download-model-qwen2.5-7b-instruct-q4_k_m');
    expect(notif?.tone).toBe('success');
    expect(notif?.title).toBe('Model Download Complete');
    expect(notif?.action?.label).toBe('Load Model');
  });

  it('downloadHfModel handles CANCELLED, INSUFFICIENT_DISK_SPACE, and retryable errors cleanly', async () => {
    const req = {
      downloadId: 'hf:org/repo:sub/model.gguf',
      repoId: 'org/repo',
      rfilename: 'sub/model.gguf',
      sizeBytes: 1_000_000,
    };

    // 1. CANCELLED -> info notification without retry
    const spy = vi.spyOn(tauriMod.api, 'downloadHfModel').mockImplementationOnce(async () => {
      expect(useModelStore.getState().downloads[req.downloadId]).toMatchObject({
        downloadId: req.downloadId,
        filename: 'model.gguf',
        totalBytes: 1_000_000,
      });
      throw {
        code: 'CANCELLED',
        message: 'Cancelled by user',
        messageFa: 'دانلود توسط کاربر لغو شد',
        recoverable: true,
        suggestionFa: null,
        suggestionEn: null,
      };
    });

    expect(await useModelStore.getState().downloadHfModel(req)).toBeNull();
    expect(useModelStore.getState().downloads[req.downloadId]).toBeUndefined();
    const cancelNotif = useNotificationStore.getState().history[0];
    expect(cancelNotif?.tone).toBe('info');
    expect(cancelNotif?.dedupeKey).toBe(`download-model-${req.downloadId}`);
    expect(cancelNotif?.action).toBeUndefined();

    // 2. INSUFFICIENT_DISK_SPACE -> omits retry action so notifyErrorPayload falls back to Open Storage
    spy.mockRejectedValueOnce({
      code: 'INSUFFICIENT_DISK_SPACE',
      message: 'Not enough space',
      messageFa: 'فضای دیسک کافی نیست',
      recoverable: false,
      suggestionFa: null,
      suggestionEn: null,
    });
    expect(await useModelStore.getState().downloadHfModel(req)).toBeNull();
    const diskNotif = useNotificationStore.getState().history[0];
    expect(diskNotif?.tone).toBe('error');
    expect(diskNotif?.action?.label).toBe('Open Storage');

    // 3. Retryable network error -> attaches retry action that re-invokes downloadHfModel
    const recoveredProfile = makeProfile({ id: 'prof-hf-recovered', catalogId: null });
    spy
      .mockRejectedValueOnce({
        code: 'DOWNLOAD_FAILED',
        message: 'Connection reset',
        messageFa: 'اتصال قطع شد',
        recoverable: true,
        suggestionFa: null,
        suggestionEn: null,
      })
      .mockResolvedValueOnce(recoveredProfile);

    expect(await useModelStore.getState().downloadHfModel(req)).toBeNull();
    const retryNotif = useNotificationStore.getState().history[0];
    expect(retryNotif?.tone).toBe('error');
    expect(retryNotif?.action).toBeDefined();

    retryNotif?.action?.onClick();
    await vi.waitFor(() => {
      expect(useModelStore.getState().profiles.some((p) => p.id === 'prof-hf-recovered')).toBe(
        true,
      );
    });
    expect(spy).toHaveBeenCalledTimes(4);
  });

  it('guards both download paths when outside Tauri runtime', async () => {
    vi.spyOn(tauriMod, 'isTauriRuntime').mockReturnValue(false);
    const catalogSpy = vi.spyOn(tauriMod.api, 'downloadCatalogModel');
    const hfSpy = vi.spyOn(tauriMod.api, 'downloadHfModel');

    expect(await useModelStore.getState().downloadCatalogModel('cat-1')).toBeUndefined();
    expect(
      await useModelStore.getState().downloadHfModel({
        downloadId: 'hf:a/b:c.gguf',
        repoId: 'a/b',
        rfilename: 'c.gguf',
      }),
    ).toBeNull();

    expect(catalogSpy).not.toHaveBeenCalled();
    expect(hfSpy).not.toHaveBeenCalled();
    expect(useModelStore.getState().downloads).toEqual({});
  });
});

describe('DownloadProgressBar', () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    container = document.createElement('div');
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(async () => {
    await act(async () => {
      root.unmount();
    });
    container.remove();
  });

  it('renders comfortable and compact variants with unified SHA-256 verification labels and clamped fill width', async () => {
    useSettingsStore.setState({ locale: 'en', numerals: 'latin' });

    const verifyingEvent: DownloadProgressEvent = {
      downloadId: 'dl-1',
      filename: 'model.gguf',
      stage: 'verifying',
      downloadedBytes: 512 * 1024 * 1024,
      totalBytes: 1024 * 1024 * 1024,
      percent: 125.4,
      speedBytesPerSec: 10 * 1024 * 1024,
      etaSeconds: 50,
    };

    await act(async () => {
      root.render(<DownloadProgressBar progress={verifyingEvent} variant="compact" />);
    });

    expect(container.textContent).toContain('Verifying file checksum (SHA-256)…');
    expect(container.textContent).toContain('125.4%');
    expect(container.textContent).toContain('remaining');
    const compactWrapper = container.firstElementChild as HTMLElement;
    expect(compactWrapper.className).toContain('border-t');
    expect(container.querySelector('.fyby-progress-track')?.className).toContain('h-2');
    expect(container.querySelector('.text-ui-10')).not.toBeNull();
    expect((container.querySelector('.fyby-progress-fill') as HTMLElement).style.width).toBe(
      '100%',
    );

    await act(async () => {
      root.render(
        <DownloadProgressBar
          progress={{ ...verifyingEvent, stage: 'downloading', percent: -10, etaSeconds: null }}
          variant="comfortable"
        />,
      );
    });

    expect(container.textContent).toContain('Downloading GGUF…');
    expect(container.textContent).not.toContain('remaining');
    const comfortableWrapper = container.firstElementChild as HTMLElement;
    expect(comfortableWrapper.className).toContain('fyby-inset-well');
    expect(container.querySelector('.fyby-progress-track')?.className).toContain('h-2.5');
    expect(container.querySelector('.text-ui-11')).not.toBeNull();
    expect((container.querySelector('.fyby-progress-fill') as HTMLElement).style.width).toBe('0%');

    // Persian locale preserves exact Persian SHA-256 label
    useSettingsStore.setState({ locale: 'fa', numerals: 'persian' });
    await act(async () => {
      root.render(<DownloadProgressBar progress={verifyingEvent} variant="compact" />);
    });
    expect(container.textContent).toContain('در حال تأیید یکپارچگی فایل (SHA-256)…');
    expect(container.textContent).toContain('زمان باقی‌مانده');
  });
});
