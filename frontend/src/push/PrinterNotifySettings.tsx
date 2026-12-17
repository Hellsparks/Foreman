/**
 * Settings → Notifications → Per printer: what each printer may raise at all.
 * Off = nothing, Inbox = Attention only, Push = Attention and phones.
 * Watch only fits printers Foreman only watches (e.g. Bambus in read-only).
 */
import { useCallback, useEffect, useState } from "react";
import { notifyApi, type Category, type Level, type NotifyOverview, type Preset } from "../api/notify";

export const CATEGORY_LABELS: Record<Category, string> = {
  print_done: "Print done",
  error: "Errors",
  waiting: "Waiting for you",
  runout: "Runout",
  offline: "Offline",
  filament: "Filament & AMS",
  maintenance: "Maintenance",
};

export const LEVEL_LABELS: Record<Level, string> = { off: "Off", inbox: "Inbox", push: "Push" };

export const PRESET_LABELS: Record<Preset, string> = {
  full: "Full",
  watch_only: "Watch only",
  silent: "Silent",
};

const LEVELS: Level[] = ["off", "inbox", "push"];

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function PrinterNotifySettings() {
  const [data, setData] = useState<NotifyOverview | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      setData(await notifyApi.overview());
    } catch (e) {
      setError(message(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (e) {
      setError(message(e));
    } finally {
      await load();
      setBusy(false);
    }
  };

  if (!data) return error ? <p className="push__error">{error}</p> : null;

  return (
    <div className="push__box notify" aria-labelledby="notify-heading">
      <b id="notify-heading">Per printer</b>
      <p className="push__hint">
        Off: nothing at all. Inbox: shows under Attention, never on a phone. Push: Attention, and phones that have the
        kind switched on above. Watch only keeps errors and finished prints in the inbox and turns the rest off. Security
        and backup warnings always show.
      </p>
      {error && (
        <p className="push__error" role="alert">
          {error}
        </p>
      )}
      {data.printers.length === 0 ? (
        <p className="push__hint">No printers yet.</p>
      ) : (
        <div className="notify__scroll">
          <table className="notify__table">
            <thead>
              <tr>
                <th scope="col">Printer</th>
                <th scope="col">Preset</th>
                {data.categories.map((c) => (
                  <th key={c} scope="col">
                    {CATEGORY_LABELS[c]}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {data.printers.map((p) => (
                <tr key={p.printer_id}>
                  <th scope="row">{p.name}</th>
                  <td>
                    <select
                      className="notify__select"
                      aria-label={`${p.name}: preset`}
                      disabled={busy}
                      value={p.rules.preset ?? ""}
                      onChange={(e) =>
                        e.target.value && void run(() => notifyApi.setPreset(p.printer_id, e.target.value as Preset))
                      }
                    >
                      {p.rules.preset === null && <option value="">Custom</option>}
                      {data.presets.map(({ preset }) => (
                        <option key={preset} value={preset}>
                          {PRESET_LABELS[preset]}
                        </option>
                      ))}
                    </select>
                  </td>
                  {data.categories.map((c) => (
                    <td key={c}>
                      <select
                        className="notify__select"
                        aria-label={`${p.name}: ${CATEGORY_LABELS[c]}`}
                        disabled={busy}
                        value={p.rules.levels[c] ?? "inbox"}
                        onChange={(e) => void run(() => notifyApi.setLevel(p.printer_id, c, e.target.value as Level))}
                      >
                        {LEVELS.map((l) => (
                          <option key={l} value={l}>
                            {LEVEL_LABELS[l]}
                          </option>
                        ))}
                      </select>
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
