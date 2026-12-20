import { create } from 'zustand';

import { getDict, type Locale } from '@/lib/i18n';
import { api, extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import type {
  CatalogModel,
  CleanupPartialDownloadsResult,
  DownloadHfModelRequest,
  DownloadProgressEvent,
  ErrorPayload,
  HfModelSummary,
  HfRepoInspection,
  HfSortOption,
  ModelProfile,
  PartialDownloadInfo,
  SidecarStatus,
} from '@/lib/types';

import { notify, notifyErrorPayload } from './notificationStore';
import { useSettingsStore } from './settingsStore';

interface ExtendedModelSettings {
  locale: Locale;
  autoLoadLastModel?: boolean;
  lastLoadedModelProfileId?: string | null;
  notifyOnDownloadComplete?: boolean;
  noMmap?: boolean;
  preferredGpuIndex?: number | null;
  hfToken?: string;
  hfMirror?: string;
  setLastLoadedModelProfileId?: (profileId: string | null) => void;
}

function readLocalJson<T>(key: string): T | null {
  if (typeof localStorage === 'undefined') return null;
  try {
    const raw = localStorage.getItem(`fyby:${key}`);
    return raw ? (JSON.parse(raw) as T) : null;
  } catch {
    return null;
  }
}

function readModelSettings(): ExtendedModelSettings {
  const s = useSettingsStore.getState() as unknown as Partial<ExtendedModelSettings>;
  const localAutoLoad = readLocalJson<unknown>('autoLoadLastModel');
  const localLastId = readLocalJson<unknown>('lastLoadedModelProfileId');

  return {
    locale: s.locale === 'en' ? 'en' : 'fa',
    autoLoadLastModel:
      typeof s.autoLoadLastModel === 'boolean' ? s.autoLoadLastModel : localAutoLoad === true,
    lastLoadedModelProfileId:
      typeof s.lastLoadedModelProfileId === 'string'
        ? s.lastLoadedModelProfileId
        : s.lastLoadedModelProfileId === null
          ? null
          : typeof localLastId === 'string'
            ? localLastId
            : null,
    notifyOnDownloadComplete:
      typeof s.notifyOnDownloadComplete === 'boolean' ? s.notifyOnDownloadComplete : true,
    noMmap: typeof s.noMmap === 'boolean' ? s.noMmap : false,
    preferredGpuIndex:
      typeof s.preferredGpuIndex === 'number' && Number.isInteger(s.preferredGpuIndex)
        ? s.preferredGpuIndex
        : null,
    hfToken: typeof s.hfToken === 'string' ? s.hfToken : '',
    hfMirror: typeof s.hfMirror === 'string' ? s.hfMirror : '',
    setLastLoadedModelProfileId: s.setLastLoadedModelProfileId,
  };
}

function recordLastLoadedProfileId(profileId: string | null): void {
  const ext = readModelSettings();
  if (typeof ext.setLastLoadedModelProfileId === 'function') {
    ext.setLastLoadedModelProfileId(profileId);
    return;
  }
  if (typeof localStorage !== 'undefined') {
    try {
      localStorage.setItem('fyby:lastLoadedModelProfileId', JSON.stringify(profileId));
    } catch {
      // ignore storage quota errors
    }
  }
  if (isTauriRuntime()) {
    void api.setSetting('lastLoadedModelProfileId', profileId).catch(() => {});
  }
}

export interface ModelStore {
  catalog: CatalogModel[];
  profiles: ModelProfile[];
  sidecar: SidecarStatus | null;
  hydrated: boolean;
  loadingModelId: string | null;
  downloads: Record<string, DownloadProgressEvent>;
  partialDownloads: PartialDownloadInfo[];
  oomAlert: {
    profileId: string | null;
    error: ErrorPayload;
    suggestedNgl: number | null;
    suggestedCtx: number | null;
  } | null;

  hydrate: () => Promise<void>;
  refreshSidecar: () => Promise<void>;
  refreshPartialDownloads: () => Promise<PartialDownloadInfo[]>;
  cleanupPartialDownloads: (
    filename?: string | null,
  ) => Promise<CleanupPartialDownloadsResult | null>;
  autoLoadSavedModel: () => Promise<boolean>;
  downloadCatalogModel: (catalogId: string) => Promise<void>;
  searchHfModels: (options?: {
    query?: string | null;
    sort?: HfSortOption;
    limit?: number;
  }) => Promise<HfModelSummary[]>;
  inspectHfRepo: (repoInput: string) => Promise<HfRepoInspection>;
  downloadHfModel: (request: DownloadHfModelRequest) => Promise<ModelProfile | null>;
  cancelDownload: (downloadId: string) => Promise<void>;
  importCustomModel: (
    request: Parameters<typeof api.importCustomModel>[0],
  ) => Promise<ModelProfile | null>;
  saveProfile: (profile: ModelProfile) => Promise<ModelProfile | null>;
  deleteProfile: (profileId: string, deleteFile?: boolean) => Promise<void>;
  loadModel: (profileId: string) => Promise<boolean>;
  stopModel: () => Promise<void>;
  recoverFromOom: () => Promise<void>;
  reportOomError: (profileId: string | null, error: ErrorPayload) => void;
  clearOomAlert: () => void;
}

export const useModelStore = create<ModelStore>((set, get) => ({
  catalog: [],
  profiles: [],
  sidecar: null,
  hydrated: false,
  loadingModelId: null,
  downloads: {},
  partialDownloads: [],
  oomAlert: null,

  hydrate: async () => {
    if (!isTauriRuntime()) {
      set({
        catalog: [
          {
            id: 'qwen2.5-7b-instruct-q4_k_m',
            name: 'Qwen2.5-7B-Instruct',
            displayNameFa: 'کوئن ۲.۵ — ۷ میلیارد (متعادل و فارسی عالی)',
            family: 'Qwen2.5',
            quantization: 'Q4_K_M',
            paramsB: 7.6,
            sizeBytes: 4_683_075_232,
            minVramMb: 6144,
            recommendedRamMb: 16384,
            farsiRating: 5,
            descriptionFa:
              'بهترین انتخاب همه‌کاره برای نوشتار فارسی، برنامه‌نویسی و تحلیل متون با توازن عالی سرعت و دقت.',
            descriptionEn: 'Balanced all-rounder with strong Persian fluency.',
            hfRepo: 'bartowski/Qwen2.5-7B-Instruct-GGUF',
            filename: 'Qwen2.5-7B-Instruct-Q4_K_M.gguf',
            downloadUrl: '',
            sha256: null,
            tags: ['پیشنهادی', 'فارسی قوی', 'کدنویسی'],
          },
        ],
        hydrated: true,
      });
      return;
    }

    try {
      const binaryOverride = useSettingsStore.getState().llamaBinaryOverride || null;
      const [catalog, profiles, sidecar, partialDownloads] = await Promise.all([
        api.getModelCatalog(),
        api.listModelProfiles(),
        api.getSidecarStatus(binaryOverride),
        api.listPartialDownloads().catch(() => [] as PartialDownloadInfo[]),
      ]);
      set({ catalog, profiles, sidecar, partialDownloads, hydrated: true });
    } catch {
      set({ hydrated: true });
    }
  },

  refreshSidecar: async () => {
    if (!isTauriRuntime()) return;
    try {
      const binaryOverride = useSettingsStore.getState().llamaBinaryOverride || null;
      const sidecar = await api.getSidecarStatus(binaryOverride);
      set({ sidecar });
    } catch {
      // ignore
    }
  },

  refreshPartialDownloads: async () => {
    if (!isTauriRuntime()) return [];
    try {
      const partialDownloads = await api.listPartialDownloads();
      set({ partialDownloads });
      return partialDownloads;
    } catch {
      return get().partialDownloads;
    }
  },

  cleanupPartialDownloads: async (filename = null) => {
    if (!isTauriRuntime()) return null;
    const ext = readModelSettings();
    try {
      const result = await api.cleanupPartialDownloads(filename);
      await get().refreshPartialDownloads();
      notify({
        message:
          ext.locale === 'fa'
            ? `${result.filesRemoved} فایل نیمه‌تمام پاک‌سازی شد.`
            : `Removed ${result.filesRemoved} incomplete download file(s).`,
        tone: 'success',
        category: 'download',
        dedupeKey: 'cleanup-partials',
      });
      return result;
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'download' });
      return null;
    }
  },

  autoLoadSavedModel: async () => {
    if (!isTauriRuntime()) return false;
    const ext = readModelSettings();
    if (!ext.autoLoadLastModel || !ext.lastLoadedModelProfileId) {
      return false;
    }

    const currentSidecar = get().sidecar;
    if (currentSidecar?.running && currentSidecar.ready) {
      return true;
    }
    if (get().loadingModelId) {
      return false;
    }

    let profiles = get().profiles;
    if (profiles.length === 0) {
      profiles = await api.listModelProfiles().catch(() => []);
      if (profiles.length > 0) {
        set({ profiles });
      }
    }

    const exists = profiles.some((p) => p.id === ext.lastLoadedModelProfileId);
    if (!exists) return false;

    return get().loadModel(ext.lastLoadedModelProfileId);
  },

  downloadCatalogModel: async (catalogId) => {
    if (!isTauriRuntime()) return;
    const ext = readModelSettings();
    const dict = getDict(ext.locale);

    set((s) => ({
      downloads: {
        ...s.downloads,
        [catalogId]: {
          downloadId: catalogId,
          filename: catalogId,
          stage: 'downloading',
          downloadedBytes: 0,
          totalBytes: null,
          percent: 0,
          speedBytesPerSec: 0,
          etaSeconds: null,
        },
      },
    }));

    try {
      const profile = await api.downloadCatalogModel(
        catalogId,
        (ev) => {
          set((s) => ({
            downloads: { ...s.downloads, [catalogId]: ev },
          }));
        },
        {
          hfToken: ext.hfToken?.trim() || null,
          hfMirror: ext.hfMirror?.trim() || null,
        },
      );
      set((s) => {
        const next = { ...s.downloads };
        delete next[catalogId];
        return {
          downloads: next,
          profiles: [profile, ...s.profiles.filter((p) => p.id !== profile.id)],
        };
      });
      void get().refreshPartialDownloads();

      const currentPrefs = readModelSettings();
      const shouldNotifyDownload = currentPrefs.notifyOnDownloadComplete ?? true;
      notify({
        title: currentPrefs.locale === 'fa' ? 'دانلود مدل تکمیل شد' : 'Model Download Complete',
        message:
          currentPrefs.locale === 'fa'
            ? `مدل «${profile.displayNameFa}» آماده اجراست.`
            : `Model “${profile.name}” is downloaded and ready to load.`,
        tone: 'success',
        category: 'download',
        playSound: shouldNotifyDownload,
        desktopNotify: shouldNotifyDownload,
        dedupeKey: `download-model-${catalogId}`,
        action: {
          label: currentPrefs.locale === 'fa' ? 'بارگذاری مدل' : 'Load Model',
          onClick: () => {
            void get().loadModel(profile.id);
          },
        },
      });
    } catch (err) {
      set((s) => {
        const next = { ...s.downloads };
        delete next[catalogId];
        return { downloads: next };
      });
      void get().refreshPartialDownloads();

      const payload = extractErrorPayload(err);
      if (payload.code !== 'CANCELLED') {
        notifyErrorPayload(payload, {
          title: ext.locale === 'fa' ? 'خطا در دانلود مدل' : 'Model Download Failed',
          category: 'download',
          playSound: true,
          dedupeKey: `download-model-${catalogId}`,
          action:
            payload.code === 'INSUFFICIENT_DISK_SPACE'
              ? undefined
              : {
                  label: dict.retry,
                  onClick: () => {
                    void get().downloadCatalogModel(catalogId);
                  },
                },
        });
      } else {
        notify({
          message:
            ext.locale === 'fa'
              ? 'دانلود متوقف شد؛ فایل نیمه‌تمام برای ادامه بعدی حفظ شده است.'
              : 'Download cancelled; partial file kept for resume.',
          tone: 'info',
          category: 'download',
          dedupeKey: `download-model-${catalogId}`,
        });
      }
    }
  },

  searchHfModels: async (options) => {
    if (!isTauriRuntime()) return [];
    const ext = readModelSettings();
    return api.searchHfModels({
      query: options?.query ?? null,
      sort: options?.sort ?? 'downloads',
      limit: options?.limit ?? 20,
      hfToken: ext.hfToken?.trim() || null,
      hfMirror: ext.hfMirror?.trim() || null,
    });
  },

  inspectHfRepo: async (repoInput) => {
    const ext = readModelSettings();
    return api.inspectHfRepo(repoInput, {
      hfToken: ext.hfToken?.trim() || null,
      hfMirror: ext.hfMirror?.trim() || null,
    });
  },

  downloadHfModel: async (request) => {
    if (!isTauriRuntime()) return null;
    const ext = readModelSettings();
    const dict = getDict(ext.locale);
    const dlId = request.downloadId;

    set((s) => ({
      downloads: {
        ...s.downloads,
        [dlId]: {
          downloadId: dlId,
          filename: request.rfilename.split('/').pop() ?? request.rfilename,
          stage: 'downloading',
          downloadedBytes: 0,
          totalBytes: request.sizeBytes ?? null,
          percent: 0,
          speedBytesPerSec: 0,
          etaSeconds: null,
        },
      },
    }));

    try {
      const profile = await api.downloadHfModel(
        request,
        (ev) => {
          set((s) => ({
            downloads: { ...s.downloads, [dlId]: ev },
          }));
        },
        {
          hfToken: ext.hfToken?.trim() || null,
          hfMirror: ext.hfMirror?.trim() || null,
        },
      );
      set((s) => {
        const next = { ...s.downloads };
        delete next[dlId];
        return {
          downloads: next,
          profiles: [profile, ...s.profiles.filter((p) => p.id !== profile.id)],
        };
      });
      void get().refreshPartialDownloads();

      const currentPrefs = readModelSettings();
      const shouldNotifyDownload = currentPrefs.notifyOnDownloadComplete ?? true;
      notify({
        title: currentPrefs.locale === 'fa' ? 'دانلود مدل تکمیل شد' : 'Model Download Complete',
        message:
          currentPrefs.locale === 'fa'
            ? `مدل «${profile.displayNameFa}» آماده اجراست.`
            : `Model “${profile.name}” is downloaded and ready to load.`,
        tone: 'success',
        category: 'download',
        playSound: shouldNotifyDownload,
        desktopNotify: shouldNotifyDownload,
        dedupeKey: `download-model-${dlId}`,
        action: {
          label: currentPrefs.locale === 'fa' ? 'بارگذاری مدل' : 'Load Model',
          onClick: () => {
            void get().loadModel(profile.id);
          },
        },
      });
      return profile;
    } catch (err) {
      set((s) => {
        const next = { ...s.downloads };
        delete next[dlId];
        return { downloads: next };
      });
      void get().refreshPartialDownloads();

      const payload = extractErrorPayload(err);
      if (payload.code !== 'CANCELLED') {
        notifyErrorPayload(payload, {
          title: ext.locale === 'fa' ? 'خطا در دانلود مدل' : 'Model Download Failed',
          category: 'download',
          playSound: true,
          dedupeKey: `download-model-${dlId}`,
          action:
            payload.code === 'INSUFFICIENT_DISK_SPACE'
              ? undefined
              : {
                  label: dict.retry,
                  onClick: () => {
                    void get().downloadHfModel(request);
                  },
                },
        });
      } else {
        notify({
          message:
            ext.locale === 'fa'
              ? 'دانلود متوقف شد؛ فایل نیمه‌تمام برای ادامه بعدی حفظ شده است.'
              : 'Download cancelled; partial file kept for resume.',
          tone: 'info',
          category: 'download',
          dedupeKey: `download-model-${dlId}`,
        });
      }
      return null;
    }
  },

  cancelDownload: async (downloadId) => {
    if (!isTauriRuntime()) return;
    await api.cancelDownload(downloadId).catch(() => {});
  },

  importCustomModel: async (request) => {
    if (!isTauriRuntime()) return null;
    const ext = readModelSettings();
    try {
      const profile = await api.importCustomModel(request);
      set((s) => ({
        profiles: [profile, ...s.profiles.filter((p) => p.id !== profile.id)],
      }));
      notify({
        message:
          ext.locale === 'fa'
            ? `مدل اختصاصی «${profile.displayNameFa}» اضافه شد.`
            : `Imported custom model “${profile.name}”.`,
        tone: 'success',
        category: 'model',
        action: {
          label: ext.locale === 'fa' ? 'بارگذاری مدل' : 'Load Model',
          onClick: () => {
            void get().loadModel(profile.id);
          },
        },
      });
      return profile;
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), {
        category: 'model',
        playSound: true,
      });
      return null;
    }
  },

  saveProfile: async (profile) => {
    if (!isTauriRuntime()) return null;
    const ext = readModelSettings();
    try {
      const saved = await api.saveModelProfile(profile);
      set((s) => ({
        profiles: s.profiles.map((p) => (p.id === saved.id ? saved : p)),
      }));
      notify({
        message:
          ext.locale === 'fa' ? 'تنظیمات پروفایل مدل ذخیره شد.' : 'Model profile settings saved.',
        tone: 'success',
        category: 'model',
        dedupeKey: `profile-saved-${saved.id}`,
      });
      return saved;
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'model' });
      return null;
    }
  },

  deleteProfile: async (profileId, deleteFile = false) => {
    if (!isTauriRuntime()) return;
    const ext = readModelSettings();
    const wasLoaded = get().sidecar?.modelProfileId === profileId;
    try {
      await api.deleteModelProfile(profileId, deleteFile);
      set((s) => ({
        profiles: s.profiles.filter((p) => p.id !== profileId),
      }));
      if (ext.lastLoadedModelProfileId === profileId) {
        recordLastLoadedProfileId(null);
      }
      // Refresh sidecar so deleting the currently-loaded profile immediately updates status
      if (wasLoaded) {
        await get().refreshSidecar();
      }
      notify({
        message: ext.locale === 'fa' ? 'مدل حذف شد.' : 'Model profile deleted.',
        tone: 'info',
        category: 'model',
      });
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'model' });
    }
  },

  loadModel: async (profileId) => {
    if (!isTauriRuntime()) return false;
    const settings = useSettingsStore.getState();
    const ext = readModelSettings();
    const dict = getDict(ext.locale);

    set({ loadingModelId: profileId, oomAlert: null });
    try {
      const sidecar = await api.loadLocalModel({
        profileId,
        backendOverride: settings.backendPreference === 'auto' ? null : settings.backendPreference,
        binaryOverride: settings.llamaBinaryOverride || null,
        noMmap: ext.noMmap ?? false,
        gpuDeviceIndex: ext.preferredGpuIndex ?? null,
      });
      set({ sidecar, loadingModelId: null });
      recordLastLoadedProfileId(profileId);

      const autoNote =
        ext.locale === 'fa'
          ? sidecar.autoAdjustedNoteFa?.trim()
          : sidecar.autoAdjustedNoteEn?.trim() || sidecar.autoAdjustedNoteFa?.trim();

      notify({
        message:
          ext.locale === 'fa'
            ? `مدل «${sidecar.modelName ?? ''}» با موفقیت بارگذاری شد.`
            : `Model “${sidecar.modelName ?? ''}” loaded and ready.`,
        suggestion: autoNote || undefined,
        tone: autoNote ? 'info' : 'success',
        category: 'model',
        durationMs: autoNote ? 9000 : undefined,
        dedupeKey: 'model-load',
      });
      return true;
    } catch (err) {
      const payload = extractErrorPayload(err);
      const status = await api
        .getSidecarStatus(settings.llamaBinaryOverride || null)
        .catch(() => null);
      set({ loadingModelId: null, sidecar: status ?? get().sidecar });
      if (payload.code === 'VRAM_OOM') {
        // Never hardcode 16/4096 here — preserve backend stepped-down suggestion or null
        set({
          oomAlert: {
            profileId,
            error: payload,
            suggestedNgl: status?.suggestedOomNgl ?? null,
            suggestedCtx: status?.suggestedOomCtx ?? null,
          },
        });
        notifyErrorPayload(payload, {
          category: 'model',
          sticky: true,
          playSound: true,
          dedupeKey: 'err-vram-oom',
          onRecoverVram: () => {
            void get().recoverFromOom();
          },
        });
      } else {
        notifyErrorPayload(payload, {
          title: ext.locale === 'fa' ? 'خطا در بارگذاری مدل' : 'Model Load Failed',
          category: 'model',
          playSound: true,
          dedupeKey: 'model-load',
          action:
            payload.code === 'SIDECAR_NOT_FOUND'
              ? undefined
              : {
                  label: dict.retry,
                  onClick: () => {
                    void get().loadModel(profileId);
                  },
                },
        });
      }
      return false;
    }
  },

  stopModel: async () => {
    if (!isTauriRuntime()) return;
    const ext = readModelSettings();
    const sidecar = await api.stopLocalModel().catch(() => null);
    if (sidecar) set({ sidecar });
    notify({
      message:
        ext.locale === 'fa'
          ? 'موتور محلی متوقف و حافظه VRAM آزاد شد.'
          : 'Local engine stopped and VRAM released.',
      tone: 'info',
      category: 'model',
      dedupeKey: 'model-stop',
    });
  },

  recoverFromOom: async () => {
    if (!isTauriRuntime()) return;
    const settings = useSettingsStore.getState();
    const ext = readModelSettings();
    const alert = get().oomAlert;
    const targetId = alert?.profileId ?? get().sidecar?.modelProfileId;
    if (!targetId) return;

    set({ loadingModelId: targetId });
    try {
      // Pass null for ngl/ctx so backend computes iterative step-down from persisted profile,
      // while preserving the user's backendPreference & llamaBinaryOverride.
      const sidecar = await api.recoverFromVramOom(
        targetId,
        null,
        null,
        settings.backendPreference === 'auto' ? null : settings.backendPreference,
        settings.llamaBinaryOverride || null,
      );
      const profiles = await api.listModelProfiles();
      set({ sidecar, profiles, loadingModelId: null, oomAlert: null });
      recordLastLoadedProfileId(targetId);

      notify({
        message:
          ext.locale === 'fa'
            ? 'مدل با تنظیمات بهینه VRAM مجدداً بارگذاری شد.'
            : 'Model recovered with optimized VRAM settings.',
        tone: 'success',
        category: 'model',
        playSound: true,
        dedupeKey: 'err-vram-oom',
      });
    } catch (err) {
      set({ loadingModelId: null });
      notifyErrorPayload(extractErrorPayload(err), {
        category: 'model',
        playSound: true,
      });
    }
  },

  reportOomError: (profileId, error) =>
    set((s) => ({
      oomAlert: {
        profileId: profileId ?? s.sidecar?.modelProfileId ?? null,
        error,
        suggestedNgl: s.sidecar?.suggestedOomNgl ?? null,
        suggestedCtx: s.sidecar?.suggestedOomCtx ?? null,
      },
    })),

  clearOomAlert: () => set({ oomAlert: null }),
}));
