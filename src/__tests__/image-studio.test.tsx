import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ImageStudioModal } from '@/components/imagegen/ImageStudioModal';
import { api } from '@/lib/tauri';
import type { GeneratedImageRecord } from '@/lib/types';
import {
  composeFinalImagePrompt,
  MAX_CACHED_IMAGE_DATA_URLS,
  MAX_CONCURRENT_IMAGE_LOADS,
  useImageGenStore,
} from '@/stores/imageGenStore';
import { useSettingsStore } from '@/stores/settingsStore';

function makeGalleryRecords(count: number): GeneratedImageRecord[] {
  return Array.from({ length: count }, (_, idx) => ({
    id: `img-${idx + 1}`,
    prompt: `Persian courtyard ${idx + 1}`,
    enhancedPrompt: null,
    negativePrompt: '',
    modelId: 'z-image-turbo-q4_0',
    stylePreset: 'none',
    width: 1024,
    height: 1024,
    steps: 8,
    cfgScale: 1.0,
    seed: 1000 + idx,
    filePath: `/tmp/images/img-${idx + 1}.png`,
    fileSizeBytes: 1024 * 512,
    generationMs: 1200,
    createdAt: new Date(1_700_000_000_000 - idx * 1000).toISOString(),
  }));
}

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (err: unknown) => void;
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (err: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

class MockIntersectionObserver {
  static instances: MockIntersectionObserver[] = [];

  callback: IntersectionObserverCallback;
  options?: IntersectionObserverInit;
  elements = new Set<Element>();

  constructor(callback: IntersectionObserverCallback, options?: IntersectionObserverInit) {
    this.callback = callback;
    this.options = options;
    MockIntersectionObserver.instances.push(this);
  }

  observe = (el: Element) => {
    this.elements.add(el);
  };

  unobserve = (el: Element) => {
    this.elements.delete(el);
  };

  disconnect = () => {
    this.elements.clear();
  };

  takeRecords = () => [];

  trigger(el: Element, isIntersecting: boolean) {
    if (!this.elements.has(el)) return;
    this.callback(
      [
        {
          target: el,
          isIntersecting,
          intersectionRatio: isIntersecting ? 1 : 0,
        } as IntersectionObserverEntry,
      ],
      this as unknown as IntersectionObserver,
    );
  }

  static triggerAllForElements(predicate: (el: Element) => boolean) {
    for (const instance of MockIntersectionObserver.instances) {
      for (const el of instance.elements) {
        instance.trigger(el, predicate(el));
      }
    }
  }

  static reset() {
    MockIntersectionObserver.instances = [];
  }
}

describe('FYBY Image Studio (Z-Image-Turbo)', () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;
  const origShowModal = HTMLDialogElement.prototype.showModal;
  const origClose = HTMLDialogElement.prototype.close;

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    MockIntersectionObserver.reset();
    host = document.createElement('div');
    document.body.appendChild(host);
    root = createRoot(host);

    HTMLDialogElement.prototype.showModal = function showModalMock() {
      this.setAttribute('open', '');
    };
    HTMLDialogElement.prototype.close = function closeMock() {
      this.removeAttribute('open');
    };

    useSettingsStore.setState({
      activeModal: 'imagegen',
      locale: 'en',
      theme: 'dark',
      numerals: 'persian',
    });
    useImageGenStore.setState({
      activeTab: 'create',
      prompt: '',
      enhancedPrompt: '',
      negativePrompt: '',
      stylePreset: 'none',
      width: 1024,
      height: 1024,
      steps: 8,
      cfgScale: 1.0,
      seed: -1,
      gallery: [],
      imageDataUrls: {},
      loadingImageIds: {},
      selectedImageId: null,
      lightboxImageId: null,
      initializedHardwareDefaults: false,
    });
  });

  afterEach(async () => {
    await act(() => root.unmount());
    host.remove();
    HTMLDialogElement.prototype.showModal = origShowModal;
    HTMLDialogElement.prototype.close = origClose;
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    useSettingsStore.setState({ activeModal: null, theme: 'dark', locale: 'fa' });
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('composes style preset descriptors cleanly without mutating empty prompts', () => {
    expect(composeFinalImagePrompt('', '', 'photorealistic')).toBe('');
    expect(composeFinalImagePrompt('Persian garden', '', 'none')).toBe('Persian garden');
    expect(
      composeFinalImagePrompt('Persian garden', 'Sunlit courtyard in Kashan', 'persian_miniature'),
    ).toContain('lapis lazuli');
  });

  it('renders Create, Gallery, and Models & Engine tabs with Z-Image-Turbo catalog', async () => {
    await act(async () => {
      root.render(<ImageStudioModal />);
    });

    expect(host.textContent).toContain('Image Studio');
    expect(host.textContent).toContain('Z-Image-Turbo');

    // Aspect ratio switch updates resolution cleanly
    const wideBtn = host.querySelector<HTMLButtonElement>('[data-aspect-ratio="16:9"]');
    expect(wideBtn).not.toBeNull();
    await act(async () => {
      wideBtn!.click();
    });
    expect(useImageGenStore.getState().width).toBe(1024);
    expect(useImageGenStore.getState().height).toBe(576);

    // Style preset toggle
    const miniatureBtn = host.querySelector<HTMLButtonElement>(
      '[data-style-preset="persian_miniature"]',
    );
    expect(miniatureBtn).not.toBeNull();
    await act(async () => {
      miniatureBtn!.click();
    });
    expect(useImageGenStore.getState().stylePreset).toBe('persian_miniature');

    // Switch to Models & Engine tab and verify curated Z-Image-Turbo quantizations
    const modelsTab = host.querySelector<HTMLButtonElement>('#fyby-imagegen-tabs-models');
    expect(modelsTab).not.toBeNull();
    await act(async () => {
      modelsTab!.click();
    });
    expect(host.textContent).toContain('Z-Image-Turbo (Q4_0)');
    expect(host.textContent).toContain('Z-Image-Turbo (Q3_K)');
    expect(host.textContent).toContain('Z-Image-Turbo (Q6_K)');
    expect(host.textContent).toContain('Install Engine');

    // Switch to Gallery tab
    const galleryTab = host.querySelector<HTMLButtonElement>('#fyby-imagegen-tabs-gallery');
    expect(galleryTab).not.toBeNull();
    await act(async () => {
      galleryTab!.click();
    });
    expect(host.textContent).toContain('No generated images yet');
  });

  it('renders cleanly in Persian RTL with localized numerals', async () => {
    useSettingsStore.setState({
      activeModal: 'imagegen',
      locale: 'fa',
      numerals: 'persian',
      theme: 'light',
    });

    await act(async () => {
      root.render(<ImageStudioModal />);
    });

    expect(host.textContent).toContain('استودیو تولید تصویر');
    expect(host.textContent).toContain('۱۰۲۴ × ۱۰۲۴');
  });

  it('shows bilingual manual-path guidance instead of one-click setup when enginePack is null', async () => {
    const prevStatus = useImageGenStore.getState().status;
    expect(prevStatus).not.toBeNull();
    const manualStatus = {
      ...(prevStatus as NonNullable<typeof prevStatus>),
      binaryFound: false,
      binaryPath: null,
      enginePack: null,
    };

    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    vi.spyOn(api, 'getImageGenStatus').mockResolvedValue(manualStatus);
    vi.spyOn(api, 'listGeneratedImages').mockResolvedValue([]);
    const openSettingsSpy = vi.spyOn(useSettingsStore.getState(), 'openSettingsTab');

    try {
      useImageGenStore.setState({
        activeTab: 'create',
        status: manualStatus,
      });

      await act(async () => {
        root.render(<ImageStudioModal />);
      });
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });

      expect(host.textContent).not.toContain('One-click setup required');
      expect(host.textContent).toContain('backends/sd/');
      expect(host.textContent).toContain('Settings → Hardware & Remote');

      const tab1Cta = host.querySelector<HTMLButtonElement>('#fyby-imagegen-setup-cta');
      expect(tab1Cta).not.toBeNull();
      await act(async () => {
        tab1Cta?.click();
      });
      expect(openSettingsSpy).toHaveBeenCalledWith('hardware');

      // Reopen on Models & Engine tab in Persian and verify manual hint + Settings CTA (and no 1-click install button)
      useSettingsStore.setState({ activeModal: 'imagegen', locale: 'fa' });
      useImageGenStore.setState({ activeTab: 'models' });
      await act(async () => {
        root.render(<ImageStudioModal />);
      });
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });

      expect(host.querySelector('#fyby-install-sd-engine-btn')).toBeNull();
      expect(host.querySelector('[data-imagegen-manual-hint]')).not.toBeNull();
      expect(host.textContent).not.toContain('نصب یک‌کلیکی موتور آفلاین تصویر');
      expect(host.textContent).toContain('تنظیمات ← سخت‌افزار و سرور');

      const tab3SettingsBtn = host.querySelector<HTMLButtonElement>('#fyby-sd-engine-settings-btn');
      expect(tab3SettingsBtn).not.toBeNull();
      await act(async () => {
        tab3SettingsBtn?.click();
      });
      expect(openSettingsSpy).toHaveBeenCalledTimes(2);
      expect(openSettingsSpy).toHaveBeenLastCalledWith('hardware');
    } finally {
      useImageGenStore.setState({ status: prevStatus });
    }
  });

  it('gates 120-item gallery thumbnail IPC calls to visible cards and caps retained cache entries', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    vi.stubGlobal('IntersectionObserver', MockIntersectionObserver);

    const records = makeGalleryRecords(120);
    vi.spyOn(api, 'getImageGenStatus').mockRejectedValue(new Error('skip status'));
    vi.spyOn(api, 'listGeneratedImages').mockResolvedValue(records);
    const readSpy = vi
      .spyOn(api, 'readGeneratedImageDataUrl')
      .mockImplementation(async (id) => `data:image/png;base64,${id}`);

    useImageGenStore.setState({
      activeTab: 'gallery',
      gallery: records,
      imageDataUrls: {},
      loadingImageIds: {},
      selectedImageId: null,
      lightboxImageId: null,
    });

    await act(async () => {
      root.render(<ImageStudioModal />);
    });

    // Only the first stage preload from refreshGallery (img-1) should have run;
    // off-screen GalleryThumb cards must NOT trigger readGeneratedImageDataUrl.
    const callsAfterMount = new Set(readSpy.mock.calls.map(([id]) => id));
    expect(callsAfterMount.size).toBeLessThanOrEqual(1);
    expect(MockIntersectionObserver.instances.length).toBe(120);

    // Simulate 12 visible cards entering the viewport (with rootMargin: 200px)
    const visiblePrompts = new Set(records.slice(0, 12).map((r) => r.prompt));
    await act(async () => {
      MockIntersectionObserver.triggerAllForElements((el) =>
        visiblePrompts.has(el.getAttribute('aria-label') ?? ''),
      );
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });

    // Initial visible load should issue only 12 IPC calls instead of 120
    expect(readSpy.mock.calls.length).toBe(12);
    expect(Object.keys(useImageGenStore.getState().imageDataUrls).length).toBe(12);

    // Parent re-render (e.g. changing prompt state) should not re-trigger IPC calls
    await act(async () => {
      useImageGenStore.getState().setPrompt('unrelated update');
    });
    expect(readSpy.mock.calls.length).toBe(12);

    // Scroll through 50 additional cards in batches and verify peak retained cache stays capped at 36
    let peakRetained = Object.keys(useImageGenStore.getState().imageDataUrls).length;
    for (let start = 12; start < 62; start += 10) {
      const batchPrompts = new Set(records.slice(start, start + 10).map((r) => r.prompt));
      await act(async () => {
        MockIntersectionObserver.triggerAllForElements((el) =>
          batchPrompts.has(el.getAttribute('aria-label') ?? ''),
        );
      });
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
      peakRetained = Math.max(
        peakRetained,
        Object.keys(useImageGenStore.getState().imageDataUrls).length,
      );
    }

    expect(peakRetained).toBeLessThanOrEqual(MAX_CACHED_IMAGE_DATA_URLS);
    expect(Object.keys(useImageGenStore.getState().imageDataUrls).length).toBe(
      MAX_CACHED_IMAGE_DATA_URLS,
    );
  });

  it('falls back to eager GalleryThumb loading when IntersectionObserver is unavailable', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    vi.stubGlobal('IntersectionObserver', undefined);

    const records = makeGalleryRecords(3);
    vi.spyOn(api, 'getImageGenStatus').mockRejectedValue(new Error('skip status'));
    vi.spyOn(api, 'listGeneratedImages').mockResolvedValue(records);
    const readSpy = vi
      .spyOn(api, 'readGeneratedImageDataUrl')
      .mockImplementation(async (id) => `data:image/png;base64,${id}`);

    useImageGenStore.setState({
      activeTab: 'gallery',
      gallery: records,
      imageDataUrls: {},
      loadingImageIds: {},
      selectedImageId: null,
      lightboxImageId: null,
    });

    await act(async () => {
      root.render(<ImageStudioModal />);
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });

    expect(readSpy).toHaveBeenCalledTimes(3);
    expect(Object.keys(useImageGenStore.getState().imageDataUrls)).toEqual([
      'img-1',
      'img-2',
      'img-3',
    ]);
  });

  it('bounds concurrent ensureImageDataUrl IPC calls and deduplicates duplicate requests', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};

    const deferreds = new Map<string, Deferred<string>>();
    let inFlight = 0;
    let maxInFlight = 0;

    const readSpy = vi.spyOn(api, 'readGeneratedImageDataUrl').mockImplementation((id) => {
      inFlight += 1;
      maxInFlight = Math.max(maxInFlight, inFlight);
      const deferred = createDeferred<string>();
      deferreds.set(id, deferred);
      return deferred.promise.finally(() => {
        inFlight -= 1;
      });
    });

    const store = useImageGenStore.getState();
    const duplicateA = store.ensureImageDataUrl('img-1');
    const duplicateB = store.ensureImageDataUrl('img-1');
    expect(duplicateA).toBe(duplicateB);

    const pending = [duplicateA];
    for (let i = 2; i <= 10; i += 1) {
      pending.push(store.ensureImageDataUrl(`img-${i}`));
    }

    // Immediately at most MAX_CONCURRENT_IMAGE_LOADS (4) IPC calls should be active
    expect(inFlight).toBe(MAX_CONCURRENT_IMAGE_LOADS);
    expect(maxInFlight).toBe(MAX_CONCURRENT_IMAGE_LOADS);
    expect(readSpy).toHaveBeenCalledTimes(MAX_CONCURRENT_IMAGE_LOADS);

    // Resolve tasks one by one as they become active
    for (let i = 1; i <= 10; i += 1) {
      const id = `img-${i}`;
      const deferred = deferreds.get(id);
      expect(deferred).toBeDefined();
      deferred!.resolve(`data:image/png;base64,${id}`);
      await Promise.resolve();
      await Promise.resolve();
    }

    const results = await Promise.all(pending);
    expect(await duplicateB).toBe('data:image/png;base64,img-1');
    expect(results[0]).toBe('data:image/png;base64,img-1');
    expect(results[9]).toBe('data:image/png;base64,img-10');
    expect(readSpy).toHaveBeenCalledTimes(10);
    expect(maxInFlight).toBe(MAX_CONCURRENT_IMAGE_LOADS);
  });

  it('evicts oldest unpinned LRU entries while keeping selectedImageId and lightboxImageId pinned', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    vi.spyOn(api, 'readGeneratedImageDataUrl').mockImplementation(
      async (id) => `data:image/png;base64,${id}`,
    );

    const store = useImageGenStore.getState();
    // Fill cache to capacity: img-1 .. img-36
    for (let i = 1; i <= MAX_CACHED_IMAGE_DATA_URLS; i += 1) {
      await store.ensureImageDataUrl(`img-${i}`);
    }

    // Pin img-1 (selected) and img-2 (lightbox), and touch img-3 via cache hit
    store.setSelectedImageId('img-1');
    store.setLightboxImageId('img-2');
    const cachedHit = await store.ensureImageDataUrl('img-3');
    expect(cachedHit).toBe('data:image/png;base64,img-3');

    // Load 2 more images -> oldest unpinned entries (img-4 and img-5) should be evicted
    await store.ensureImageDataUrl('img-37');
    await store.ensureImageDataUrl('img-38');

    const cache = useImageGenStore.getState().imageDataUrls;
    expect(Object.keys(cache).length).toBe(MAX_CACHED_IMAGE_DATA_URLS);
    expect(cache['img-1']).toBeDefined();
    expect(cache['img-2']).toBeDefined();
    expect(cache['img-3']).toBeDefined();
    expect(cache['img-4']).toBeUndefined();
    expect(cache['img-5']).toBeUndefined();
    expect(cache['img-37']).toBeDefined();
    expect(cache['img-38']).toBeDefined();
  });

  it('reloads an evicted thumbnail when opened in lightbox and cleans up deleted in-flight loads', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    vi.stubGlobal('IntersectionObserver', MockIntersectionObserver);

    const records = makeGalleryRecords(6);
    vi.spyOn(api, 'getImageGenStatus').mockRejectedValue(new Error('skip status'));
    vi.spyOn(api, 'listGeneratedImages').mockResolvedValue(records);
    vi.spyOn(api, 'deleteGeneratedImage').mockResolvedValue(undefined);

    const deferreds = new Map<string, Deferred<string>>();
    const readSpy = vi.spyOn(api, 'readGeneratedImageDataUrl').mockImplementation((id) => {
      const deferred = createDeferred<string>();
      deferreds.set(id, deferred);
      return deferred.promise;
    });

    // Render modal with lightbox opened on an image that is NOT in imageDataUrls (simulating eviction)
    useImageGenStore.setState({
      activeTab: 'gallery',
      gallery: records,
      imageDataUrls: {},
      loadingImageIds: {},
      selectedImageId: 'img-1',
      lightboxImageId: 'img-5',
    });

    await act(async () => {
      root.render(<ImageStudioModal />);
    });

    // Both selectedImageId (img-1) and lightboxImageId (img-5) should be requested
    expect(readSpy).toHaveBeenCalledWith('img-5');
    await act(async () => {
      deferreds.get('img-5')?.resolve('data:image/png;base64,img-5');
      deferreds.get('img-1')?.resolve('data:image/png;base64,img-1');
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(useImageGenStore.getState().imageDataUrls['img-5']).toBe('data:image/png;base64,img-5');
    expect(host.querySelector('.fyby-imgstudio-lightbox img')).not.toBeNull();

    // Start an in-flight load for img-2 and a queued load for img-6 (after saturating 4 slots)
    let p2!: Promise<string | null>;
    let p3!: Promise<string | null>;
    let p4!: Promise<string | null>;
    let p6!: Promise<string | null>;
    await act(async () => {
      p2 = useImageGenStore.getState().ensureImageDataUrl('img-2');
      p3 = useImageGenStore.getState().ensureImageDataUrl('img-3');
      p4 = useImageGenStore.getState().ensureImageDataUrl('img-4');
      p6 = useImageGenStore.getState().ensureImageDataUrl('img-6');

      // Delete img-2 while its IPC call is in flight
      await useImageGenStore.getState().deleteImage('img-2');

      // Resolve stale in-flight img-2 completion — it must be ignored and NOT re-added to cache
      deferreds.get('img-2')?.resolve('data:image/png;base64,stale-img-2');
      deferreds.get('img-3')?.resolve('data:image/png;base64,img-3');
      deferreds.get('img-4')?.resolve('data:image/png;base64,img-4');
      deferreds.get('img-6')?.resolve('data:image/png;base64,img-6');
      await Promise.all([p2, p3, p4, p6]);
    });

    expect(await p2).toBeNull();
    expect(await p3).toBe('data:image/png;base64,img-3');
    expect(await p4).toBe('data:image/png;base64,img-4');
    expect(await p6).toBe('data:image/png;base64,img-6');
    expect(useImageGenStore.getState().imageDataUrls['img-2']).toBeUndefined();
    expect(useImageGenStore.getState().gallery.some((g) => g.id === 'img-2')).toBe(false);
  });

  it('does not enter an LRU eviction/reload loop when >36 thumbs are visible without IntersectionObserver', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    vi.stubGlobal('IntersectionObserver', undefined);

    const records = makeGalleryRecords(50);
    vi.spyOn(api, 'getImageGenStatus').mockRejectedValue(new Error('skip status'));
    vi.spyOn(api, 'listGeneratedImages').mockResolvedValue(records);
    const readSpy = vi
      .spyOn(api, 'readGeneratedImageDataUrl')
      .mockImplementation(async (id) => `data:image/png;base64,${id}`);

    useImageGenStore.setState({
      activeTab: 'gallery',
      gallery: records,
      imageDataUrls: {},
      loadingImageIds: {},
      selectedImageId: null,
      lightboxImageId: null,
    });

    await act(async () => {
      root.render(<ImageStudioModal />);
    });

    // Drain queued batches (50 records across 4-wide queue) + extra ticks to ensure no re-fetch loop
    for (let i = 0; i < 8; i += 1) {
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
    }

    // Each of the 50 thumbnails must be fetched at most once (no eviction -> re-fetch loop!)
    expect(readSpy).toHaveBeenCalledTimes(50);
    expect(Object.keys(useImageGenStore.getState().imageDataUrls).length).toBe(
      MAX_CACHED_IMAGE_DATA_URLS,
    );
  });

  it('does not retry a broken selectedImageId when unrelated thumbnails update imageDataUrls', async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    vi.stubGlobal('IntersectionObserver', MockIntersectionObserver);

    const records = makeGalleryRecords(5);
    vi.spyOn(api, 'getImageGenStatus').mockRejectedValue(new Error('skip status'));
    vi.spyOn(api, 'listGeneratedImages').mockResolvedValue(records);
    const readSpy = vi.spyOn(api, 'readGeneratedImageDataUrl').mockImplementation(async (id) => {
      if (id === 'img-1') {
        throw new Error('missing file');
      }
      return `data:image/png;base64,${id}`;
    });

    useImageGenStore.setState({
      activeTab: 'gallery',
      gallery: records,
      imageDataUrls: {},
      loadingImageIds: {},
      selectedImageId: 'img-1',
      lightboxImageId: null,
    });

    await act(async () => {
      root.render(<ImageStudioModal />);
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });

    const initialCallsForBroken = readSpy.mock.calls.filter(([id]) => id === 'img-1').length;
    expect(initialCallsForBroken).toBe(1);

    // Load unrelated thumbnails (img-2..img-4), replacing imageDataUrls map repeatedly
    const otherPrompts = new Set(records.slice(1, 4).map((r) => r.prompt));
    await act(async () => {
      MockIntersectionObserver.triggerAllForElements((el) =>
        otherPrompts.has(el.getAttribute('aria-label') ?? ''),
      );
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });

    // Broken selectedImageId must NOT have been retried when unrelated thumbs populated imageDataUrls
    const finalCallsForBroken = readSpy.mock.calls.filter(([id]) => id === 'img-1').length;
    expect(finalCallsForBroken).toBe(1);
    expect(useImageGenStore.getState().imageDataUrls['img-2']).toBe('data:image/png;base64,img-2');
  });
});
