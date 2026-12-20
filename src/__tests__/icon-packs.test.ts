import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it } from 'vitest';
import plainMark from '@/assets/brand/fyby-plain-logo.png';
import {
  ImageStudioIcon,
  KnowledgeBookIcon,
  PackArtwork,
  PackUiIcon,
} from '@/components/icons/PersianIcons';
import { PlainGlyph } from '@/components/icons/PlainGlyph';
import {
  ARTWORK_ICON_NAMES,
  DEFAULT_ICON_PACK,
  getBrandOptics,
  getIconPack,
  getTouchIcon,
  ICON_PACK_LIST,
  UI_ICON_NAMES,
} from '@/lib/iconPacks';
import { useSettingsStore } from '@/stores/settingsStore';

describe('icon pack selection', () => {
  afterEach(() => localStorage.removeItem('fyby:iconPack'));

  it('resolves the full control and illustration set for every pack', () => {
    for (const pack of ICON_PACK_LIST) {
      expect(Object.keys(pack.ui)).toEqual([...UI_ICON_NAMES]);
      expect(Object.keys(pack.artwork)).toEqual([...ARTWORK_ICON_NAMES]);
      expect(Object.isFrozen(pack.ui)).toBe(true);
      expect(Object.isFrozen(pack.artwork)).toBe(true);
    }
    for (const type of ['ui', 'artwork'] as const) {
      expect(new Set(ICON_PACK_LIST.map((pack) => pack[type]['app-mark'])).size).toBe(
        ICON_PACK_LIST.length,
      );
    }
    expect(ICON_PACK_LIST.filter((pack) => pack.isDefault).map((pack) => pack.id)).toEqual([
      DEFAULT_ICON_PACK,
    ]);
  });

  it('uses the illustrated masters in studio headers and the compact cuts in tools', () => {
    const host = document.createElement('div');
    const pack = getIconPack(DEFAULT_ICON_PACK);
    for (const [name, Icon] of [
      ['image-studio', ImageStudioIcon],
      ['knowledge', KnowledgeBookIcon],
    ] as const) {
      host.innerHTML = renderToStaticMarkup(createElement(Icon, { size: 46, framed: true }));
      expect(host.querySelector('.art-mount[data-framed] img')?.getAttribute('src')).toBe(
        pack.artwork[name],
      );
      host.innerHTML = renderToStaticMarkup(createElement(Icon, { size: 16 }));
      expect(host.querySelector('img.pack-glyph')?.getAttribute('src')).toBe(pack.ui[name]);
    }
  });

  it('keeps compact symbol density bands independent of the full pack preview', () => {
    const element = document.createElement('div');
    for (const pack of ICON_PACK_LIST) {
      const expected = getBrandOptics(pack.id);
      for (const component of [
        createElement(PackUiIcon, { name: 'app-mark', size: 39, packId: pack.id }),
        createElement(PackArtwork, { name: 'app-mark', size: 44, packId: pack.id }),
      ]) {
        element.innerHTML = renderToStaticMarkup(component);
        const sources = [...element.querySelectorAll<HTMLSourceElement>('picture > source')];
        expect(sources.map((source) => source.srcset)).toEqual(expected.map((image) => image.url));
        expect(
          sources.slice(0, 3).every((source) => source.media.startsWith('(max-resolution:')),
        ).toBe(true);
        expect(sources[3].hasAttribute('media')).toBe(false);
      }
      element.innerHTML = renderToStaticMarkup(
        createElement(PackArtwork, {
          name: 'app-mark',
          packId: pack.id,
          size: 64,
          style: { width: '100%', height: '100%' },
        }),
      );
      expect(element.querySelector('img')?.srcset).toContain(`${pack.artwork['app-mark']} 640w`);
    }

    // Plain dark compact symbol marks stay directly mounted beside wordmarks while excluding the 640w master
    const plainOptics = getBrandOptics('plain');
    element.innerHTML = renderToStaticMarkup(
      createElement(PlainGlyph, { name: 'app-mark', size: 36 }),
    );
    const plainCompactImg = element.querySelector<HTMLImageElement>(
      ':scope > img[data-brand-role="symbol"]',
    );
    expect(plainCompactImg).not.toBeNull();
    expect(plainCompactImg?.getAttribute('src')).toBe(plainOptics[plainOptics.length - 1].url);
    expect(plainCompactImg?.srcset).toContain(`${plainOptics[0].url} 32w`);
    expect(plainCompactImg?.srcset).not.toContain('640w');

    element.innerHTML = renderToStaticMarkup(
      createElement(PlainGlyph, { name: 'app-mark', size: 64 }),
    );
    expect(element.querySelector('img')?.srcset).toContain('640w');
  });

  it('loads the fresh default and preserves each earlier pack selection', async () => {
    await useSettingsStore.getState().hydrate();
    expect(document.documentElement.dataset.iconPack).toBe('08-plush-kashan');
    for (const id of [
      '07-carpet-toranj',
      '03-shadow-khatam',
      '04-carbon-and-cinnabar',
      '06-midnight-brocade',
    ]) {
      localStorage.setItem('fyby:iconPack', JSON.stringify(id));
      await useSettingsStore.getState().hydrate();
      expect(useSettingsStore.getState().iconPack).toBe(id);
      expect(document.documentElement.dataset.iconPack).toBe(id);
    }
  });

  it('updates the browser and touch icons when the appearance changes', () => {
    const favicon = document.createElement('link');
    const touch = document.createElement('link');
    favicon.rel = 'icon';
    touch.rel = 'apple-touch-icon';
    document.head.append(favicon, touch);
    const { theme, iconPack } = useSettingsStore.getState();
    try {
      useSettingsStore.getState().setTheme('dark');
      for (const pack of ICON_PACK_LIST) {
        useSettingsStore.getState().setIconPack(pack.id);
        expect(favicon.getAttribute('href')).toBe(getBrandOptics(pack.id)[0].url);
        expect(touch.getAttribute('href')).toBe(getTouchIcon(pack.id));
        expect(touch.getAttribute('sizes')).toBe('256x256');
      }
      useSettingsStore.getState().setTheme('plain');
      expect(favicon.getAttribute('href')).toBe(getBrandOptics('plain')[0].url);
      expect(touch.getAttribute('href')).toBe(plainMark);
      expect(touch.getAttribute('sizes')).toBe('640x640');
    } finally {
      favicon.remove();
      touch.remove();
      useSettingsStore.getState().setTheme(theme);
      useSettingsStore.getState().setIconPack(iconPack);
    }
  });
});
