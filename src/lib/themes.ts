import type { Locale } from './i18n';
import type { UiIconName } from './iconPacks';

export const THEME_MODES = ['dark', 'light', 'plain'] as const;
export type ThemeMode = (typeof THEME_MODES)[number];

export const THEME_ICONS = {
  dark: 'moon',
  light: 'sun',
  plain: 'contrast',
} as const satisfies Record<ThemeMode, UiIconName>;

export const THEME_NAMES: Record<ThemeMode, Record<Locale, string>> = {
  dark: { fa: 'فرش مشکی', en: 'Black carpet' },
  light: { fa: 'فرش کرم', en: 'Cream carpet' },
  plain: { fa: 'تیرهٔ ساده', en: 'Plain dark' },
};

export const THEME_DESCRIPTIONS: Record<ThemeMode, Record<Locale, string>> = {
  dark: {
    fa: 'پشم گبهٔ مشکی و کوک زرین',
    en: 'Woven dark Gabbeh & gold stitch',
  },
  light: {
    fa: 'پشم کرم خام و قلم قهوه‌ای گرم',
    en: 'Undyed ivory wool & warm sepia',
  },
  plain: {
    fa: 'تیرهٔ ساده و خلوت بدون بافت',
    en: 'Minimal obsidian, no texture',
  },
};

export function isThemeMode(value: unknown): value is ThemeMode {
  return THEME_MODES.some((mode) => mode === value);
}

export function nextTheme(current: ThemeMode): ThemeMode {
  return THEME_MODES[(THEME_MODES.indexOf(current) + 1) % THEME_MODES.length];
}
