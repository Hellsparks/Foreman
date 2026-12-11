import type { InputHTMLAttributes, ReactNode } from "react";

interface CheckboxProps
  extends Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "onChange" | "checked" | "children"> {
  checked: boolean;
  onChange: (checked: boolean) => void;
  /** The visible label; it is also the accessible name. */
  children: ReactNode;
}

/**
 * Fieldwork checkbox: `label.fw-control.fw-control--check` around a native input
 * (22px square, selected fill + checkmark, 48px row). Use it for independent
 * choices instead of a bare `<input type="checkbox">`, which draws the browser's own.
 */
export default function Checkbox({ checked, onChange, children, className, ...rest }: CheckboxProps) {
  return (
    <label className={`fw-control fw-control--check${className ? ` ${className}` : ""}`}>
      <input {...rest} type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      <span className="fw-control-copy">{children}</span>
    </label>
  );
}
