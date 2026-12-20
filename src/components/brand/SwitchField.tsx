import { type ReactNode, useId } from 'react';

interface SwitchFieldProps {
  label: ReactNode;
  description?: ReactNode;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  className?: string;
  labelClassName?: string;
}

export function SwitchField({
  label,
  description,
  checked,
  onCheckedChange,
  disabled,
  className = '',
  labelClassName = '',
}: SwitchFieldProps) {
  const id = useId();
  return (
    <label className={`switch-field ${className}`} htmlFor={id}>
      <span className="switch-field__copy">
        <span id={`${id}-label`} className={`switch-field__label ${labelClassName}`}>
          {label}
        </span>
        {description && (
          <span id={`${id}-description`} className="switch-field__description">
            {description}
          </span>
        )}
      </span>
      <span className="switch-field__control">
        <input
          id={id}
          type="checkbox"
          role="switch"
          aria-checked={checked}
          aria-labelledby={`${id}-label`}
          aria-describedby={description ? `${id}-description` : undefined}
          checked={checked}
          disabled={disabled}
          onChange={(event) => onCheckedChange(event.currentTarget.checked)}
        />
        <span className="switch-field__track" aria-hidden="true">
          <span className="switch-field__thumb" />
        </span>
      </span>
    </label>
  );
}
