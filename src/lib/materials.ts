export type StudioMaterials = {
  tray: 'carpet' | 'smoked-chrome' | 'blackened-copper' | 'black-chrome';
  pile: 'woven' | 'silk';
  detail: 'lacquer' | 'enamel';
  trim: 'stitched' | 'plain' | 'engraved';
  control: 'plush' | 'flat' | 'mounted';
};

export const TRAY_FINISH_LABELS: Record<
  StudioMaterials['tray'],
  { dark: { fa: string; en: string }; light: { fa: string; en: string } }
> = {
  carpet: {
    dark: { fa: 'فرش زمینه', en: 'Matching carpet' },
    light: { fa: 'فرش زمینه', en: 'Matching carpet' },
  },
  'blackened-copper': {
    dark: { fa: 'مس سیاه‌قلم', en: 'Damascened copper' },
    light: { fa: 'مس روشن', en: 'Burnished copper' },
  },
  'smoked-chrome': {
    dark: { fa: 'آهن نقره‌کوب', en: 'Silver-inlaid iron' },
    light: { fa: 'نقرهٔ مات', en: 'Brushed silver' },
  },
  'black-chrome': {
    dark: { fa: 'کروم سیاه', en: 'Black chrome' },
    light: { fa: 'کروم نقره‌ای', en: 'Satin chrome' },
  },
};

export function getTrayFinishLabel(
  tray: StudioMaterials['tray'],
  theme: 'dark' | 'light' | 'plain',
  locale: 'fa' | 'en',
): string {
  const variant = theme === 'light' ? 'light' : 'dark';
  return TRAY_FINISH_LABELS[tray][variant][locale];
}

export const DEFAULT_MATERIALS: StudioMaterials = {
  tray: 'carpet',
  pile: 'woven',
  detail: 'enamel',
  trim: 'stitched',
  control: 'plush',
};

export type MaterialSample = 'A' | 'B';
export type MaterialStudy = {
  active: MaterialSample;
  samples: Record<MaterialSample, StudioMaterials>;
};

export const DEFAULT_MATERIAL_STUDY: MaterialStudy = {
  active: 'A',
  samples: {
    A: DEFAULT_MATERIALS,
    B: {
      tray: 'black-chrome',
      pile: 'silk',
      detail: 'lacquer',
      trim: 'engraved',
      control: 'mounted',
    },
  },
};

export const MATERIAL_PREFERENCE_VERSION = 2;
// Restoring an existing profile only enables a metal surface when it was saved explicitly.
// A fresh comparison can still offer the separate black chrome sample B.
const SAVED_STUDY_DEFAULTS: MaterialStudy = {
  ...DEFAULT_MATERIAL_STUDY,
  samples: { A: DEFAULT_MATERIALS, B: { ...DEFAULT_MATERIAL_STUDY.samples.B, tray: 'carpet' } },
};
const LEGACY_STUDY: MaterialStudy = {
  active: 'A',
  samples: {
    A: { ...DEFAULT_MATERIALS, trim: 'plain', control: 'flat' },
    B: SAVED_STUDY_DEFAULTS.samples.B,
  },
};

export function resolveMaterials(input: unknown, fallback = DEFAULT_MATERIALS): StudioMaterials {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return fallback;
  const values = input as Record<string, unknown>;
  return {
    tray:
      values.tray === 'blackened-copper' ||
      values.tray === 'smoked-chrome' ||
      values.tray === 'black-chrome' ||
      values.tray === 'carpet'
        ? values.tray
        : fallback.tray,
    pile: values.pile === 'silk' || values.pile === 'woven' ? values.pile : fallback.pile,
    detail:
      values.detail === 'lacquer' || values.detail === 'enamel' ? values.detail : fallback.detail,
    trim:
      values.trim === 'plain' || values.trim === 'engraved' || values.trim === 'stitched'
        ? values.trim
        : fallback.trim,
    control:
      values.control === 'flat' || values.control === 'mounted' || values.control === 'plush'
        ? values.control
        : fallback.control,
  };
}

export function resolveMaterialStudy(input: unknown, fallback?: MaterialStudy): MaterialStudy {
  if (!input || typeof input !== 'object' || Array.isArray(input))
    return fallback ?? DEFAULT_MATERIAL_STUDY;
  const record = input as Record<string, unknown>;
  const defaults =
    fallback ??
    (record.version === MATERIAL_PREFERENCE_VERSION ? SAVED_STUDY_DEFAULTS : LEGACY_STUDY);
  const hasAxes =
    'tray' in record ||
    'pile' in record ||
    'detail' in record ||
    'trim' in record ||
    'control' in record;
  if ('samples' in record || (!hasAxes && 'active' in record)) {
    const samples =
      record.samples && typeof record.samples === 'object' && !Array.isArray(record.samples)
        ? (record.samples as Record<string, unknown>)
        : {};
    return {
      active: record.active === 'A' || record.active === 'B' ? record.active : defaults.active,
      samples: {
        A: resolveMaterials(samples.A, defaults.samples.A),
        B: resolveMaterials(samples.B, defaults.samples.B),
      },
    };
  }
  // Early single-composition preferences become sample A.
  if (hasAxes) {
    return {
      active: 'A',
      samples: { A: resolveMaterials(record, defaults.samples.A), B: defaults.samples.B },
    };
  }
  return defaults;
}
