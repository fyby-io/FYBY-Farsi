import { create } from 'zustand';

import { api, extractErrorPayload, isTauriRuntime, pickPngSavePath } from '@/lib/tauri';
import type {
  DownloadProgressEvent,
  GeneratedImageRecord,
  ImageGenProgressEvent,
  ImageGenRuntimeStatus,
} from '@/lib/types';
import { useModelStore } from '@/stores/modelStore';
import { notify, notifyErrorPayload, useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

export type ImageStudioTab = 'create' | 'gallery' | 'models';

export type ImageStylePresetId =
  | 'none'
  | 'photorealistic'
  | 'persian_miniature'
  | 'cinematic'
  | 'architectural'
  | 'editorial'
  | 'studio_product';

export interface ImageStylePreset {
  id: ImageStylePresetId;
  labelFa: string;
  labelEn: string;
  suffixEn: string;
}

export const IMAGE_STYLE_PRESETS: readonly ImageStylePreset[] = [
  {
    id: 'none',
    labelFa: 'طبیعی (بدون سبک)',
    labelEn: 'Natural',
    suffixEn: '',
  },
  {
    id: 'photorealistic',
    labelFa: 'عکاسی واقعی',
    labelEn: 'Photorealistic',
    suffixEn:
      'natural photographic lighting, shot on 50mm prime lens, shallow depth of field, authentic film grain, crisp tactile detail',
  },
  {
    id: 'persian_miniature',
    labelFa: 'نگارگری ایرانی',
    labelEn: 'Persian Miniature',
    suffixEn:
      'classical Persian miniature illumination art, lapis lazuli and burnished gold leaf accents, intricate arabesque floral borders, fine brushwork on aged handmade paper',
  },
  {
    id: 'cinematic',
    labelFa: 'سینمایی',
    labelEn: 'Cinematic',
    suffixEn:
      'anamorphic cinema still, volumetric golden hour atmosphere, rich moody contrast, carefully composed wide frame, 35mm film color grading',
  },
  {
    id: 'architectural',
    labelFa: 'معماری',
    labelEn: 'Architectural',
    suffixEn:
      'architectural photography, balanced geometric perspective, warm natural sunlight across carved stone and turquoise tilework, ultra-clean structural lines',
  },
  {
    id: 'editorial',
    labelFa: 'تصویرسازی هنری',
    labelEn: 'Editorial Art',
    suffixEn:
      'refined editorial book illustration, expressive ink linework with rich gouache washes, balanced negative space, gallery print quality',
  },
  {
    id: 'studio_product',
    labelFa: 'عکاسی محصول',
    labelEn: 'Studio Product',
    suffixEn:
      'minimalist commercial studio photography, soft diffused key light, subtle contact shadows on matte stone surface, sharp material fidelity',
  },
] as const;

export interface AspectRatioPreset {
  id: string;
  ratioLabel: string;
  labelFa: string;
  labelEn: string;
  width: number;
  height: number;
}

export const ASPECT_RATIO_PRESETS: readonly AspectRatioPreset[] = [
  { id: '1:1', ratioLabel: '1:1', labelFa: 'مربع', labelEn: 'Square', width: 1024, height: 1024 },
  { id: '3:4', ratioLabel: '3:4', labelFa: 'عمودی', labelEn: 'Portrait', width: 768, height: 1024 },
  { id: '4:3', ratioLabel: '4:3', labelFa: 'افقی', labelEn: 'Landscape', width: 1024, height: 768 },
  { id: '16:9', ratioLabel: '16:9', labelFa: 'سینمایی', labelEn: 'Wide', width: 1024, height: 576 },
  {
    id: '9:16',
    ratioLabel: '9:16',
    labelFa: 'استوری',
    labelEn: 'Vertical',
    width: 576,
    height: 1024,
  },
  {
    id: 'draft',
    ratioLabel: '512²',
    labelFa: 'سریع',
    labelEn: 'Fast Draft',
    width: 512,
    height: 512,
  },
] as const;

export const IMAGE_PROMPT_EXAMPLES: readonly {
  titleFa: string;
  titleEn: string;
  promptFa: string;
  promptEn: string;
  style: ImageStylePresetId;
}[] = [
  {
    titleFa: 'حیاط کاشان در غروب',
    titleEn: 'Kashan Courtyard',
    promptFa:
      'حیاط سنتی ایرانی در کاشان هنگام غروب آفتاب، حوض فیروزه‌ای آرام با انعکاس درختان انار و فانوس‌های برنجی روشن روی ایوان آجری',
    promptEn:
      'A tranquil historic Persian courtyard in Kashan at dusk, turquoise reflecting pool mirroring pomegranate trees, warm brass lanterns glowing under brick arches',
    style: 'photorealistic',
  },
  {
    titleFa: 'نگارگری سیمرغ و کوه قاف',
    titleEn: 'Simurgh Miniature',
    promptFa:
      'سیمرغ باشکوه در حال پرواز بر فراز کوه قاف و ابرهای پیچ‌درپیچ طلایی، تذهیب لاجوردی و ورق طلا',
    promptEn:
      'Mythical Simurgh soaring above Mount Qaf amid swirling gilded clouds, lapis lazuli sky, delicate Persian illumination gold-leaf borders',
    style: 'persian_miniature',
  },
  {
    titleFa: 'چایخانه کوهستانی زمستانی',
    titleEn: 'Winter Teahouse',
    promptFa:
      'چایخانه چوبی دنج در ارتفاعات برفی البرز، سماور برنجی بخارآلود، استکان کمر‌باریک چای زعفرانی کنار پنجره با منظره قله‌های مه‌آلود',
    promptEn:
      'Cozy wooden teahouse high in the snowy Alborz mountains, steaming brass samovar and saffron tea in a slender glass beside a frosted window overlooking misty peaks',
    style: 'cinematic',
  },
  {
    titleFa: 'کتابخانه مدرن ایرانی',
    titleEn: 'Persian Library',
    promptFa:
      'کتابخانه معماری مدرن الهام‌گرفته از طاق‌های یزد، نورگیرهای هندسی با پرتوهای گرم خورشید روی قفسه‌های چوب گردو و کف سنگ تراورتن',
    promptEn:
      'Modern architectural library inspired by Yazd vaulted arches, geometric skylights casting crisp golden sunbeams onto walnut bookshelves and travertine stone',
    style: 'architectural',
  },
] as const;

const PREVIEW_IMAGE_GEN_STATUS: ImageGenRuntimeStatus = {
  binaryFound: false,
  binaryPath: null,
  engineName: 'stable-diffusion.cpp (sd-cli)',
  engineRelease: null,
  engineBackend: 'vulkan',
  sdDir: '%LOCALAPPDATA%\\FYBY\\backends\\sd',
  imageModelsDir: '%LOCALAPPDATA%\\FYBY\\image-models',
  imagesDir: '%LOCALAPPDATA%\\FYBY\\images',
  enginePack: {
    id: 'sd-cpp-win-vulkan-x64',
    releaseTag: 'master-1163-0915ceb',
    backend: 'vulkan',
    labelEn: 'stable-diffusion.cpp (Windows Vulkan GPU + CPU)',
    labelFa: 'موتور تصویر stable-diffusion.cpp (ویندوز Vulkan GPU + CPU)',
    downloadUrl:
      'https://github.com/leejet/stable-diffusion.cpp/releases/download/master-1163-0915ceb/sd-master-0915ceb-bin-win-vulkan-x64.zip',
    approxSizeMb: 30,
  },
  optimization: {
    backend: 'vulkan',
    recommendedModelId: 'z-image-turbo-q4_0',
    diffusionFa: true,
    offloadToCpu: true,
    clipOnCpu: true,
    vaeTiling: true,
    autoUnloadLlm: true,
    threads: 7,
    defaultWidth: 1024,
    defaultHeight: 1024,
    summaryFa:
      'نسخه پیشنهادی Z-Image-Turbo Q4_0 با Flash Attention، VAE Tiling و آزادسازی خودکار VRAM در محیط دسکتاپ.',
    summaryEn:
      'Recommended Z-Image-Turbo Q4_0 with Flash Attention, VAE tiling, and automatic LLM VRAM handoff on desktop.',
  },
  models: [
    {
      id: 'z-image-turbo-q4_0',
      name: 'Z-Image-Turbo (Q4_0)',
      displayNameFa: 'Z-Image-Turbo متعادل (Q4_0)',
      family: 'Z-Image-Turbo (S3-DiT 6B)',
      quantization: 'Q4_0',
      license: 'Apache 2.0',
      descriptionFa:
        'گزینه اول پیشنهادی — تولید تصاویر بسیار باکیفیت و فوتورئالیستیک تنها در ۸ گام؛ سازگار با کارت‌های ۸ گیگابایتی و اپل سیلیکون.',
      descriptionEn:
        'Primary choice — crisp photorealistic & artistic output in just 8 steps; balanced for 8 GB+ GPUs and Apple Silicon.',
      diffusionFilename: 'z_image_turbo-Q4_0.gguf',
      diffusionUrl:
        'https://huggingface.co/leejet/Z-Image-Turbo-GGUF/resolve/main/z_image_turbo-Q4_0.gguf',
      diffusionBytes: 3_683_332_000,
      textEncoderFilename: 'Qwen3-4B-Instruct-2507-Q4_K_M.gguf',
      textEncoderUrl:
        'https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/main/Qwen3-4B-Instruct-2507-Q4_K_M.gguf',
      textEncoderBytes: 2_497_315_000,
      vaeFilename: 'ae.safetensors',
      vaeUrl:
        'https://huggingface.co/Comfy-Org/z_image_turbo/resolve/main/split_files/vae/ae.safetensors',
      vaeBytes: 335_304_388,
      totalBytes: 6_515_951_388,
      remainingDownloadBytes: 6_515_951_388,
      minVramMb: 6144,
      recommendedVramMb: 8192,
      defaultSteps: 8,
      defaultCfgScale: 1.0,
      defaultWidth: 1024,
      defaultHeight: 1024,
      recommended: true,
      diffusionInstalled: false,
      sharedComponentsInstalled: false,
      installed: false,
      localDiffusionPath: null,
      localTextEncoderPath: null,
      localVaePath: null,
    },
    {
      id: 'z-image-turbo-q3_k',
      name: 'Z-Image-Turbo (Q3_K)',
      displayNameFa: 'Z-Image-Turbo سبک (Q3_K)',
      family: 'Z-Image-Turbo (S3-DiT 6B)',
      quantization: 'Q3_K',
      license: 'Apache 2.0',
      descriptionFa:
        'نسخه کم‌حجم برای لپ‌تاپ‌ها و کارت‌های ۶ گیگابایتی یا حافظه محدود — سریع و پایدار با حفظ کیفیت بالا.',
      descriptionEn:
        'Compact quantization for 6 GB GPUs, laptops, and tighter unified memory while keeping crisp 8-step results.',
      diffusionFilename: 'z_image_turbo-Q3_K.gguf',
      diffusionUrl:
        'https://huggingface.co/leejet/Z-Image-Turbo-GGUF/resolve/main/z_image_turbo-Q3_K.gguf',
      diffusionBytes: 3_143_530_000,
      textEncoderFilename: 'Qwen3-4B-Instruct-2507-Q4_K_M.gguf',
      textEncoderUrl:
        'https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/main/Qwen3-4B-Instruct-2507-Q4_K_M.gguf',
      textEncoderBytes: 2_497_315_000,
      vaeFilename: 'ae.safetensors',
      vaeUrl:
        'https://huggingface.co/Comfy-Org/z_image_turbo/resolve/main/split_files/vae/ae.safetensors',
      vaeBytes: 335_304_388,
      totalBytes: 5_976_149_388,
      remainingDownloadBytes: 5_976_149_388,
      minVramMb: 4096,
      recommendedVramMb: 6144,
      defaultSteps: 8,
      defaultCfgScale: 1.0,
      defaultWidth: 1024,
      defaultHeight: 1024,
      recommended: false,
      diffusionInstalled: false,
      sharedComponentsInstalled: false,
      installed: false,
      localDiffusionPath: null,
      localTextEncoderPath: null,
      localVaePath: null,
    },
    {
      id: 'z-image-turbo-q6_k',
      name: 'Z-Image-Turbo (Q6_K)',
      displayNameFa: 'Z-Image-Turbo استودیویی (Q6_K)',
      family: 'Z-Image-Turbo (S3-DiT 6B)',
      quantization: 'Q6_K',
      license: 'Apache 2.0',
      descriptionFa:
        'حداکثر جزئیات بافت، نورپردازی و تایپوگرافی برای کارت‌های ۱۲ گیگابایت به بالا یا مک‌های ۲۴ گیگابایتی.',
      descriptionEn:
        'Maximum fidelity for textures, lighting, and fine detail on 12 GB+ GPUs or 24 GB+ Apple Silicon.',
      diffusionFilename: 'z_image_turbo-Q6_K.gguf',
      diffusionUrl:
        'https://huggingface.co/leejet/Z-Image-Turbo-GGUF/resolve/main/z_image_turbo-Q6_K.gguf',
      diffusionBytes: 5_263_210_000,
      textEncoderFilename: 'Qwen3-4B-Instruct-2507-Q4_K_M.gguf',
      textEncoderUrl:
        'https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/main/Qwen3-4B-Instruct-2507-Q4_K_M.gguf',
      textEncoderBytes: 2_497_315_000,
      vaeFilename: 'ae.safetensors',
      vaeUrl:
        'https://huggingface.co/Comfy-Org/z_image_turbo/resolve/main/split_files/vae/ae.safetensors',
      vaeBytes: 335_304_388,
      totalBytes: 8_095_829_388,
      remainingDownloadBytes: 8_095_829_388,
      minVramMb: 8192,
      recommendedVramMb: 12288,
      defaultSteps: 8,
      defaultCfgScale: 1.0,
      defaultWidth: 1024,
      defaultHeight: 1024,
      recommended: false,
      diffusionInstalled: false,
      sharedComponentsInstalled: false,
      installed: false,
      localDiffusionPath: null,
      localTextEncoderPath: null,
      localVaePath: null,
    },
  ],
};

export const MAX_CONCURRENT_IMAGE_LOADS = 4;
export const MAX_CACHED_IMAGE_DATA_URLS = 36;

interface QueuedImageLoad {
  imageId: string;
  version: number;
  start: () => void;
  cancel: () => void;
}

const inFlightImageLoads = new Map<string, Promise<string | null>>();
const pendingImageLoadQueue: QueuedImageLoad[] = [];
const imageLoadVersions = new Map<string, number>();
let activeImageLoadCount = 0;
let imageDataUrlLruOrder: string[] = [];

function syncLruOrderWithCache(imageDataUrls: Record<string, string>) {
  const reconciled: string[] = [];
  const seen = new Set<string>();
  for (const id of imageDataUrlLruOrder) {
    if (id in imageDataUrls && !seen.has(id)) {
      reconciled.push(id);
      seen.add(id);
    }
  }
  for (const id of Object.keys(imageDataUrls)) {
    if (!seen.has(id)) {
      reconciled.push(id);
      seen.add(id);
    }
  }
  imageDataUrlLruOrder = reconciled;
}

function touchImageLru(imageId: string | null, imageDataUrls: Record<string, string>) {
  if (!imageId || !(imageId in imageDataUrls)) return;
  syncLruOrderWithCache(imageDataUrls);
  const idx = imageDataUrlLruOrder.indexOf(imageId);
  if (idx !== -1 && idx !== imageDataUrlLruOrder.length - 1) {
    imageDataUrlLruOrder.splice(idx, 1);
    imageDataUrlLruOrder.push(imageId);
  }
}

function removeImageFromLru(imageId: string) {
  const idx = imageDataUrlLruOrder.indexOf(imageId);
  if (idx !== -1) {
    imageDataUrlLruOrder.splice(idx, 1);
  }
}

function upsertImageDataUrlWithLru(
  imageDataUrls: Record<string, string>,
  imageId: string,
  dataUrl: string,
  pinnedIds: ReadonlySet<string>,
): Record<string, string> {
  syncLruOrderWithCache(imageDataUrls);
  const nextUrls: Record<string, string> = { ...imageDataUrls, [imageId]: dataUrl };

  const existingIdx = imageDataUrlLruOrder.indexOf(imageId);
  if (existingIdx !== -1) {
    imageDataUrlLruOrder.splice(existingIdx, 1);
  }
  imageDataUrlLruOrder.push(imageId);

  while (imageDataUrlLruOrder.length > MAX_CACHED_IMAGE_DATA_URLS) {
    const evictIdx = imageDataUrlLruOrder.findIndex((id) => id !== imageId && !pinnedIds.has(id));
    if (evictIdx === -1) break;
    const [evictedId] = imageDataUrlLruOrder.splice(evictIdx, 1);
    delete nextUrls[evictedId];
  }

  return nextUrls;
}

function buildPinnedImageIds(
  selectedImageId: string | null,
  lightboxImageId: string | null,
): Set<string> {
  const pinned = new Set<string>();
  if (selectedImageId) pinned.add(selectedImageId);
  if (lightboxImageId) pinned.add(lightboxImageId);
  return pinned;
}

function drainImageLoadQueue() {
  while (activeImageLoadCount < MAX_CONCURRENT_IMAGE_LOADS && pendingImageLoadQueue.length > 0) {
    const next = pendingImageLoadQueue.shift();
    if (!next) break;
    if ((imageLoadVersions.get(next.imageId) ?? 0) !== next.version) {
      next.cancel();
      continue;
    }
    next.start();
  }
}

function cancelPendingImageLoads(imageId: string) {
  imageLoadVersions.set(imageId, (imageLoadVersions.get(imageId) ?? 0) + 1);
  inFlightImageLoads.delete(imageId);
  for (let i = pendingImageLoadQueue.length - 1; i >= 0; i -= 1) {
    if (pendingImageLoadQueue[i].imageId === imageId) {
      const [cancelled] = pendingImageLoadQueue.splice(i, 1);
      cancelled.cancel();
    }
  }
}

export function composeFinalImagePrompt(
  rawPrompt: string,
  enhancedPrompt: string,
  stylePreset: ImageStylePresetId,
): string {
  const base = (enhancedPrompt.trim() || rawPrompt.trim()).trim();
  if (!base) return '';
  const preset = IMAGE_STYLE_PRESETS.find((p) => p.id === stylePreset);
  if (!preset || !preset.suffixEn) return base;
  return `${base}, ${preset.suffixEn}`;
}

export interface ImageGenStore {
  activeTab: ImageStudioTab;
  status: ImageGenRuntimeStatus | null;
  gallery: GeneratedImageRecord[];
  imageDataUrls: Record<string, string>;
  loadingImageIds: Record<string, boolean>;
  selectedImageId: string | null;
  lightboxImageId: string | null;

  // Studio prompt & parameters
  prompt: string;
  enhancedPrompt: string;
  negativePrompt: string;
  stylePreset: ImageStylePresetId;
  selectedModelId: string;
  width: number;
  height: number;
  steps: number;
  cfgScale: number;
  seed: number; // -1 means random
  offloadToCpu: boolean;
  clipOnCpu: boolean;
  vaeTiling: boolean;
  diffusionFa: boolean;
  autoUnloadLlm: boolean;
  customDiffusionPath: string;
  customVaePath: string;
  customLlmPath: string;
  initializedHardwareDefaults: boolean;

  // Live job states
  isGenerating: boolean;
  activeJobId: string | null;
  generationProgress: ImageGenProgressEvent | null;
  isEnhancingPrompt: boolean;
  engineDownload: DownloadProgressEvent | null;
  modelDownloads: Record<string, DownloadProgressEvent>;

  setActiveTab: (tab: ImageStudioTab) => void;
  setPrompt: (prompt: string) => void;
  setEnhancedPrompt: (enhancedPrompt: string) => void;
  setNegativePrompt: (negativePrompt: string) => void;
  setStylePreset: (preset: ImageStylePresetId) => void;
  setSelectedModelId: (modelId: string) => void;
  setDimensions: (width: number, height: number) => void;
  setSteps: (steps: number) => void;
  setCfgScale: (cfgScale: number) => void;
  setSeed: (seed: number) => void;
  setOffloadToCpu: (enabled: boolean) => void;
  setClipOnCpu: (enabled: boolean) => void;
  setVaeTiling: (enabled: boolean) => void;
  setDiffusionFa: (enabled: boolean) => void;
  setAutoUnloadLlm: (enabled: boolean) => void;
  setCustomDiffusionPath: (path: string) => void;
  setCustomVaePath: (path: string) => void;
  setCustomLlmPath: (path: string) => void;
  setSelectedImageId: (id: string | null) => void;
  setLightboxImageId: (id: string | null) => void;

  hydrate: () => Promise<void>;
  refreshStatus: () => Promise<void>;
  refreshGallery: () => Promise<void>;
  ensureImageDataUrl: (imageId: string) => Promise<string | null>;

  installEngine: () => Promise<void>;
  cancelEngineInstall: () => Promise<void>;
  downloadModel: (modelId: string) => Promise<void>;
  cancelModelDownload: (modelId: string) => Promise<void>;
  removeModel: (modelId: string) => Promise<void>;

  enhancePromptWithLlm: () => Promise<void>;
  generate: () => Promise<void>;
  cancelGeneration: () => Promise<void>;
  deleteImage: (imageId: string) => Promise<void>;
  exportImage: (record: GeneratedImageRecord) => Promise<void>;
  reuseParameters: (record: GeneratedImageRecord) => void;
}

export const useImageGenStore = create<ImageGenStore>((set, get) => ({
  activeTab: 'create',
  status: null,
  gallery: [],
  imageDataUrls: {},
  loadingImageIds: {},
  selectedImageId: null,
  lightboxImageId: null,

  prompt: '',
  enhancedPrompt: '',
  negativePrompt: '',
  stylePreset: 'none',
  selectedModelId: 'z-image-turbo-q4_0',
  width: 1024,
  height: 1024,
  steps: 8,
  cfgScale: 1.0,
  seed: -1,
  offloadToCpu: true,
  clipOnCpu: true,
  vaeTiling: true,
  diffusionFa: true,
  autoUnloadLlm: true,
  customDiffusionPath: '',
  customVaePath: '',
  customLlmPath: '',
  initializedHardwareDefaults: false,

  isGenerating: false,
  activeJobId: null,
  generationProgress: null,
  isEnhancingPrompt: false,
  engineDownload: null,
  modelDownloads: {},

  setActiveTab: (activeTab) => set({ activeTab }),
  setPrompt: (prompt) => set({ prompt }),
  setEnhancedPrompt: (enhancedPrompt) => set({ enhancedPrompt }),
  setNegativePrompt: (negativePrompt) => set({ negativePrompt }),
  setStylePreset: (stylePreset) => set({ stylePreset }),
  setSelectedModelId: (selectedModelId) => set({ selectedModelId }),
  setDimensions: (width, height) => set({ width, height }),
  setSteps: (steps) => set({ steps: Math.min(50, Math.max(1, Math.round(steps))) }),
  setCfgScale: (cfgScale) =>
    set({ cfgScale: Math.round(Math.min(15, Math.max(1, cfgScale)) * 10) / 10 }),
  setSeed: (seed) => set({ seed: Number.isFinite(seed) ? Math.trunc(seed) : -1 }),
  setOffloadToCpu: (offloadToCpu) => set({ offloadToCpu }),
  setClipOnCpu: (clipOnCpu) => set({ clipOnCpu }),
  setVaeTiling: (vaeTiling) => set({ vaeTiling }),
  setDiffusionFa: (diffusionFa) => set({ diffusionFa }),
  setAutoUnloadLlm: (autoUnloadLlm) => set({ autoUnloadLlm }),
  setCustomDiffusionPath: (customDiffusionPath) => set({ customDiffusionPath }),
  setCustomVaePath: (customVaePath) => set({ customVaePath }),
  setCustomLlmPath: (customLlmPath) => set({ customLlmPath }),
  setSelectedImageId: (selectedImageId) => {
    touchImageLru(selectedImageId, get().imageDataUrls);
    set({ selectedImageId });
  },
  setLightboxImageId: (lightboxImageId) => {
    touchImageLru(lightboxImageId, get().imageDataUrls);
    set({ lightboxImageId });
  },

  hydrate: async () => {
    await Promise.all([get().refreshStatus(), get().refreshGallery()]);
  },

  refreshStatus: async () => {
    if (!isTauriRuntime()) {
      const opt = PREVIEW_IMAGE_GEN_STATUS.optimization;
      set((s) => ({
        status: PREVIEW_IMAGE_GEN_STATUS,
        ...(s.initializedHardwareDefaults
          ? {}
          : {
              selectedModelId: opt.recommendedModelId,
              width: opt.defaultWidth,
              height: opt.defaultHeight,
              diffusionFa: opt.diffusionFa,
              offloadToCpu: opt.offloadToCpu,
              clipOnCpu: opt.clipOnCpu,
              vaeTiling: opt.vaeTiling,
              autoUnloadLlm: opt.autoUnloadLlm,
              initializedHardwareDefaults: true,
            }),
      }));
      return;
    }

    try {
      const sdOverride = useSettingsStore.getState().sdBinaryOverride.trim() || null;
      const status = await api.getImageGenStatus(sdOverride);
      const installedModel = status.models.find((m) => m.installed);
      const opt = status.optimization;

      set((s) => {
        const nextModel =
          s.selectedModelId === 'custom'
            ? 'custom'
            : status.models.some((m) => m.id === s.selectedModelId && m.installed)
              ? s.selectedModelId
              : (installedModel?.id ?? opt.recommendedModelId);

        return {
          status,
          selectedModelId: nextModel,
          ...(s.initializedHardwareDefaults
            ? {}
            : {
                width: opt.defaultWidth,
                height: opt.defaultHeight,
                diffusionFa: opt.diffusionFa,
                offloadToCpu: opt.offloadToCpu,
                clipOnCpu: opt.clipOnCpu,
                vaeTiling: opt.vaeTiling,
                autoUnloadLlm: opt.autoUnloadLlm,
                initializedHardwareDefaults: true,
              }),
        };
      });
    } catch {
      // ignore transient startup probe errors
    }
  },

  refreshGallery: async () => {
    if (!isTauriRuntime()) return;
    try {
      const gallery = await api.listGeneratedImages(120);
      set((s) => ({
        gallery,
        selectedImageId: s.selectedImageId ?? gallery[0]?.id ?? null,
      }));
      const firstId = gallery[0]?.id;
      if (firstId && !get().imageDataUrls[firstId]) {
        void get().ensureImageDataUrl(firstId);
      }
    } catch {
      // ignore
    }
  },

  ensureImageDataUrl: (imageId) => {
    const currentState = get();
    const existing = currentState.imageDataUrls[imageId];
    if (existing) {
      touchImageLru(imageId, currentState.imageDataUrls);
      return Promise.resolve(existing);
    }
    if (!isTauriRuntime()) return Promise.resolve(null);

    const existingPromise = inFlightImageLoads.get(imageId);
    if (existingPromise) {
      return existingPromise;
    }

    const version = imageLoadVersions.get(imageId) ?? 0;
    set((s) => ({ loadingImageIds: { ...s.loadingImageIds, [imageId]: true } }));

    let resolveLoad!: (value: string | null) => void;
    const loadPromise = new Promise<string | null>((resolve) => {
      resolveLoad = resolve;
    });
    inFlightImageLoads.set(imageId, loadPromise);

    const cleanupPending = () => {
      if (inFlightImageLoads.get(imageId) === loadPromise) {
        inFlightImageLoads.delete(imageId);
      }
      set((s) => {
        if (!(imageId in s.loadingImageIds)) return s;
        const { [imageId]: _, ...restLoading } = s.loadingImageIds;
        return { loadingImageIds: restLoading };
      });
    };

    const task: QueuedImageLoad = {
      imageId,
      version,
      cancel: () => {
        cleanupPending();
        resolveLoad(null);
      },
      start: () => {
        activeImageLoadCount += 1;
        void api
          .readGeneratedImageDataUrl(imageId)
          .then((dataUrl) => {
            if ((imageLoadVersions.get(imageId) ?? 0) !== version) {
              cleanupPending();
              resolveLoad(null);
              return;
            }
            if (inFlightImageLoads.get(imageId) === loadPromise) {
              inFlightImageLoads.delete(imageId);
            }
            set((s) => {
              const { [imageId]: _, ...restLoading } = s.loadingImageIds;
              const pinned = buildPinnedImageIds(s.selectedImageId, s.lightboxImageId);
              return {
                imageDataUrls: upsertImageDataUrlWithLru(s.imageDataUrls, imageId, dataUrl, pinned),
                loadingImageIds: restLoading,
              };
            });
            resolveLoad(dataUrl);
          })
          .catch(() => {
            cleanupPending();
            resolveLoad(null);
          })
          .finally(() => {
            activeImageLoadCount = Math.max(0, activeImageLoadCount - 1);
            drainImageLoadQueue();
          });
      },
    };

    pendingImageLoadQueue.push(task);
    drainImageLoadQueue();
    return loadPromise;
  },

  installEngine: async () => {
    if (!isTauriRuntime()) return;
    const isEn = useSettingsStore.getState().locale === 'en';
    set({
      engineDownload: {
        downloadId: 'image-engine-pack',
        filename: 'sd-cli',
        stage: 'downloading',
        downloadedBytes: 0,
        totalBytes: null,
        percent: 0,
        speedBytesPerSec: 0,
        etaSeconds: null,
      },
    });
    try {
      const status = await api.installImageEngine((ev) => {
        set({ engineDownload: ev });
      });
      set({ status, engineDownload: null });
      useNotificationStore.getState().notify({
        title: isEn ? 'Image Engine Ready' : 'موتور تولید تصویر آماده شد',
        message: isEn
          ? 'stable-diffusion.cpp (sd-cli) was installed and verified.'
          : 'موتور آفلاین stable-diffusion.cpp (sd-cli) با موفقیت نصب و آماده اجرا شد.',
        tone: 'success',
        category: 'download',
      });
      void useSettingsStore.getState().refreshStorageStats();
    } catch (err) {
      set({ engineDownload: null });
      const payload = extractErrorPayload(err);
      if (payload.code === 'CANCELLED') {
        notify({
          message: isEn ? 'Engine download cancelled.' : 'دانلود موتور تصویر متوقف شد.',
          tone: 'info',
          category: 'system',
        });
      } else {
        notifyErrorPayload(payload, { category: 'download' });
      }
    }
  },

  cancelEngineInstall: async () => {
    if (!isTauriRuntime()) return;
    await api.cancelDownload('image-engine-pack').catch(() => {});
  },

  downloadModel: async (modelId) => {
    if (!isTauriRuntime()) return;
    const settings = useSettingsStore.getState();
    const isEn = settings.locale === 'en';
    set((s) => ({
      modelDownloads: {
        ...s.modelDownloads,
        [modelId]: {
          downloadId: `img-${modelId}`,
          filename: modelId,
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
      const installed = await api.downloadImageModel(
        modelId,
        (ev) => {
          set((s) => ({ modelDownloads: { ...s.modelDownloads, [modelId]: ev } }));
        },
        {
          hfToken: settings.hfToken || null,
          hfMirror: settings.hfMirror || null,
        },
      );
      set((s) => {
        const { [modelId]: _, ...rest } = s.modelDownloads;
        return { modelDownloads: rest, selectedModelId: installed.id };
      });
      await get().refreshStatus();
      void useSettingsStore.getState().refreshStorageStats();
      useNotificationStore.getState().notify({
        title: isEn ? 'Z-Image-Turbo Ready' : 'بسته Z-Image-Turbo آماده شد',
        message: isEn
          ? `${installed.name} and shared encoder/VAE are ready for offline generation.`
          : `مدل ${installed.displayNameFa} همراه با انکودر Qwen3-4B و VAE با موفقیت نصب شد.`,
        tone: 'success',
        category: 'download',
        playSound: settings.notifyOnDownloadComplete,
        desktopNotify: settings.notifyOnDownloadComplete,
      });
    } catch (err) {
      set((s) => {
        const { [modelId]: _, ...rest } = s.modelDownloads;
        return { modelDownloads: rest };
      });
      const payload = extractErrorPayload(err);
      if (payload.code === 'CANCELLED') {
        notify({
          message: isEn
            ? 'Download paused — progress is preserved on disk.'
            : 'دانلود متوقف شد؛ پیشرفت قبلی روی دیسک حفظ شده است.',
          tone: 'info',
          category: 'system',
        });
      } else {
        notifyErrorPayload(payload, { category: 'download' });
      }
    }
  },

  cancelModelDownload: async (modelId) => {
    if (!isTauriRuntime()) return;
    await api.cancelDownload(`img-${modelId}`).catch(() => {});
  },

  removeModel: async (modelId) => {
    if (!isTauriRuntime()) return;
    const isEn = useSettingsStore.getState().locale === 'en';
    try {
      await api.removeImageModel(modelId);
      await get().refreshStatus();
      void useSettingsStore.getState().refreshStorageStats();
      notify({
        message: isEn ? 'Image model removed from disk.' : 'بسته مدل تصویر از حافظه حذف شد.',
        tone: 'info',
        category: 'system',
      });
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'model' });
    }
  },

  enhancePromptWithLlm: async () => {
    const state = get();
    const settings = useSettingsStore.getState();
    const isEn = settings.locale === 'en';
    if (!state.prompt.trim()) {
      notify({
        message: isEn
          ? 'Enter a Persian or English idea first.'
          : 'ابتدا ایده تصویر خود را به فارسی یا انگلیسی بنویسید.',
        tone: 'info',
        category: 'system',
      });
      return;
    }

    if (!isTauriRuntime()) {
      const styleObj = IMAGE_STYLE_PRESETS.find((p) => p.id === state.stylePreset);
      const demo = `Sunlit atmospheric composition depicting ${state.prompt.trim()}, rich architectural materials, balanced depth, soft warm highlights${
        styleObj?.suffixEn ? `, ${styleObj.suffixEn}` : ''
      }`;
      set({ enhancedPrompt: demo });
      return;
    }

    set({ isEnhancingPrompt: true });
    try {
      const styleObj = IMAGE_STYLE_PRESETS.find((p) => p.id === state.stylePreset);
      const res = await api.enhanceImagePrompt(state.prompt.trim(), {
        styleHint: styleObj && styleObj.id !== 'none' ? styleObj.labelEn : null,
        remoteProvider: settings.useRemoteProvider ? settings.remoteProvider : null,
      });
      set({ enhancedPrompt: res.enhancedPrompt, isEnhancingPrompt: false });
      notify({
        message: isEn
          ? `Visual prompt refined using ${res.providerLabel}.`
          : `پرامپت بصری با کمک ${res.providerLabel} بهینه‌سازی شد.`,
        tone: 'success',
        category: 'system',
      });
    } catch (err) {
      set({ isEnhancingPrompt: false });
      const payload = extractErrorPayload(err);
      if (payload.code === 'SIDECAR_NOT_RUNNING') {
        notify({
          message: isEn
            ? 'Load a local LLM (or enable Remote Provider) to auto-translate & enhance prompts — or generate directly with Z-Image-Turbo.'
            : 'برای ترجمه و تقویت خودکار پرامپت ابتدا یک مدل گفت‌وگو بارگذاری کنید؛ همچنین می‌توانید مستقیم با Z-Image-Turbo تولید کنید.',
          tone: 'info',
          category: 'system',
        });
      } else {
        notifyErrorPayload(payload, { category: 'chat' });
      }
    }
  },

  generate: async () => {
    const state = get();
    const settings = useSettingsStore.getState();
    const isEn = settings.locale === 'en';
    const rawPrompt = state.prompt.trim();

    if (!rawPrompt) {
      notify({
        message: isEn
          ? 'Please describe the image you want to create.'
          : 'لطفاً توصیف تصویر را وارد کنید.',
        tone: 'info',
        category: 'system',
      });
      return;
    }

    if (!isTauriRuntime()) {
      notify({
        message: isEn
          ? 'Offline Z-Image-Turbo generation runs in the FYBY desktop app.'
          : 'تولید تصویر آفلاین Z-Image-Turbo در نسخه دسکتاپ فای بای اجرا می‌شود.',
        tone: 'info',
        category: 'system',
      });
      return;
    }

    const finalPrompt = composeFinalImagePrompt(rawPrompt, state.enhancedPrompt, state.stylePreset);

    set({
      isGenerating: true,
      activeJobId: null,
      generationProgress: {
        jobId: 'pending',
        stage: 'loading',
        currentStep: 0,
        totalSteps: state.steps,
        percent: 4,
        messageFa: 'در حال آماده‌سازی موتور Z-Image-Turbo…',
        messageEn: 'Preparing Z-Image-Turbo engine…',
        unloadedLlmForVram: false,
      },
    });

    try {
      const result = await api.generateImage(
        {
          prompt: rawPrompt,
          enhancedPrompt: finalPrompt !== rawPrompt ? finalPrompt : null,
          negativePrompt: state.negativePrompt.trim() || null,
          stylePreset: state.stylePreset,
          modelId: state.selectedModelId,
          width: state.width,
          height: state.height,
          steps: state.steps,
          cfgScale: state.cfgScale,
          seed: state.seed,
          offloadToCpu: state.offloadToCpu,
          clipOnCpu: state.clipOnCpu,
          vaeTiling: state.vaeTiling,
          diffusionFa: state.diffusionFa,
          autoUnloadLlm: state.autoUnloadLlm,
          binaryOverride: settings.sdBinaryOverride.trim() || null,
          customDiffusionPath:
            state.selectedModelId === 'custom' ? state.customDiffusionPath.trim() || null : null,
          customVaePath:
            state.selectedModelId === 'custom' ? state.customVaePath.trim() || null : null,
          customLlmPath:
            state.selectedModelId === 'custom' ? state.customLlmPath.trim() || null : null,
        },
        (ev) => {
          set({
            activeJobId: ev.jobId,
            generationProgress: ev,
          });
        },
      );

      set((s) => {
        const pinned = buildPinnedImageIds(result.record.id, s.lightboxImageId);
        return {
          isGenerating: false,
          activeJobId: null,
          generationProgress: null,
          gallery: [result.record, ...s.gallery.filter((g) => g.id !== result.record.id)],
          imageDataUrls: upsertImageDataUrlWithLru(
            s.imageDataUrls,
            result.record.id,
            result.dataUrl,
            pinned,
          ),
          selectedImageId: result.record.id,
        };
      });

      if (result.unloadedLlmForVram) {
        void useModelStore.getState().refreshSidecar();
      }
      void useSettingsStore.getState().refreshStorageStats();

      useNotificationStore.getState().notify({
        title: isEn ? 'Image Generated' : 'تصویر ساخته شد',
        message: isEn
          ? `Rendered ${result.record.width}×${result.record.height} in ${(result.record.generationMs / 1000).toFixed(1)}s.`
          : `تصویر ${result.record.width}×${result.record.height} در ${(result.record.generationMs / 1000).toFixed(1)} ثانیه ساخته شد.`,
        tone: 'success',
        category: 'chat',
        playSound: settings.notifyOnGenerationComplete,
        desktopNotify: settings.notifyOnGenerationComplete,
      });
    } catch (err) {
      set({ isGenerating: false, activeJobId: null, generationProgress: null });
      const payload = extractErrorPayload(err);
      if (payload.code === 'CANCELLED') {
        notify({
          message: isEn ? 'Image generation cancelled.' : 'تولید تصویر متوقف شد.',
          tone: 'info',
          category: 'system',
        });
      } else {
        notifyErrorPayload(payload, { category: 'model' });
        if (
          payload.code === 'IMAGE_BINARY_NOT_FOUND' ||
          payload.code === 'IMAGE_MODEL_NOT_INSTALLED'
        ) {
          set({ activeTab: 'models' });
        }
      }
    }
  },

  cancelGeneration: async () => {
    if (!isTauriRuntime()) return;
    const jobId = get().activeJobId;
    await api.cancelImageGeneration(jobId).catch(() => {});
  },

  deleteImage: async (imageId) => {
    if (!isTauriRuntime()) return;
    const isEn = useSettingsStore.getState().locale === 'en';
    try {
      await api.deleteGeneratedImage(imageId);
      cancelPendingImageLoads(imageId);
      removeImageFromLru(imageId);
      set((s) => {
        const nextGallery = s.gallery.filter((item) => item.id !== imageId);
        const { [imageId]: _, ...restUrls } = s.imageDataUrls;
        const { [imageId]: __, ...restLoading } = s.loadingImageIds;
        return {
          gallery: nextGallery,
          imageDataUrls: restUrls,
          loadingImageIds: restLoading,
          selectedImageId:
            s.selectedImageId === imageId ? (nextGallery[0]?.id ?? null) : s.selectedImageId,
          lightboxImageId: s.lightboxImageId === imageId ? null : s.lightboxImageId,
        };
      });
      void useSettingsStore.getState().refreshStorageStats();
      notify({
        message: isEn ? 'Image deleted.' : 'تصویر از نگارخانه حذف شد.',
        tone: 'info',
        category: 'system',
      });
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
    }
  },

  exportImage: async (record) => {
    if (!isTauriRuntime()) return;
    const isEn = useSettingsStore.getState().locale === 'en';
    const defaultName = `fyby-zimage-${record.seed}.png`;
    const dest = await pickPngSavePath(defaultName);
    if (!dest) return;
    try {
      await api.exportGeneratedImage(record.id, dest);
      notify({
        message: isEn ? 'Image saved as PNG.' : 'تصویر با موفقیت ذخیره شد.',
        tone: 'success',
        category: 'system',
      });
    } catch (err) {
      notifyErrorPayload(extractErrorPayload(err), { category: 'system' });
    }
  },

  reuseParameters: (record) => {
    const presetValid = IMAGE_STYLE_PRESETS.some((p) => p.id === record.stylePreset);
    set({
      activeTab: 'create',
      prompt: record.prompt,
      enhancedPrompt: record.enhancedPrompt ?? '',
      negativePrompt: record.negativePrompt,
      stylePreset: presetValid ? (record.stylePreset as ImageStylePresetId) : 'none',
      selectedModelId: record.modelId,
      width: record.width,
      height: record.height,
      steps: record.steps,
      cfgScale: record.cfgScale,
      seed: record.seed,
      selectedImageId: record.id,
      lightboxImageId: null,
    });
  },
}));
