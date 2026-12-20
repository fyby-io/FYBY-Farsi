import { afterEach, describe, expect, it } from 'vitest';

import {
  DEFAULT_MATERIAL_STUDY,
  DEFAULT_MATERIALS,
  MATERIAL_PREFERENCE_VERSION,
  resolveMaterialStudy,
  resolveMaterials,
} from '@/lib/materials';
import { useSettingsStore } from '@/stores/settingsStore';

describe('material preferences', () => {
  afterEach(() => {
    localStorage.removeItem('fyby:materials');
    localStorage.removeItem('fyby:numerals');
    useSettingsStore.setState({
      materials: DEFAULT_MATERIALS,
      materialStudy: DEFAULT_MATERIAL_STUDY,
    });
    delete document.documentElement.dataset.detailFinish;
    delete document.documentElement.dataset.trimFinish;
    delete document.documentElement.dataset.controlFinish;
  });

  it('restores valid axes from older, partial or malformed settings independently', () => {
    expect(resolveMaterials({ tray: 'smoked-chrome', pile: 'unknown', detail: 7 })).toEqual({
      ...DEFAULT_MATERIALS,
      tray: 'smoked-chrome',
    });
    expect(resolveMaterials(null)).toEqual(DEFAULT_MATERIALS);
    expect(resolveMaterials(['enamel'])).toEqual(DEFAULT_MATERIALS);
    expect(resolveMaterialStudy({ tray: 'smoked-chrome' })).toEqual({
      active: 'A',
      samples: {
        A: { ...DEFAULT_MATERIALS, tray: 'smoked-chrome', trim: 'plain', control: 'flat' },
        B: { ...DEFAULT_MATERIAL_STUDY.samples.B, tray: 'carpet' },
      },
    });
    const oldStudy = {
      active: 'B',
      samples: {
        A: { tray: 'smoked-chrome', detail: 'lacquer', pile: 'woven' },
        B: { tray: 'blackened-copper', detail: 'enamel', pile: 'silk' },
      },
    };
    expect(resolveMaterialStudy(oldStudy)).toEqual({
      active: 'B',
      samples: {
        A: { ...oldStudy.samples.A, trim: 'plain', control: 'flat' },
        B: { ...oldStudy.samples.B, trim: 'engraved', control: 'mounted' },
      },
    });
    expect(
      resolveMaterialStudy({
        version: MATERIAL_PREFERENCE_VERSION,
        samples: { A: { detail: 'lacquer' } },
      }),
    ).toEqual({
      active: 'A',
      samples: {
        A: { ...DEFAULT_MATERIALS, detail: 'lacquer' },
        B: { ...DEFAULT_MATERIAL_STUDY.samples.B, tray: 'carpet' },
      },
    });
  });

  it('restores carpet for missing, null, incomplete or invalid saved sidebar surfaces', () => {
    expect(resolveMaterialStudy(null).samples.A.tray).toBe('carpet');
    expect(resolveMaterialStudy({}).samples.A.tray).toBe('carpet');
    expect(resolveMaterialStudy({ pile: 'silk' }).samples.A.tray).toBe('carpet');
    for (const version of [undefined, MATERIAL_PREFERENCE_VERSION]) {
      for (const sample of [null, {}, { tray: null }, { tray: 'unrecognized' }]) {
        const study = resolveMaterialStudy({
          version,
          active: 'B',
          samples: { A: sample, B: sample },
        });
        expect(study.samples.A.tray).toBe('carpet');
        expect(study.samples.B.tray).toBe('carpet');
      }
    }
  });

  it('persists edits, retains unrelated axes, and restores the live detail finish on startup', async () => {
    const store = useSettingsStore.getState();
    store.setMaterials({ tray: 'black-chrome' });
    store.setMaterials({ trim: 'engraved' });
    store.setMaterials({ control: 'mounted' });
    store.setMaterials({ detail: 'lacquer' });
    store.selectMaterialSample('B');
    store.setMaterials({ tray: 'blackened-copper', detail: 'enamel', trim: 'plain' });
    store.setMaterials({ control: 'flat' });
    const expected = {
      active: 'B',
      samples: {
        A: {
          tray: 'black-chrome',
          pile: 'woven',
          detail: 'lacquer',
          trim: 'engraved',
          control: 'mounted',
        },
        B: {
          tray: 'blackened-copper',
          pile: 'silk',
          detail: 'enamel',
          trim: 'plain',
          control: 'flat',
        },
      },
    };
    expect(JSON.parse(localStorage.getItem('fyby:materials')!)).toEqual({
      version: MATERIAL_PREFERENCE_VERSION,
      ...expected,
    });
    useSettingsStore.setState({
      materialStudy: DEFAULT_MATERIAL_STUDY,
      materials: DEFAULT_MATERIALS,
    });
    await store.hydrate();
    expect(useSettingsStore.getState().materialStudy).toEqual(expected);
    expect(useSettingsStore.getState().materials).toEqual(expected.samples.B);
    expect(document.documentElement.dataset.detailFinish).toBe('enamel');
    expect(document.documentElement.dataset.trimFinish).toBe('plain');
    expect(document.documentElement.dataset.controlFinish).toBe('flat');
    store.selectMaterialSample('A');
    expect(useSettingsStore.getState().materials).toEqual(expected.samples.A);
    expect(document.documentElement.dataset.detailFinish).toBe('lacquer');
    expect(document.documentElement.dataset.trimFinish).toBe('engraved');
    expect(document.documentElement.dataset.controlFinish).toBe('mounted');
  });

  it('copies, restores and swaps full samples while applying the active slot immediately', async () => {
    const store = useSettingsStore.getState();
    const get = useSettingsStore.getState;
    store.setMaterials({ tray: 'smoked-chrome', pile: 'silk', trim: 'plain' });
    const { A, B } = get().materialStudy.samples;
    store.replaceMaterialSample('B', A);
    expect(get().materialStudy).toEqual({ active: 'A', samples: { A, B: A } });

    store.selectMaterialSample('B');
    store.setMaterials({ control: 'flat' });
    expect(get().materialStudy.samples.A).toEqual(A);
    expect(get().materialStudy.samples.B.control).toBe('flat');
    store.replaceMaterialSample('B', B);
    expect(get().materials).toEqual(B);

    store.swapMaterialSamples();
    expect(get().materialStudy).toEqual({ active: 'B', samples: { A: B, B: A } });
    expect(get().materials).toEqual(A);
    expect(document.documentElement.dataset.trimFinish).toBe('plain');
    await store.hydrate();
    expect(get().materialStudy).toEqual({ active: 'B', samples: { A: B, B: A } });
    expect(get().materials).toEqual(A);
    store.swapMaterialSamples();
    expect(get().materials).toEqual(B);
  });

  it('retains explicit legacy compositions and the numeral preference without writing over saved settings on startup', async () => {
    const raw = JSON.stringify({
      active: 'A',
      samples: {
        A: { tray: 'smoked-chrome', control: 'mounted' },
        B: { tray: 'blackened-copper', trim: 'plain' },
      },
    });
    localStorage.setItem('fyby:materials', raw);
    localStorage.setItem('fyby:numerals', JSON.stringify('latin'));
    await useSettingsStore.getState().hydrate();
    const { materialStudy, numerals } = useSettingsStore.getState();
    expect(materialStudy.samples.A).toMatchObject({
      tray: 'smoked-chrome',
      control: 'mounted',
      trim: 'plain',
    });
    expect(materialStudy.samples.B).toMatchObject({
      tray: 'blackened-copper',
      control: 'mounted',
      trim: 'plain',
    });
    expect(numerals).toBe('latin');
    expect(localStorage.getItem('fyby:materials')).toBe(raw);
    expect(localStorage.getItem('fyby:numerals')).toBe('"latin"');
  });
});
