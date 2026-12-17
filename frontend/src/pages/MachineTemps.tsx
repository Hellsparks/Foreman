import type { MachineReadings } from "../api/types/MachineReadings";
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
