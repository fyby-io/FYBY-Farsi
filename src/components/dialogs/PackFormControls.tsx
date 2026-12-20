import { type ComponentProps, useRef } from 'react';

import { CheckIcon, ChevronRightIcon, CloseIcon } from '@/components/icons/PersianIcons';

import './pack-form-controls.css';

export function PackSelect({ dir, ...props }: ComponentProps<'select'>) {
  return (
    <span className="pack-select-field" dir={dir}>
      <select {...props} dir={dir} />
      <span className="pack-select-arrow" aria-hidden="true">
        <ChevronRightIcon size={13} />
      </span>
    </span>
  );
}

export function PackSummary({ children, className = '', ...props }: ComponentProps<'summary'>) {
  return (
    <summary {...props} className={`pack-summary ${className}`}>
      <span className="pack-summary-arrow" aria-hidden="true">
        <ChevronRightIcon size={14} />
      </span>
      {children}
    </summary>
  );
}

export function PackCheckbox({ className = '', ...props }: Omit<ComponentProps<'input'>, 'type'>) {
  return (
    <span className={`pack-checkbox-field ${className}`}>
      <input {...props} type="checkbox" />
      <span className="pack-checkbox-check" aria-hidden="true">
        <CheckIcon size={13} />
      </span>
    </span>
  );
}

type SearchInputProps = Pick<
  ComponentProps<'input'>,
  'id' | 'dir' | 'placeholder' | 'className'
> & {
  value: string;
  onValueChange: (value: string) => void;
  clearLabel: string;
};

export function PackSearchInput({ value, onValueChange, clearLabel, ...props }: SearchInputProps) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <>
      <input
        {...props}
        ref={input}
        type="search"
        data-pack-search=""
        value={value}
        onChange={(event) => onValueChange(event.target.value)}
      />
      {value && (
        <button
          type="button"
          className="pack-search-clear"
          aria-label={clearLabel}
          onClick={() => {
            onValueChange('');
            input.current?.focus();
          }}
        >
          <CloseIcon size={13} />
        </button>
      )}
    </>
  );
}
