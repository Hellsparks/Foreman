import type { CSSProperties, InputHTMLAttributes, ReactNode } from "react";

interface RadioProps
  extends Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "onChange" | "checked" | "children" | "className" | "style" | "title"> {
  checked: boolean;
  /** Called when this option gets picked. */
  onChange: () => void;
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
 * Fieldwork radio: `label.fw-control.fw-control--radio` around a native input
 * (22px circle, selected fill + dot, 48px row). Use it for every one-of-few choice
 * instead of a bare `<input type="radio">`, which draws the browser's own. Give the
 * options of one group the same `name`.
 */
export default function Radio({ checked, onChange, children, className, style, title, compact, ...rest }: RadioProps) {
  const cls = ["fw-control", "fw-control--radio", compact ? "ui-check--compact" : "", className ?? ""].filter(Boolean).join(" ");
  return (
    <label className={cls} style={style} title={title}>
      <input {...rest} type="radio" checked={checked} onChange={(e) => e.target.checked && onChange()} />
      {children}
    </label>
  );
}
