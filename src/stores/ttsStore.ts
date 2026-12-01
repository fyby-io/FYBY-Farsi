import { create } from 'zustand';

import { type AudioQueueState, ttsAudioQueue } from '@/lib/audioQueue';
import { getDict, type Locale } from '@/lib/i18n';
import { api, extractErrorPayload, isTauriRuntime } from '@/lib/tauri';
import type { DownloadProgressEvent, TtsRuntimeStatus } from '@/lib/types';

import { notify, notifyErrorPayload } from './notificationStore';
import { useSettingsStore } from './settingsStore';

interface ExtendedTtsSettings {
  locale: Locale;
  notifyOnDownloadComplete?: boolean;
  hfToken?: string;
  hfMirror?: string;
}

function readTtsSettings(): ExtendedTtsSettings {
  const s = useSettingsStore.getState() as unknown as Partial<ExtendedTtsSettings>;
  return {
    locale: s.locale === 'en' ? 'en' : 'fa',
    notifyOnDownloadComplete:
      typeof s.notifyOnDownloadComplete === 'boolean'
        ? s.notifyOnDownloadComplete
        : true,
    hfToken: typeof s.hfToken === 'string' ? s.hfToken : '',
    hfMirror: typeof s.hfMirror === 'string' ? s.hfMirror : '',
  };
}

export interface TtsStore {
  status: TtsRuntimeStatus | null;
  selectedVoiceId: string;
  speed: number;
  autoSpeak: boolean;
  announceCodeBlocks: boolean;
  activeMessageId: string | null;
  activeSessionId: string | null;
  playback: AudioQueueState;
  voiceDownloads: Record<string, DownloadProgressEvent>;

  hydrate: () => Promise<void>;
  refreshStatus: () => Promise<void>;
  setSelectedVoiceId: (voiceId: string) => void;
  setSpeed: (speed: number) => void;
  setAutoSpeak: (enabled: boolean) => void;
  setAnnounceCodeBlocks: (enabled: boolean) => void;
  downloadVoice: (voiceId: string) => Promise<void>;
  cancelVoiceDownload: (voiceId: string) => Promise<void>;
  removeVoice: (voiceId: string) => Promise<void>;
  speakMessage: (messageId: string, text: string) => Promise<void>;
  pausePlayback: () => Promise<void>;
  resumePlayback: () => Promise<void>;
  stopPlayback: () => Promise<void>;
}

export const useTtsStore = create<TtsStore>((set, get) => {
  let lastSurfacedAudioErr: string | null = null;

  // Keep WebAudio queue state synchronized into Zustand.
  // Preserve `activeMessageId` across CPU sentence-synthesis gaps until `streamComplete` is true (#66 #15).
  ttsAudioQueue.subscribe((playback) => {
    if (playback.lastError && playback.lastError !== lastSurfacedAudioErr) {
      lastSurfacedAudioErr = playback.lastError;
      const ext = readTtsSettings();
      notify({
        title: getDict(ext.locale).persianVoice,
        message:
          ext.locale === 'fa'
            ? `خطا در پخش صوت جمله: ${playback.lastError}`
            : `Audio playback error: ${playback.lastError}`,
        tone: 'error',
        category: 'tts',
        dedupeKey: 'tts-playback-err',
      });
    } else if (!playback.lastError) {
      lastSurfacedAudioErr = null;
    }

    const done =
      playback.streamComplete &&
      !playback.isPlaying &&
      !playback.isPaused &&
      playback.queuedCount === 0;

    set((prev) => ({
      playback,
      activeMessageId: done ? null : prev.activeMessageId,
      activeSessionId: done ? null : prev.activeSessionId,
    }));
  });

  return {
    status: null,
    selectedVoiceId: 'fa_IR-mana-medium',
    speed: 1.0,
    autoSpeak: false,
    announceCodeBlocks: true,
    activeMessageId: null,
    activeSessionId: null,
    playback: ttsAudioQueue.getState(),
    voiceDownloads: {},

    hydrate: async () => {
      if (!isTauriRuntime()) {
        set({
          status: {
            binaryFound: false,
            binaryPath: null,
            engineName: 'piper-onnx',
            ttsDir: '%LOCALAPPDATA%\\FYBY\\tts',
            voices: [
              {
                id: 'fa_IR-mana-medium',
                nameFa: 'مانا (استاندارد و شفاف)',
                nameEn: 'Mana (Medium)',
                genderFa: 'زن',
                quality: 'medium',
                engine: 'piper-onnx',
                descriptionFa:
                  'صدای فارسی بسیار طبیعی و رسا مبتنی بر پروژه Mana-Persian-Piper.',
                approxSizeMb: 63,
                sampleRate: 22050,
                onnxFilename: 'fa_IR-mana-medium.onnx',
                configFilename: 'fa_IR-mana-medium.onnx.json',
                onnxUrl: '',
                configUrl: '',
                onnxSha256: null,
                installed: false,
                localOnnxPath: null,
              },
            ],
          },
        });
        return;
      }

      try {
        const settings = await api.getAllSettings();
        const selectedVoiceId =
          typeof settings.ttsVoiceId === 'string'
            ? settings.ttsVoiceId
            : 'fa_IR-mana-medium';
        const speed = typeof settings.ttsSpeed === 'number' ? settings.ttsSpeed : 1.0;
        const autoSpeak =
          typeof settings.ttsAutoSpeak === 'boolean' ? settings.ttsAutoSpeak : false;

        ttsAudioQueue.setPlaybackRate(speed);
        const override = useSettingsStore.getState().piperBinaryOverride;
        const status = await api.getTtsStatus(override || null);
        set({ status, selectedVoiceId, speed, autoSpeak });
      } catch {
        // ignore
      }
    },

    refreshStatus: async () => {
      if (!isTauriRuntime()) return;
      const override = useSettingsStore.getState().piperBinaryOverride;
      const status = await api.getTtsStatus(override || null).catch(() => null);
      if (status) set({ status });
    },

    setSelectedVoiceId: (selectedVoiceId) => {
      set({ selectedVoiceId });
      if (isTauriRuntime()) void api.setSetting('ttsVoiceId', selectedVoiceId);
    },

    setSpeed: (raw) => {
      const speed = Math.round(Math.max(0.8, Math.min(1.5, raw)) * 100) / 100;
      ttsAudioQueue.setPlaybackRate(speed);
      set({ speed });
      if (isTauriRuntime()) void api.setSetting('ttsSpeed', speed);
    },

    setAutoSpeak: (autoSpeak) => {
      set({ autoSpeak });
      if (isTauriRuntime()) void api.setSetting('ttsAutoSpeak', autoSpeak);
    },

    setAnnounceCodeBlocks: (announceCodeBlocks) => set({ announceCodeBlocks }),

    downloadVoice: async (voiceId) => {
      if (!isTauriRuntime()) return;
      const ext = readTtsSettings();
      const dict = getDict(ext.locale);
      const downloadId = `tts-${voiceId}`;

      set((s) => ({
        voiceDownloads: {
          ...s.voiceDownloads,
          [voiceId]: {
            downloadId,
            filename: `${voiceId}.onnx`,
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
        await api.downloadTtsVoice(
          voiceId,
          (ev) => {
            set((s) => ({
              voiceDownloads: { ...s.voiceDownloads, [voiceId]: ev },
            }));
          },
          {
            hfToken: ext.hfToken?.trim() || null,
            hfMirror: ext.hfMirror?.trim() || null,
          },
        );
        set((s) => {
          const next = { ...s.voiceDownloads };
          delete next[voiceId];
          return { voiceDownloads: next };
        });
        await get().refreshStatus();

        const currentPrefs = readTtsSettings();
        const shouldNotifyDownload = currentPrefs.notifyOnDownloadComplete ?? true;
        notify({
          title:
            currentPrefs.locale === 'fa'
              ? 'بسته صدای فارسی آماده شد'
              : 'Persian Voice Ready',
          message:
            currentPrefs.locale === 'fa'
              ? 'بسته صدای فارسی با موفقیت دانلود و آماده استفاده شد.'
              : 'Persian voice package downloaded and ready.',
          tone: 'success',
          category: 'download',
          playSound: shouldNotifyDownload,
          desktopNotify: shouldNotifyDownload,
          dedupeKey: `download-voice-${voiceId}`,
          action: {
            label: getDict(currentPrefs.locale).openVoices,
            onClick: () => useSettingsStore.getState().setActiveModal('voices'),
          },
        });
      } catch (err) {
        set((s) => {
          const next = { ...s.voiceDownloads };
          delete next[voiceId];
          return { voiceDownloads: next };
        });
        const payload = extractErrorPayload(err);
        if (payload.code === 'CANCELLED') {
          notify({
            message:
              ext.locale === 'fa'
                ? 'دانلود بسته صدای فارسی لغو شد.'
                : 'Persian voice download cancelled.',
            tone: 'info',
            category: 'download',
            dedupeKey: `download-voice-${voiceId}`,
          });
        } else {
          notifyErrorPayload(payload, {
            title: ext.locale === 'fa' ? 'خطا در دانلود صدا' : 'Voice Download Failed',
            category: 'download',
            playSound: true,
            dedupeKey: `download-voice-${voiceId}`,
            action:
              payload.code === 'INSUFFICIENT_DISK_SPACE'
                ? undefined
                : {
                    label: dict.retry,
                    onClick: () => {
                      void get().downloadVoice(voiceId);
                    },
                  },
          });
        }
      }
    },

    cancelVoiceDownload: async (voiceId) => {
      if (!isTauriRuntime()) return;
      const downloadId = get().voiceDownloads[voiceId]?.downloadId ?? `tts-${voiceId}`;
      await api.cancelDownload(downloadId).catch(() => {});
    },

    removeVoice: async (voiceId) => {
      if (!isTauriRuntime()) return;
      const ext = readTtsSettings();
      try {
        await api.removeTtsVoice(voiceId);
        await get().refreshStatus();
        notify({
          message:
            ext.locale === 'fa' ? 'بسته صدای فارسی حذف شد.' : 'Persian voice removed.',
          tone: 'info',
          category: 'tts',
        });
      } catch (err) {
        notifyErrorPayload(extractErrorPayload(err), { category: 'tts' });
      }
    },

    speakMessage: async (messageId, text) => {
      const ext = readTtsSettings();
      const dict = getDict(ext.locale);

      if (!isTauriRuntime()) {
        notify({
          message:
            ext.locale === 'fa'
              ? 'پخش صدای محلی ONNX در نسخه دسکتاپ ویندوز فعال است.'
              : 'Local ONNX Persian voice playback runs in the desktop Tauri app.',
          tone: 'info',
          category: 'tts',
          dedupeKey: 'tts-preview-info',
        });
        return;
      }

      const { selectedVoiceId, speed, announceCodeBlocks, activeMessageId } = get();
      const qState = ttsAudioQueue.getState();
      if (
        activeMessageId === messageId &&
        (qState.isPlaying || qState.isSynthesizing || qState.isPaused)
      ) {
        await get().stopPlayback();
        return;
      }

      await get().stopPlayback();
      const pendingToken = `pending-${Date.now()}`;
      ttsAudioQueue.beginSession(pendingToken);
      set({ activeMessageId: messageId });

      try {
        const binaryOverride = useSettingsStore.getState().piperBinaryOverride || null;
        let receivedAnyChunk = false;
        let receivedFinal = false;

        const sessionId = await api.speakTextStream(
          {
            text,
            voiceId: selectedVoiceId,
            speed,
            announceCodeBlocks,
            binaryOverride,
          },
          (chunk) => {
            receivedAnyChunk = true;
            if (chunk.isFinal) receivedFinal = true;
            set((s) =>
              s.activeSessionId === chunk.sessionId
                ? s
                : { activeSessionId: chunk.sessionId },
            );
            ttsAudioQueue.enqueue({
              sessionId: chunk.sessionId,
              sentenceIndex: chunk.sentenceIndex,
              totalSentences: chunk.totalSentences,
              sentenceText: chunk.sentenceText,
              wavBase64: chunk.wavBase64,
              durationMs: chunk.durationMs,
              isFinal: chunk.isFinal,
              // Pass Piper's synthesis speed so WebAudio plays at 1.0x pitch (#66 #15)
              synthesizedSpeed: speed,
            });
          },
        );

        set({ activeSessionId: sessionId });
        if (!receivedFinal) {
          ttsAudioQueue.markSessionComplete(receivedAnyChunk ? sessionId : pendingToken);
        }
      } catch (err) {
        ttsAudioQueue.stop();
        set({ activeMessageId: null, activeSessionId: null });
        const payload = extractErrorPayload(err);
        if (
          payload.code === 'TTS_VOICE_NOT_INSTALLED' ||
          payload.code === 'TTS_BINARY_NOT_FOUND'
        ) {
          notifyErrorPayload(payload, {
            title: dict.persianVoice,
            tone: 'warning',
            category: 'tts',
            playSound: true,
            dedupeKey: `tts-err-${payload.code}`,
          });
          useSettingsStore.getState().setActiveModal('voices');
        } else if (payload.code !== 'CANCELLED') {
          notifyErrorPayload(payload, {
            title: dict.persianVoice,
            category: 'tts',
            playSound: true,
            dedupeKey: `tts-err-${payload.code}`,
            action: {
              label: dict.retry,
              onClick: () => {
                void get().speakMessage(messageId, text);
              },
            },
          });
        }
      }
    },

    pausePlayback: async () => {
      await ttsAudioQueue.pause();
    },

    resumePlayback: async () => {
      await ttsAudioQueue.resume();
    },

    stopPlayback: async () => {
      const sid = get().activeSessionId;
      ttsAudioQueue.stop();
      set({ activeMessageId: null, activeSessionId: null });
      if (isTauriRuntime()) {
        await api.stopTts(sid).catch(() => {});
      }
    },
  };
});
