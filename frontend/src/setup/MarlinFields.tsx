/** Add printer, Marlin (TCP): model preset (or a custom bed and nozzle) and how
 *  Foreman prints on it. Marlin can't report its bed size or nozzle reliably. */
import { useEffect, useState } from "react";
import { setupApi } from "../api/setup";
import type { MarlinPreset } from "../api/types/MarlinPreset";
import type { MarlinPrintMode } from "../api/types/MarlinPrintMode";
import type { MarlinForm } from "./setupLogic";

/** The presets, loaded once per form. */
export function useMarlinPresets(enabled: boolean): MarlinPreset[] {
  const [presets, setPresets] = useState<MarlinPreset[]>([]);
  useEffect(() => {
    if (!enabled || presets.length > 0) return;
    setupApi.marlinPresets().then(setPresets, () => setPresets([]));
  }, [enabled, presets.length]);
  return presets;
}

/** Field classes of the form it sits in (Fleet's add panel or the setup wizard). */
const STYLES = {
  fleet: { field: "fleet__form-field", short: "fleet__form-field fleet__form-field--short", label: "fleet__form-label", input: "fleet__form-input", select: "fleet__form-input" },
  setup: { field: "su-field", short: "su-field", label: "", input: "auth__input auth__mono", select: "bk-select" },
} as const;

export default function MarlinFields({
  value,
  onChange,
  presets,
  variant,
}: {
  value: MarlinForm;
  onChange: (v: MarlinForm) => void;
  presets: MarlinPreset[];
  variant: keyof typeof STYLES;
}) {
  const s = STYLES[variant];
  const set = (patch: Partial<MarlinForm>) => onChange({ ...value, ...patch });
  const custom = value.model === "custom";
  const label = (id: string, text: string) =>
    variant === "fleet" ? (
      <label className={s.label} htmlFor={id}>
        {text}
      </label>
    ) : (
      <span>{text}</span>
    );
  const Field = variant === "fleet" ? "div" : "label";
  const num = (id: string, text: string, v: string, patch: (x: string) => Partial<MarlinForm>, placeholder: string) => (
    <Field className={s.short}>
      {label(id, text)}
      <input
        id={id}
        className={s.input}
        inputMode="decimal"
        value={v}
        placeholder={placeholder}
        onChange={(e) => set(patch(e.target.value))}
      />
    </Field>
  );
  return (
    <>
      <Field className={s.field}>
        {label("marlin-model", "Model")}
        <select id="marlin-model" className={s.select} value={value.model} onChange={(e) => set({ model: e.target.value })}>
          {presets.map((p) => (
            <option key={p.key} value={p.key}>
              {p.name} ({p.bed_x}×{p.bed_y}×{p.bed_z})
            </option>
          ))}
          <option value="custom">Other (enter bed size)</option>
        </select>
      </Field>
      {custom && (
        <>
          {num("marlin-bed-x", "Bed X (mm)", value.bedX, (x) => ({ bedX: x }), "220")}
          {num("marlin-bed-y", "Bed Y (mm)", value.bedY, (x) => ({ bedY: x }), "220")}
          {num("marlin-bed-z", "Height (mm)", value.bedZ, (x) => ({ bedZ: x }), "250")}
          {num("marlin-nozzle", "Nozzle (mm)", value.nozzle, (x) => ({ nozzle: x }), "0.4")}
        </>
      )}
      <Field className={s.short}>
        {label("marlin-mode", "Prints")}
        <select
          id="marlin-mode"
          className={s.select}
          value={value.mode}
          title="Streamed: Foreman sends the file line by line (the server must keep running). SD card: the printer runs a file on its SD card; uploading over TCP is slow."
          onChange={(e) => set({ mode: e.target.value as MarlinPrintMode })}
        >
          <option value="stream">Streamed by Foreman</option>
          <option value="sd">From the SD card</option>
        </select>
      </Field>
    </>
  );
}
