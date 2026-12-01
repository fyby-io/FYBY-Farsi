import { describe, expect, it } from 'vitest';

import {
  formatTimestamp,
  getDateGroupKey,
  getDateGroupLabel,
  gregorianToJalali,
} from '@/lib/jalali';

describe('Solar Hijri (Jalali) calendar utilities', () => {
  it('converts Nowruz and known Gregorian dates accurately', () => {
    // 2025-03-21 is 1 Farvardin 1404 (1403 was a Jalali leap year with 30 Esfand!)
    expect(gregorianToJalali(2025, 3, 21)).toEqual({ year: 1404, month: 1, day: 1 });
    expect(gregorianToJalali(2025, 3, 20)).toEqual({ year: 1403, month: 12, day: 30 });
    // 2024-03-20 is 1 Farvardin 1403
    expect(gregorianToJalali(2024, 3, 20)).toEqual({ year: 1403, month: 1, day: 1 });
    // 2026-03-21 is 1 Farvardin 1405
    expect(gregorianToJalali(2026, 3, 21)).toEqual({ year: 1405, month: 1, day: 1 });
  });

  it('formats timestamps in Jalali with Persian digits and Gregorian with Latin digits', () => {
    const iso = '2025-03-21T10:30:00';
    const faJalali = formatTimestamp(iso, {
      calendar: 'jalali',
      locale: 'fa',
      numerals: 'persian',
      includeTime: true,
    });
    expect(faJalali).toContain('۱ فروردین ۱۴۰۴');
    expect(faJalali).toContain('۱۰:۳۰');

    const latinGreg = formatTimestamp(iso, {
      calendar: 'gregorian',
      locale: 'en',
      numerals: 'latin',
      includeTime: false,
    });
    expect(latinGreg).toBe('2025/03/21');
  });

  it('groups conversation dates into Farsi relative buckets', () => {
    const now = new Date(2025, 2, 21, 15, 0, 0);
    expect(getDateGroupKey(new Date(2025, 2, 21, 9, 0, 0).toISOString(), now)).toBe('today');
    expect(getDateGroupKey(new Date(2025, 2, 20, 22, 0, 0).toISOString(), now)).toBe('yesterday');
    expect(getDateGroupKey(new Date(2025, 2, 16, 12, 0, 0).toISOString(), now)).toBe('last7Days');
    expect(getDateGroupKey(new Date(2025, 2, 1, 12, 0, 0).toISOString(), now)).toBe('last30Days');
    expect(getDateGroupKey(new Date(2024, 11, 1, 12, 0, 0).toISOString(), now)).toBe('older');

    expect(getDateGroupLabel('last7Days', 'fa', 'persian')).toBe('۷ روز گذشته');
    expect(getDateGroupLabel('today', 'fa', 'persian')).toBe('امروز');
  });
});
