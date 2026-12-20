import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Composer } from '@/components/chat/Composer';
import { CommandPalette } from '@/components/common/CommandPalette';
import { ThemeMenu } from '@/components/layout/ThemeMenu';
import { MaterialStudio } from '@/components/settings/MaterialStudio';
import { VoiceManagerModal } from '@/components/tts/VoiceManagerModal';
import { DEFAULT_ICON_PACK, getUiIconUrl } from '@/lib/iconPacks';
import { useSettingsStore } from '@/stores/settingsStore';
import { useTtsStore } from '@/stores/ttsStore';

describe('UI polish & bug fixes', () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;
  const origShowModal = HTMLDialogElement.prototype.showModal;
  const origClose = HTMLDialogElement.prototype.close;

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    host = document.createElement('div');
    document.body.appendChild(host);
    root = createRoot(host);

    // jsdom does not implement native showModal/close on HTMLDialogElement
    HTMLDialogElement.prototype.showModal = function showModalMock() {
      this.setAttribute('open', '');
    };
    HTMLDialogElement.prototype.close = function closeMock() {
      this.removeAttribute('open');
    };
  });

  afterEach(async () => {
    await act(() => root.unmount());
    host.remove();
    HTMLDialogElement.prototype.showModal = origShowModal;
    HTMLDialogElement.prototype.close = origClose;
    useSettingsStore.setState({
      theme: 'dark',
      iconPack: DEFAULT_ICON_PACK,
      locale: 'fa',
      numerals: 'persian',
      activeModal: null,
      commandPaletteOpen: false,
    });
    vi.unstubAllGlobals();
  });

  it('switches mounted composer actions with the pack and Plain theme', async () => {
    useSettingsStore.setState({ theme: 'dark', iconPack: DEFAULT_ICON_PACK });
    await act(() => root.render(<Composer />));
    expect(host.querySelector('#fyby-send-btn .composer-send-key')).not.toBeNull();

    const pack = '04-carbon-and-cinnabar';
    await act(() => useSettingsStore.setState({ iconPack: pack }));
    for (const name of ['send', 'attachment', 'prompt-template', 'microphone'] as const) {
      expect(host.querySelector(`img[data-glyph="${name}"]`)?.getAttribute('src')).toBe(
        getUiIconUrl(pack, name),
      );
    }

    await act(() => useSettingsStore.setState({ theme: 'plain' }));
    expect(host.querySelector('#fyby-send-btn svg[data-glyph="send"] path')).not.toBeNull();
    expect(host.querySelector('svg[data-glyph="attachment"] path')).not.toBeNull();
    expect(host.querySelector('#fyby-send-btn img')).toBeNull();
  });

  it('renders Latin numerals for Voice Speech speed in English mode even when numerals defaults to persian', async () => {
    useSettingsStore.setState({
      locale: 'en',
      numerals: 'persian',
      activeModal: 'voices',
    });
    useTtsStore.setState({ speed: 1.0 });

    await act(() => root.render(<VoiceManagerModal />));

    const presetsText = host.querySelector('.voice-speed-presets')?.textContent ?? '';
    const currentText = host.querySelector('.voice-speed-current')?.textContent ?? '';

    expect(presetsText).toContain('0.8×');
    expect(presetsText).toContain('1.0×');
    expect(presetsText).toContain('1.5×');
    expect(currentText).toBe('1.00×');
    expect(presetsText).not.toMatch(/[۰-۹]/);
    expect(currentText).not.toMatch(/[۰-۹]/);

    // Switching back to Farsi with persian numerals restores Persian digits
    await act(() => useSettingsStore.setState({ locale: 'fa', numerals: 'persian' }));
    expect(host.querySelector('.voice-speed-current')?.textContent).toBe('۱.۰۰×');
    expect(host.querySelector('.voice-speed-presets')?.textContent).toContain('۰.۸×');
  });

  it('renders Command Palette on a carpet WoolSurface in dark and light carpet themes with padded search input, and omits WoolSurface in plain dark', async () => {
    useSettingsStore.setState({ theme: 'dark', commandPaletteOpen: true, locale: 'en' });
    await act(() => root.render(<CommandPalette />));

    const palette = host.querySelector('#fyby-command-palette');
    const input = host.querySelector('#fyby-command-palette-input');
    expect(palette).not.toBeNull();
    expect(palette?.classList.contains('wool-host')).toBe(true);
    expect(palette?.querySelector('.wool-surface')).not.toBeNull();
    expect(input?.classList.contains('fyby-cmd-input')).toBe(true);
    expect(input?.className).toContain('px-3');
    expect(input?.className).toContain('py-2');

    // Light cream carpet theme also keeps WoolSurface
    await act(() => useSettingsStore.getState().setTheme('light'));
    expect(host.querySelector('#fyby-command-palette .wool-surface')).not.toBeNull();

    // Plain dark omits WoolSurface cleanly
    await act(() => useSettingsStore.getState().setTheme('plain'));
    expect(host.querySelector('#fyby-command-palette .wool-surface')).toBeNull();
  });

  it('opens the TopBar ThemeMenu dropdown showing all three themes with swatches and switches themes on selection', async () => {
    useSettingsStore.setState({ theme: 'dark', locale: 'en' });
    await act(() => root.render(<ThemeMenu />));

    const trigger = host.querySelector<HTMLButtonElement>('#fyby-theme-menu-btn')!;
    expect(trigger).not.toBeNull();
    expect(trigger.getAttribute('aria-haspopup')).toBe('menu');
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
    expect(host.querySelector('#fyby-theme-menu')).toBeNull();

    await act(() => trigger.click());
    const menu = host.querySelector('#fyby-theme-menu');
    expect(menu).not.toBeNull();
    expect(trigger.getAttribute('aria-expanded')).toBe('true');

    const options = Array.from(
      host.querySelectorAll<HTMLButtonElement>('#fyby-theme-menu [role="menuitemradio"]'),
    );
    expect(options).toHaveLength(3);
    expect(options.map((el) => el.dataset.themeOption)).toEqual(['dark', 'light', 'plain']);
    expect(options[0].getAttribute('aria-checked')).toBe('true');
    expect(options[1].getAttribute('aria-checked')).toBe('false');

    // Selecting Cream carpet updates the store and closes the menu
    await act(() => options[1].click());
    expect(useSettingsStore.getState().theme).toBe('light');
    expect(host.querySelector('#fyby-theme-menu')).toBeNull();

    // Re-open and select Plain dark
    await act(() => trigger.click());
    const plainBtn = host.querySelector<HTMLButtonElement>(
      '#fyby-theme-menu [data-theme-option="plain"]',
    )!;
    await act(() => plainBtn.click());
    expect(useSettingsStore.getState().theme).toBe('plain');
    expect(host.querySelector('#fyby-theme-menu')).toBeNull();
  });

  it('adapts MaterialStudio metal finish labels between Black carpet and Cream carpet, renders zero WebGL canvases in tray swatches, and toggles carpet theme inline', async () => {
    useSettingsStore.setState({ theme: 'dark', locale: 'en' });
    await act(() => root.render(<MaterialStudio visible />));

    const trayAxis = () => host.querySelector('[data-material-axis="tray"]')?.textContent ?? '';
    expect(trayAxis()).toContain('Damascened copper');
    expect(trayAxis()).toContain('Silver-inlaid iron');
    expect(trayAxis()).toContain('Black chrome');
    expect(host.querySelectorAll('.tray-surface canvas')).toHaveLength(0);

    // Clicking Cream carpet inside the Material Studio toolbar flips labels to the light metal set
    const lightBtn = host.querySelector<HTMLButtonElement>('[data-material-theme="light"]')!;
    expect(lightBtn).not.toBeNull();
    await act(() => lightBtn.click());

    expect(useSettingsStore.getState().theme).toBe('light');
    expect(trayAxis()).toContain('Burnished copper');
    expect(trayAxis()).toContain('Brushed silver');
    expect(trayAxis()).toContain('Satin chrome');
    expect(host.querySelectorAll('.tray-surface canvas')).toHaveLength(0);
  });
});
