import type { KeyboardEvent, ReactNode } from 'react';

interface DialogTabsProps<T extends string> {
  id: string;
  label: string;
  tabs: ReadonlyArray<{ value: T; label: ReactNode }>;
  selected: T;
  onChange: (value: T) => void;
}

export function DialogTabs<T extends string>({
  id,
  label,
  tabs,
  selected,
  onChange,
}: DialogTabsProps<T>) {
  const navigate = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    const rtl = getComputedStyle(event.currentTarget).direction === 'rtl';
    const next = {
      Home: 0,
      End: tabs.length - 1,
      ArrowLeft: (index + (rtl ? 1 : -1) + tabs.length) % tabs.length,
      ArrowRight: (index + (rtl ? -1 : 1) + tabs.length) % tabs.length,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    onChange(tabs[next].value);
    document.getElementById(`${id}-${tabs[next].value}`)?.focus();
  };

  return (
    <div role="tablist" aria-label={label} className="fyby-dialog-nav">
      {tabs.map((tab, index) => (
        <button
          id={`${id}-${tab.value}`}
          key={tab.value}
          type="button"
          role="tab"
          aria-selected={selected === tab.value}
          aria-controls={`${id}-panel`}
          tabIndex={selected === tab.value ? 0 : -1}
          data-active={selected === tab.value ? 'true' : undefined}
          onClick={() => onChange(tab.value)}
          onKeyDown={(event) => navigate(event, index)}
          className="fyby-segmented-tab inline-flex items-center gap-1.5 rounded-lg font-semibold"
        >
          {tab.label}
        </button>
      ))}
    </div>
  );
}
