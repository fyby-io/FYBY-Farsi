import { create } from 'zustand';

import { type ActiveMicRecorder, startMicWavRecorder } from '@/lib/audioRecorder';
import { api, extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import type {
  DownloadProgressEvent,
  SttModelSpec,
  SttRuntimeStatus,
} from '@/lib/types';
import { notify } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

export type SttLanguage = 'fa' | 'auto' | 'en';

const PREVIEW_STT_STATUS: SttRuntimeStatus = {
  binaryFound: true,
  binaryPath: 'bin/whisper/whisper-cli.exe',
  canAutoInstallEngine: true,
  modelsDir: 'stt-models',
  whisperDir: 'backends/whisper',
  models: [
    {
      id: 'whisper-large-v3-turbo-q5_0',
      name: 'Whisper Large v3 Turbo (Q5_0)',
      displayNameFa: 'ویسپر لارج ۳ توربو (پیشنهادی فارسی)',
      filename: 'ggml-large-v3-turbo-q5_0.bin',
      downloadUrl: '',
      approxSizeBytes: 574_041_195,
      persianQuality: 5,
      descriptionFa:
        'دقیق‌ترین و سریع‌ترین مدل برای فارسی محاوره‌ای و دوزبانه فارسی/انگلیسی (۴ برابر سریع‌تر از Large v3).',
      descriptionEn:
        'Best Persian & bilingual Persian/English accuracy with 4× faster decoding than Large v3.',
      recommended: true,
      installed: true,
      filePath: 'stt-models/ggml-large-v3-turbo-q5_0.bin',
    },
    {
      id: 'whisper-medium-q5_0',
      name: 'Whisper Medium (Q5_0)',
      displayNameFa: 'ویسپر مدیوم (دوزبانه متعادل)',
      filename: 'ggml-medium-q5_0.bin',
      downloadUrl: '',
      approxSizeBytes: 539_212_467,
      persianQuality: 4,
      descriptionFa:
        'دقت بسیار خوب روی فارسی و انگلیسی با پایداری عالی روی پردازنده مرکزی (CPU).',
      descriptionEn:
        'Balanced Persian and English transcription quality with steady CPU performance.',
      recommended: false,
      installed: false,
      filePath: null,
    },
    {
      id: 'whisper-small-q5_1',
      name: 'Whisper Small (Q5_1)',
      displayNameFa: 'ویسپر کوچک و سبک (۱۹۰ مگابایت)',
      filename: 'ggml-small-q5_1.bin',
      downloadUrl: '',
      approxSizeBytes: 190_085_487,
      persianQuality: 3,
      descriptionFa:
        'فوق‌العاده سبک و سریع برای لپ‌تاپ‌های کم‌حافظه یا تست سریع گفتار به متن آفلاین.',
      descriptionEn:
        'Ultra-lightweight model ideal for low-RAM laptops and instant offline CPU dictation.',
      recommended: false,
      installed: false,
      filePath: null,
    },
  ],
};

let activeRecorder: ActiveMicRecorder | null = null;
let timerInterval: ReturnType<typeof setInterval> | null = null;

function clearRecordingTimer() {
  if (timerInterval !== null) {
    clearInterval(timerInterval);
    timerInterval = null;
  }
}

interface SttStore {
  status: SttRuntimeStatus | null;
  selectedModelId: string;
  language: SttLanguage;
  recording: boolean;
  transcribing: boolean;
  elapsedSec: number;
  engineDownload: DownloadProgressEvent | null;
  modelDownloads: Record<string, DownloadProgressEvent>;

  hydrate: () => Promise<void>;
  setSelectedModelId: (id: string) => void;
  setLanguage: (lang: SttLanguage) => void;
  installEngine: () => Promise<void>;
  downloadModel: (modelId: string) => Promise<void>;
  removeModel: (modelId: string) => Promise<void>;
  startRecording: () => Promise<boolean>;
  stopAndTranscribe: () => Promise<string | null>;
  cancelRecording: () => void;
}

export const useSttStore = create<SttStore>((set, get) => ({
  status: null,
  selectedModelId: 'whisper-large-v3-turbo-q5_0',
  language: 'fa',
  recording: false,
  transcribing: false,
  elapsedSec: 0,
  engineDownload: null,
  modelDownloads: {},

  hydrate: async () => {
    if (!isTauriRuntime()) {
      set((s) => (s.status ? s : { status: PREVIEW_STT_STATUS }));
      return;
    }
    try {
      const status = await api.getSttStatus(null);
      const installed = status.models.find((m) => m.installed);
      set((s) => ({
        status,
        selectedModelId: status.models.some(
          (m) => m.id === s.selectedModelId && m.installed,
        )
          ? s.selectedModelId
          : (installed?.id ?? s.selectedModelId),
      }));
    } catch {
      // Non-fatal
    }
  },

  setSelectedModelId: (id) => set({ selectedModelId: id }),

  setLanguage: (lang) => set({ language: lang }),

  installEngine: async () => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (!isTauriRuntime()) {
      notify({
        message: isEn
          ? 'whisper.cpp engine installation runs in the desktop app.'
          : 'نصب موتور whisper.cpp در نسخه دسکتاپ فای بای اجرا می‌شود.',
        tone: 'info',
        category: 'system',
      });
      return;
    }
    try {
      const status = await api.installWhisperEngine((ev) => {
        set({ engineDownload: ev });
      });
      set({ status, engineDownload: null });
      notify({
        message: isEn
          ? 'whisper.cpp engine installed in backends/whisper/.'
          : 'موتور whisper.cpp با موفقیت نصب شد.',
        tone: 'success',
        category: 'download',
      });
    } catch (err) {
      set({ engineDownload: null });
      const payload = extractErrorPayload(err);
      notify({
        message: isEn ? payload.message : payload.messageFa,
        tone: 'error',
        category: 'download',
      });
    }
  },

  downloadModel: async (modelId) => {
    const settings = useSettingsStore.getState();
    const isEn = settings.locale === 'en';
    if (!isTauriRuntime()) {
      notify({
        message: isEn
          ? 'Whisper model downloads run in the desktop app.'
          : 'دانلود مدل‌های Whisper در نسخه دسکتاپ انجام می‌شود.',
        tone: 'info',
        category: 'download',
      });
      return;
    }

    try {
      const updated: SttModelSpec = await api.downloadSttModel(
        modelId,
        (ev) => {
          set((s) => ({
            modelDownloads: { ...s.modelDownloads, [modelId]: ev },
          }));
        },
        {
          hfToken: settings.hfToken || null,
          hfMirror: settings.hfMirror || null,
        },
      );
      set((s) => {
        const nextDl = { ...s.modelDownloads };
        delete nextDl[modelId];
        return {
          modelDownloads: nextDl,
          selectedModelId: updated.id,
          status: s.status
            ? {
                ...s.status,
                models: s.status.models.map((m) => (m.id === updated.id ? updated : m)),
              }
            : s.status,
        };
      });
      notify({
        message: isEn
          ? `Downloaded ${updated.name}.`
          : `مدل «${updated.displayNameFa}» آماده دیکته صوتی شد.`,
        tone: 'success',
        category: 'download',
      });
    } catch (err) {
      set((s) => {
        const nextDl = { ...s.modelDownloads };
        delete nextDl[modelId];
        return { modelDownloads: nextDl };
      });
      const payload = extractErrorPayload(err);
      notify({
        message: isEn ? payload.message : payload.messageFa,
        tone: 'error',
        category: 'download',
      });
    }
  },

  removeModel: async (modelId) => {
    const isEn = useSettingsStore.getState().locale === 'en';
    if (!isTauriRuntime()) return;
    try {
      await api.removeSttModel(modelId);
      await get().hydrate();
      notify({
        message: isEn ? 'Whisper model removed.' : 'مدل Whisper حذف شد.',
        tone: 'info',
        category: 'system',
      });
    } catch (err) {
      const payload = extractErrorPayload(err);
      notify({ message: payload.messageFa, tone: 'error', category: 'system' });
    }
  },

  startRecording: async () => {
    if (get().recording || get().transcribing) return false;
    const isEn = useSettingsStore.getState().locale === 'en';

    if (!isTauriRuntime()) {
      // Browser preview mode: allow live recording state inspection without hardware mic block
      const startedAt = Date.now();
      clearRecordingTimer();
      timerInterval = setInterval(() => {
        set({ elapsedSec: Math.floor((Date.now() - startedAt) / 1000) });
      }, 250);
      set({ recording: true, elapsedSec: 0 });
      return true;
    }

    // Ensure status is hydrated and engine + model are ready before opening mic
    if (!get().status) {
      await get().hydrate();
    }
    const status = get().status;
    const hasModel = Boolean(status?.models.some((m) => m.installed));
    if (!status?.binaryFound || !hasModel) {
      useSettingsStore.getState().setActiveModal('voices');
      const needsOnlyModel = Boolean(status?.binaryFound) && !hasModel;
      notify({
        message: needsOnlyModel
          ? isEn
            ? 'Download a Whisper model in Persian Voices → Voice Input to start offline dictation.'
            : 'برای شروع دیکته صوتی آفلاین، یک مدل Whisper فارسی در بخش «گفتار و شنیدار» دانلود کنید.'
          : isEn
            ? 'Install whisper.cpp and a Whisper model in Persian Voices → Voice Input first.'
            : 'برای دیکته آفلاین، ابتدا موتور whisper.cpp و یک مدل فارسی را در بخش «گفتار و شنیدار» نصب کنید.',
        tone: 'warning',
        category: 'system',
        dedupeKey: 'stt-setup-needed',
      });
      return false;
    }

    try {
      activeRecorder = await startMicWavRecorder();
      const startedAt = Date.now();
      clearRecordingTimer();
      timerInterval = setInterval(() => {
        set({ elapsedSec: Math.floor((Date.now() - startedAt) / 1000) });
      }, 250);
      set({ recording: true, elapsedSec: 0 });
      return true;
    } catch (err) {
      activeRecorder = null;
      clearRecordingTimer();
      set({ recording: false, elapsedSec: 0 });
      notify({
        message: isEn
          ? `Microphone error: ${err instanceof Error ? err.message : String(err)}`
          : 'دسترسی به میکروفون امکان‌پذیر نشد. لطفاً مجوز میکروفون را در ویندوز/مک بررسی کنید.',
        tone: 'error',
        category: 'system',
      });
      return false;
    }
  },

  cancelRecording: () => {
    clearRecordingTimer();
    if (activeRecorder) {
      activeRecorder.cancel();
      activeRecorder = null;
    }
    set({ recording: false, elapsedSec: 0 });
  },

  stopAndTranscribe: async () => {
    if (!get().recording) return null;
    const isEn = useSettingsStore.getState().locale === 'en';
    clearRecordingTimer();

    if (!isTauriRuntime()) {
      set({ recording: false, transcribing: true });
      await new Promise((r) => setTimeout(r, 180));
      set({ transcribing: false, elapsedSec: 0 });
      return get().language === 'en'
        ? 'Summarize the attached Persian architecture documents.'
        : 'خلاصه‌ای از معماری آفلاین فای بای و مزایای جستجوی بدون امبدینگ بنویس.';
    }

    const recorder = activeRecorder;
    activeRecorder = null;
    set({ recording: false, transcribing: true, elapsedSec: 0 });

    if (!recorder) {
      set({ transcribing: false });
      return null;
    }

    try {
      const wavBase64 = await recorder.stop();
      const res = await api.transcribeAudioWav({
        wavBase64,
        modelId: get().selectedModelId,
        language: get().language,
      });
      set({ transcribing: false });
      if (!res.text.trim()) {
        notify({
          message: isEn
            ? 'No speech detected in the recording.'
            : 'گفتاری در صدای ضبط‌شده تشخیص داده نشد.',
          tone: 'info',
          category: 'system',
        });
        return null;
      }
      return res.text.trim();
    } catch (err) {
      set({ transcribing: false });
      const payload = extractErrorPayload(err);
      notify({
        message: isEn ? payload.message : payload.messageFa,
        tone: 'error',
        category: 'system',
      });
      return null;
    }
  },
}));
