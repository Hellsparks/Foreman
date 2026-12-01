/** Tools (W10, W11). Reference: docs/ui-ref/Tools.dc.html. Calibration (5.4), Swatches + Export (5.5); Import comes later. */
import { useCallback, useEffect, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { exportsApi, type ExportRow } from "../api/exports";
import Calibration from "../calibration/Calibration";
import Exports, { FileOrcaExport } from "../exports/Exports";
import { useFilament } from "../filament/policy";
import Swatches from "../exports/Swatches";
import { EdgePanel, PhoneTitle } from "../ui";
import "./Tools.css";

type Tab = "cal" | "swatch" | "import" | "export";
const TABS: [Tab, string][] = [
  ["cal", "Calibration"],
  ["swatch", "Swatches"],
  ["import", "Import"],
  ["export", "Export"],
];
/** Tabs that need filament records (TD values, swatches); gone while tracking is Off. */
const RECORD_TABS: Tab[] = ["swatch"];

export default function Tools() {
  // `?tab=swatch&filament=12`: the Filament page's "Make swatch".
  const [params] = useSearchParams();
  const [tab, setTab] = useState<Tab>(() => TABS.find(([id]) => id === params.get("tab"))?.[0] ?? "cal");
  const [rows, setRows] = useState<ExportRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { filamentRecords } = useFilament();
  const tabs = TABS.filter(([id]) => filamentRecords || !RECORD_TABS.includes(id));
  const needRows = filamentRecords && (tab === "swatch" || tab === "export");
  useEffect(() => {
    if (!needRows) return;
    exportsApi.rows().then(
      (r) => {
        setRows(r);
        setError(null);
      },
      (e) => setError(e instanceof Error ? e.message : String(e)),
    );
  }, [needRows]);
  const onError = useCallback((e: string | null) => setError(e), []);

  return (
    <div className="tl">
      <header className="tl-head">
        <h1 className="tl-title phone-dup-title">Tools</h1>
        <PhoneTitle>
          Tools <span>· {TABS.find(([id]) => id === tab)?.[1]}</span>
        </PhoneTitle>
        <EdgePanel side="left" label="Tools sections" storageKey="tools.sections">
        <div role="tablist" aria-label="Tools" className="tl-tabs">
          {tabs.map(([id, label]) => (
            <button key={id} type="button" role="tab" aria-selected={tab === id} className="tl-tab" onClick={() => setTab(id)}>
              {label}
            </button>
          ))}
        </div>
        </EdgePanel>
      </header>
      {needRows && error && (
        <p className="tl-error" role="alert">
          {error}
        </p>
      )}
      {tab === "cal" ? (
        <Calibration />
      ) : tab === "import" ? (
        <p className="tl-muted">Coming in a later session.</p>
      ) : !filamentRecords ? (
        tab === "export" ? <FileOrcaExport onError={onError} /> : null
      ) : rows === null ? (
        <p className="tl-muted">Loading filaments…</p>
      ) : tab === "swatch" ? (
        <Swatches rows={rows} preset={Number(params.get("filament")) || null} onError={onError} />
      ) : (
        <Exports rows={rows} onError={onError} />
      )}
    </div>
  );
}
