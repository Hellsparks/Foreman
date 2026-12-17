import type { CSSProperties, InputHTMLAttributes } from "react";

interface RangeProps extends Omit<InputHTMLAttributes<HTMLInputElement>, "type" | "value" | "onChange" | "min" | "max" | "style"> {
  value: number;
  min: number;
  max: number;
  onChange: (value: number) => void;
  style?: CSSProperties;
}

/**
 * Fieldwork slider (`.fw-range`): a token-coloured track filled up to the value and a
 * square thumb. Use it instead of a bare `<input type="range">`, which draws the
 * browser's own track.
 */
export default function Range({ value, min, max, onChange, className, style, ...rest }: RangeProps) {
  const fill = max > min ? ((Math.min(max, Math.max(min, value)) - min) / (max - min)) * 100 : 0;
  return (
    <input
      {...rest}
      type="range"
      min={min}
      max={max}
      value={value}
      className={`fw-range ui-range${className ? ` ${className}` : ""}`}
      style={{ ...style, "--fw-range-fill": `${fill}%` } as CSSProperties}
      onChange={(e) => onChange(Number(e.target.value))}
    />
  );
}
