/**
 * Persian orthography, ZWNJ (U+200C) preservation, and numeral formatting helpers.
 * Note: Code blocks and KaTeX math ALWAYS remain ASCII 0-9.
 */

export const ZWNJ = '\u200C';

const PERSIAN_DIGITS = ['۰', '۱', '۲', '۳', '۴', '۵', '۶', '۷', '۸', '۹'] as const;

export function toPersianDigits(input: string | number): string {
  return String(input).replace(/[0-9]/g, (d) => PERSIAN_DIGITS[Number(d)]);
}

export function toLatinDigits(input: string | number): string {
  return String(input)
    .replace(/[۰-۹]/g, (ch) => String(ch.charCodeAt(0) - 0x06f0))
    .replace(/[٠-٩]/g, (ch) => String(ch.charCodeAt(0) - 0x0660));
}

export function formatDigits(
  input: string | number,
  numerals: 'persian' | 'latin',
): string {
  return numerals === 'persian' ? toPersianDigits(input) : toLatinDigits(input);
}

/**
 * Formats bytes into human-readable MB/GB units with locale-aware digits.
 */
export function formatBytes(
  bytes: number,
  locale: 'fa' | 'en',
  numerals: 'persian' | 'latin',
): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return formatDigits(locale === 'fa' ? '0 مگابایت' : '0 MB', numerals);
  }
  const gb = bytes / (1024 * 1024 * 1024);
  if (gb >= 1) {
    const val = gb.toFixed(2);
    return formatDigits(locale === 'fa' ? `${val} گیگابایت` : `${val} GB`, numerals);
  }
  const mb = bytes / (1024 * 1024);
  const val = mb.toFixed(1);
  return formatDigits(locale === 'fa' ? `${val} مگابایت` : `${val} MB`, numerals);
}

export function formatSpeed(
  bytesPerSec: number,
  locale: 'fa' | 'en',
  numerals: 'persian' | 'latin',
): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return '';
  const mb = bytesPerSec / (1024 * 1024);
  const txt =
    locale === 'fa'
      ? `${mb.toFixed(1)} مگابایت/ثانیه`
      : `${mb.toFixed(1)} MB/s`;
  return formatDigits(txt, numerals);
}

export function formatEta(
  seconds: number | null | undefined,
  locale: 'fa' | 'en',
  numerals: 'persian' | 'latin',
): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds <= 0) return '';
  if (seconds < 60) {
    return formatDigits(
      locale === 'fa' ? `${Math.ceil(seconds)} ثانیه` : `${Math.ceil(seconds)}s`,
      numerals,
    );
  }
  const mins = Math.floor(seconds / 60);
  const rem = Math.floor(seconds % 60);
  return formatDigits(
    locale === 'fa' ? `${mins} دقیقه و ${rem} ثانیه` : `${mins}m ${rem}s`,
    numerals,
  );
}

/**
 * Normalizes Arabic Kaf/Yeh while preserving ZWNJ (U+200C) cleanly.
 */
export function normalizePersianInput(text: string): string {
  return text.replace(/\u0643/g, '\u06A9').replace(/[\u064A\u0649]/g, '\u06CC');
}

// Test letters first so Persian numerals, Arabic punctuation and combining marks
// cannot determine the reading direction of the words that follow them.
const rtlLetter = /[\p{Script=Arabic}\p{Script=Hebrew}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}\p{Script=Adlam}\p{Script=Samaritan}\p{Script=Mandaic}\p{Script=Hanifi_Rohingya}]/u;

export function detectTextDirection(text: string, fallback: 'rtl' | 'ltr' | null = 'rtl') {
  const firstLetter = text.match(/\p{Letter}/u)?.[0];
  return firstLetter ? (rtlLetter.test(firstLetter) ? 'rtl' : 'ltr') : fallback;
}
