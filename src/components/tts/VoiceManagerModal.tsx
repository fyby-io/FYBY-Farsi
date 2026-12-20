import { useEffect, useState } from 'react';

import { SwitchField } from '@/components/brand/SwitchField';
import { DialogTabs } from '@/components/dialogs/DialogTabs';
import { desktopActionAvailable } from '@/components/dialogs/desktopAction';
import { StudioDialog, useDialogPresence } from '@/components/dialogs/StudioDialog';
import { useDialogCopy } from '@/components/dialogs/useDialogCopy';
import {
  CheckIcon,
  CloseIcon,
  DownloadIcon,
  MicIcon,
  PackArtwork,
  PlayIcon,
  StopIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { getDict } from '@/lib/i18n';
import { formatDigits } from '@/lib/persian';
import { isTauriRuntime } from '@/lib/tauri';
import { useSettingsStore } from '@/stores/settingsStore';
import { type SttLanguage, useSttStore } from '@/stores/sttStore';
import { useTtsStore } from '@/stores/ttsStore';

type VoiceTab = 'tts' | 'stt';
const SPEED_PRESETS = [0.8, 0.9, 1.0, 1.15, 1.3, 1.5] as const;
const STT_LANG_OPTIONS: ReadonlyArray<{ id: SttLanguage; fa: string; en: string }> = [
  { id: 'fa', fa: 'فارسی', en: 'Persian (FA)' },
  { id: 'auto', fa: 'تشخیص خودکار', en: 'Auto-Detect' },
  { id: 'en', fa: 'انگلیسی', en: 'English (EN)' },
];

export function VoiceManagerModal() {
  const copy = useDialogCopy();
  const activeModal = useSettingsStore((s) => s.activeModal);
  const present = useDialogPresence(activeModal, 'voices');
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const confirmBeforeDelete = useSettingsStore((s) => s.confirmBeforeDelete);
  const requestConfirm = useSettingsStore((s) => s.requestConfirm);
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);

  const status = useTtsStore((s) => s.status);
  const selectedVoiceId = useTtsStore((s) => s.selectedVoiceId);
  const setSelectedVoiceId = useTtsStore((s) => s.setSelectedVoiceId);
  const speed = useTtsStore((s) => s.speed);
  const setSpeed = useTtsStore((s) => s.setSpeed);
  const autoSpeak = useTtsStore((s) => s.autoSpeak);
  const setAutoSpeak = useTtsStore((s) => s.setAutoSpeak);
  const announceCodeBlocks = useTtsStore((s) => s.announceCodeBlocks);
  const setAnnounceCodeBlocks = useTtsStore((s) => s.setAnnounceCodeBlocks);
  const voiceDownloads = useTtsStore((s) => s.voiceDownloads);
  const downloadVoice = useTtsStore((s) => s.downloadVoice);
  const cancelVoiceDownload = useTtsStore((s) => s.cancelVoiceDownload);
  const removeVoice = useTtsStore((s) => s.removeVoice);
  const speakMessage = useTtsStore((s) => s.speakMessage);

  const sttStatus = useSttStore((s) => s.status);
  const sttSelectedModelId = useSttStore((s) => s.selectedModelId);
  const setSttSelectedModelId = useSttStore((s) => s.setSelectedModelId);
  const sttLanguage = useSttStore((s) => s.language);
  const setSttLanguage = useSttStore((s) => s.setLanguage);
  const sttEngineDownload = useSttStore((s) => s.engineDownload);
  const sttModelDownloads = useSttStore((s) => s.modelDownloads);
  const hydrateStt = useSttStore((s) => s.hydrate);
  const installWhisperEngine = useSttStore((s) => s.installEngine);
  const downloadSttModel = useSttStore((s) => s.downloadModel);
  const removeSttModel = useSttStore((s) => s.removeModel);

  const [voiceTab, setVoiceTab] = useState<VoiceTab>('tts');

  const isOpen = activeModal === 'voices';
  const dict = getDict(locale);
  const isEn = locale === 'en';
  const displayNumerals = isEn ? 'latin' : numerals;

  useEffect(() => {
    if (isOpen) {
      void hydrateStt();
    }
  }, [hydrateStt, isOpen]);

  if (!present) return null;

  const voices = status?.voices ?? [];
  const installedCount = voices.filter((v) => v.installed).length;

  const handleRemoveVoice = (voiceId: string, voiceName: string) => {
    if (!desktopActionAvailable()) return;
    if (confirmBeforeDelete) {
      requestConfirm({
        title: isEn ? 'Remove Persian Voice Pack' : 'حذف بسته صدای فارسی',
        description: isEn
          ? `Remove installed voice pack “${voiceName}” from local storage?`
          : `آیا می‌خواهید بسته صدای «${voiceName}» را از حافظه محلی حذف کنید؟`,
        confirmLabel: dict.delete,
        cancelLabel: dict.cancel,
        tone: 'danger',
        onConfirm: () => removeVoice(voiceId),
      });
    } else {
      void removeVoice(voiceId);
    }
  };

  return (
    <StudioDialog
      titleId="fyby-voices-modal-title"
      width="medium"
      trapFocus
      guardOverlayDismiss
      guardImeEscape
      cornerOrnamentSize={30}
      onDismiss={() => setActiveModal(null)}
    >
      {/* Header */}
      <div className="fyby-dialog-heading relative flex items-start justify-between gap-4 px-6 py-4.5">
        <div className="flex min-w-0 items-center gap-3.5">
          <PackArtwork name="voice" size={48} framed rounded="2xl" />
          <div className="min-w-0">
            <h2
              tabIndex={-1}
              id="fyby-voices-modal-title"
              className="text-base font-bold tracking-tight text-ink-primary"
            >
              {locale === 'fa' ? 'گفتار و شنیدار فارسی' : 'Persian Voice (TTS & STT)'}
            </h2>
            <p className="mt-0.5 text-xs text-ink-secondary">
              {locale === 'fa'
                ? 'خوانش آفلاین با Piper و دیکته صوتی آفلاین با whisper.cpp'
                : 'Offline speech playback (Piper) and voice dictation (whisper.cpp).'}
            </p>
          </div>
        </div>
        <button
          type="button"
          onClick={() => setActiveModal(null)}
          aria-label={copy('بستن پنجره مدیریت صدای فارسی', 'Close voice settings')}
          className="fyby-ghost-btn shrink-0 rounded-xl p-2 text-ink-secondary"
        >
          <CloseIcon size={18} />
        </button>
      </div>

      <DialogTabs
        id="fyby-voice-tabs"
        label={isEn ? 'Voice sections' : 'بخش‌های گفتار و شنیدار'}
        selected={voiceTab}
        onChange={setVoiceTab}
        tabs={[
          {
            value: 'tts',
            label: <span>{isEn ? 'Read Aloud (TTS · Piper)' : 'گفتار خروجی (TTS · Piper)'}</span>,
          },
          {
            value: 'stt',
            label: (
              <span className="inline-flex items-center gap-1.5">
                <MicIcon size={13} />
                <span>
                  {isEn ? 'Voice Input (STT · Whisper)' : 'شنیدار و دیکته (STT · Whisper)'}
                </span>
              </span>
            ),
          },
        ]}
      />

      <div className="flex-1 space-y-5 overflow-y-auto bg-canvas/40 p-6">
        {voiceTab === 'stt' ? (
          <div className="space-y-4">
            {/* Whisper Engine Card */}
            <section className="fyby-card space-y-2.5 rounded-2xl p-4 text-xs">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <h3 className="font-bold text-gold">
                    {copy(
                      'موتور دیکته آفلاین (whisper.cpp)',
                      'Offline Dictation Engine (whisper.cpp)',
                    )}
                  </h3>
                  <p className="mt-0.5 font-medium text-ink-primary">
                    {sttStatus?.binaryFound
                      ? copy(
                          'موتور whisper-cli همراه برنامه نصب و آماده است.',
                          'Bundled whisper-cli engine is installed and ready.',
                        )
                      : copy(
                          'موتور whisper-cli یافت نشد (نصب دستی/خودکار در دسترس است).',
                          'whisper-cli binary was not found (auto-install fallback available).',
                        )}
                  </p>
                </div>
                {!sttStatus?.binaryFound && (
                  <button
                    type="button"
                    disabled={sttEngineDownload !== null}
                    onClick={() => void installWhisperEngine()}
                    className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold disabled:opacity-50"
                  >
                    <DownloadIcon size={14} />
                    <span>
                      {sttEngineDownload
                        ? `${formatDigits(sttEngineDownload.percent.toFixed(0), displayNumerals)}%`
                        : copy('نصب خودکار whisper.cpp', 'Install whisper.cpp')}
                    </span>
                  </button>
                )}
              </div>
              {sttStatus?.binaryPath && (
                <bdi dir="ltr" className="block break-all font-mono text-ui-11 text-ink-muted">
                  {sttStatus.binaryPath}
                </bdi>
              )}
              {sttEngineDownload && (
                <div className="fyby-progress-track h-2 w-full rounded-full">
                  <div
                    className="fyby-progress-fill h-full rounded-full"
                    style={{ width: `${Math.min(100, Math.max(0, sttEngineDownload.percent))}%` }}
                  />
                </div>
              )}
            </section>

            {/* Dictation Language Selector */}
            <section className="fyby-card space-y-3 rounded-2xl p-4 text-xs">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                  <h3 className="font-bold text-gold">
                    {copy('زبان تشخیص گفتار', 'Dictation Language')}
                  </h3>
                  <p className="mt-0.5 text-ui-11 text-ink-secondary">
                    {copy(
                      'حالت «فارسی» بهترین دقت را روی اصطلاحات و نیم‌فاصله فارسی دارد؛ «تشخیص خودکار» برای دوزبانه مناسب است.',
                      'Persian gives highest Farsi accuracy; Auto-Detect switches seamlessly between Persian and English.',
                    )}
                  </p>
                </div>
                <div className="fyby-segmented-control rounded-xl">
                  {STT_LANG_OPTIONS.map((opt) => {
                    const active = sttLanguage === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        data-stt-lang={opt.id}
                        aria-pressed={active}
                        data-active={active ? 'true' : undefined}
                        onClick={() => setSttLanguage(opt.id)}
                        className="fyby-segmented-tab rounded-lg px-2.5 py-1 text-ui-11 font-semibold"
                      >
                        {isEn ? opt.en : opt.fa}
                      </button>
                    );
                  })}
                </div>
              </div>
            </section>

            {/* Curated Whisper GGML Models */}
            <section className="space-y-2.5">
              <div className="flex items-center justify-between px-1">
                <h3 className="text-xs font-bold text-gold">
                  {copy(
                    'مدل‌های آفلاین Whisper (پشتیبانی فارسی)',
                    'Offline Whisper Models (Persian-Ready)',
                  )}
                </h3>
              </div>
              {(sttStatus?.models ?? []).map((model) => {
                const dl = sttModelDownloads[model.id];
                const isSelected = sttSelectedModelId === model.id && model.installed;
                const sizeMb = Math.round(model.approxSizeBytes / (1024 * 1024));
                return (
                  <div
                    key={model.id}
                    data-stt-model={model.id}
                    className="fyby-card rounded-2xl p-4 text-xs"
                  >
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="min-w-0 flex-1 space-y-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="font-bold text-ink-primary">
                            {isEn ? model.name : model.displayNameFa}
                          </span>
                          {model.recommended && (
                            <span className="fyby-gold-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                              {copy('پیشنهادی', 'Recommended')}
                            </span>
                          )}
                          <span className="fyby-tabular-nums text-ui-10-5 text-ink-muted">
                            ~{formatDigits(sizeMb, displayNumerals)} MB
                          </span>
                        </div>
                        <p className="leading-relaxed text-ink-secondary">
                          {isEn ? model.descriptionEn : model.descriptionFa}
                        </p>
                      </div>

                      <div className="flex shrink-0 items-center gap-2">
                        {model.installed ? (
                          <>
                            <button
                              type="button"
                              onClick={() => setSttSelectedModelId(model.id)}
                              className={`inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs font-semibold ${
                                isSelected
                                  ? 'fyby-teal-btn'
                                  : 'fyby-ghost-btn border border-border-subtle'
                              }`}
                            >
                              {isSelected && <CheckIcon size={13} />}
                              <span>
                                {isSelected ? copy('فعال', 'Active') : copy('انتخاب', 'Select')}
                              </span>
                            </button>
                            <button
                              type="button"
                              onClick={() => void removeSttModel(model.id)}
                              aria-label={dict.delete}
                              title={dict.delete}
                              className="fyby-ghost-btn inline-flex h-8 w-8 items-center justify-center rounded-xl text-ink-muted hover:text-ruby-bright"
                            >
                              <TrashIcon size={14} />
                            </button>
                          </>
                        ) : (
                          <button
                            type="button"
                            disabled={Boolean(dl)}
                            onClick={() => void downloadSttModel(model.id)}
                            className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold disabled:opacity-50"
                          >
                            <DownloadIcon size={14} />
                            <span>
                              {dl
                                ? `${formatDigits(dl.percent.toFixed(0), displayNumerals)}%`
                                : copy('دانلود مدل', 'Download')}
                            </span>
                          </button>
                        )}
                      </div>
                    </div>

                    {dl && (
                      <div className="fyby-inset-well mt-3 space-y-1.5 rounded-xl p-2.5">
                        <div className="flex items-center justify-between text-ui-10">
                          <span className="font-semibold text-turquoise-bright">
                            {copy('در حال دانلود مدل Whisper…', 'Downloading Whisper model…')}
                          </span>
                          <span className="fyby-tabular-nums font-bold text-gold-bright">
                            {formatDigits(`${dl.percent.toFixed(0)}%`, displayNumerals)}
                          </span>
                        </div>
                        <div className="fyby-progress-track h-2 w-full rounded-full">
                          <div
                            className="fyby-progress-fill h-full rounded-full"
                            style={{ width: `${Math.min(100, Math.max(0, dl.percent))}%` }}
                          />
                        </div>
                      </div>
                    )}
                  </div>
                );
              })}
            </section>
          </div>
        ) : (
          <>
            <section className="fyby-card space-y-1 rounded-2xl p-4 text-xs">
              <h3 className="font-bold text-gold">{copy('موتور خوانش', 'Speech engine')}</h3>
              <p className="font-medium text-ink-primary">
                {!isTauriRuntime()
                  ? copy(
                      'برای دسترسی به بسته‌های صدا، برنامهٔ دسکتاپ را باز کنید.',
                      'Open the desktop app to access local voice packs.',
                    )
                  : !status
                    ? copy('در حال بررسی موتور…', 'Checking the speech engine…')
                    : status.binaryFound
                      ? copy(
                          `موتور ${status.engineName} آماده است`,
                          `${status.engineName} is ready`,
                        )
                      : copy('فایل piper.exe پیدا نشد.', 'Piper was not found.')}
              </p>
              {isTauriRuntime() && status && !status.binaryFound && (
                <p className="leading-relaxed text-ink-secondary">
                  {copy(
                    'ابزار نصب را اجرا کنید یا مسیر piper.exe را در تنظیمات سخت‌افزار وارد کنید.',
                    'Run the setup script or enter the path to piper.exe in hardware settings.',
                  )}{' '}
                  <bdi dir="ltr" className="font-mono">
                    scripts/fetch-sidecars.ps1
                  </bdi>
                </p>
              )}
              {isTauriRuntime() && status?.ttsDir && (
                <bdi dir="ltr" className="block break-all font-mono text-ink-secondary">
                  {status.ttsDir}
                </bdi>
              )}
            </section>

            {/* Playback Preferences */}
            <section className="fyby-card space-y-4 rounded-2xl p-4.5">
              <div className="flex items-center gap-2.5">
                <h3 className="text-xs font-bold text-gold">
                  {copy('تنظیمات پخش و سرعت گفتار', 'Playback')}
                </h3>
                <div className="fyby-gold-rule-start" />
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <SwitchField
                  className="fyby-inset-well gap-3 rounded-xl px-3.5 py-3 text-xs"
                  label={copy('حالت خوانش خودکار (Auto-Speak)', 'Read responses aloud')}
                  description={copy(
                    'خواندن جمله‌به‌جمله پاسخ مدل هم‌زمان با نگارش',
                    'Read each sentence as the model writes.',
                  )}
                  checked={autoSpeak}
                  onCheckedChange={setAutoSpeak}
                />

                <SwitchField
                  className="fyby-inset-well gap-3 rounded-xl px-3.5 py-3 text-xs"
                  label={copy('اعلام کوتاه بلوک‌های کد', 'Announce code blocks')}
                  description={copy(
                    'به‌جای خواندن کد خام، عبارت «قطعه کد» خوانده شود',
                    'Say “code block” in place of the code.',
                  )}
                  checked={announceCodeBlocks}
                  onCheckedChange={setAnnounceCodeBlocks}
                />
              </div>

              {/* Speed Slider + Quick Presets */}
              <div className="voice-speed fyby-inset-well space-y-2.5 rounded-xl px-3.5 py-3">
                <div className="voice-speed-layout text-xs">
                  <span className="font-medium text-ink-secondary">
                    {copy('سرعت گفتار', 'Speech speed')}
                  </span>
                  {/* biome-ignore lint/a11y/useSemanticElements: preserve div role="group" for .fyby-segmented-control flex styling across WebKit */}
                  <div
                    role="group"
                    aria-label={copy('سرعت‌های پیش‌فرض گفتار', 'Preset speech speeds')}
                    className="voice-speed-presets fyby-segmented-control flex-wrap rounded-lg"
                  >
                    {SPEED_PRESETS.map((sp) => {
                      const active = Math.abs(speed - sp) < 0.01;
                      return (
                        <button
                          key={sp}
                          type="button"
                          dir="ltr"
                          aria-pressed={active}
                          data-active={active ? 'true' : undefined}
                          onClick={() => setSpeed(sp)}
                          className="fyby-segmented-tab fyby-tabular-nums bidi-ltr-isolate rounded-md px-2 py-0.5 text-ui-10 font-semibold"
                        >
                          {formatDigits(`${sp === 1 ? '1.0' : sp}×`, displayNumerals)}
                        </button>
                      );
                    })}
                  </div>
                  <span
                    dir="ltr"
                    className="voice-speed-current fyby-gold-pill fyby-tabular-nums bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono font-bold"
                  >
                    {formatDigits(`${speed.toFixed(2)}×`, displayNumerals)}
                  </span>
                </div>
                <input
                  type="range"
                  min={0.8}
                  max={1.5}
                  step={0.05}
                  value={speed}
                  aria-valuetext={formatDigits(`${speed.toFixed(2)}×`, displayNumerals)}
                  onChange={(e) => setSpeed(Number(e.target.value))}
                  aria-label={copy('تنظیم دقیق سرعت گفتار', 'Adjust speech speed')}
                  className="w-full"
                />
              </div>
            </section>

            {/* Voice Pack List */}
            <div className="space-y-3">
              <div className="flex items-center gap-2.5">
                <h3 className="text-xs font-bold text-gold">
                  {copy('بسته‌های صدای فارسی (ONNX)', 'Persian voice packs')}
                </h3>
                <span className="fyby-teal-pill fyby-tabular-nums rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                  {formatDigits(installedCount, displayNumerals)} {copy('از', 'of')}{' '}
                  {formatDigits(voices.length, displayNumerals)} {copy('نصب‌شده', 'installed')}
                </span>
                <div className="fyby-gold-rule-start" />
              </div>

              {voices.length === 0 && (
                <p className="fyby-inset-well rounded-xl px-4 py-3 text-sm text-ink-secondary">
                  {copy('هیچ بستهٔ صدایی در دسترس نیست.', 'No voice packs are available.')}
                </p>
              )}
              {voices.map((voice) => {
                const dl = voiceDownloads[voice.id];
                const isSelected = selectedVoiceId === voice.id;
                const isActiveInstalled = isSelected && voice.installed;
                const clampedPercent = dl ? Math.min(100, Math.max(0, dl.percent)) : 0;

                return (
                  <div
                    key={voice.id}
                    className={`fyby-card relative overflow-hidden rounded-2xl p-4.5 transition-[border-color,box-shadow] duration-200 ${
                      isActiveInstalled
                        ? 'border-turquoise-bright/70 ring-1 ring-turquoise-bright/20'
                        : ''
                    }`}
                  >
                    {isActiveInstalled && (
                      <div
                        aria-hidden="true"
                        className="pointer-events-none absolute inset-x-10 top-0 h-[2px] bg-gradient-to-r from-transparent via-turquoise-bright to-transparent opacity-85"
                      />
                    )}

                    <div className="grid min-w-0 gap-4 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-start">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="brand-heading text-sm font-bold text-ink-primary">
                            {copy(voice.nameFa, voice.nameEn)}
                          </span>
                          {isActiveInstalled && (
                            <span
                              data-active="true"
                              className="fyby-teal-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold"
                            >
                              {copy('صدای فعال', 'Current voice')}
                            </span>
                          )}
                          <span className="rounded-md border border-border-subtle bg-surface-elevated px-2 py-0.5 text-ui-10 font-medium text-ink-secondary">
                            {copy(
                              voice.genderFa,
                              voice.genderFa === 'زن'
                                ? 'Female'
                                : voice.genderFa === 'مرد'
                                  ? 'Male'
                                  : voice.genderFa,
                            )}
                          </span>
                          <span
                            dir="ltr"
                            className="fyby-gold-pill bidi-ltr-isolate rounded-md px-2 py-0.5 font-mono text-ui-10 font-semibold"
                          >
                            {voice.id}
                          </span>
                        </div>

                        {locale === 'fa' && (
                          <p className="mt-1.5 text-xs leading-6 text-ink-secondary">
                            {voice.descriptionFa}
                          </p>
                        )}

                        {/* Voice Telemetry */}
                        <div className="mt-2.5 flex flex-wrap items-center gap-2 text-ui-10">
                          <span className="fyby-inset-well fyby-tabular-nums rounded-lg px-2 py-0.5 text-ink-secondary">
                            {copy(
                              `حجم: حدود ${formatDigits(voice.approxSizeMb, numerals)} مگابایت`,
                              `Size: ~${voice.approxSizeMb} MB`,
                            )}
                          </span>
                          <span className="fyby-inset-well fyby-tabular-nums rounded-lg px-2 py-0.5 text-ink-secondary">
                            {copy('نرخ نمونه:', 'Sample rate')}{' '}
                            {copy(
                              `${formatDigits((voice.sampleRate / 1000).toFixed(1), numerals)} کیلوهرتز`,
                              `${(voice.sampleRate / 1000).toFixed(1)} kHz`,
                            )}
                          </span>
                          <span className="fyby-inset-well rounded-lg px-2 py-0.5 text-ink-muted">
                            {copy('کیفیت:', 'Quality')}{' '}
                            {voice.quality === 'low'
                              ? copy('سبک', 'Low')
                              : voice.quality === 'medium'
                                ? copy('متوسط', 'Medium')
                                : voice.quality === 'high'
                                  ? copy('بالا', 'High')
                                  : voice.quality}
                          </span>
                        </div>
                      </div>

                      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                        {voice.installed ? (
                          <>
                            <button
                              type="button"
                              aria-pressed={isSelected}
                              onClick={() => setSelectedVoiceId(voice.id)}
                              className={`inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold ${
                                isSelected
                                  ? 'fyby-teal-btn'
                                  : 'fyby-card-interactive text-ink-primary'
                              }`}
                            >
                              {isSelected && <CheckIcon size={13} />}
                              <span>
                                {isSelected ? copy('فعال', 'Selected') : copy('انتخاب', 'Select')}
                              </span>
                            </button>
                            <button
                              type="button"
                              onClick={() => {
                                setSelectedVoiceId(voice.id);
                                void speakMessage(
                                  `sample-${voice.id}`,
                                  'سلام! من فای بای هستم؛ دستیار هوش مصنوعی فارسی و آفلاین شما.',
                                );
                              }}
                              aria-label={copy(
                                `تست صدای ${voice.nameFa}`,
                                `Preview ${voice.nameEn}`,
                              )}
                              title={copy('تست صدا', 'Preview voice')}
                              className="fyby-teal-pill rounded-xl p-2 active:scale-[0.96]"
                            >
                              <PlayIcon size={14} />
                            </button>
                            <button
                              type="button"
                              onClick={() =>
                                handleRemoveVoice(voice.id, copy(voice.nameFa, voice.nameEn))
                              }
                              aria-label={copy(
                                `حذف بسته صدای ${voice.nameFa}`,
                                `Remove ${voice.nameEn}`,
                              )}
                              title={copy('حذف بسته صدا', 'Remove voice')}
                              className="fyby-ghost-btn rounded-xl border border-border-subtle p-2 text-ink-muted hover:border-ruby-bright/50 hover:bg-ruby-soft"
                            >
                              <TrashIcon size={14} />
                            </button>
                          </>
                        ) : dl ? (
                          <button
                            type="button"
                            onClick={() => void cancelVoiceDownload(voice.id)}
                            aria-label={
                              isEn
                                ? `Cancel download for ${voice.nameEn}`
                                : `توقف دانلود ${voice.nameFa}`
                            }
                            className="fyby-tabular-nums inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/60 bg-ruby-soft px-3 py-1.5 text-xs font-semibold text-ink-primary transition-[transform,background-color,border-color,color] duration-150 hover:border-gold-hairline hover:bg-ruby hover:text-ink-on-accent active:scale-[0.98]"
                          >
                            <StopIcon size={13} />
                            <span>
                              {dict.cancel} (
                              {formatDigits(`${dl.percent.toFixed(0)}%`, displayNumerals)})
                            </span>
                          </button>
                        ) : (
                          <button
                            type="button"
                            onClick={() => {
                              if (desktopActionAvailable()) void downloadVoice(voice.id);
                            }}
                            className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold"
                          >
                            <DownloadIcon size={14} />
                            <span>{copy('دانلود صدا', 'Download voice')}</span>
                          </button>
                        )}
                      </div>
                    </div>

                    {dl && (
                      <div className="fyby-inset-well mt-3.5 space-y-1.5 rounded-xl p-2.5">
                        <div className="flex items-center justify-between text-ui-10">
                          <span className="font-semibold text-turquoise-bright">
                            {dl.stage === 'verifying'
                              ? copy('تأیید بسته ONNX…', 'Verifying ONNX pack…')
                              : copy('در حال دانلود بسته صدا…', 'Downloading voice…')}
                          </span>
                          <span className="fyby-tabular-nums font-bold text-gold-bright">
                            {formatDigits(`${dl.percent.toFixed(0)}%`, displayNumerals)}
                          </span>
                        </div>
                        <div className="fyby-progress-track h-2 w-full rounded-full">
                          <div
                            className="fyby-progress-fill h-full rounded-full"
                            style={{ width: `${clampedPercent}%` }}
                          />
                        </div>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </>
        )}
      </div>
    </StudioDialog>
  );
}
