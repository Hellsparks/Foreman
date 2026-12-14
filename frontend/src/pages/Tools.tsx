/** Tools (W10, W11). Reference: docs/ui-ref/Tools.dc.html. Calibration (5.4), Swatches + Export (5.5); Import comes later. */
import { useCallback, useEffect, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { exportsApi, type ExportRow } from "../api/exports";
import Calibration from "../calibration/Calibration";
import Resonance from "../calibration/Resonance";
import Exports, { FileOrcaExport } from "../exports/Exports";
import { useFilament } from "../filament/policy";
import Swatches from "../exports/Swatches";
import { EdgePanel, EmptyState, PageHeader } from "../ui";
import { TOOLS_RECORD_TABS, TOOLS_TABS } from "../shell/sections";
import "./Tools.css";

type Tab = (typeof TOOLS_TABS)[number][0];

export default function Tools() {
  // `?tab=swatch&filament=12,15`: the Filament page's "Make swatches".
  const [params] = useSearchParams();
  const [tab, setTab] = useState<Tab>(() => {
    // Old links: the history was once a view inside the calibration tab.
    if (params.get("view") === "resonance") return "resonance";
    return TOOLS_TABS.find(([id]) => id === params.get("tab"))?.[0] ?? "cal";
  });
  const [rows, setRows] = useState<ExportRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { filamentRecords } = useFilament();
  const tabs = TOOLS_TABS.filter(([id]) => filamentRecords || !TOOLS_RECORD_TABS.includes(id));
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
    <div className={`tl${tab === "swatch" && filamentRecords && rows !== null ? " tl--fill" : ""}`}>
      <PageHeader className="tl-head" title="Tools" section={TOOLS_TABS.find(([id]) => id === tab)?.[1]}>
        <EdgePanel side="left" label="Tools sections">
        <div role="tablist" aria-label="Tools" className="tl-tabs">
          {tabs.map(([id, label]) => (
            <button key={id} type="button" role="tab" aria-selected={tab === id} className="tl-tab" onClick={() => setTab(id)}>
              {label}
            </button>
          ))}
        </div>
        </EdgePanel>
      </PageHeader>
      {needRows && error && (
        <p className="tl-error" role="alert">
          {error}
        </p>
      )}
      {tab === "cal" ? (
        <Calibration />
      ) : tab === "resonance" ? (
        <Resonance />
      ) : tab === "import" ? (
        <EmptyState>Import is coming in a later session.</EmptyState>
      ) : !filamentRecords ? (
        tab === "export" ? <FileOrcaExport onError={onError} /> : null
      ) : rows === null ? (
        <p className="tl-muted">Loading filaments…</p>
      ) : tab === "swatch" ? (
        <Swatches rows={rows} preset={(params.get("filament") ?? "").split(",").map(Number).filter((n) => n > 0)} onError={onError} />
      ) : (
        <Exports rows={rows} onError={onError} />
      )}
    </div>
  );
}
