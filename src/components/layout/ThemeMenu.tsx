import { useEffect, useRef, useState } from 'react';

import { CheckIcon, PackUiIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import {
  THEME_DESCRIPTIONS,
  THEME_ICONS,
  THEME_MODES,
  THEME_NAMES,
  type ThemeMode,
} from '@/lib/themes';
import { useNotificationStore } from '@/stores/notificationStore';
import { useSettingsStore } from '@/stores/settingsStore';

import './ThemeMenu.css';

/**
 * Tactile TopBar theme selector dropdown with live visual swatches for
 * Black carpet, Cream carpet, and Plain dark. Supports full keyboard menu
 * navigation (ArrowUp/Down/Home/End/Escape), RTL/LTR alignment, and all
 * three FYBY theme surfaces.
 */
export function ThemeMenu() {
  const theme = useSettingsStore((s) => s.theme);
  const setTheme = useSettingsStore((s) => s.setTheme);
  const locale = useSettingsStore((s) => s.locale);

  const [open, setOpen] = useState(false);

  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);

  const fa = locale === 'fa';
  const dir = fa ? 'rtl' : 'ltr';
  const currentName = THEME_NAMES[theme][locale];
  const triggerLabel = fa
    ? `انتخاب پوسته (فعلی: ${currentName})`
    : `Choose theme (Current: ${currentName})`;

  // Close on outside click or Escape while open
  useEffect(() => {
    if (!open) return;

    const handleKeyDown = (e: KeyboardEvent) => {
      if (useSettingsStore.getState().confirmDialog) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
        triggerRef.current?.focus();
      }
    };

    const handleOutsideClick = (e: Event) => {
      const target = e.target as Node | null;
      if (containerRef.current && target && !containerRef.current.contains(target)) {
        setOpen(false);
      }
    };

    const outsideEvent =
      typeof window !== 'undefined' && 'PointerEvent' in window
        ? 'pointerdown'
        : 'mousedown';

    window.addEventListener('keydown', handleKeyDown, true);
    document.addEventListener(outsideEvent, handleOutsideClick);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
      document.removeEventListener(outsideEvent, handleOutsideClick);
    };
  }, [open]);

  // Focus active theme option when opened via keyboard
  const focusOption = (index: number) => {
    const safe = (index + THEME_MODES.length) % THEME_MODES.length;
    itemRefs.current[safe]?.focus();
  };

  const handleToggle = () => {
    setOpen((prev) => {
      const next = !prev;
      if (next) {
        useNotificationStore.getState().setHistoryOpen(false);
      }
      return next;
    });
  };

  const handleTriggerKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!open) {
        useNotificationStore.getState().setHistoryOpen(false);
        setOpen(true);
        const activeIdx = THEME_MODES.indexOf(theme);
        requestAnimationFrame(() => {
          focusOption(activeIdx >= 0 ? activeIdx : 0);
        });
      }
    }
  };

  const handleMenuKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const currentIdx = itemRefs.current.findIndex((el) => el === document.activeElement);
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      focusOption(currentIdx < 0 ? 0 : currentIdx + 1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      focusOption(currentIdx < 0 ? THEME_MODES.length - 1 : currentIdx - 1);
    } else if (e.key === 'Home') {
      e.preventDefault();
      focusOption(0);
    } else if (e.key === 'End') {
      e.preventDefault();
      focusOption(THEME_MODES.length - 1);
    } else if (e.key === 'Tab') {
      setOpen(false);
    }
  };

  const handleSelect = (mode: ThemeMode) => {
    setTheme(mode);
    setOpen(false);
    triggerRef.current?.focus();
  };

  return (
    <div ref={containerRef} className="theme-menu relative inline-flex items-center">
      <button
        ref={triggerRef}
        id="fyby-theme-menu-btn"
        type="button"
        onClick={handleToggle}
        onKeyDown={handleTriggerKeyDown}
        aria-label={triggerLabel}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? 'fyby-theme-menu' : undefined}
        data-active={open ? 'true' : undefined}
        title={triggerLabel}
        className="topbar-tool theme-menu__trigger"
      >
        <span className="theme-menu__trigger-icon" aria-hidden="true">
          <PackUiIcon name={THEME_ICONS[theme]} size={theme === 'plain' ? 17 : 19} />
        </span>
        <span className="theme-menu__chevron" aria-hidden="true">
          <PackUiIcon name="chevron-right" size={12} style={{ width: '100%', height: '100%' }} />
        </span>
      </button>

      {open && (
        <div
          id="fyby-theme-menu"
          role="menu"
          aria-label={fa ? 'انتخاب پوسته' : 'Theme selector'}
          dir={dir}
          onKeyDown={handleMenuKeyDown}
          className="theme-menu__panel fyby-modal-shell wool-host"
        >
          <WoolSurface />
          <div className="theme-menu__inner">
            <div className="theme-menu__header">
              <span>{fa ? 'پوستهٔ نمایش' : 'Theme'}</span>
              <span className="theme-menu__current-tag">{currentName}</span>
            </div>

            <div className="theme-menu__list">
              {THEME_MODES.map((mode, index) => {
                const isActive = theme === mode;
                return (
                  <button
                    key={mode}
                    ref={(el) => {
                      itemRefs.current[index] = el;
                    }}
                    type="button"
                    role="menuitemradio"
                    aria-checked={isActive}
                    data-theme-option={mode}
                    data-active={isActive ? 'true' : undefined}
                    onClick={() => handleSelect(mode)}
                    className="theme-menu__item"
                  >
                    <span
                      className="theme-menu__swatch"
                      data-swatch-theme={mode}
                      aria-hidden="true"
                    >
                      <span className="theme-menu__swatch-bar" />
                      <span className="theme-menu__swatch-line" />
                      <span className="theme-menu__swatch-dot" />
                    </span>

                    <span className="theme-menu__copy">
                      <span className="theme-menu__name">{THEME_NAMES[mode][locale]}</span>
                      <span className="theme-menu__desc">
                        {THEME_DESCRIPTIONS[mode][locale]}
                      </span>
                    </span>

                    <span className="theme-menu__check" aria-hidden="true">
                      {isActive && <CheckIcon size={12} />}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
