import { useEffect, useMemo, useRef, useState } from 'react';
import { SwitchField } from '@/components/brand/SwitchField';
import { DialogTabs } from '@/components/dialogs/DialogTabs';
import { desktopActionAvailable } from '@/components/dialogs/desktopAction';
import { PackSearchInput, PackSelect, PackSummary } from '@/components/dialogs/PackFormControls';
import { StudioDialog, useDialogPresence } from '@/components/dialogs/StudioDialog';
import { useDialogCopy } from '@/components/dialogs/useDialogCopy';
import {
  CheckIcon,
  CloseIcon,
  CopyIcon,
  DownloadIcon,
  FolderIcon,
  ImageStudioIcon,
  RefreshIcon,
  SearchIcon,
  StopIcon,
  TrashIcon,
} from '@/components/icons/PersianIcons';
import { getDict } from '@/lib/i18n';
import { formatTimestamp } from '@/lib/jalali';
import { formatDigits, normalizePersianInput } from '@/lib/persian';
import { api, extractErrorPayload, isTauriRuntime, pickImageModelFile } from '@/lib/tauri';
import type { GeneratedImageRecord } from '@/lib/types';
import { useChatStore } from '@/stores/chatStore';
import {
  ASPECT_RATIO_PRESETS,
  IMAGE_PROMPT_EXAMPLES,
  IMAGE_STYLE_PRESETS,
  type ImageStudioTab,
  useImageGenStore,
} from '@/stores/imageGenStore';
import { notify } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

import './ImageStudioModal.css';

function formatBytesCompact(bytes: number, locale: 'fa' | 'en', numerals: 'persian' | 'latin') {
  const numMode = locale === 'en' ? 'latin' : numerals;
  if (bytes >= 1024 * 1024 * 1024) {
    return `${formatDigits((bytes / (1024 * 1024 * 1024)).toFixed(2), numMode)} GB`;
  }
  if (bytes >= 1024 * 1024) {
    return `${formatDigits((bytes / (1024 * 1024)).toFixed(0), numMode)} MB`;
  }
  return `${formatDigits(Math.max(1, Math.round(bytes / 1024)), numMode)} KB`;
}

function formatSpeed(bytesPerSec: number, locale: 'fa' | 'en', numerals: 'persian' | 'latin') {
  const numMode = locale === 'en' ? 'latin' : numerals;
  if (bytesPerSec <= 0) return '';
  if (bytesPerSec >= 1024 * 1024) {
    return `${formatDigits((bytesPerSec / (1024 * 1024)).toFixed(1), numMode)} MB/s`;
  }
  return `${formatDigits(Math.round(bytesPerSec / 1024), numMode)} KB/s`;
}

function GalleryThumb({
  record,
  dataUrl,
  onEnsure,
  onOpen,
}: {
  record: GeneratedImageRecord;
  dataUrl: string | undefined;
  onEnsure: (id: string) => unknown;
  onOpen: (id: string) => void;
}) {
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const requestedRecordIdRef = useRef<string | null>(null);
  const [isVisible, setIsVisible] = useState(() => typeof IntersectionObserver === 'undefined');

  useEffect(() => {
    if (typeof IntersectionObserver === 'undefined') {
      setIsVisible(true);
      return;
    }

    const node = buttonRef.current;
    if (!node) return;

    const observer = new IntersectionObserver(
      (entries) => {
        const latest = entries[entries.length - 1];
        if (latest) {
          setIsVisible(latest.isIntersecting);
        }
      },
      { rootMargin: '200px' },
    );

    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!isVisible) {
      requestedRecordIdRef.current = null;
      return;
    }
    if (requestedRecordIdRef.current === record.id) {
      return;
    }
    requestedRecordIdRef.current = record.id;
    if (!dataUrl) {
      void onEnsure(record.id);
    }
  }, [dataUrl, isVisible, onEnsure, record.id]);

  return (
    <button
      ref={buttonRef}
      type="button"
      onClick={() => onOpen(record.id)}
      className="fyby-imgstudio-gallery-thumb group text-start focus-visible:outline-none"
      aria-label={record.prompt}
    >
      {dataUrl ? (
        <img
          src={dataUrl}
          alt={record.prompt}
          loading="lazy"
          className="transition-transform duration-200 group-hover:scale-[1.03]"
        />
      ) : (
        <div className="flex h-full w-full items-center justify-center text-ink-muted">
          <ImageStudioIcon size={28} className="opacity-45" />
        </div>
      )}
    </button>
  );
}

export function ImageStudioModal() {
  const copy = useDialogCopy();
  const activeModal = useSettingsStore((s) => s.activeModal);
  const present = useDialogPresence(activeModal, 'imagegen');
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const openSettingsTab = useSettingsStore((s) => s.openSettingsTab);
  const confirmBeforeDelete = useSettingsStore((s) => s.confirmBeforeDelete);
  const requestConfirm = useSettingsStore((s) => s.requestConfirm);
  const locale = useSettingsStore((s) => s.locale);
  const calendar = useSettingsStore((s) => s.calendar);
  const numerals = useSettingsStore((s) => s.numerals);

  const activeTab = useImageGenStore((s) => s.activeTab);
  const setActiveTab = useImageGenStore((s) => s.setActiveTab);
  const status = useImageGenStore((s) => s.status);
  const gallery = useImageGenStore((s) => s.gallery);
  const imageDataUrls = useImageGenStore((s) => s.imageDataUrls);
  const selectedImageId = useImageGenStore((s) => s.selectedImageId);
  const setSelectedImageId = useImageGenStore((s) => s.setSelectedImageId);
  const lightboxImageId = useImageGenStore((s) => s.lightboxImageId);
  const setLightboxImageId = useImageGenStore((s) => s.setLightboxImageId);

  const prompt = useImageGenStore((s) => s.prompt);
  const setPrompt = useImageGenStore((s) => s.setPrompt);
  const enhancedPrompt = useImageGenStore((s) => s.enhancedPrompt);
  const setEnhancedPrompt = useImageGenStore((s) => s.setEnhancedPrompt);
  const negativePrompt = useImageGenStore((s) => s.negativePrompt);
  const setNegativePrompt = useImageGenStore((s) => s.setNegativePrompt);
  const stylePreset = useImageGenStore((s) => s.stylePreset);
  const setStylePreset = useImageGenStore((s) => s.setStylePreset);
  const selectedModelId = useImageGenStore((s) => s.selectedModelId);
  const setSelectedModelId = useImageGenStore((s) => s.setSelectedModelId);
  const width = useImageGenStore((s) => s.width);
  const height = useImageGenStore((s) => s.height);
  const setDimensions = useImageGenStore((s) => s.setDimensions);
  const steps = useImageGenStore((s) => s.steps);
  const setSteps = useImageGenStore((s) => s.setSteps);
  const cfgScale = useImageGenStore((s) => s.cfgScale);
  const setCfgScale = useImageGenStore((s) => s.setCfgScale);
  const seed = useImageGenStore((s) => s.seed);
  const setSeed = useImageGenStore((s) => s.setSeed);
  const offloadToCpu = useImageGenStore((s) => s.offloadToCpu);
  const setOffloadToCpu = useImageGenStore((s) => s.setOffloadToCpu);
  const setClipOnCpu = useImageGenStore((s) => s.setClipOnCpu);
  const vaeTiling = useImageGenStore((s) => s.vaeTiling);
  const setVaeTiling = useImageGenStore((s) => s.setVaeTiling);
  const diffusionFa = useImageGenStore((s) => s.diffusionFa);
  const setDiffusionFa = useImageGenStore((s) => s.setDiffusionFa);
  const autoUnloadLlm = useImageGenStore((s) => s.autoUnloadLlm);
  const setAutoUnloadLlm = useImageGenStore((s) => s.setAutoUnloadLlm);
  const customDiffusionPath = useImageGenStore((s) => s.customDiffusionPath);
  const setCustomDiffusionPath = useImageGenStore((s) => s.setCustomDiffusionPath);
  const customVaePath = useImageGenStore((s) => s.customVaePath);
  const setCustomVaePath = useImageGenStore((s) => s.setCustomVaePath);
  const customLlmPath = useImageGenStore((s) => s.customLlmPath);
  const setCustomLlmPath = useImageGenStore((s) => s.setCustomLlmPath);

  const isGenerating = useImageGenStore((s) => s.isGenerating);
  const generationProgress = useImageGenStore((s) => s.generationProgress);
  const isEnhancingPrompt = useImageGenStore((s) => s.isEnhancingPrompt);
  const engineDownload = useImageGenStore((s) => s.engineDownload);
  const modelDownloads = useImageGenStore((s) => s.modelDownloads);

  const hydrate = useImageGenStore((s) => s.hydrate);
  const ensureImageDataUrl = useImageGenStore((s) => s.ensureImageDataUrl);
  const installEngine = useImageGenStore((s) => s.installEngine);
  const cancelEngineInstall = useImageGenStore((s) => s.cancelEngineInstall);
  const downloadModel = useImageGenStore((s) => s.downloadModel);
  const cancelModelDownload = useImageGenStore((s) => s.cancelModelDownload);
  const removeModel = useImageGenStore((s) => s.removeModel);
  const enhancePromptWithLlm = useImageGenStore((s) => s.enhancePromptWithLlm);
  const generate = useImageGenStore((s) => s.generate);
  const cancelGeneration = useImageGenStore((s) => s.cancelGeneration);
  const deleteImage = useImageGenStore((s) => s.deleteImage);
  const exportImage = useImageGenStore((s) => s.exportImage);
  const reuseParameters = useImageGenStore((s) => s.reuseParameters);

  const [galleryQuery, setGalleryQuery] = useState('');
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const isOpen = activeModal === 'imagegen';
  const isEn = locale === 'en';
  const dict = getDict(locale);
  const displayNumerals = isEn ? 'latin' : numerals;

  useEffect(() => {
    if (!isOpen) return;
    void hydrate();
  }, [hydrate, isOpen]);

  // Ensure selected stage image has its PNG data URL loaded
  const selectedCachedDataUrl = selectedImageId ? imageDataUrls[selectedImageId] : undefined;
  useEffect(() => {
    if (isOpen && selectedImageId && !selectedCachedDataUrl) {
      void ensureImageDataUrl(selectedImageId);
    }
  }, [ensureImageDataUrl, isOpen, selectedCachedDataUrl, selectedImageId]);

  // Ensure lightbox image is reloaded if its thumbnail was evicted from the LRU cache
  const lightboxCachedDataUrl = lightboxImageId ? imageDataUrls[lightboxImageId] : undefined;
  useEffect(() => {
    if (isOpen && lightboxImageId && !lightboxCachedDataUrl) {
      void ensureImageDataUrl(lightboxImageId);
    }
  }, [ensureImageDataUrl, isOpen, lightboxCachedDataUrl, lightboxImageId]);
  const filteredGallery = useMemo(() => {
    const q = normalizePersianInput(galleryQuery.trim()).toLocaleLowerCase();
    if (!q) return gallery;
    return gallery.filter((item) => {
      const hay = normalizePersianInput(
        `${item.prompt} ${item.enhancedPrompt ?? ''} ${item.modelId} ${item.seed}`,
      ).toLocaleLowerCase();
      return hay.includes(q);
    });
  }, [gallery, galleryQuery]);

  if (!present) return null;

  const models = status?.models ?? [];
  const installedModels = models.filter((m) => m.installed);
  const hasEngine = Boolean(status?.binaryFound);
  const hasEnginePack = Boolean(status?.enginePack);
  const hasReadyModel =
    installedModels.length > 0 ||
    (selectedModelId === 'custom' && customDiffusionPath.trim().length > 0);
  const stageRecord = gallery.find((g) => g.id === selectedImageId) ?? gallery[0] ?? null;
  const stageDataUrl = stageRecord ? imageDataUrls[stageRecord.id] : undefined;
  const lightboxRecord = lightboxImageId
    ? (gallery.find((g) => g.id === lightboxImageId) ?? null)
    : null;
  const lightboxDataUrl = lightboxRecord ? imageDataUrls[lightboxRecord.id] : undefined;

  const handleCopyPrompt = async (record: GeneratedImageRecord) => {
    const text = record.enhancedPrompt
      ? `${record.prompt}\n\n${record.enhancedPrompt}`
      : record.prompt;
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(record.id);
      window.setTimeout(() => setCopiedId((prev) => (prev === record.id ? null : prev)), 1800);
    } catch {
      notify({
        message: isEn ? 'Unable to copy prompt.' : 'کپی پرامپت ناموفق بود.',
        tone: 'error',
        category: 'system',
      });
    }
  };

  const handleDeleteImage = (record: GeneratedImageRecord) => {
    if (!desktopActionAvailable()) return;
    if (confirmBeforeDelete) {
      requestConfirm({
        title: isEn ? 'Delete Generated Image' : 'حذف تصویر ساخته‌شده',
        description: isEn
          ? 'Permanently delete this PNG image from your local FYBY gallery?'
          : 'آیا می‌خواهید این تصویر را به‌طور دائمی از نگارخانه محلی حذف کنید؟',
        confirmLabel: dict.delete,
        cancelLabel: dict.cancel,
        tone: 'danger',
        onConfirm: () => deleteImage(record.id),
      });
    } else {
      void deleteImage(record.id);
    }
  };

  const handleRemoveModel = (modelId: string, modelName: string) => {
    if (!desktopActionAvailable()) return;
    if (confirmBeforeDelete) {
      requestConfirm({
        title: isEn ? 'Remove Image Model Pack' : 'حذف بسته مدل تصویر',
        description: isEn
          ? `Delete “${modelName}” from local storage? Shared Qwen3-4B & VAE files are removed automatically if no other Z-Image-Turbo variant remains installed.`
          : `آیا می‌خواهید مدل «${modelName}» را از حافظه حذف کنید؟ در صورت نبود نسخه دیگر، فایل‌های مشترک Qwen3-4B و VAE نیز پاک می‌شوند.`,
        confirmLabel: dict.delete,
        cancelLabel: dict.cancel,
        tone: 'danger',
        onConfirm: () => removeModel(modelId),
      });
    } else {
      void removeModel(modelId);
    }
  };

  const handleOpenFolder = (subdir: 'images' | 'image-models') => {
    if (!isTauriRuntime()) {
      notify({
        message: isEn
          ? 'Opening local folders is available in the desktop app.'
          : 'باز کردن پوشه‌های محلی در نسخه دسکتاپ فعال است.',
        tone: 'info',
        category: 'system',
      });
      return;
    }
    void api.openDataDir(subdir).catch((err) => {
      notify({
        message: extractErrorPayload(err).messageFa,
        tone: 'error',
        category: 'system',
      });
    });
  };

  const handleDiscussInChat = async (record: GeneratedImageRecord) => {
    const dataUrl = imageDataUrls[record.id] ?? (await ensureImageDataUrl(record.id));
    if (!dataUrl) {
      notify({
        message: isEn
          ? 'Could not read the image data to attach to chat.'
          : 'خواندن فایل تصویر برای ارسال به گفت‌وگو ناموفق بود.',
        tone: 'error',
        category: 'system',
      });
      return;
    }
    useChatStore.getState().enqueuePendingImage({
      fileName: `fyby-zimage-${record.seed}.png`,
      mimeType: 'image/png',
      dataUrl,
      sizeBytes: record.fileSizeBytes || Math.round((dataUrl.length * 3) / 4),
      width: record.width,
      height: record.height,
    });
    setLightboxImageId(null);
    setActiveModal(null);
    notify({
      message: isEn
        ? 'Attached image to chat composer — ask your vision model about it.'
        : 'تصویر به کادر گفت‌وگو پیوست شد — می‌توانید درباره آن بپرسید.',
      tone: 'success',
      category: 'system',
    });
    window.setTimeout(() => {
      document.getElementById('fyby-composer-input')?.focus();
    }, 60);
  };

  const tabs: ReadonlyArray<{ value: ImageStudioTab; label: React.ReactNode }> = [
    {
      value: 'create',
      label: <span>{isEn ? 'Create' : 'ساخت تصویر'}</span>,
    },
    {
      value: 'gallery',
      label: (
        <span className="inline-flex items-center gap-1.5">
          <span>{isEn ? 'Gallery' : 'نگارخانه'}</span>
          {gallery.length > 0 && (
            <span className="fyby-gold-pill fyby-tabular-nums rounded-full px-1.5 py-0 text-ui-10">
              {formatDigits(gallery.length, displayNumerals)}
            </span>
          )}
        </span>
      ),
    },
    {
      value: 'models',
      label: (
        <span className="inline-flex items-center gap-1.5">
          <span>{isEn ? 'Models & Engine' : 'مدل و موتور'}</span>
          <span
            className={`h-2 w-2 rounded-full ${
              hasEngine && installedModels.length > 0 ? 'bg-turquoise-bright' : 'bg-gold'
            }`}
            aria-hidden="true"
          />
        </span>
      ),
    },
  ];

  return (
    <StudioDialog
      titleId="fyby-imagegen-modal-title"
      width="wide"
      trapFocus
      guardOverlayDismiss
      guardImeEscape
      cornerOrnamentSize={30}
      onBeforeDismiss={() => {
        if (!lightboxImageId) return false;
        setLightboxImageId(null);
        return true;
      }}
      onEscapeCapture={(e) => {
        if (lightboxImageId) {
          e.preventDefault();
          e.stopPropagation();
          setLightboxImageId(null);
        }
      }}
      onDismiss={() => setActiveModal(null)}
    >
      {/* Dialog Header */}
      <div className="fyby-dialog-heading relative flex items-start justify-between gap-4 px-6 py-4">
        <div className="flex min-w-0 items-center gap-3.5">
          <ImageStudioIcon size={46} framed />
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2
                tabIndex={-1}
                id="fyby-imagegen-modal-title"
                className="text-base font-bold tracking-tight text-ink-primary"
              >
                {isEn ? 'Image Studio' : 'استودیو تولید تصویر'}
              </h2>
              <span
                dir="ltr"
                className="fyby-gold-pill bidi-ltr-isolate rounded-full px-2 py-0.5 font-mono text-ui-10 font-semibold"
              >
                Z-Image-Turbo
              </span>
              {status?.engineBackend && (
                <span
                  dir="ltr"
                  className="fyby-teal-pill bidi-ltr-isolate rounded-full px-2 py-0.5 font-mono text-ui-10 font-semibold uppercase"
                >
                  {status.engineBackend}
                </span>
              )}
            </div>
            <p className="mt-0.5 text-xs text-ink-secondary">
              {isEn
                ? '100% offline 8-step diffusion via stable-diffusion.cpp — tuned for Windows & Apple Silicon.'
                : 'تولید تصویر کاملاً آفلاین و سریع در ۸ گام با موتور stable-diffusion.cpp — بهینه برای ویندوز و مک.'}
            </p>
          </div>
        </div>
        <button
          type="button"
          onClick={() => setActiveModal(null)}
          aria-label={copy('بستن استودیو تصویر', 'Close Image Studio')}
          className="fyby-ghost-btn shrink-0 rounded-xl p-2 text-ink-secondary"
        >
          <CloseIcon size={18} />
        </button>
      </div>

      {/* Navigation Tabs */}
      <DialogTabs
        id="fyby-imagegen-tabs"
        label={isEn ? 'Image Studio sections' : 'بخش‌های استودیو تصویر'}
        tabs={tabs}
        selected={activeTab}
        onChange={setActiveTab}
      />

      {/* Scrollable Tab Body */}
      <div
        id="fyby-imagegen-tabs-panel"
        role="tabpanel"
        className="flex-1 overflow-y-auto px-6 py-5"
      >
        {/* ================================================================
            TAB 1: CREATE STUDIO
            ================================================================ */}
        {activeTab === 'create' && (
          <div className="space-y-3.5">
            {(!hasEngine || !hasReadyModel) && (
              <div className="fyby-card fyby-imgstudio-setup-banner flex flex-wrap items-center justify-between gap-3 rounded-2xl border-gold-hairline/75 px-4 py-2.5 text-xs">
                <div className="min-w-0 flex-1">
                  <div className="font-bold text-ink-primary">
                    {!hasEngine
                      ? hasEnginePack
                        ? isEn
                          ? 'One-click setup required: Install offline image engine (sd-cli)'
                          : 'راه‌اندازی اولیه: نصب یک‌کلیکی موتور آفلاین تصویر (sd-cli)'
                        : isEn
                          ? 'Offline image engine (sd-cli) not detected — set a local path in Settings'
                          : 'موتور آفلاین تصویر (sd-cli) یافت نشد — مسیر فایل را در تنظیمات وارد کنید'
                      : isEn
                        ? 'Download Z-Image-Turbo to start generating images offline'
                        : 'برای شروع ساخت تصویر، بسته پیشنهادی Z-Image-Turbo را دانلود کنید'}
                  </div>
                  <p className="mt-0.5 text-ui-11 text-ink-secondary">
                    {!hasEngine && !hasEnginePack
                      ? isEn
                        ? 'No one-click engine download is available on this platform. Place sd-cli in backends/sd/ inside your FYBY data folder or set its path in Settings → Hardware & Remote.'
                        : 'نصب یک‌کلیکی موتور برای این سیستم در دسترس نیست. فایل اجرایی sd-cli را در پوشه backends/sd/ در مسیر داده‌های فای بای قرار دهید یا مسیر آن را در تنظیمات ← سخت‌افزار و سرور مشخص کنید.'
                      : isEn
                        ? 'Zero Python needed. Uses isolated stable-diffusion.cpp binaries + Apache 2.0 Z-Image-Turbo GGUF.'
                        : 'بدون نیاز به پایتون؛ اجرای مستقیم با باینری سبک stable-diffusion.cpp و مدل آزاد Z-Image-Turbo.'}
                  </p>
                </div>
                {!hasEngine && !hasEnginePack ? (
                  <button
                    type="button"
                    id="fyby-imagegen-setup-cta"
                    onClick={() => openSettingsTab('hardware')}
                    className="fyby-teal-btn shrink-0 rounded-xl px-3.5 py-1.5 text-xs font-semibold"
                  >
                    {isEn ? 'Set Path in Settings' : 'تنظیم مسیر در تنظیمات'}
                  </button>
                ) : (
                  <button
                    type="button"
                    id="fyby-imagegen-setup-cta"
                    onClick={() => setActiveTab('models')}
                    className="fyby-teal-btn shrink-0 rounded-xl px-3.5 py-1.5 text-xs font-semibold"
                  >
                    {isEn ? 'Open Models & Engine' : 'تنظیم مدل و موتور'}
                  </button>
                )}
              </div>
            )}

            <div className="fyby-imgstudio-grid">
              {/* LEFT / START COLUMN: Prompt & Parameters */}
              <div className="space-y-3">
                {/* Prompt Box */}
                <section className="fyby-card space-y-2.5 rounded-2xl p-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <label htmlFor="fyby-img-prompt" className="text-xs font-bold text-ink-primary">
                      {isEn
                        ? 'Visual Prompt (Persian or English)'
                        : 'توصیف تصویر (فارسی یا انگلیسی)'}
                    </label>
                    <button
                      type="button"
                      id="fyby-img-enhance-btn"
                      disabled={isEnhancingPrompt || isGenerating || !prompt.trim()}
                      onClick={() => void enhancePromptWithLlm()}
                      className="fyby-teal-btn inline-flex items-center gap-1.5 rounded-xl px-2.5 py-1 text-ui-11 font-semibold disabled:opacity-45"
                    >
                      <span>
                        {isEnhancingPrompt
                          ? isEn
                            ? 'Refining…'
                            : 'در حال بهبود…'
                          : isEn
                            ? 'Enhance / Translate with AI'
                            : 'تقویت و ترجمه با هوش مصنوعی'}
                      </span>
                    </button>
                  </div>

                  <textarea
                    id="fyby-img-prompt"
                    dir="auto"
                    rows={3}
                    value={prompt}
                    onChange={(e) => setPrompt(e.target.value)}
                    onKeyDown={(e) => {
                      if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !isGenerating) {
                        e.preventDefault();
                        void generate();
                      }
                    }}
                    placeholder={
                      isEn
                        ? 'Describe the scene, lighting, mood, or materials… (Ctrl+Enter to generate)'
                        : 'صحنه، نورپردازی، فضا یا سبک دلخواه خود را بنویسید… (مثلاً: حیاط سنتی کاشان در غروب با حوض فیروزه‌ای)'
                    }
                    className="fyby-inset-well w-full resize-none rounded-xl px-3 py-2.5 text-xs leading-relaxed text-ink-primary placeholder:text-ink-muted focus:outline-none"
                  />

                  {/* Curated Persian & architectural quick starters */}
                  {!prompt.trim() && (
                    <div className="space-y-1.5">
                      <div className="text-ui-10-5 font-medium text-ink-muted">
                        {isEn ? 'Quick inspirations:' : 'ایده‌های آماده برای شروع:'}
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {IMAGE_PROMPT_EXAMPLES.map((ex) => (
                          <button
                            key={ex.titleEn}
                            type="button"
                            onClick={() => {
                              setPrompt(isEn ? ex.promptEn : ex.promptFa);
                              setEnhancedPrompt('');
                              setStylePreset(ex.style);
                            }}
                            className="fyby-imgstudio-chip"
                          >
                            {isEn ? ex.titleEn : ex.titleFa}
                          </button>
                        ))}
                      </div>
                    </div>
                  )}

                  {/* Enhanced / Translated Visual Prompt Preview */}
                  {enhancedPrompt && (
                    <div className="fyby-inset-well space-y-1.5 rounded-xl p-2.5">
                      <div className="flex items-center justify-between gap-2 text-ui-10-5">
                        <span className="font-semibold text-gold">
                          {isEn
                            ? 'AI-Refined Prompt (sent to Z-Image-Turbo)'
                            : 'پرامپت بصری بهینه‌شده (ارسال به Z-Image-Turbo)'}
                        </span>
                        <button
                          type="button"
                          onClick={() => setEnhancedPrompt('')}
                          className="text-ui-10-5 text-ink-muted hover:text-ink-primary"
                        >
                          {isEn ? 'Clear' : 'پاک کردن'}
                        </button>
                      </div>
                      <textarea
                        dir="ltr"
                        rows={3}
                        value={enhancedPrompt}
                        onChange={(e) => setEnhancedPrompt(e.target.value)}
                        className="bidi-ltr-isolate w-full resize-none rounded-lg bg-transparent px-1.5 py-1 text-ui-11 leading-relaxed text-ink-secondary focus:outline-none"
                      />
                    </div>
                  )}
                </section>

                {/* Style & Aspect Ratio Card */}
                <section className="fyby-card space-y-3.5 rounded-2xl p-4">
                  <div className="space-y-2">
                    <div className="text-xs font-bold text-ink-primary">
                      {isEn ? 'Art Direction Style' : 'سبک هنری'}
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {IMAGE_STYLE_PRESETS.map((preset) => (
                        <button
                          key={preset.id}
                          type="button"
                          data-style-preset={preset.id}
                          data-active={stylePreset === preset.id ? 'true' : undefined}
                          aria-pressed={stylePreset === preset.id}
                          onClick={() => setStylePreset(preset.id)}
                          className="fyby-imgstudio-chip"
                        >
                          {isEn ? preset.labelEn : preset.labelFa}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="space-y-2">
                    <div className="flex items-center justify-between text-xs">
                      <span className="font-bold text-ink-primary">
                        {isEn ? 'Aspect Ratio & Resolution' : 'نسبت تصویر و ابعاد'}
                      </span>
                      <span
                        dir="ltr"
                        className="fyby-tabular-nums bidi-ltr-isolate font-mono text-ui-11 text-gold"
                      >
                        {formatDigits(width, displayNumerals)} ×{' '}
                        {formatDigits(height, displayNumerals)}
                      </span>
                    </div>
                    <div className="grid grid-cols-3 gap-1.5 sm:grid-cols-6">
                      {ASPECT_RATIO_PRESETS.map((preset) => {
                        const active = width === preset.width && height === preset.height;
                        return (
                          <button
                            key={preset.id}
                            type="button"
                            data-aspect-ratio={preset.id}
                            data-active={active ? 'true' : undefined}
                            aria-pressed={active}
                            onClick={() => setDimensions(preset.width, preset.height)}
                            className="fyby-imgstudio-ratio-btn"
                          >
                            <span
                              dir="ltr"
                              className="bidi-ltr-isolate font-mono text-ui-11 font-bold"
                            >
                              {preset.ratioLabel}
                            </span>
                            <span className="text-ui-10 opacity-80">
                              {isEn ? preset.labelEn : preset.labelFa}
                            </span>
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* Active Model Selector */}
                  <div className="space-y-1.5">
                    <label
                      htmlFor="fyby-img-model-select"
                      className="block text-xs font-bold text-ink-primary"
                    >
                      {isEn ? 'Diffusion Model' : 'مدل تولید تصویر'}
                    </label>
                    <PackSelect
                      id="fyby-img-model-select"
                      value={selectedModelId}
                      onChange={(e) => setSelectedModelId(e.target.value)}
                      className="fyby-inset-well w-full rounded-xl px-3 py-2 text-xs text-ink-primary outline-none"
                    >
                      {models.map((m) => (
                        <option key={m.id} value={m.id} className="bg-surface text-ink-primary">
                          {isEn ? m.name : m.displayNameFa}{' '}
                          {m.installed
                            ? isEn
                              ? '— Installed'
                              : '— نصب‌شده'
                            : isEn
                              ? '— Not downloaded'
                              : '— نیاز به دانلود'}
                        </option>
                      ))}
                      <option value="custom" className="bg-surface text-ink-primary">
                        {isEn
                          ? 'Custom Local GGUF / Safetensors…'
                          : 'مدل محلی سفارشی (GGUF / Safetensors)…'}
                      </option>
                    </PackSelect>
                  </div>
                </section>

                {/* Collapsible Advanced Controls & VRAM Tuning */}
                <details className="fyby-card rounded-2xl p-4 text-xs">
                  <PackSummary className="cursor-pointer select-none font-bold text-ink-primary">
                    {isEn
                      ? 'Advanced Controls & VRAM Optimization'
                      : 'تنظیمات پیشرفته و بهینه‌سازی حافظه (VRAM)'}
                  </PackSummary>
                  <div className="mt-3.5 space-y-3.5">
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      <div>
                        <div className="mb-1 flex items-center justify-between text-ui-11">
                          <span className="font-medium text-ink-secondary">
                            {isEn ? 'Steps (Z-Image-Turbo: 8)' : 'تعداد گام‌ها (پیشنهادی: ۸)'}
                          </span>
                          <span className="fyby-gold-pill fyby-tabular-nums rounded-full px-2 py-0.5 text-ui-10 font-bold">
                            {formatDigits(steps, displayNumerals)}
                          </span>
                        </div>
                        <input
                          id="fyby-img-steps-slider"
                          type="range"
                          min={4}
                          max={20}
                          step={1}
                          value={steps}
                          onChange={(e) => setSteps(Number(e.target.value))}
                          className="w-full"
                        />
                      </div>

                      <div>
                        <div className="mb-1 flex items-center justify-between text-ui-11">
                          <span className="font-medium text-ink-secondary">
                            {isEn ? 'CFG Guidance (Turbo: 1.0)' : 'ضریب CFG (پیشنهادی: ۱٫۰)'}
                          </span>
                          <span className="fyby-gold-pill fyby-tabular-nums rounded-full px-2 py-0.5 text-ui-10 font-bold">
                            {formatDigits(cfgScale.toFixed(1), displayNumerals)}
                          </span>
                        </div>
                        <input
                          id="fyby-img-cfg-slider"
                          type="range"
                          min={1.0}
                          max={7.0}
                          step={0.5}
                          value={cfgScale}
                          onChange={(e) => setCfgScale(Number(e.target.value))}
                          className="w-full"
                        />
                      </div>
                    </div>

                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      <div>
                        <label
                          htmlFor="fyby-img-seed"
                          className="mb-1 block text-ui-11 font-medium text-ink-secondary"
                        >
                          {isEn ? 'Seed (-1 = Random)' : 'بذر تصادفی (Seed؛ ۱- = تصادفی)'}
                        </label>
                        <div className="flex items-center gap-1.5">
                          <input
                            id="fyby-img-seed"
                            type="number"
                            dir="ltr"
                            value={seed}
                            onChange={(e) => setSeed(Number(e.target.value))}
                            className="fyby-inset-well bidi-ltr-isolate min-w-0 flex-1 rounded-xl px-2.5 py-1.5 font-mono text-xs text-ink-primary outline-none"
                          />
                          <button
                            type="button"
                            onClick={() => setSeed(-1)}
                            title={isEn ? 'Random seed' : 'بذر تصادفی'}
                            className="fyby-ghost-btn shrink-0 rounded-xl border border-border-subtle px-2.5 py-1.5 text-ui-11"
                          >
                            {isEn ? 'Random' : 'تصادفی'}
                          </button>
                        </div>
                      </div>

                      <div>
                        <label
                          htmlFor="fyby-img-negative"
                          className="mb-1 block text-ui-11 font-medium text-ink-secondary"
                        >
                          {isEn ? 'Negative Prompt (Optional)' : 'پرامپت منفی (اختیاری)'}
                        </label>
                        <input
                          id="fyby-img-negative"
                          type="text"
                          dir="auto"
                          value={negativePrompt}
                          onChange={(e) => setNegativePrompt(e.target.value)}
                          placeholder={
                            isEn ? 'blurry, low contrast, watermark…' : 'تاری، واترمارک، اعوجاج…'
                          }
                          className="fyby-inset-well w-full rounded-xl px-2.5 py-1.5 text-xs text-ink-primary placeholder:text-ink-muted outline-none"
                        />
                      </div>
                    </div>

                    <div className="space-y-2 pt-1">
                      <SwitchField
                        className="fyby-inset-well gap-3 rounded-xl px-3 py-2"
                        label={
                          isEn
                            ? 'Auto-Pause Chat LLM to Free GPU VRAM'
                            : 'توقف موقت مدل چت برای آزادسازی VRAM'
                        }
                        description={
                          isEn
                            ? 'Safely stops llama-server before rendering so 8–12 GB GPUs never run out of memory.'
                            : 'پیش از رندر تصویر، مدل گفت‌وگو را موقتاً آزاد می‌کند تا کارت‌های ۸ تا ۱۲ گیگابایتی با خطای کمبود حافظه مواجه نشوند.'
                        }
                        checked={autoUnloadLlm}
                        onCheckedChange={setAutoUnloadLlm}
                      />
                      <SwitchField
                        className="fyby-inset-well gap-3 rounded-xl px-3 py-2"
                        label={
                          isEn
                            ? 'Low-VRAM Mode (CPU Offload + VAE Tiling)'
                            : 'حالت بهینه حافظه (CPU Offload + VAE Tiling)'
                        }
                        description={
                          isEn
                            ? 'Keeps Qwen3-4B encoder in system RAM and tiles VAE decoding for smooth 1024px output on 6–8 GB cards.'
                            : 'انکودر Qwen3-4B را در رم سیستم نگه می‌دارد و بازسازی VAE را تکه‌ای انجام می‌دهد.'
                        }
                        checked={offloadToCpu && vaeTiling}
                        onCheckedChange={(checked) => {
                          setOffloadToCpu(checked);
                          setClipOnCpu(checked);
                          setVaeTiling(checked);
                        }}
                      />
                      <SwitchField
                        className="fyby-inset-well gap-3 rounded-xl px-3 py-2"
                        label={
                          isEn
                            ? 'Diffusion Flash Attention (--diffusion-fa)'
                            : 'شتاب‌دهنده Flash Attention (--diffusion-fa)'
                        }
                        description={
                          isEn
                            ? 'Strongly recommended for Z-Image-Turbo — faster denoising and lower peak VRAM on Vulkan & Metal.'
                            : 'برای Z-Image-Turbo اکیداً توصیه می‌شود؛ سرعت بالاتر و مصرف حافظه کمتر.'
                        }
                        checked={diffusionFa}
                        onCheckedChange={setDiffusionFa}
                      />
                    </div>
                  </div>
                </details>
              </div>

              {/* RIGHT / END COLUMN: Live Render Canvas Stage */}
              <div className="space-y-3">
                <section className="fyby-card space-y-3 rounded-2xl p-4">
                  <div className="fyby-imgstudio-stage">
                    {isGenerating && generationProgress ? (
                      <div className="flex w-full max-w-xs flex-col items-center gap-3 px-6 py-8 text-center">
                        <ImageStudioIcon size={44} framed />
                        <div className="space-y-1">
                          <div className="text-xs font-bold text-ink-primary">
                            {isEn ? generationProgress.messageEn : generationProgress.messageFa}
                          </div>
                          <div className="fyby-tabular-nums text-ui-11 text-gold">
                            {formatDigits(Math.round(generationProgress.percent), displayNumerals)}%
                            {generationProgress.stage === 'sampling' &&
                              generationProgress.totalSteps > 0 && (
                                <>
                                  {' • '}
                                  {isEn
                                    ? `Step ${generationProgress.currentStep}/${generationProgress.totalSteps}`
                                    : `گام ${formatDigits(generationProgress.currentStep, displayNumerals)} از ${formatDigits(generationProgress.totalSteps, displayNumerals)}`}
                                </>
                              )}
                          </div>
                        </div>
                        <div className="fyby-progress-track h-2 w-full overflow-hidden rounded-full">
                          <div
                            className="fyby-progress-fill h-full rounded-full transition-all duration-200"
                            style={{
                              width: `${Math.max(4, Math.min(100, generationProgress.percent))}%`,
                            }}
                          />
                        </div>
                      </div>
                    ) : stageRecord && stageDataUrl ? (
                      <button
                        type="button"
                        onClick={() => setLightboxImageId(stageRecord.id)}
                        aria-label={
                          isEn ? 'Open full image preview' : 'باز کردن پیش‌نمایش کامل تصویر'
                        }
                        className="block w-full cursor-zoom-in border-0 bg-transparent p-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gold"
                      >
                        <img src={stageDataUrl} alt={stageRecord.prompt} />
                      </button>
                    ) : (
                      <div className="flex flex-col items-center justify-center gap-2.5 px-6 py-10 text-center">
                        <ImageStudioIcon size={50} framed />
                        <div className="text-xs font-bold text-ink-primary">
                          {isEn ? 'Your Offline Canvas Awaits' : 'بوم آفلاین آماده خلق اثر است'}
                        </div>
                        <p className="max-w-[24ch] text-ui-11 leading-relaxed text-ink-secondary">
                          {isEn
                            ? 'Write a Persian or English description and Z-Image-Turbo will render crisp 1024px imagery locally in 8 steps.'
                            : 'توصیف خود را به فارسی یا انگلیسی بنویسید تا Z-Image-Turbo در ۸ گام تصویر باکیفیت بسازد.'}
                        </p>
                      </div>
                    )}
                  </div>

                  {/* Active Image Metadata & Actions */}
                  {stageRecord && !isGenerating && (
                    <div className="space-y-2.5">
                      <p
                        dir="auto"
                        className="line-clamp-2 text-ui-11-5 leading-relaxed text-ink-secondary"
                      >
                        {stageRecord.prompt}
                      </p>

                      <div className="flex flex-wrap items-center gap-1.5 text-ui-10-5">
                        <span
                          dir="ltr"
                          className="fyby-gold-pill fyby-tabular-nums bidi-ltr-isolate rounded-full px-2 py-0.5 font-mono"
                        >
                          {stageRecord.width}×{stageRecord.height}
                        </span>
                        <span className="fyby-teal-pill fyby-tabular-nums rounded-full px-2 py-0.5">
                          {isEn
                            ? `${stageRecord.steps} steps`
                            : `${formatDigits(stageRecord.steps, displayNumerals)} گام`}
                        </span>
                        <span
                          dir="ltr"
                          className="fyby-inset-well fyby-tabular-nums bidi-ltr-isolate rounded-full px-2 py-0.5 font-mono text-ink-secondary"
                        >
                          Seed: {stageRecord.seed}
                        </span>
                        {stageRecord.generationMs > 0 && (
                          <span className="fyby-inset-well fyby-tabular-nums rounded-full px-2 py-0.5 text-ink-secondary">
                            {formatDigits(
                              (stageRecord.generationMs / 1000).toFixed(1),
                              displayNumerals,
                            )}
                            s
                          </span>
                        )}
                      </div>

                      <div className="flex flex-wrap items-center gap-1.5 pt-1">
                        <button
                          type="button"
                          onClick={() => void handleDiscussInChat(stageRecord)}
                          className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-ui-11 font-semibold"
                        >
                          <span>{isEn ? 'Discuss in Chat' : 'ارسال به گفت‌وگو'}</span>
                        </button>
                        <button
                          type="button"
                          onClick={() => void exportImage(stageRecord)}
                          className="fyby-teal-btn inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-ui-11 font-semibold"
                        >
                          <DownloadIcon size={13} />
                          <span>{isEn ? 'Save PNG' : 'ذخیره PNG'}</span>
                        </button>
                        <button
                          type="button"
                          onClick={() => reuseParameters(stageRecord)}
                          className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-border-subtle px-2.5 py-1.5 text-ui-11 font-medium text-ink-primary"
                        >
                          <RefreshIcon size={13} />
                          <span>{isEn ? 'Remix Seed' : 'بازآفرینی'}</span>
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleCopyPrompt(stageRecord)}
                          className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-border-subtle px-2.5 py-1.5 text-ui-11 font-medium text-ink-primary"
                        >
                          {copiedId === stageRecord.id ? (
                            <CheckIcon size={13} />
                          ) : (
                            <CopyIcon size={13} />
                          )}
                          <span>
                            {copiedId === stageRecord.id
                              ? dict.copied
                              : isEn
                                ? 'Copy Prompt'
                                : 'کپی پرامپت'}
                          </span>
                        </button>
                        <button
                          type="button"
                          onClick={() => handleDeleteImage(stageRecord)}
                          aria-label={dict.delete}
                          className="fyby-ghost-btn ms-auto inline-flex items-center justify-center rounded-xl border border-ruby-hover/60 p-1.5 text-ink-secondary hover:bg-ruby-soft"
                        >
                          <TrashIcon size={13} />
                        </button>
                      </div>
                    </div>
                  )}

                  {/* Recent Strip (Quick Iteration Switcher) */}
                  {gallery.length > 1 && (
                    <div className="space-y-1.5 border-t border-border-subtle/70 pt-3">
                      <div className="flex items-center justify-between text-ui-10-5 text-ink-muted">
                        <span>{isEn ? 'Recent renders' : 'تصاویر اخیر'}</span>
                        <button
                          type="button"
                          onClick={() => setActiveTab('gallery')}
                          className="font-semibold text-gold hover:underline"
                        >
                          {isEn ? 'View all' : 'مشاهده همه'}
                        </button>
                      </div>
                      <div className="grid grid-cols-4 gap-2">
                        {gallery.slice(0, 4).map((item) => (
                          <button
                            key={item.id}
                            type="button"
                            onClick={() => {
                              setSelectedImageId(item.id);
                              void ensureImageDataUrl(item.id);
                            }}
                            className={`aspect-square overflow-hidden rounded-lg border transition ${
                              stageRecord?.id === item.id
                                ? 'border-gold ring-1 ring-gold/40'
                                : 'border-border-subtle opacity-80 hover:opacity-100'
                            }`}
                          >
                            {imageDataUrls[item.id] ? (
                              <img
                                src={imageDataUrls[item.id]}
                                alt={item.prompt}
                                className="h-full w-full object-cover"
                              />
                            ) : (
                              <div className="flex h-full w-full items-center justify-center bg-inset-well text-ink-muted">
                                <ImageStudioIcon size={16} />
                              </div>
                            )}
                          </button>
                        ))}
                      </div>
                    </div>
                  )}
                </section>
              </div>
            </div>
          </div>
        )}

        {/* ================================================================
            TAB 2: LOCAL GALLERY
            ================================================================ */}
        {activeTab === 'gallery' && (
          <div className="space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2.5">
              <div className="fyby-inset-well fine-stitch flex min-w-[14rem] flex-1 items-center gap-2 rounded-xl px-3 py-1.5">
                <SearchIcon size={15} className="shrink-0 opacity-75" />
                <PackSearchInput
                  dir="auto"
                  value={galleryQuery}
                  onValueChange={setGalleryQuery}
                  clearLabel={isEn ? 'Clear search' : 'پاک کردن جستجو'}
                  placeholder={
                    isEn
                      ? 'Search prompts, models, or seeds…'
                      : 'جستجو در پرامپت‌ها، مدل یا شماره بذر…'
                  }
                  className="w-full border-0 bg-transparent px-2.5 py-1.5 text-xs text-ink-primary placeholder:text-ink-muted focus:outline-none"
                />
              </div>

              <button
                type="button"
                onClick={() => handleOpenFolder('images')}
                className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-border-subtle px-3 py-2 text-xs font-semibold text-ink-primary"
              >
                <FolderIcon size={14} />
                <span>{isEn ? 'Open Images Folder' : 'باز کردن پوشه تصاویر'}</span>
              </button>
            </div>

            {filteredGallery.length === 0 ? (
              <div className="fyby-card flex flex-col items-center justify-center gap-2.5 rounded-2xl px-6 py-12 text-center">
                <ImageStudioIcon size={48} framed />
                <div className="text-sm font-bold text-ink-primary">
                  {gallery.length === 0
                    ? isEn
                      ? 'No generated images yet'
                      : 'هنوز تصویری در نگارخانه ذخیره نشده است'
                    : isEn
                      ? 'No matching images found'
                      : 'تصویری مطابق جستجوی شما یافت نشد'}
                </div>
                <p className="max-w-sm text-xs text-ink-secondary">
                  {isEn
                    ? 'Every PNG you render is automatically archived locally with its prompt, model, and reproducible seed.'
                    : 'هر تصویری که بسازید به‌صورت خودکار همراه با پرامپت و بذر دقیق آن در حافظه محلی ذخیره می‌شود.'}
                </p>
                {gallery.length === 0 && (
                  <button
                    type="button"
                    onClick={() => setActiveTab('create')}
                    className="fyby-velvet-btn mt-1 rounded-xl px-4 py-2 text-xs font-semibold"
                  >
                    {isEn ? 'Create First Image' : 'ساخت اولین تصویر'}
                  </button>
                )}
              </div>
            ) : (
              <div className="fyby-imgstudio-gallery-grid">
                {filteredGallery.map((item) => (
                  <article key={item.id} className="fyby-imgstudio-gallery-card">
                    <GalleryThumb
                      record={item}
                      dataUrl={imageDataUrls[item.id]}
                      onEnsure={ensureImageDataUrl}
                      onOpen={setLightboxImageId}
                    />
                    <div className="flex flex-1 flex-col justify-between gap-2 p-2.5 text-ui-11">
                      <div>
                        <p dir="auto" className="line-clamp-2 font-medium text-ink-primary">
                          {item.prompt}
                        </p>
                        <div className="mt-1 flex items-center justify-between text-ui-10 text-ink-muted">
                          <span dir="ltr" className="bidi-ltr-isolate font-mono">
                            {item.width}×{item.height}
                          </span>
                          <span>
                            {formatTimestamp(item.createdAt, {
                              calendar,
                              locale,
                              numerals: displayNumerals,
                            })}
                          </span>
                        </div>
                      </div>
                      <div className="flex items-center gap-1 border-t border-border-subtle/60 pt-2">
                        <button
                          type="button"
                          onClick={() => void handleDiscussInChat(item)}
                          className="fyby-teal-btn flex-1 rounded-lg px-2 py-1 text-ui-10-5 font-semibold"
                        >
                          {isEn ? 'Chat' : 'چت'}
                        </button>
                        <button
                          type="button"
                          onClick={() => reuseParameters(item)}
                          className="fyby-ghost-btn flex-1 rounded-lg border border-border-subtle px-2 py-1 text-ui-10-5 font-semibold text-ink-primary"
                        >
                          {isEn ? 'Remix' : 'بازآفرینی'}
                        </button>
                        <button
                          type="button"
                          onClick={() => void exportImage(item)}
                          title={isEn ? 'Save PNG' : 'ذخیره PNG'}
                          className="fyby-ghost-btn rounded-lg border border-border-subtle p-1 text-ink-secondary"
                        >
                          <DownloadIcon size={12} />
                        </button>
                        <button
                          type="button"
                          onClick={() => handleDeleteImage(item)}
                          title={dict.delete}
                          className="fyby-ghost-btn rounded-lg border border-ruby-hover/60 p-1 text-ink-secondary hover:bg-ruby-soft"
                        >
                          <TrashIcon size={12} />
                        </button>
                      </div>
                    </div>
                  </article>
                ))}
              </div>
            )}
          </div>
        )}

        {/* ================================================================
            TAB 3: MODELS & ENGINE (WINDOWS + MACOS)
            ================================================================ */}
        {activeTab === 'models' && (
          <div className="space-y-4">
            {/* Engine Status & Hardware Auto-Optimization Card */}
            <section className="fyby-card space-y-3.5 rounded-2xl p-4 text-xs">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <h3 className="text-ui-13 font-bold text-gold">
                      {isEn
                        ? 'Offline Image Engine (stable-diffusion.cpp)'
                        : 'موتور آفلاین تولید تصویر (stable-diffusion.cpp)'}
                    </h3>
                    <span
                      className={`${
                        hasEngine ? 'fyby-teal-pill' : 'fyby-gold-pill'
                      } rounded-full px-2 py-0.5 text-ui-10 font-semibold`}
                    >
                      {hasEngine
                        ? isEn
                          ? 'Installed & Ready'
                          : 'نصب‌شده و آماده'
                        : isEn
                          ? 'Not Installed'
                          : 'نصب نشده'}
                    </span>
                  </div>
                  <p className="text-ui-11-5 leading-relaxed text-ink-secondary">
                    {isEn ? status?.optimization.summaryEn : status?.optimization.summaryFa}
                  </p>
                  {status?.binaryPath && (
                    <div
                      dir="ltr"
                      className="bidi-ltr-isolate truncate font-mono text-ui-10-5 text-ink-muted"
                    >
                      {status.binaryPath}
                    </div>
                  )}
                  {!hasEngine && !hasEnginePack && !engineDownload && (
                    <p
                      data-imagegen-manual-hint
                      className="text-ui-11 leading-relaxed text-ink-secondary"
                    >
                      {isEn
                        ? 'No one-click engine download is available on this platform. Place a compatible sd-cli binary under backends/sd/ in your FYBY data folder, or configure its path in Settings → Hardware & Remote.'
                        : 'نصب یک‌کلیکی موتور برای این سیستم در دسترس نیست. فایل اجرایی سازگار sd-cli را در پوشه backends/sd/ در مسیر داده‌های فای بای قرار دهید یا مسیر آن را در تنظیمات ← سخت‌افزار و سرور وارد کنید.'}
                    </p>
                  )}
                </div>

                <div className="flex shrink-0 flex-wrap items-center gap-2">
                  {engineDownload ? (
                    <>
                      <span className="fyby-gold-pill fyby-tabular-nums rounded-xl px-3 py-1.5 text-ui-11 font-semibold">
                        {formatDigits(engineDownload.percent.toFixed(0), displayNumerals)}%
                      </span>
                      <button
                        type="button"
                        onClick={() => void cancelEngineInstall()}
                        className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/65 bg-ruby-soft/65 px-3 py-1.5 text-xs font-semibold text-ink-primary"
                      >
                        <StopIcon size={13} />
                        <span>{dict.cancel}</span>
                      </button>
                    </>
                  ) : !hasEngine && status?.enginePack ? (
                    <button
                      type="button"
                      id="fyby-install-sd-engine-btn"
                      onClick={() => {
                        if (desktopActionAvailable()) void installEngine();
                      }}
                      className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-4 py-2 text-xs font-semibold"
                    >
                      <DownloadIcon size={14} />
                      <span>
                        {isEn
                          ? `Install Engine (~${status.enginePack.approxSizeMb} MB)`
                          : `نصب موتور تصویر (~${formatDigits(status.enginePack.approxSizeMb, displayNumerals)} MB)`}
                      </span>
                    </button>
                  ) : !hasEngine ? (
                    <>
                      <button
                        type="button"
                        id="fyby-sd-engine-settings-btn"
                        onClick={() => openSettingsTab('hardware')}
                        className="fyby-teal-btn inline-flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs font-semibold"
                      >
                        <span>{isEn ? 'Set Path in Settings' : 'تنظیم مسیر در تنظیمات'}</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => handleOpenFolder('image-models')}
                        className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-border-subtle px-3 py-1.5 text-xs font-semibold text-ink-primary"
                      >
                        <FolderIcon size={14} />
                        <span>{isEn ? 'Open Models Folder' : 'پوشه مدل‌های تصویر'}</span>
                      </button>
                    </>
                  ) : (
                    <button
                      type="button"
                      onClick={() => handleOpenFolder('image-models')}
                      className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-border-subtle px-3 py-1.5 text-xs font-semibold text-ink-primary"
                    >
                      <FolderIcon size={14} />
                      <span>{isEn ? 'Open Models Folder' : 'پوشه مدل‌های تصویر'}</span>
                    </button>
                  )}
                </div>
              </div>

              {engineDownload && (
                <div className="fyby-progress-track h-1.5 w-full overflow-hidden rounded-full">
                  <div
                    className="fyby-progress-fill h-full rounded-full transition-all"
                    style={{ width: `${engineDownload.percent}%` }}
                  />
                </div>
              )}

              <div className="fyby-inset-well flex flex-wrap items-center gap-x-4 gap-y-1.5 rounded-xl px-3 py-2 text-ui-11 text-ink-secondary">
                <span>
                  {isEn ? 'Backend:' : 'شتاب‌دهنده:'}{' '}
                  <strong className="font-mono uppercase text-ink-primary">
                    {status?.engineBackend ?? 'auto'}
                  </strong>
                </span>
                <span>
                  {isEn ? 'Threads:' : 'رشته‌های پردازنده:'}{' '}
                  <strong className="fyby-tabular-nums text-ink-primary">
                    {formatDigits(status?.optimization.threads ?? 6, displayNumerals)}
                  </strong>
                </span>
                <span>
                  {isEn ? 'Shared Components:' : 'اجزای مشترک:'}{' '}
                  <strong className="text-ink-primary">
                    {models[0]?.sharedComponentsInstalled
                      ? isEn
                        ? 'Qwen3-4B + VAE Ready'
                        : 'Qwen3-4B و VAE آماده'
                      : isEn
                        ? 'Auto-fetched with first pack (2.7 GB once)'
                        : 'دانلود خودکار یک‌باره با اولین بسته (۲٫۷ GB)'}
                  </strong>
                </span>
              </div>
            </section>

            {/* Curated Z-Image-Turbo Model Packs */}
            <section className="fyby-card space-y-3 rounded-2xl p-4 text-xs">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <h3 className="text-ui-13 font-bold text-gold">
                    {isEn
                      ? 'Z-Image-Turbo Catalog (Apache 2.0)'
                      : 'کاتالوگ پیشنهادی Z-Image-Turbo (آزاد Apache 2.0)'}
                  </h3>
                </div>
                <span className="text-ui-11 text-ink-muted">
                  {isEn
                    ? 'Resumable HuggingFace downloads • Honors HF Mirror & Token'
                    : 'دانلود با قابلیت ادامه از HuggingFace • سازگار با میرور و توکن تنظیمات'}
                </span>
              </div>

              <div className="space-y-2.5">
                {models.map((m) => {
                  const dl = modelDownloads[m.id];
                  const isActiveModel = selectedModelId === m.id;
                  return (
                    <div
                      key={m.id}
                      data-image-model={m.id}
                      className="fyby-inset-well space-y-2.5 rounded-xl p-3.5"
                    >
                      <div className="flex flex-wrap items-start justify-between gap-3">
                        <div className="min-w-0 flex-1 space-y-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-ui-13 font-bold text-ink-primary">
                              {isEn ? m.name : m.displayNameFa}
                            </span>
                            <span
                              dir="ltr"
                              className="bidi-ltr-isolate rounded-md border border-border-subtle bg-surface px-1.5 py-0.5 font-mono text-ui-10 font-semibold text-gold"
                            >
                              {m.quantization}
                            </span>
                            {m.recommended && (
                              <span className="fyby-gold-pill rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                                {isEn ? 'Recommended' : 'پیشنهادی برای سیستم شما'}
                              </span>
                            )}
                            {m.installed && (
                              <span className="fyby-teal-pill inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-ui-10 font-semibold">
                                <CheckIcon size={11} />
                                <span>{isEn ? 'Installed' : 'نصب‌شده'}</span>
                              </span>
                            )}
                          </div>
                          <p className="text-ui-11 leading-relaxed text-ink-secondary">
                            {isEn ? m.descriptionEn : m.descriptionFa}
                          </p>
                          <div className="flex flex-wrap items-center gap-3 text-ui-10-5 text-ink-muted">
                            <span className="fyby-tabular-nums">
                              {isEn ? 'Min VRAM:' : 'حداقل VRAM:'}{' '}
                              {formatDigits((m.minVramMb / 1024).toFixed(0), displayNumerals)} GB
                            </span>
                            <span className="fyby-tabular-nums">
                              {isEn ? 'Diffusion GGUF:' : 'فایل مدل:'}{' '}
                              {formatBytesCompact(m.diffusionBytes, locale, numerals)}
                            </span>
                            <span className="fyby-tabular-nums">
                              {m.installed
                                ? isEn
                                  ? `Total Pack: ${formatBytesCompact(m.totalBytes, locale, numerals)}`
                                  : `حجم کل بسته: ${formatBytesCompact(m.totalBytes, locale, numerals)}`
                                : isEn
                                  ? `To Download: ${formatBytesCompact(m.remainingDownloadBytes, locale, numerals)}`
                                  : `حجم دانلود مورد نیاز: ${formatBytesCompact(m.remainingDownloadBytes, locale, numerals)}`}
                            </span>
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-2">
                          {dl ? (
                            <button
                              type="button"
                              onClick={() => void cancelModelDownload(m.id)}
                              className="fyby-ghost-btn inline-flex items-center gap-1.5 rounded-xl border border-ruby-bright/65 bg-ruby-soft/65 px-3 py-1.5 text-xs font-semibold text-ink-primary"
                            >
                              <StopIcon size={13} />
                              <span>{isEn ? 'Pause' : 'توقف'}</span>
                            </button>
                          ) : m.installed ? (
                            <>
                              <button
                                type="button"
                                onClick={() => {
                                  setSelectedModelId(m.id);
                                  setActiveTab('create');
                                }}
                                className={
                                  isActiveModel
                                    ? 'fyby-teal-btn rounded-xl px-3 py-1.5 text-xs font-semibold'
                                    : 'fyby-ghost-btn rounded-xl border border-gold-hairline/70 px-3 py-1.5 text-xs font-semibold text-ink-primary'
                                }
                              >
                                {isActiveModel
                                  ? isEn
                                    ? 'Active in Studio'
                                    : 'فعال در استودیو'
                                  : isEn
                                    ? 'Use Model'
                                    : 'انتخاب مدل'}
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  handleRemoveModel(m.id, isEn ? m.name : m.displayNameFa)
                                }
                                aria-label={dict.delete}
                                className="fyby-ghost-btn rounded-xl border border-ruby-hover/65 p-1.5 text-ink-secondary hover:bg-ruby-soft"
                              >
                                <TrashIcon size={14} />
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              onClick={() => {
                                if (desktopActionAvailable()) void downloadModel(m.id);
                              }}
                              className="fyby-velvet-btn inline-flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-semibold"
                            >
                              <DownloadIcon size={14} />
                              <span>{isEn ? 'Download Pack' : 'دانلود بسته'}</span>
                            </button>
                          )}
                        </div>
                      </div>

                      {dl && (
                        <div className="space-y-1">
                          <div className="flex flex-wrap items-center justify-between gap-2 text-ui-10-5 text-ink-secondary">
                            <span dir="ltr" className="bidi-ltr-isolate truncate font-mono">
                              {dl.filename}
                            </span>
                            <span className="fyby-tabular-nums">
                              {formatDigits(dl.percent.toFixed(1), displayNumerals)}%
                              {dl.speedBytesPerSec > 0
                                ? ` • ${formatSpeed(dl.speedBytesPerSec, locale, numerals)}`
                                : ''}
                            </span>
                          </div>
                          <div className="fyby-progress-track h-1.5 w-full overflow-hidden rounded-full">
                            <div
                              className="fyby-progress-fill h-full rounded-full transition-all"
                              style={{ width: `${Math.min(100, dl.percent)}%` }}
                            />
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </section>

            {/* Custom Local Model Paths (FLUX.2, Qwen-Image, Ming-Image, SDXL, etc.) */}
            <details className="fyby-card rounded-2xl p-4 text-xs">
              <PackSummary className="cursor-pointer select-none font-bold text-ink-primary">
                {isEn
                  ? 'Custom Local GGUF / Safetensors Model (FLUX.2, Qwen-Image, Ming-Image)'
                  : 'استفاده از فایل مدل محلی سفارشی (FLUX.2، Qwen-Image، Ming-Image)'}
              </PackSummary>
              <div className="mt-3.5 space-y-3">
                <p className="text-ui-11 text-ink-secondary">
                  {isEn
                    ? 'Point to any stable-diffusion.cpp compatible GGUF or safetensors diffusion checkpoint plus optional VAE and LLM/CLIP encoder.'
                    : 'می‌توانید مسیر هر مدل سازگار با stable-diffusion.cpp (فایل .gguf یا .safetensors) را همراه با VAE و Text Encoder دلخواه وارد کنید.'}
                </p>

                {(
                  [
                    {
                      id: 'custom-diff',
                      labelFa: 'فایل مدل اصلی (Diffusion / Checkpoint)',
                      labelEn: 'Diffusion Model / Checkpoint (.gguf / .safetensors)',
                      val: customDiffusionPath,
                      setVal: setCustomDiffusionPath,
                    },
                    {
                      id: 'custom-vae',
                      labelFa: 'فایل VAE (اختیاری)',
                      labelEn: 'VAE File (Optional)',
                      val: customVaePath,
                      setVal: setCustomVaePath,
                    },
                    {
                      id: 'custom-llm',
                      labelFa: 'فایل Text Encoder / LLM (اختیاری)',
                      labelEn: 'Text Encoder / LLM GGUF (Optional)',
                      val: customLlmPath,
                      setVal: setCustomLlmPath,
                    },
                  ] as const
                ).map((field) => (
                  <div key={field.id} className="space-y-1">
                    <label
                      htmlFor={field.id}
                      className="block text-ui-11 font-medium text-ink-secondary"
                    >
                      {isEn ? field.labelEn : field.labelFa}
                    </label>
                    <div className="flex items-center gap-2">
                      <input
                        id={field.id}
                        type="text"
                        dir="ltr"
                        value={field.val}
                        onChange={(e) => field.setVal(e.target.value)}
                        placeholder="C:\Models\..."
                        className="fyby-inset-well bidi-ltr-isolate min-w-0 flex-1 rounded-xl px-3 py-1.5 font-mono text-ui-11 text-ink-primary outline-none"
                      />
                      <button
                        type="button"
                        onClick={async () => {
                          if (!desktopActionAvailable()) return;
                          const picked = await pickImageModelFile(
                            isEn ? field.labelEn : field.labelFa,
                          );
                          if (picked) {
                            field.setVal(picked);
                            setSelectedModelId('custom');
                          }
                        }}
                        className="fyby-ghost-btn shrink-0 rounded-xl border border-border-subtle px-3 py-1.5 text-ui-11 font-semibold text-ink-primary"
                      >
                        {isEn ? 'Browse…' : 'انتخاب فایل…'}
                      </button>
                    </div>
                  </div>
                ))}

                {customDiffusionPath.trim() && (
                  <button
                    type="button"
                    onClick={() => {
                      setSelectedModelId('custom');
                      setActiveTab('create');
                    }}
                    className="fyby-teal-btn rounded-xl px-3.5 py-2 text-xs font-semibold"
                  >
                    {isEn ? 'Use Custom Model in Studio' : 'استفاده از مدل سفارشی در استودیو'}
                  </button>
                )}
              </div>
            </details>
          </div>
        )}
      </div>

      {/* Pinned Create-Tab Studio Action Footer — always visible & never clipped */}
      {activeTab === 'create' && (
        <div className="fyby-imgstudio-footer">
          <div className="flex min-w-0 flex-wrap items-center gap-2 text-ui-11 text-ink-secondary">
            <span
              dir="ltr"
              className="fyby-gold-pill fyby-tabular-nums bidi-ltr-isolate rounded-full px-2.5 py-0.5 font-mono font-semibold"
            >
              {formatDigits(width, displayNumerals)} × {formatDigits(height, displayNumerals)}
            </span>
            <span className="fyby-tabular-nums">
              {isEn
                ? `${steps} steps • CFG ${cfgScale.toFixed(1)}`
                : `${formatDigits(steps, displayNumerals)} گام • CFG ${formatDigits(cfgScale.toFixed(1), displayNumerals)}`}
            </span>
          </div>

          <div className="flex shrink-0 items-center gap-2">
            {isGenerating ? (
              <button
                type="button"
                id="fyby-img-cancel-btn"
                onClick={() => void cancelGeneration()}
                className="fyby-ghost-btn inline-flex items-center justify-center gap-2 rounded-xl border border-ruby-bright/70 bg-ruby-soft/65 px-4 py-2 text-xs font-bold text-ink-primary"
              >
                <StopIcon size={15} />
                <span>{isEn ? 'Stop Generation' : 'توقف تولید تصویر'}</span>
              </button>
            ) : (
              <button
                type="button"
                id="fyby-img-generate-btn"
                disabled={!prompt.trim()}
                onClick={() => void generate()}
                className="fyby-velvet-btn inline-flex items-center justify-center gap-2 rounded-xl px-5 py-2 text-xs font-bold disabled:opacity-45"
              >
                <ImageStudioIcon size={15} />
                <span>
                  {isEn
                    ? `Generate ${width}×${height} Image`
                    : `ساخت تصویر (${formatDigits(width, displayNumerals)}×${formatDigits(height, displayNumerals)})`}
                </span>
              </button>
            )}
          </div>
        </div>
      )}

      {/* Full-Resolution Lightbox */}
      {lightboxRecord && lightboxDataUrl && (
        <div
          className="fyby-imgstudio-lightbox"
          role="dialog"
          aria-modal="true"
          aria-label={isEn ? 'Full image preview' : 'پیش‌نمایش کامل تصویر'}
          onClick={(e) => {
            if (e.target === e.currentTarget) setLightboxImageId(null);
          }}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.preventDefault();
              setLightboxImageId(null);
            }
          }}
        >
          <img src={lightboxDataUrl} alt={lightboxRecord.prompt} />
          <div className="flex max-w-3xl flex-wrap items-center justify-center gap-2 rounded-2xl border border-gold-hairline/50 bg-surface/95 px-4 py-2.5 text-xs text-ink-primary shadow-xl">
            <span dir="auto" className="max-w-md truncate text-ink-secondary">
              {lightboxRecord.prompt}
            </span>
            <button
              type="button"
              onClick={() => void handleDiscussInChat(lightboxRecord)}
              className="fyby-velvet-btn inline-flex items-center gap-1 rounded-xl px-3 py-1.5 text-ui-11 font-semibold"
            >
              <span>{isEn ? 'Discuss in Chat' : 'ارسال به گفت‌وگو'}</span>
            </button>
            <button
              type="button"
              onClick={() => void exportImage(lightboxRecord)}
              className="fyby-teal-btn inline-flex items-center gap-1 rounded-xl px-3 py-1.5 text-ui-11 font-semibold"
            >
              <DownloadIcon size={13} />
              <span>{isEn ? 'Save PNG' : 'ذخیره PNG'}</span>
            </button>
            <button
              type="button"
              onClick={() => reuseParameters(lightboxRecord)}
              className="fyby-ghost-btn inline-flex items-center gap-1 rounded-xl border border-border-subtle px-3 py-1.5 text-ui-11 font-semibold"
            >
              <RefreshIcon size={13} />
              <span>{isEn ? 'Remix' : 'بازآفرینی'}</span>
            </button>
            <button
              type="button"
              onClick={() => setLightboxImageId(null)}
              className="fyby-ghost-btn rounded-xl border border-border-subtle p-1.5"
              aria-label={isEn ? 'Close preview' : 'بستن پیش‌نمایش'}
            >
              <CloseIcon size={14} />
            </button>
          </div>
        </div>
      )}
    </StudioDialog>
  );
}
