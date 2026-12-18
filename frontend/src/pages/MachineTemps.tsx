import { useEffect, useRef, useState } from "react";
import type { LightReading } from "../api/types/LightReading";
import type { MachineReadings } from "../api/types/MachineReadings";
import { Popover, Range, SectionLabel, Swatch } from "../ui";
import type { TempReading } from "../api/types/TempReading";

function Row({ name, t, note }: { name: string; t: TempReading; note?: string }) {
  return (
    <div className="heater-row">
      <span className="heater-row__name">
        {name}
        {note && <span style={{ color: "var(--fw-text-muted)", fontSize: 12 }}> {note}</span>}
      </span>
      <span className="heater-row__now">{t.actual.toFixed(0)}°</span>
      {t.target > 0 && <span className="heater-row__target">→ {t.target.toFixed(0)}°</span>}
    </div>
  );
}

/** Read-only heater rows beyond one nozzle and a bed: each nozzle of a multi-nozzle
 *  printer (all of them, or only the idle ones when the active one has its own row),
 *  then the chamber. */
export function ExtraHeaterRows({ machine, idleOnly }: { machine: MachineReadings | undefined; idleOnly?: boolean }) {
  if (!machine) return null;
  const nozzles = machine.nozzles.filter((n) => !idleOnly || !n.active);
  return (
    <>
      {nozzles.map((n) => (
        <Row
          key={n.index}
          name={`${n.label} nozzle`}
          t={n}
          note={[n.active ? "active" : null, n.diameter ? `${n.diameter} mm` : null].filter(Boolean).join(" · ") || undefined}
        />
      ))}
      {machine.chamber && <Row name="Chamber" t={machine.chamber} />}
    </>
  );
}

/** A heater row with a target field and Off, like the nozzle and bed rows above it. */
function SetRow({ name, t, max, note, onSet }: { name: string; t: TempReading; max: number; note?: string; onSet: (target: number) => void }) {
  const [draft, setDraft] = useState(String(t.target));
  const [focused, setFocused] = useState(false);
  useEffect(() => {
    if (!focused) setDraft(String(t.target));
  }, [t.target, focused]);
  return (
    <div className="heater-row">
      <span className="heater-row__name">
        {name}
        {note && <span style={{ color: "var(--fw-text-muted)", fontSize: 12 }}> {note}</span>}
      </span>
      <span className="heater-row__now" style={{ color: t.actual > 50 ? "var(--fw-danger)" : undefined }}>
        {t.actual.toFixed(0)}°
      </span>
      <span className="heater-row__arrow" aria-hidden="true">→</span>
      <input
        type="number"
        className="heater-row__input"
        min={0}
        max={max}
        step={1}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onFocus={() => setFocused(true)}
        onBlur={() => {
          setFocused(false);
          const v = Number(draft);
          if (!isNaN(v) && v >= 0 && v <= max && v !== t.target) onSet(v);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
        }}
        aria-label={`${name} target, max ${max} °C`}
      />
      <button className="heater-row__off" onClick={() => onSet(0)} aria-label={`Turn ${name.toLowerCase()} off`}>
        Off
      </button>
    </div>
  );
}

/** Settable rows for the idle nozzle(s) and the chamber (Bambu X2D / H2D). The active
 *  nozzle keeps the page's own Nozzle row. */
export function ExtraHeaterControls({ machine, cmd }: { machine: MachineReadings | undefined; cmd: (kind: string, body: Record<string, unknown>) => void }) {
  if (!machine) return null;
  return (
    <>
      {machine.nozzles
        .filter((n) => !n.active)
        .map((n) => (
          <SetRow
            key={n.index}
            name={`${n.label} nozzle`}
            t={n}
            max={350}
            note={n.diameter ? `${n.diameter} mm` : undefined}
            onSet={(target) => cmd("set_tool_temp", { tool: n.index, target })}
          />
        ))}
      {machine.chamber && (
        <SetRow name="Chamber" t={machine.chamber} max={65} onSet={(target) => cmd("set_chamber_temp", { target })} />
      )}
    </>
  );
}

/** The printer's lights, each with an on/off switch (Bambu `lights_report`). */
export function LightControls({ machine, cmd }: { machine: MachineReadings | undefined; cmd: (kind: string, body: Record<string, unknown>) => void }) {
  const lights = machine?.lights ?? [];
  if (lights.length === 0) return null;
  return (
    <section className="live-panel" aria-label="Lights">
      <SectionLabel as="h2">Lights</SectionLabel>
      {lights.map((l) => (
        <LightRow key={l.node} light={l} cmd={cmd} />
      ))}
    </section>
  );
}

/** Colours offered in one tap; any other comes from the picker. */
const LIGHT_PRESETS = ["FFFFFF", "FFD8A8", "FF0000", "FF8000", "FFFF00", "00FF00", "00FFFF", "0000FF", "FF00FF"];

function LightRow({ light: l, cmd }: { light: LightReading; cmd: (kind: string, body: Record<string, unknown>) => void }) {
  const on = l.mode !== "off";
  const anchor = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [hex, setHex] = useState(l.color ?? "FFFFFF");
  const [level, setLevel] = useState(100);
  useEffect(() => {
    if (!open && l.color) setHex(l.color);
  }, [l.color, open]);
  const apply = (c: string, pct: number) => cmd("set_light", { node: l.node, color: c, brightness: pct / 100 });
  return (
    <div className="heater-row">
      <span className="heater-row__name">{l.label}</span>
      <span className="heater-row__now" style={{ fontSize: 13 }}>{l.mode}</span>
      {l.rgb && (
        <>
          <button
            ref={anchor}
            type="button"
            className="heater-row__off"
            aria-haspopup="dialog"
            aria-expanded={open}
            aria-label={`${l.label} colour`}
            onClick={() => setOpen((o) => !o)}
          >
            <Swatch color={on && l.color ? `#${l.color}` : undefined} kind={on && l.color ? "solid" : "empty"} size={14} />
          </button>
          <Popover anchorRef={anchor} open={open} onClose={() => setOpen(false)} label={`${l.label} colour`}>
            <div style={{ display: "grid", gap: "var(--fw-space-2)", padding: "var(--fw-space-3)", minWidth: 220 }}>
              <div style={{ display: "flex", flexWrap: "wrap", gap: "var(--fw-space-1)" }}>
                {LIGHT_PRESETS.map((p) => (
                  <button
                    key={p}
                    type="button"
                    className="heater-row__off"
                    aria-label={`Colour #${p}`}
                    aria-pressed={hex.toUpperCase() === p}
                    onClick={() => {
                      setHex(p);
                      apply(p, level);
                    }}
                  >
                    <Swatch color={`#${p}`} size={14} />
                  </button>
                ))}
              </div>
              <label style={{ display: "flex", alignItems: "center", gap: "var(--fw-space-2)", fontSize: 13 }}>
                Custom
                <input
                  type="color"
                  value={`#${hex}`}
                  onChange={(e) => setHex(e.target.value.slice(1).toUpperCase())}
                  onBlur={() => apply(hex, level)}
                  aria-label={`${l.label} custom colour`}
                />
              </label>
              <label style={{ display: "grid", gap: "var(--fw-space-1)", fontSize: 13 }}>
                Brightness {level} %
                <Range min={1} max={100} value={level} onChange={setLevel} onPointerUp={() => apply(hex, level)} onKeyUp={() => apply(hex, level)} aria-label={`${l.label} brightness`} />
              </label>
            </div>
          </Popover>
        </>
      )}
      <button
        className="heater-row__off"
        aria-pressed={on}
        onClick={() => cmd("set_light", { node: l.node, brightness: on ? 0 : 1 })}
        aria-label={`Turn ${l.label.toLowerCase()} ${on ? "off" : "on"}`}
      >
        {on ? "Off" : "On"}
      </button>
    </div>
  );
}

/** AMS humidity and temperature, one line per unit that reports it. */
export function AmsClimate({ machine }: { machine: MachineReadings | undefined }) {
  const units = machine?.ams_units ?? [];
  if (units.length === 0) return null;
  return (
    <ul className="live-watch__ams" role="list" aria-label="AMS climate">
      {units.map((u) => {
        const parts = [
          u.humidity != null ? `${u.humidity} % RH` : u.humidity_level != null ? `humidity level ${u.humidity_level}` : null,
          u.temp != null ? `${u.temp.toFixed(0)} °C` : null,
          u.drying_minutes_left ? `drying, ${u.drying_minutes_left} min left` : null,
        ].filter(Boolean);
        return (
          <li key={u.unit}>
            <span>AMS {u.unit < 26 ? String.fromCharCode(65 + u.unit) : u.unit}</span>
            <span className="live-watch__k">{parts.join(" · ")}</span>
          </li>
        );
      })}
    </ul>
  );
}

/** Fleet-card text for the extra readings ("Nozzles R 28 · L 180/220 °C · Chamber 33 °C"). */
export function machineTempsLine(machine: MachineReadings | undefined): string[] {
  if (!machine) return [];
  const fmt = (t: TempReading) => `${t.actual.toFixed(0)}${t.target > 0 ? ` / ${t.target.toFixed(0)}` : ""}`;
  const out: string[] = [];
  if (machine.nozzles.length > 1) {
    out.push(`Nozzles ${machine.nozzles.map((n) => `${n.label.charAt(0)} ${fmt(n)}`).join(", ")} °C`);
  }
  if (machine.chamber) out.push(`Chamber ${fmt(machine.chamber)} °C`);
  return out;
}
