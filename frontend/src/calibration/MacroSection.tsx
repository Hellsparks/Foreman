/** Optional PRINT_START / PRINT_END / [skew_correction] patch so the saved skew profile loads in every print. */
import { useEffect, useState } from "react";
import { calibrationApi, type MacroPatch, type SkewPrinter } from "../api/calibration";

type Toast = (text: string, undo?: () => void) => void;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export default function MacroSection({ printer, toast, onError }: { printer: SkewPrinter; toast: Toast; onError: (e: string | null) => void }) {
  const [patch, setPatch] = useState<MacroPatch | null>(null);
  const [loading, setLoading] = useState(false);
  const [restart, setRestart] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    setPatch(null);
    setRestart(false);
  }, [printer.id]);

  const review = async () => {
    setLoading(true);
    try {
      const p = await calibrationApi.macrosPreview(printer.id);
      setPatch(p);
      setRestart(p.adds_section);
      onError(null);
    } catch (e) {
      onError(errText(e));
    } finally {
      setLoading(false);
    }
  };
  const write = async () => {
    if (!patch) return;
    setBusy(true);
    try {
      const r = await calibrationApi.macrosApply(printer.id, patch, restart);
      toast(`${r.written.length} file${r.written.length === 1 ? "" : "s"} written (.bak kept)${r.restarted ? " · FIRMWARE_RESTART sent" : ""}`);
      setPatch(null);
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const restartBlocked = printer.state !== "idle";

  return (
    <section className="tl-sec">
      <h2 className="tl-h2">Optional · load the profile in every print</h2>
      <p className="tl-small tl-muted">
        Add <code className="tl-code-inline">SKEW_PROFILE LOAD=foreman</code> to PRINT_START (last line, after homing and purge)
        and <code className="tl-code-inline">SET_SKEW CLEAR=1</code> to PRINT_END, and <code className="tl-code-inline">[skew_correction]</code>{" "}
        to printer.cfg if it's missing. You review the diff first; nothing is written until you press Write.
      </p>
      <div className="tl-row">
        <button type="button" className="tl-btn" disabled={loading} onClick={() => void review()}>
          {loading ? "Reading config…" : patch ? "Re-read config" : "Review changes"}
        </button>
      </div>
      {patch && (
        <>
          <ul className="tl-notes">
            {patch.notes.map((n) => (
              <li key={n}>{n}</li>
            ))}
          </ul>
          {patch.files.length === 0 ? (
            <p className="tl-small tl-fg--ok">✓ Nothing to change.</p>
          ) : (
            <>
              {patch.files.map((f) => (
                <div key={f.path} className="tl-diff">
                  <div className="tl-mono tl-small">{f.path}</div>
                  <pre className="tl-code">
                    {f.diff.map((l, i) => (
                      <span key={i} className={l.startsWith("+ ") ? "tl-diff__add" : l.startsWith("- ") ? "tl-diff__del" : undefined}>
                        {l}
                        {"\n"}
                      </span>
                    ))}
                  </pre>
                </div>
              ))}
              <label className="tl-check">
                <input type="checkbox" checked={restart} disabled={restartBlocked} onChange={() => setRestart(!restart)} /> FIRMWARE_RESTART
                after writing{patch.adds_section ? " (needed: [skew_correction] is new — SET_SKEW won't work until Klipper restarts)" : ""}
              </label>
              {restartBlocked && (
                <span className="tl-small tl-fg--warn">{printer.name} is {printer.state ?? "offline"} — restart not offered.</span>
              )}
              <div className="tl-row">
                <button type="button" className="tl-btn tl-btn--primary" disabled={busy} onClick={() => void write()}>
                  Write {patch.files.length} file{patch.files.length === 1 ? "" : "s"} (.bak first)
                </button>
              </div>
            </>
          )}
        </>
      )}
    </section>
  );
}
