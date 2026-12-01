/**
 * Exact algorithmic Gregorian <-> Solar Hijri (Jalali / شمسی) calendar conversion
 * with zero external dependencies and full offline WebView2 reliability.
 */

import { formatDigits } from './persian';

export interface JalaliDate {
  year: number;
  month: number; // 1..12
  day: number; // 1..31
}

export const JALALI_MONTHS_FA = [
  'فروردین',
  'اردیبهشت',
  'خرداد',
  'تیر',
  'مرداد',
  'شهریور',
  'مهر',
  'آبان',
  'آذر',
  'دی',
  'بهمن',
  'اسفند',
] as const;

export const JALALI_MONTHS_EN = [
  'Farvardin',
  'Ordibehesht',
  'Khordad',
  'Tir',
  'Mordad',
  'Shahrivar',
  'Mehr',
  'Aban',
  'Azar',
  'Dey',
  'Bahman',
  'Esfand',
] as const;

/**
 * Converts a Gregorian calendar date (year, month 1..12, day 1..31) into Solar Hijri (Jalali).
 * Uses exact Julian Day Number arithmetic (valid across centuries).
 */
export function gregorianToJalali(gy: number, gm: number, gd: number): JalaliDate {
  const gdm = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
  const gy2 = gm > 2 ? gy + 1 : gy;
  let days =
    355666 +
    365 * gy +
    Math.floor((gy2 + 3) / 4) -
    Math.floor((gy2 + 99) / 100) +
    Math.floor((gy2 + 399) / 400) +
    gd +
    gdm[gm - 1];

  let jy = -1595 + 33 * Math.floor(days / 12053);
  days %= 12053;
  jy += 4 * Math.floor(days / 1461);
  days %= 1461;

  if (days > 365) {
    jy += Math.floor((days - 1) / 365);
    days = (days - 1) % 365;
  }

  let jm: number;
  let jd: number;
  if (days < 186) {
    jm = 1 + Math.floor(days / 31);
    jd = 1 + (days % 31);
  } else {
    jm = 7 + Math.floor((days - 186) / 30);
    jd = 1 + ((days - 186) % 30);
  }

  return { year: jy, month: jm, day: jd };
}

export function dateToJalali(date: Date): JalaliDate {
  return gregorianToJalali(date.getFullYear(), date.getMonth() + 1, date.getDate());
}

export function formatTimestamp(
  isoString: string,
  options: {
    calendar: 'jalali' | 'gregorian';
    locale: 'fa' | 'en';
    numerals: 'persian' | 'latin';
    includeTime?: boolean;
  },
): string {
  const d = new Date(isoString);
  if (Number.isNaN(d.getTime())) return '';

  const hh = String(d.getHours()).padStart(2, '0');
  const mm = String(d.getMinutes()).padStart(2, '0');
  const timePart = options.includeTime ? ` — ${hh}:${mm}` : '';

  let raw: string;
  if (options.calendar === 'jalali') {
    const j = dateToJalali(d);
    const monthName =
      options.locale === 'fa'
        ? JALALI_MONTHS_FA[j.month - 1]
        : JALALI_MONTHS_EN[j.month - 1];
    raw =
      options.locale === 'fa'
        ? `${j.day} ${monthName} ${j.year}${timePart}`
        : `${j.day} ${monthName} ${j.year}${timePart}`;
  } else {
    const year = d.getFullYear();
    const month = String(d.getMonth() + 1).padStart(2, '0');
    const day = String(d.getDate()).padStart(2, '0');
    raw = `${year}/${month}/${day}${timePart}`;
  }

  return formatDigits(raw, options.numerals);
}

export function formatTimeOnly(
  isoString: string,
  numerals: 'persian' | 'latin',
): string {
  const d = new Date(isoString);
  if (Number.isNaN(d.getTime())) return '';
  const hh = String(d.getHours()).padStart(2, '0');
  const mm = String(d.getMinutes()).padStart(2, '0');
  return formatDigits(`${hh}:${mm}`, numerals);
}

export type DateGroupKey = 'today' | 'yesterday' | 'last7Days' | 'last30Days' | 'older';

export function getDateGroupKey(isoString: string, now = new Date()): DateGroupKey {
  const target = new Date(isoString);
  if (Number.isNaN(target.getTime())) return 'older';

  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfTarget = new Date(
    target.getFullYear(),
    target.getMonth(),
    target.getDate(),
  ).getTime();

  const diffDays = Math.floor((startOfToday - startOfTarget) / 86_400_000);
  if (diffDays <= 0) return 'today';
  if (diffDays === 1) return 'yesterday';
  if (diffDays <= 7) return 'last7Days';
  if (diffDays <= 30) return 'last30Days';
  return 'older';
}

export function getDateGroupLabel(
  group: DateGroupKey,
  locale: 'fa' | 'en',
  numerals: 'persian' | 'latin',
): string {
  const labels: Record<DateGroupKey, { fa: string; en: string }> = {
    today: { fa: 'امروز', en: 'Today' },
    yesterday: { fa: 'دیروز', en: 'Yesterday' },
    last7Days: { fa: '7 روز گذشته', en: 'Last 7 Days' },
    last30Days: { fa: '30 روز گذشته', en: 'Last 30 Days' },
    older: { fa: 'قدیمی‌تر', en: 'Older' },
  };
  return formatDigits(labels[group][locale], numerals);
}
