import type { CSSProperties, InputHTMLAttributes, ReactNode } from "react";

interface CheckboxProps
  extends Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "onChange" | "checked" | "children" | "className" | "style" | "title"> {
  checked: boolean;
  onChange: (checked: boolean) => void;
  /** The visible label (any content). Without one, pass `aria-label`. */
  children?: ReactNode;
  /** Extra classes on the wrapping label (layout hooks of the place it sits in). */
  className?: string;
  style?: CSSProperties;
  title?: string;
  /** No 48px row: for table cells and dense lists. */
  compact?: boolean;
}

/**
 * Fieldwork checkbox: `label.fw-control.fw-control--check` around a native input
 * (22px square, selected fill + checkmark, 48px row). Use it for every independent
 * choice instead of a bare `<input type="checkbox">`, which draws the browser's own.
 */
export default function Checkbox({ checked, onChange, children, className, style, title, compact, ...rest }: CheckboxProps) {
  const cls = ["fw-control", "fw-control--check", compact ? "ui-check--compact" : "", className ?? ""].filter(Boolean).join(" ");
  return (
    <label className={cls} style={style} title={title}>
      <input {...rest} type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      {children}
    </label>
  );
}
