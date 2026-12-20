import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import mainLogo from '@/assets/brand/fyby-main.webp';
import { AppShell } from '@/components/layout/AppShell';
import { getArtworkUrl, getBrandOptics, ICON_PACK_LIST } from '@/lib/iconPacks';
import { useChatStore } from '@/stores/chatStore';
import { useSettingsStore } from '@/stores/settingsStore';

it('keeps one shell-level carpet when the welcome screen becomes a conversation', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  const host = document.createElement('div');
  const root = createRoot(host);
  const previousChat = useChatStore.getState();
  const previousTheme = useSettingsStore.getState().theme;
  const previousPack = useSettingsStore.getState().iconPack;

  try {
    await act(() => root.render(<AppShell />));
    const shell = host.firstElementChild!;
    const carpet = shell.querySelector(':scope > .carpet-background');
    const welcomeHeading = host.querySelector('main h1');
    expect(welcomeHeading).not.toBeNull();
    expect(host.querySelectorAll('.carpet-background')).toHaveLength(1);
    const navigation = host.querySelector('#fyby-sidebar');
    expect(navigation?.getAttribute('data-tray-finish')).toBe('carpet');
    expect(navigation?.querySelector('.tray-surface, .tray-inlay, .drawer-wool')).toBeNull();
    expect(navigation?.querySelector('input[type="search"]')).not.toBeNull();
    expect(carpet).not.toBeNull();
    expect(carpet?.getAttribute('data-scene')).toBe('welcome');
    expect(welcomeHeading?.querySelector('img')?.getAttribute('alt')).toBeTruthy();
    for (const pack of ICON_PACK_LIST) {
      await act(() => useSettingsStore.getState().setIconPack(pack.id));
      expect(welcomeHeading?.querySelector('[data-brand-role=main]')?.getAttribute('src')).toBe(
        mainLogo,
      );
      expect(navigation?.querySelector('[data-brand-role=symbol]')?.getAttribute('src')).toBe(
        getArtworkUrl(pack.id, 'app-mark'),
      );
      expect(navigation?.querySelector('picture > source')?.getAttribute('srcset')).toBe(
        getBrandOptics(pack.id)[0].url,
      );
    }
    expect(shell.querySelectorAll('[data-brand-role=main]')).toHaveLength(1);

    await act(() => useChatStore.getState().sendMessage('Test conversation'));

    expect(host.contains(welcomeHeading)).toBe(false);
    expect(host.querySelectorAll('.carpet-background')).toHaveLength(1);
    expect(shell.querySelector(':scope > .carpet-background')).toBe(carpet);
    expect(carpet?.getAttribute('data-scene')).toBe('conversation');
    expect(host.querySelector('.carpet-background__medallion, .welcome-crest')).toBeNull();

    await act(() => useSettingsStore.getState().setTheme('light'));
    expect(document.documentElement.classList.contains('dark')).toBe(false);
    expect(shell.querySelector(':scope > .carpet-background')).toBe(carpet);
    await act(() => useSettingsStore.getState().setTheme('plain'));
    expect(document.documentElement.dataset.theme).toBe('plain');
    expect(host.querySelector('.carpet-background, .wool-surface, .tray-surface')).toBeNull();
    await act(() => useSettingsStore.getState().setTheme('dark'));
    expect(document.documentElement.classList.contains('plain')).toBe(false);
    expect(shell.querySelector(':scope > .carpet-background')).not.toBeNull();
  } finally {
    await act(() => root.unmount());
    useSettingsStore.getState().setTheme(previousTheme);
    useSettingsStore.getState().setIconPack(previousPack);
    useChatStore.setState(previousChat, true);
    vi.unstubAllGlobals();
  }
});

it('keeps the plain welcome and sidebar marks directly beside their wordmarks', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  const host = document.createElement('div');
  const root = createRoot(host);
  const previousTheme = useSettingsStore.getState().theme;

  try {
    useSettingsStore.getState().setTheme('plain');
    await act(() => root.render(<AppShell />));
    const welcome = host.querySelector('#welcome-wordmark');
    const rail = host.querySelector('#fyby-sidebar .rail-heading');
    expect(
      welcome?.querySelector(':scope > [data-brand-role="symbol"] + span')?.textContent,
    ).toBeTruthy();
    expect(
      rail?.querySelector(':scope > [data-brand-role="symbol"] + .rail-brand')?.textContent,
    ).toContain('FYBY FARSI');
  } finally {
    await act(() => root.unmount());
    useSettingsStore.getState().setTheme(previousTheme);
    vi.unstubAllGlobals();
  }
});
