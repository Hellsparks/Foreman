/**
 * Settings → Notifications → Per printer (NotificationCentre.dc.html, phone sheet
 * layout): one short line per printer with a Full / Watch / Silent switch and a
 * summary. "Customize" opens that printer's seven kinds as Off · Inbox · Push
 * switches. Select printers to apply a preset to several at once. Saves at once.
 */
import { useCallback, useEffect, useState } from "react";
import {
  CATEGORY_LABELS,
  LEVEL_LABELS,
  LEVEL_SYMBOLS,
  PRESET_LABELS,
  notifyApi,
  type Category,
  type Level,
  type NotifyOverview,
  type Preset,
  type PrinterNotify,
} from "../api/notify";
import { Checkbox, ToastStack, useToasts } from "../ui";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const LEVELS: Level[] = ["off", "inbox", "push"];
const LEVEL_HINT: Record<Level, string> = {
  off: "Nothing at all",
  inbox: "Under Attention, never on a phone",
  push: "Attention and your phones",
};

function summary(rules: PrinterNotify): string {
  const v = Object.values(rules.levels);
  const n = (l: Level) => v.filter((x) => x === l).length;
  return `${n("push")} push · ${n("inbox")} inbox · ${n("off")} off`;
}

export default function PrinterNotifySettings() {
  const [data, setData] = useState<NotifyOverview | null>(null);
  const [error, setError] = useState("");
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [open, setOpen] = useState<Set<number>>(new Set());
  const { toasts, addToast, removeToast } = useToasts();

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

  const apply = (rules: PrinterNotify) =>
    setData((d) => d && { ...d, printers: d.printers.map((p) => (p.printer_id === rules.printer_id ? { ...p, rules } : p)) });

  const save = async (call: () => Promise<PrinterNotify>) => {
    setError("");
    try {
      apply(await call());
    } catch (e) {
      setError(message(e));
      await load();
    }
  };

  const setPreset = async (ids: number[], preset: Preset) => {
    if (!data) return;
    const before = data.printers.filter((p) => ids.includes(p.printer_id)).map((p) => p.rules);
    for (const id of ids) await save(() => notifyApi.setPreset(id, preset));
    const who = ids.length === 1 ? (data.printers.find((p) => p.printer_id === ids[0])?.name ?? "Printer") : `${ids.length} printers`;
    addToast(`${who} set to ${PRESET_LABELS[preset]}`, () => {
      for (const r of before) void save(() => notifyApi.setLevels(r.printer_id, r.levels));
    });
  };

  const setLevel = (id: number, c: Category, level: Level) => void save(() => notifyApi.setLevel(id, c, level));

  const flip = (set: Set<number>, id: number, on: boolean) => {
    const n = new Set(set);
    if (on) n.add(id);
    else n.delete(id);
    return n;
  };

  if (!data) return error ? <p className="push__error">{error}</p> : null;
  const ids = [...selected];

  return (
    <section className="notify" aria-labelledby="notify-heading">
      <div className="notify__head">
        <h2 id="notify-heading" className="push__heading">
          Per printer
        </h2>
        <p className="push__hint">
          What each printer may tell you. Watch only fits printers Foreman only watches: errors and finished prints in
          the inbox, the rest off. Security and backup warnings always show.
        </p>
      </div>

      {error && (
        <p className="push__error" role="alert">
          {error}
        </p>
      )}

      {ids.length > 0 && (
        <div className="notify__bulk" role="group" aria-label="Apply a preset to the selected printers">
          <b>{ids.length} selected</b>
          {data.presets.map(({ preset }) => (
            <button
              key={preset}
              type="button"
              className="notify__btn"
              onClick={() => {
                void setPreset(ids, preset);
                setSelected(new Set());
              }}
            >
              {PRESET_LABELS[preset]}
            </button>
          ))}
          <button type="button" className="notify__btn notify__btn--quiet" onClick={() => setSelected(new Set())}>
            Clear
          </button>
        </div>
      )}

      {data.printers.length === 0 ? (
        <p className="push__hint">No printers yet.</p>
      ) : (
        <ul className="notify__list" role="list">
          {data.printers.map((p) => {
            const cur = p.rules.preset;
            const expanded = open.has(p.printer_id) || cur === null;
            return (
              <li key={p.printer_id} className={`notify__item${selected.has(p.printer_id) ? " notify__item--sel" : ""}`}>
                <div className="notify__row">
                  <Checkbox
                    compact
                    checked={selected.has(p.printer_id)}
                    onChange={(on) => setSelected((s) => flip(s, p.printer_id, on))}
                    aria-label={`Select ${p.name}`}
                  />
                  <div className="notify__name">
                    <b>{p.name}</b>
                    <span className="push__hint">{summary(p.rules)}</span>
                  </div>
                  <div className="notify__seg" role="group" aria-label={`${p.name}: preset`}>
                    {data.presets.map(({ preset }) => (
                      <button
                        key={preset}
                        type="button"
                        aria-pressed={cur === preset}
                        onClick={() => cur !== preset && void setPreset([p.printer_id], preset)}
                      >
                        {PRESET_LABELS[preset]}
                      </button>
                    ))}
                    {cur === null && (
                      <button type="button" aria-pressed="true" disabled>
                        Custom
                      </button>
                    )}
                  </div>
                  <button
                    type="button"
                    className="notify__btn notify__btn--quiet"
                    aria-expanded={expanded}
                    disabled={cur === null}
                    onClick={() => setOpen((s) => flip(s, p.printer_id, !s.has(p.printer_id)))}
                  >
                    {expanded ? "Hide kinds" : "Customize"}
                  </button>
                </div>
                {expanded && (
                  <div className="notify__kinds">
                    {data.categories.map((c) => {
                      const level = p.rules.levels[c] ?? "inbox";
                      return (
                        <div key={c} className="notify__kind">
                          <span>{CATEGORY_LABELS[c]}</span>
                          <div className="notify__seg notify__seg--level" role="group" aria-label={`${p.name}: ${CATEGORY_LABELS[c]}`}>
                            {LEVELS.map((l) => (
                              <button
                                key={l}
                                type="button"
                                title={LEVEL_HINT[l]}
                                aria-pressed={level === l}
                                className={`notify__lv notify__lv--${l}`}
                                onClick={() => level !== l && setLevel(p.printer_id, c, l)}
                              >
                                {LEVEL_SYMBOLS[l]} {LEVEL_LABELS[l]}
                              </button>
                            ))}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
      <p className="push__hint">
        Off: nothing. Inbox: under Attention, never on a phone. Push: Attention, and phones that have the kind switched on
        above. You can also mute straight from an Attention item: open its ⋯.
      </p>
      <ToastStack toasts={toasts} onDismiss={removeToast} />
    </section>
  );
}
