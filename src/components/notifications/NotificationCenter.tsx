import { useEffect, useMemo, useRef, useState } from 'react';

import { CloseIcon, PackUiIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { formatTimeOnly, formatTimestamp } from '@/lib/jalali';
import { formatDigits } from '@/lib/persian';
import {
  type AppNotification,
  type NotificationCategory,
  useNotificationStore,
} from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

import { NotificationToneIcon } from './NotificationToneIcon';

type NotificationFilter = 'all' | 'errors' | 'downloads' | 'chats';

interface FilterTab {
  id: NotificationFilter;
  labelFa: string;
  labelEn: string;
}

const FILTER_TABS: readonly FilterTab[] = [
  { id: 'all', labelFa: 'همه', labelEn: 'All' },
  { id: 'errors', labelFa: 'خطاها', labelEn: 'Errors' },
  { id: 'downloads', labelFa: 'دانلود و مدل', labelEn: 'Downloads & Models' },
  { id: 'chats', labelFa: 'گفت‌وگوها', labelEn: 'Chats' },
];

function matchesFilter(item: AppNotification, filter: NotificationFilter): boolean {
  switch (filter) {
    case 'errors':
      return item.tone === 'error';
    case 'downloads':
      return item.category === 'download' || item.category === 'model';
    case 'chats':
      return item.category === 'chat';
    default:
      return true;
  }
}

function getCategoryLabel(category: NotificationCategory, locale: 'fa' | 'en'): string {
  const labels: Record<NotificationCategory, { fa: string; en: string }> = {
    system: { fa: 'سیستم', en: 'System' },
    chat: { fa: 'گفت‌وگو', en: 'Chat' },
    model: { fa: 'مدل', en: 'Model' },
    download: { fa: 'دانلود', en: 'Download' },
    tts: { fa: 'صدا', en: 'Voice' },
  };
  return labels[category][locale];
}

function formatRelativeTime(
  isoString: string,
  options: {
    calendar: 'jalali' | 'gregorian';
    locale: 'fa' | 'en';
    numerals: 'persian' | 'latin';
    nowMs: number;
  },
): string {
  const createdMs = new Date(isoString).getTime();
  if (Number.isNaN(createdMs)) return '';

  const diffSec = Math.max(0, Math.floor((options.nowMs - createdMs) / 1000));
  if (diffSec < 45) {
    return options.locale === 'fa' ? 'هم‌اکنون' : 'Just now';
  }

  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) {
    const raw = options.locale === 'fa' ? `${diffMin} دقیقه پیش` : `${diffMin}m ago`;
    return formatDigits(raw, options.numerals);
  }

  const diffHours = Math.floor(diffMin / 60);
  if (diffHours < 24) {
    const clock = formatTimeOnly(isoString, options.numerals);
    const rel = options.locale === 'fa' ? `${diffHours} ساعت پیش` : `${diffHours}h ago`;
    return `${formatDigits(rel, options.numerals)} · ${clock}`;
  }

  return formatTimestamp(isoString, {
    calendar: options.calendar,
    locale: options.locale,
    numerals: options.numerals,
    includeTime: true,
  });
}

/**
 * Compact TopBar bell trigger + accessible Notification Center popover panel.
 * Displays live unread counts, category/tone filters, Jalali/Gregorian relative
 * timestamps, and actionable notifications.
 */
export function NotificationCenter() {
  const history = useNotificationStore((s) => s.history);
  const unreadCount = useNotificationStore((s) => s.unreadCount);
  const historyOpen = useNotificationStore((s) => s.historyOpen);
  const toggleHistory = useNotificationStore((s) => s.toggleHistory);
  const setHistoryOpen = useNotificationStore((s) => s.setHistoryOpen);
  const markRead = useNotificationStore((s) => s.markRead);
  const markAllRead = useNotificationStore((s) => s.markAllRead);
  const clearHistory = useNotificationStore((s) => s.clearHistory);
  const triggerAction = useNotificationStore((s) => s.triggerAction);

  const locale = useSettingsStore((s) => s.locale);
  const calendar = useSettingsStore((s) => s.calendar);
  const numerals = useSettingsStore((s) => s.numerals);

  const [activeFilter, setActiveFilter] = useState<NotificationFilter>('all');
  const [nowMs, setNowMs] = useState<number>(() => Date.now());

  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  const dir = locale === 'fa' ? 'rtl' : 'ltr';

  // Close on Escape or outside click while open
  useEffect(() => {
    if (!historyOpen) return;

    setNowMs(Date.now());
    const ticker = window.setInterval(() => {
      setNowMs(Date.now());
    }, 30_000);

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setHistoryOpen(false);
        triggerRef.current?.focus();
      }
    };

    const handleOutsideClick = (e: Event) => {
      const target = e.target as Node | null;
      if (containerRef.current && target && !containerRef.current.contains(target)) {
        setHistoryOpen(false);
      }
    };

    const outsideEvent =
      typeof window !== 'undefined' && 'PointerEvent' in window ? 'pointerdown' : 'mousedown';

    window.addEventListener('keydown', handleKeyDown, true);
    document.addEventListener(outsideEvent, handleOutsideClick);

    return () => {
      window.clearInterval(ticker);
      window.removeEventListener('keydown', handleKeyDown, true);
      document.removeEventListener(outsideEvent, handleOutsideClick);
    };
  }, [historyOpen, setHistoryOpen]);

  const filterCounts = useMemo(() => {
    const counts: Record<NotificationFilter, number> = {
      all: history.length,
      errors: 0,
      downloads: 0,
      chats: 0,
    };
    for (const item of history) {
      if (item.tone === 'error') counts.errors += 1;
      if (item.category === 'download' || item.category === 'model') {
        counts.downloads += 1;
      }
      if (item.category === 'chat') counts.chats += 1;
    }
    return counts;
  }, [history]);

  const filteredItems = useMemo(
    () => history.filter((item) => matchesFilter(item, activeFilter)),
    [history, activeFilter],
  );

  const formattedBadge = formatDigits(unreadCount > 99 ? '99+' : unreadCount, numerals);

  const triggerLabel =
    unreadCount > 0
      ? locale === 'fa'
        ? `اعلان‌ها (${formattedBadge} خوانده‌نشده)`
        : `Notifications (${formattedBadge} unread)`
      : locale === 'fa'
        ? 'اعلان‌ها'
        : 'Notifications';

  return (
    <div ref={containerRef} className="relative inline-flex items-center">
      {/* Compact TopBar Bell Trigger */}
      <button
        ref={triggerRef}
        id="fyby-notification-bell"
        type="button"
        onClick={toggleHistory}
        aria-label={triggerLabel}
        aria-expanded={historyOpen}
        aria-haspopup="dialog"
        aria-controls={historyOpen ? 'fyby-notification-panel' : undefined}
        data-active={historyOpen ? 'true' : undefined}
        data-unread-count={unreadCount}
        title={triggerLabel}
        className="fyby-card-interactive relative inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-ink-secondary hover:text-ink-primary"
      >
        <PackUiIcon name="bell" size={18} />
        {unreadCount > 0 && (
          <span
            aria-hidden="true"
            className="fyby-tabular-nums pointer-events-none absolute -end-0.5 -top-0.5 inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-ruby px-1 text-ui-9-5 font-semibold leading-none text-white shadow-[0_0_0_2px_var(--fb-chrome-bg)]"
          >
            {formattedBadge}
          </span>
        )}
      </button>

      {/* Accessible Notification Center Popover */}
      {historyOpen && (
        <section
          id="fyby-notification-panel"
          role="dialog"
          aria-label={locale === 'fa' ? 'مرکز اعلان‌ها' : 'Notification Center'}
          dir={dir}
          className="fyby-modal-shell wool-host absolute end-0 top-full z-50 mt-2 flex w-[364px] max-w-[calc(100vw-1.5rem)] flex-col overflow-hidden rounded-popover sm:w-[388px]"
        >
          <WoolSurface />
          <div className="relative z-[1] flex min-h-0 flex-1 flex-col">
            {/* Header */}
            <div className="flex items-center justify-between gap-3 px-4 pb-2.5 pt-4">
              <div className="flex min-w-0 items-baseline gap-2">
                <h2 className="truncate text-ui-13-5 font-semibold text-ink-primary">
                  {locale === 'fa' ? 'مرکز اعلان‌ها' : 'Notifications'}
                </h2>
                {unreadCount > 0 && (
                  <span className="fyby-tabular-nums shrink-0 text-ui-11 font-medium text-ink-muted">
                    {locale === 'fa' ? `${formattedBadge} خوانده‌نشده` : `${formattedBadge} unread`}
                  </span>
                )}
              </div>

              <div className="flex shrink-0 items-center gap-0.5">
                <button
                  type="button"
                  onClick={markAllRead}
                  disabled={unreadCount === 0}
                  className="fyby-notif-header-btn rounded-md px-2 py-1 text-ui-11-5 font-medium text-ink-secondary transition-colors duration-150 disabled:cursor-not-allowed disabled:opacity-40"
                >
                  {locale === 'fa' ? 'خواندن همه' : 'Mark all read'}
                </button>
                <button
                  type="button"
                  onClick={clearHistory}
                  disabled={history.length === 0}
                  className="fyby-notif-header-btn rounded-md px-2 py-1 text-ui-11-5 font-medium text-ink-secondary transition-colors duration-150 disabled:cursor-not-allowed disabled:opacity-40"
                >
                  {locale === 'fa' ? 'پاک‌کردن همه' : 'Clear all'}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setHistoryOpen(false);
                    triggerRef.current?.focus();
                  }}
                  aria-label={locale === 'fa' ? 'بستن مرکز اعلان‌ها' : 'Close notifications'}
                  className="fyby-notif-close ms-0.5 inline-flex h-7 w-7 items-center justify-center rounded-md text-ink-muted transition-colors duration-150"
                >
                  <CloseIcon size={12} />
                </button>
              </div>
            </div>

            {/* Filter Tabs */}
            <div className="border-b border-border-subtle px-4 pb-2.5">
              <div
                role="tablist"
                aria-label={locale === 'fa' ? 'فیلتر اعلان‌ها' : 'Filter notifications'}
                className="flex w-full flex-wrap items-center gap-1"
              >
                {FILTER_TABS.map((tab) => {
                  const isActive = activeFilter === tab.id;
                  const count = filterCounts[tab.id];
                  return (
                    <button
                      key={tab.id}
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      data-active={isActive ? 'true' : undefined}
                      onClick={() => setActiveFilter(tab.id)}
                      className="fyby-notif-tab inline-flex items-center gap-1 whitespace-nowrap rounded-md px-2.5 py-1 text-ui-11-5 font-medium transition-colors duration-150"
                    >
                      <span>{locale === 'fa' ? tab.labelFa : tab.labelEn}</span>
                      {count > 0 && (
                        <span className="fyby-tabular-nums text-ui-10-5 opacity-70">
                          {formatDigits(count, numerals)}
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Scrollable Chronological Feed */}
            <div className="max-h-[380px] overflow-y-auto overscroll-contain pb-2">
              {filteredItems.length === 0 ? (
                <div className="flex flex-col items-center justify-center gap-1.5 px-6 py-10 text-center">
                  <span className="mb-1 inline-flex text-ink-muted">
                    <PackUiIcon name="bell" size={20} />
                  </span>
                  <p className="text-ui-12-5 font-semibold text-ink-primary">
                    {history.length === 0
                      ? locale === 'fa'
                        ? 'اعلانی ثبت نشده است'
                        : 'No notifications yet'
                      : locale === 'fa'
                        ? 'اعلانی در این دسته وجود ندارد'
                        : 'No notifications in this filter'}
                  </p>
                  <p className="max-w-[260px] text-ui-11-5 leading-5 text-ink-muted">
                    {history.length === 0
                      ? locale === 'fa'
                        ? 'رویدادهای مدل، پایان دانلودها و پاسخ‌های پس‌زمینه اینجا نمایش داده می‌شوند.'
                        : 'Model events, finished downloads, and background chat replies will appear here.'
                      : locale === 'fa'
                        ? 'برای دیدن همه رویدادها فیلتر «همه» را انتخاب کنید.'
                        : 'Switch back to All to view other recent events.'}
                  </p>
                  {history.length > 0 && activeFilter !== 'all' && (
                    <button
                      type="button"
                      onClick={() => setActiveFilter('all')}
                      className="fyby-notif-action mt-2 inline-flex items-center rounded-md px-2.5 py-1 text-ui-11 font-medium transition-[background-color,border-color,color,transform] duration-150 ease-out active:scale-[0.97]"
                    >
                      {locale === 'fa' ? 'نمایش همه اعلان‌ها' : 'Show all notifications'}
                    </button>
                  )}
                </div>
              ) : (
                <ul className="divide-y divide-border-subtle">
                  {filteredItems.map((item) => {
                    const relativeTime = formatRelativeTime(item.createdAt, {
                      calendar,
                      locale,
                      numerals,
                      nowMs,
                    });
                    const exactTimestamp = formatTimestamp(item.createdAt, {
                      calendar,
                      locale,
                      numerals,
                      includeTime: true,
                    });

                    return (
                      // biome-ignore lint/a11y/useKeyWithClickEvents: row click marks read as pointer convenience; keyboard users have explicit actions and Mark All Read
                      <li
                        key={item.id}
                        data-notification-id={item.id}
                        data-read={item.read ? 'true' : 'false'}
                        onClick={() => {
                          if (!item.read) markRead(item.id);
                        }}
                        className={`relative flex items-start gap-3 px-4 py-3 text-xs transition-colors duration-150 ${
                          item.read
                            ? 'hover:bg-ink-primary/[0.025]'
                            : 'cursor-pointer bg-ink-primary/[0.03] hover:bg-ink-primary/[0.05]'
                        }`}
                      >
                        <NotificationToneIcon tone={item.tone} surface="feed" />

                        <div className="min-w-0 flex-1">
                          <div className="flex items-start gap-2">
                            <div className="min-w-0 flex-1">
                              {item.title && (
                                <p className="bidi-auto text-ui-12-5 font-semibold leading-5 text-ink-primary">
                                  {item.title}
                                </p>
                              )}
                              <p
                                className={`bidi-auto text-ui-12 leading-5 ${
                                  item.title
                                    ? 'text-ink-secondary'
                                    : item.read
                                      ? 'text-ink-secondary'
                                      : 'font-medium text-ink-primary'
                                }`}
                              >
                                {item.message}
                              </p>
                              {item.suggestion && (
                                <p
                                  data-notification-suggestion=""
                                  className="bidi-auto mt-1 text-ui-11 leading-[1.125rem] text-ink-muted"
                                >
                                  {item.suggestion}
                                </p>
                              )}
                            </div>

                            {!item.read && (
                              <>
                                <span
                                  aria-hidden="true"
                                  title={locale === 'fa' ? 'خوانده‌نشده' : 'Unread'}
                                  className={`mt-[7px] h-1.5 w-1.5 shrink-0 rounded-full ${
                                    item.tone === 'error' ? 'bg-ruby-bright' : 'bg-gold'
                                  }`}
                                />
                                <span className="sr-only">
                                  {locale === 'fa' ? 'خوانده‌نشده' : 'Unread'}
                                </span>
                              </>
                            )}
                          </div>

                          <div className="mt-2 flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5">
                            <p className="flex min-w-0 items-center gap-1.5 text-ui-11 text-ink-muted">
                              <span>{getCategoryLabel(item.category, locale)}</span>
                              <span aria-hidden="true" className="opacity-60">
                                ·
                              </span>
                              <time
                                dateTime={item.createdAt}
                                title={exactTimestamp}
                                className="fyby-tabular-nums"
                              >
                                {relativeTime}
                              </time>
                            </p>

                            <div className="flex items-center gap-1">
                              {!item.read && (
                                <button
                                  type="button"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    markRead(item.id);
                                  }}
                                  className="fyby-notif-subtle-btn rounded-md px-2 py-1 text-ui-11 font-medium text-ink-muted transition-colors duration-150"
                                >
                                  {locale === 'fa' ? 'خوانده شد' : 'Mark read'}
                                </button>
                              )}

                              {item.action && (
                                <button
                                  type="button"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    triggerAction(item.id);
                                    setHistoryOpen(false);
                                  }}
                                  className="fyby-notif-action inline-flex items-center rounded-md px-2.5 py-1 text-ui-11 font-medium transition-[background-color,border-color,color,transform] duration-150 ease-out active:scale-[0.97]"
                                >
                                  {item.action.label}
                                </button>
                              )}
                            </div>
                          </div>
                        </div>
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>
          </div>
        </section>
      )}
    </div>
  );
}
