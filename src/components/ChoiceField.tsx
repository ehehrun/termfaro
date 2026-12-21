import { useId } from "react";
import "./ChoiceField.css";

interface Props<Value extends string> {
  label: string;
  value: Value;
  options: readonly { value: Value; label: string; disabled?: boolean }[];
  onChange(value: Value): void;
  className?: string;
  disabled?: boolean;
  hideLabel?: boolean;
  placeholder?: string;
  required?: boolean;
}

export function ChoiceField<Value extends string>({
  label,
  value,
  options,
  onChange,
  className = "",
  disabled,
  hideLabel,
  placeholder,
  required,
}: Props<Value>) {
  const name = useId();
  const labelClass = hideLabel ? "sr-only" : undefined;

  if (options.length === 0 || options.length >= 6) {
    return (
      <label className={`choice-field-select ${className}`}>
        <span className={labelClass}>{label}</span>
        <select
          value={value}
          disabled={disabled}
          required={required}
          onChange={(event) => onChange(event.target.value as Value)}
        >
          {placeholder !== undefined && (
            <option value="" disabled>
              {placeholder}
            </option>
          )}
          {options.map((option) => (
            <option
              key={option.value}
              value={option.value}
              disabled={option.disabled}
            >
              {option.label}
            </option>
          ))}
        </select>
      </label>
    );
  }

  return (
    <fieldset className={`choice-field ${className}`} disabled={disabled}>
      <legend className={labelClass}>{label}</legend>
      <div className="choice-field-options">
        {options.map((option) => (
          <label className="choice-card" key={option.value}>
            <input
              className="sr-only"
              type="radio"
              name={name}
              value={option.value}
              checked={option.value === value}
              disabled={option.disabled}
              required={required}
              onChange={() => onChange(option.value)}
            />
            <span>{option.label}</span>
          </label>
        ))}
      </div>
    </fieldset>
  );
}
