import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ImageStudioModal } from '@/components/imagegen/ImageStudioModal';
import { composeFinalImagePrompt, useImageGenStore } from '@/stores/imageGenStore';
import { useSettingsStore } from '@/stores/settingsStore';

describe('FYBY Image Studio (Z-Image-Turbo)', () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;
  const origShowModal = HTMLDialogElement.prototype.showModal;
  const origClose = HTMLDialogElement.prototype.close;

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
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
    useSettingsStore.setState({ activeModal: null, theme: 'dark', locale: 'fa' });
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
});
