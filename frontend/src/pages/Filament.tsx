/**
 * Filament page — Spools, Filaments, Inventory, Vendors, Locations (tasks 4.1–4.3).
 * Reference: docs/ui-ref/Filament.dc.html lines 65–147 (lists), 148–195 (inventory),
 * 196–208 (vendors), 222–260 (spool inspector), 261–420 (filament + vendor forms),
 * 443–554 (new spool).
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { useNavigate, useOutletContext, useSearchParams } from "react-router-dom";
import type { ShellContext } from "../shell/Shell";
import { useEventStream } from "../hooks/useEventStream";
import {
  colourKind,
  grams,
  leftFraction,
  leftLabel,
  LOW_GRAMS,
  materialLabel,
  SPOOL_TOPICS,
  spools,
  whereLabel,
  type SpoolRow,
} from "../api/spools";
import SpoolSwatch, { ColourSwatch } from "../filament/SpoolSwatch";
import LoadSpoolPanel from "../filament/LoadSpoolPanel";
import FilamentPanel from "../filament/FilamentForm";
import NewSpoolPanel from "../filament/NewSpoolPanel";
import { amsParam } from "../api/ams";
import VendorPanel from "../filament/VendorPanel";
import {
  COLOUR_KINDS,
  filamentApi,
  materialFull,
  swatchLabel,
  withoutSwatch,
  type FilamentRow,
  type MaterialCatalogue,
  type VendorRow,
} from "../api/filaments";
import "../filament/filament.css";
import { EdgePanel, EmptyState, ExternalLink, FilterBar, PageHeader } from "../ui";
import Checkbox from "../ui/Checkbox";
import InventoryTab from "../filament/InventoryTab";
import LocationsTab, { NO_LOCATION } from "../filament/LocationsTab";
import { inventoryApi, type Inventory, type Locations } from "../api/inventory";
import { FILAMENT_TABS } from "../shell/sections";
import { exportsApi } from "../api/exports";

const TABS = FILAMENT_TABS;
type Tab = (typeof TABS)[number][0];

/** What the inspector shows. */
type Panel =
  | { kind: "spool"; id: number }
  | { kind: "load"; id: number }
  | { kind: "edit"; id: number }
  | { kind: "new-spool"; filamentId: number | null; qty?: number; ams?: { printer: number; slot: number } | null }
  | { kind: "filament"; id: number | null; vendor?: string }
  | { kind: "vendor"; id: number | null };

/** The five most common materials, for the filter buttons. */
function topMaterials(list: (string | null)[]): string[] {
  const count = new Map<string, number>();
  for (const raw of list) {
    const m = (raw ?? "").toUpperCase();
    if (m) count.set(m, (count.get(m) ?? 0) + 1);
  }
  return [...count.entries()].sort((a, b) => b[1] - a[1]).slice(0, 5).map(([m]) => m);
}

export default function Filament() {
  const { openInspector, closeInspector, inspectorOpen, inspectorBodyId } =
    useOutletContext<ShellContext>();
  const [tab, setTab] = useState<Tab>("spools");
  const [rows, setRows] = useState<SpoolRow[] | null>(null);
  const [fils, setFils] = useState<FilamentRow[] | null>(null);
  const [vendors, setVendors] = useState<VendorRow[]>([]);
  const [locations, setLocations] = useState<string[]>([]);
  const [inv, setInv] = useState<Inventory | null>(null);
  const [locs, setLocs] = useState<Locations | null>(null);
  const [loc, setLoc] = useState("");
  const [catalogue, setCatalogue] = useState<MaterialCatalogue | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [q, setQ] = useState("");
  const [fq, setFq] = useState("");
  const [mat, setMat] = useState("all");
  const [low, setLow] = useState(false);
  const [noSwatch, setNoSwatch] = useState(false);
  const [fmat, setFmat] = useState("all");
  const [fvendor, setFvendor] = useState("");
  const [showArchived, setShowArchived] = useState(false);
  const [panel, setPanel] = useState<Panel | null>(null);
  const [toast, setToast] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [sp, fl, vd, lc, iv, ls] = await Promise.all([
        spools.list(showArchived),
        filamentApi.filaments(),
        filamentApi.vendors(),
        filamentApi.locations(),
        inventoryApi.get(),
        inventoryApi.locations(),
      ]);
      setRows(sp);
      setFils(fl);
      setVendors(vd);
      setLocations(lc);
      setInv(iv);
      setLocs(ls);
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [showArchived]);
  useEffect(() => void load(), [load]);
  useEffect(() => {
    filamentApi.catalogue().then(setCatalogue, (e) => setError(e instanceof Error ? e.message : String(e)));
  }, []);
  const onSpoolEvent = useCallback(() => void load(), [load]);
  useEventStream(onSpoolEvent, SPOOL_TOPICS);
  useEffect(() => () => closeInspector(), [closeInspector]);
  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 5000);
    return () => clearTimeout(t);
  }, [toast]);

  const [portal, setPortal] = useState<Element | null>(null);
  useEffect(() => setPortal(document.getElementById(inspectorBodyId)), [inspectorBodyId, inspectorOpen]);

  const all = rows ?? [];
  const filaments = fils ?? [];
  const materials = useMemo(() => topMaterials(all.map((r) => r.spool.material)), [all]);
  const filMaterials = useMemo(() => topMaterials(filaments.map((f) => f.material)), [filaments]);

  const shown = all.filter((r) => {
    const s = r.spool;
    if (mat !== "all" && (s.material ?? "").toUpperCase() !== mat) return false;
    if (low && !(s.remaining_weight != null && s.remaining_weight < LOW_GRAMS)) return false;
    if (loc === NO_LOCATION ? !!s.location?.trim() : loc && s.location !== loc) return false;
    if (!q.trim()) return true;
    const hay = [`#${s.id}`, s.name, s.vendor, s.material, s.modifier, s.location, s.color_hex, s.lot_nr, ...r.loaded.map((l) => l.printer_name)]
      .filter(Boolean)
      .join(" ")
      .toLowerCase();
    return q.toLowerCase().replace(/#(?=[0-9a-f]{6})/g, "").split(/\s+/).filter(Boolean).every((w) => hay.includes(w));
  });
  const filsShown = (noSwatch ? withoutSwatch(filaments) : filaments).filter((f) => {
    if (fmat !== "all" && (f.material ?? "").toUpperCase() !== fmat) return false;
    if (fvendor && f.vendor !== fvendor) return false;
    if (!fq.trim()) return true;
    const hay = [f.vendor, f.name, f.material, ...f.modifiers, ...f.colours].filter(Boolean).join(" ").toLowerCase();
    return fq.toLowerCase().replace(/#/g, "").split(/\s+/).filter(Boolean).every((w) => hay.includes(w));
  });

  const kg = all.reduce((a, r) => a + (r.spool.remaining_weight ?? 0), 0) / 1000;
  const lowCount = all.filter((r) => r.spool.remaining_weight != null && r.spool.remaining_weight < LOW_GRAMS).length;
  const spoolId = panel && (panel.kind === "spool" || panel.kind === "load" || panel.kind === "edit") ? panel.id : null;
  const cur = all.find((r) => r.spool.id === spoolId) ?? null;
  const curFil = panel?.kind === "filament" && panel.id != null ? filaments.find((f) => f.id === panel.id) ?? null : null;
  const curVendor = panel?.kind === "vendor" && panel.id != null ? vendors.find((v) => v.id === panel.id) ?? null : null;

  const show = (p: Panel) => {
    setPanel(p);
    openInspector();
  };
  const close = () => {
    setPanel(null);
    closeInspector();
  };

  // Deep links (command palette): ?tab=filaments, ?spool=42, ?filament=7,
  // ?new=spool. Handled once, then cleared so the same link works again.
  const [params, setParams] = useSearchParams();
  useEffect(() => {
    if (!params.size) return;
    const t = params.get("tab");
    const spool = Number(params.get("spool"));
    const fil = Number(params.get("filament"));
    if (t && TABS.some(([id]) => id === t)) setTab(t as Tab);
    if (spool > 0) {
      setTab("spools");
      show({ kind: "spool", id: spool });
    } else if (fil > 0) {
      setTab("filaments");
      show({ kind: "filament", id: fil });
    } else if (params.get("new") === "spool") {
      // From an AMS question: the panel fills itself from what the printer read.
      show({ kind: "new-spool", filamentId: null, ams: amsParam(params.get("ams")) });
    }
    setParams({}, { replace: true });
    // show() only sets state; running once per link is the point.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [params]);

  const exportFile = (run: () => Promise<void>) =>
    void run().catch((e) => setError(e instanceof Error ? e.message : String(e)));

  return (
    <div className="fil-page">
      <PageHeader
        className="fil-head"
        title="Filament"
        section={TABS.find(([id]) => id === tab)?.[1]}
        stats={
          rows == null
            ? "Loading spools…"
            : `${all.length} spool${all.length === 1 ? "" : "s"} · ${kg.toFixed(1)} kg on hand · ${lowCount} low · ${filaments.length} filament${filaments.length === 1 ? "" : "s"} · ${vendors.length} vendor${vendors.length === 1 ? "" : "s"}`
        }
        primary={
          tab === "spools"
            ? { label: "Add spool", onClick: () => show({ kind: "new-spool", filamentId: null }) }
            : tab === "filaments"
              ? { label: "Add filament", onClick: () => show({ kind: "filament", id: null }) }
              : tab === "vendors"
                ? { label: "Add vendor", onClick: () => show({ kind: "vendor", id: null }) }
                : null
        }
        more={
          tab === "spools"
            ? [
                { label: showArchived ? "Hide archived spools" : "Show archived spools", onClick: () => setShowArchived((v) => !v) },
                { label: "Export spools (CSV)", onClick: () => exportFile(exportsApi.spoolsCsv) },
                { label: "Export Spoolman JSON", onClick: () => exportFile(exportsApi.spoolmanJson) },
              ]
            : tab === "filaments"
              ? [
                  { label: "Export Orca profiles", onClick: () => exportFile(() => exportsApi.orca(null)) },
                  { label: "Export HueForge library", onClick: () => exportFile(() => exportsApi.hueforge(null)) },
                ]
              : []
        }
      >
        <EdgePanel side="left" label="Filament sections">
        <div role="tablist" aria-label="Filament sections" className="fil-tabs">
          {TABS.map(([id, label]) => (
            <button key={id} type="button" role="tab" aria-selected={tab === id} className="fil-tab" onClick={() => setTab(id)}>
              {label}
            </button>
          ))}
        </div>
        </EdgePanel>
      </PageHeader>

      <main className="fil-main page-fill">
        {error && <p className="fil-note fil-note--bad" role="alert">{error}</p>}
        {toast && <p className="fil-note fil-note--ok" role="status">{toast}</p>}
        {tab === "filaments" ? (
          <FilamentsTab
            rows={filsShown}
            total={filaments.length}
            q={fq}
            setQ={setFq}
            noSwatch={noSwatch}
            setNoSwatch={setNoSwatch}
            noSwatchCount={withoutSwatch(filaments).length}
            materials={filMaterials}
            mat={fmat}
            setMat={setFmat}
            vendors={[...new Set(filaments.flatMap((f) => (f.vendor ? [f.vendor] : [])))].sort((a, b) => a.localeCompare(b))}
            vendor={fvendor}
            setVendor={setFvendor}
            selected={panel?.kind === "filament" ? panel.id : null}
            onOpen={(f) => show({ kind: "filament", id: f.id })}
          />
        ) : tab === "vendors" ? (
          <VendorsTab
            rows={vendors}
            selected={panel?.kind === "vendor" ? panel.id : null}
            onOpen={(v) => show({ kind: "vendor", id: v.id })}
          />
        ) : tab === "inventory" ? (
          <InventoryTab
            inv={inv}
            filaments={filaments}
            vendors={vendors}
            onChange={setInv}
            onToast={setToast}
            onBought={(r) => show({ kind: "new-spool", filamentId: r.filament.id, qty: r.buy })}
          />
        ) : tab === "locations" ? (
          <LocationsTab
            data={locs}
            onShow={(l) => {
              setLoc(l);
              setTab("spools");
            }}
            onRenamed={(m) => {
              setToast(m);
              setLoc("");
              void load();
            }}
          />
        ) : (
          <>
            <FilterBar
              label="Spool filters"
              search={{ value: q, onChange: setQ, label: "Search spools", placeholder: "#id, name, colour, location…" }}
              filters={[
                { kind: "chips", key: "mat", label: "Material", options: [["all", "All"], ...materials.map((m): [string, string] => [m, m])], value: mat, onChange: setMat },
                { kind: "toggle", key: "low", label: `Low · under ${LOW_GRAMS} g`, pressed: low, onChange: setLow },
                { kind: "toggle", key: "archived", label: "Show archived", pressed: showArchived, onChange: setShowArchived },
                {
                  kind: "select",
                  key: "loc",
                  label: "Location",
                  value: loc,
                  onChange: setLoc,
                  options: [
                    ["", "All locations"],
                    ...(locs?.locations ?? []).map((l): [string, string] => [l.name, `${l.name} · ${l.spool_count}`]),
                    ...(loc && loc !== NO_LOCATION && !locs?.locations.some((l) => l.name === loc) ? [[loc, loc] as [string, string]] : []),
                    [NO_LOCATION, "No location"],
                  ],
                },
              ]}
              onClear={() => {
                setQ("");
                setMat("all");
                setLow(false);
                setShowArchived(false);
                setLoc("");
              }}
              count={`${shown.length} shown`}
            />
            <div className="fil-table-wrap page-fill">
              <table className="fil-table ph-table ph-grid">
                <thead>
                  <tr>
                    <th>Spool</th>
                    <th>Material</th>
                    <th style={{ width: "28%" }}>Left</th>
                    <th className="ph-hide">Where</th>
                  </tr>
                </thead>
                <tbody>
                  {shown.map((r) => {
                    const s = r.spool;
                    const isLow = s.remaining_weight != null && s.remaining_weight < LOW_GRAMS;
                    return (
                      <tr key={s.id} aria-selected={spoolId === s.id} className="fil-tr" onClick={() => show({ kind: "spool", id: s.id })}>
                        <td>
                          <button
                            type="button"
                            className="fil-row-btn"
                            onClick={(e) => {
                              e.stopPropagation();
                              show({ kind: "spool", id: s.id });
                            }}
                          >
                            <SpoolSwatch spool={s} size={28} />
                            <span>
                              <b>
                                #{s.id} {s.name}
                              </b>
                              <br />
                              <span className="fil-sub">
                                {s.vendor ?? "No vendor"}
                                {s.archived ? " · archived" : ""}
                              </span>
                            </span>
                          </button>
                        </td>
                        <td>
                          <span className="fil-mono">{materialLabel(s)}</span>
                          {s.multi_color_hexes.length > 1 && (
                            <>
                              <br />
                              <span className="fil-sub">{colourKind(s)}</span>
                            </>
                          )}
                          {s.abrasive && (
                            <>
                              <br />
                              <span className="fil-abrasive">abrasive</span>
                            </>
                          )}
                        </td>
                        <td>
                          <div className="fil-bar" aria-hidden="true">
                            <div
                              className={`fil-bar__fill${isLow ? " fil-bar__fill--low" : ""}`}
                              style={{ width: `${Math.round(leftFraction(s) * 100)}%` }}
                            />
                          </div>
                          <div className={`fil-left${isLow ? " fil-left--low" : ""}`}>
                            {leftLabel(s)}
                            {isLow ? " · low" : ""}
                          </div>
                        </td>
                        <td className="ph-hide">{whereLabel(s, r.loaded)}</td>
                      </tr>
                    );
                  })}
                  {rows != null && shown.length === 0 && (
                    <tr>
                      <td colSpan={4}>
                        <EmptyState>{all.length ? "No spool matches." : "No spools in Spoolman yet."}</EmptyState>
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </>
        )}
      </main>

      {portal &&
        inspectorOpen &&
        panel &&
        createPortal(
          panel.kind === "load" && cur ? (
            <LoadSpoolPanel spoolId={cur.spool.id} onClose={() => show({ kind: "spool", id: cur.spool.id })} onLoaded={() => void load()} />
          ) : panel.kind === "edit" && cur ? (
            <EditSpoolPanel
              row={cur}
              onClose={() => show({ kind: "spool", id: cur.spool.id })}
              onSaved={() => void load().then(() => show({ kind: "spool", id: cur.spool.id }))}
            />
          ) : panel.kind === "spool" && cur ? (
            <SpoolInspector
              row={cur}
              onClose={close}
              onLoad={() => show({ kind: "load", id: cur.spool.id })}
              onEdit={() => show({ kind: "edit", id: cur.spool.id })}
              onEditFilament={() => show({ kind: "filament", id: cur.spool.filament_id })}
              onReweigh={async (g) => {
                await spools.reweigh(cur.spool.id, g);
                setToast(`Reweighed #${cur.spool.id}: ${Math.round(g)} g left, range cleared`);
                await load();
              }}
              onClone={async (n) => {
                const made = await filamentApi.cloneSpool(cur.spool.id, n);
                setToast(`Cloned #${cur.spool.id}: ${made.map((m) => `#${m.id}`).join(", ")}`);
                await load();
              }}
              onArchive={async (archived) => {
                await spools.edit(cur.spool.id, { archived, location: null, lot_nr: null, comment: null, price: null });
                if (archived && !showArchived) close();
                await load();
              }}
            />
          ) : panel.kind === "new-spool" ? (
            <NewSpoolPanel
              key={`new-${panel.filamentId ?? "x"}-${panel.qty ?? 1}-${panel.ams ? `${panel.ams.printer}:${panel.ams.slot}` : ""}`}
              ams={panel.ams ?? null}
              catalogue={catalogue}
              vendors={vendors}
              filaments={filaments}
              locations={locations}
              preset={filaments.find((f) => f.id === panel.filamentId) ?? null}
              presetQty={panel.qty}
              onClose={close}
              onCreated={(c) => {
                setToast(`Added ${c.spools.length} spool${c.spools.length === 1 ? "" : "s"} of ${[c.filament.vendor, c.filament.name].filter(Boolean).join(" ")}`);
                void load();
              }}
              onLoad={(id) => {
                setTab("spools");
                void load().then(() => show({ kind: "load", id }));
              }}
            />
          ) : panel.kind === "filament" && (panel.id == null || curFil) ? (
            <FilamentPanel
              key={`fil-${panel.id ?? "new"}`}
              filament={curFil}
              catalogue={catalogue}
              vendors={vendors}
              filaments={filaments}
              presetVendor={panel.vendor}
              onClose={close}
              onOpenDuplicate={(f) => show({ kind: "filament", id: f.id })}
              onSwatchMarked={() => void load()}
              onSaved={(f, addSpool) => {
                setToast(`Saved filament ${[f.vendor, f.name].filter(Boolean).join(" ")}`);
                void load().then(() => (addSpool ? show({ kind: "new-spool", filamentId: f.id }) : show({ kind: "filament", id: f.id })));
              }}
            />
          ) : panel.kind === "vendor" && (panel.id == null || curVendor) ? (
            <VendorPanel
              key={`vend-${panel.id ?? "new"}`}
              vendor={curVendor}
              vendors={vendors}
              onClose={close}
              onSaved={(v, addFilament) => {
                setToast(`Saved vendor ${v.name}`);
                void load().then(() =>
                  addFilament ? show({ kind: "filament", id: null, vendor: v.name }) : show({ kind: "vendor", id: v.id }),
                );
              }}
            />
          ) : null,
          portal,
        )}
    </div>
  );
}

// ── Filaments tab (reference lines 122–147) ──────────────────────────────────

function FilamentsTab({
  rows,
  total,
  q,
  setQ,
  noSwatch,
  setNoSwatch,
  noSwatchCount,
  materials,
  mat,
  setMat,
  vendors,
  vendor,
  setVendor,
  selected,
  onOpen,
}: {
  rows: FilamentRow[];
  total: number;
  q: string;
  setQ: (q: string) => void;
  noSwatch: boolean;
  setNoSwatch: (v: boolean) => void;
  noSwatchCount: number;
  materials: string[];
  mat: string;
  setMat: (m: string) => void;
  vendors: string[];
  vendor: string;
  setVendor: (v: string) => void;
  selected: number | null;
  onOpen: (f: FilamentRow) => void;
}) {
  const navigate = useNavigate();
  // Ticked filaments survive filtering, so a selection can be built up.
  const [ticked, setTicked] = useState<Set<number>>(new Set());
  const allShown = rows.length > 0 && rows.every((f) => ticked.has(f.id));
  const tick = (ids: number[], on: boolean) =>
    setTicked((s) => {
      const n = new Set(s);
      for (const id of ids) {
        if (on) n.add(id);
        else n.delete(id);
      }
      return n;
    });
  const hidden = ticked.size - rows.filter((f) => ticked.has(f.id)).length;
  return (
    <>
      <FilterBar
        label="Filament filters"
        search={{ value: q, onChange: setQ, label: "Search filaments", placeholder: "Name, vendor, material, colour…" }}
        filters={[
          { kind: "chips", key: "mat", label: "Material", options: [["all", "All"], ...materials.map((m): [string, string] => [m, m])], value: mat, onChange: setMat },
          { kind: "toggle", key: "noswatch", label: `No swatch yet · ${noSwatchCount}`, pressed: noSwatch, onChange: setNoSwatch },
          { kind: "select", key: "vendor", label: "Vendor", value: vendor, onChange: setVendor, options: [["", "All vendors"], ...vendors.map((v): [string, string] => [v, v])] },
        ]}
        onClear={() => {
          setQ("");
          setMat("all");
          setNoSwatch(false);
          setVendor("");
        }}
        count={rows.length === total ? `${total} filaments` : `${rows.length} of ${total} filaments`}
      />
      <div className="fil-table-wrap page-fill">
        <table className="fil-table ph-table ph-grid">
          <thead>
            <tr>
              <th>
                <span className="fil-pick">
                  <Checkbox compact className="fil-pick__box" aria-label="Select all shown filaments" checked={allShown} onChange={(on) => tick(rows.map((f) => f.id), on)} />
                  Filament
                </span>
              </th>
              <th>Material</th>
              <th className="ph-hide">Nozzle / bed</th>
              <th className="ph-hide">TD</th>
              <th>Stock</th>
              <th className="ph-hide">Extras</th>
              <th>Swatch</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((f) => (
              <tr key={f.id} className="fil-tr" aria-selected={selected === f.id} onClick={() => onOpen(f)}>
                <td>
                  <span className="fil-pick">
                    {/* Ticking a row must not open it. */}
                    <span className="fil-pick__cell" onClick={(e) => e.stopPropagation()}>
                      <Checkbox compact className="fil-pick__box" aria-label={`Select ${f.name}`} checked={ticked.has(f.id)} onChange={(on) => tick([f.id], on)} />
                    </span>
                    <button
                      type="button"
                      className="fil-row-btn"
                      onClick={(e) => {
                        e.stopPropagation();
                        onOpen(f);
                      }}
                    >
                      <ColourSwatch colours={f.colours} kind={f.colour_kind} size={28} />
                      <span>
                        <b>{f.name}</b>
                        <br />
                        <span className="fil-sub">{f.vendor ?? "No vendor"}</span>
                      </span>
                    </button>
                  </span>
                </td>
                <td>
                  <span className="fil-mono">{materialFull(f.material ?? "—", f.modifiers)}</span>
                  <br />
                  <span className="fil-sub">
                    {COLOUR_KINDS.find((k) => k[0] === f.colour_kind)?.[1]}
                    {f.colours.length > 1 ? ` · ${f.colours.length} colours` : ""}
                  </span>
                </td>
                <td className="fil-mono ph-hide">
                  {f.extruder_temp ?? "—"} / {f.bed_temp ?? "—"} °C
                </td>
                <td className="fil-mono ph-hide">{f.hue_td ?? "—"}</td>
                <td>
                  {f.spool_count} spool{f.spool_count === 1 ? "" : "s"}
                  {f.spool_count > 0 ? ` · ${Math.round(f.grams_left)} g` : ""}
                </td>
                <td className="fil-sub ph-hide">
                  <span className="fil-extras">
                    {f.abrasive && <span className="fil-abrasive">⚠ abrasive</span>}
                    {f.url && (
                      <ExternalLink href={f.url} label={`Product page for ${f.name}`}>
                        Link
                      </ExternalLink>
                    )}
                    {f.price != null && <span>{f.price.toFixed(2)}</span>}
                    {!f.abrasive && !f.url && f.price == null && "—"}
                  </span>
                </td>
                <td>
                  <span className={`fil-sw__badge${f.swatch_printed ? " fil-sw__badge--done" : ""}`}>{swatchLabel(f)}</span>
                </td>
              </tr>
            ))}
            {rows.length === 0 && (
              <tr>
                <td colSpan={7}>
                  <EmptyState>{noSwatch && total && !noSwatchCount ? "Every filament has a swatch." : total ? "No filament matches." : "No filaments yet. Add one, or add a spool and create its filament there."}</EmptyState>
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      {ticked.size > 0 && (
        <div className="fil-selbar" role="region" aria-label="Selected filaments">
          <span role="status">
            {ticked.size} selected{hidden > 0 ? ` · ${hidden} not shown` : ""}
          </span>
          <button type="button" className="fil-btn fil-btn--small fil-selbar__go" onClick={() => navigate(`/tools?tab=swatch&filament=${[...ticked].join(",")}`)}>
            Make {ticked.size === 1 ? "swatch" : `${ticked.size} swatches`}
          </button>
          {!allShown && rows.length > 0 && (
            <button type="button" className="fil-btn fil-btn--small" onClick={() => tick(rows.map((f) => f.id), true)}>
              Select all {rows.length} shown
            </button>
          )}
          <button type="button" className="fil-btn fil-btn--small" onClick={() => setTicked(new Set())}>
            Clear
          </button>
        </div>
      )}
    </>
  );
}

// ── Vendors tab (reference lines 196–208) ────────────────────────────────────

function VendorsTab({
  rows: all,
  selected,
  onOpen,
}: {
  rows: VendorRow[];
  selected: number | null;
  onOpen: (v: VendorRow) => void;
}) {
  const [q, setQ] = useState("");
  const needle = q.trim().toLowerCase();
  const rows = needle ? all.filter((v) => `${v.name} ${v.comment ?? ""}`.toLowerCase().includes(needle)) : all;
  return (
    <>
      <FilterBar
        label="Vendor filters"
        search={{ value: q, onChange: setQ, label: "Search vendors", placeholder: "Vendor name…" }}
        filters={[]}
        count={rows.length === all.length ? `${all.length} vendor${all.length === 1 ? "" : "s"}` : `${rows.length} of ${all.length} vendors`}
      />
      <div className="fil-table-wrap page-fill">
        <table className="fil-table ph-table ph-grid">
          <thead>
            <tr>
              <th>Vendor</th>
              <th className="ph-hide">Empty spool</th>
              <th>Filaments</th>
              <th className="ph-hide">Website</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((v) => (
              <tr key={v.id} className="fil-tr" aria-selected={selected === v.id} onClick={() => onOpen(v)}>
                <td>
                  <button
                    type="button"
                    className="fil-row-btn"
                    onClick={(e) => {
                      e.stopPropagation();
                      onOpen(v);
                    }}
                  >
                    <span>
                      <b>{v.name}</b>
                      {v.comment && (
                        <>
                          <br />
                          <span className="fil-sub">{v.comment}</span>
                        </>
                      )}
                    </span>
                  </button>
                </td>
                <td className="fil-mono ph-hide">{v.empty_spool_weight != null ? `${v.empty_spool_weight} g` : "—"}</td>
                <td>{v.filament_count}</td>
                <td className="fil-sub ph-hide">{v.website ? <ExternalLink href={v.website} label={`${v.name} website`} /> : "—"}</td>
              </tr>
            ))}
            {rows.length === 0 && (
              <tr>
                <td colSpan={4}>
                  <EmptyState>{all.length ? "No vendor matches." : "No vendors yet."}</EmptyState>
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </>
  );
}

// ── Spool inspector ───────────────────────────────────────────────────────────

function SpoolInspector({
  row,
  onClose,
  onLoad,
  onEdit,
  onEditFilament,
  onReweigh,
  onClone,
  onArchive,
}: {
  row: SpoolRow;
  onClose: () => void;
  onLoad: () => void;
  onEdit: () => void;
  onEditFilament: () => void;
  /** The owner weighed it: grams of filament now on the spool. */
  onReweigh: (grams: number) => Promise<void>;
  onClone: (n: number) => Promise<void>;
  onArchive: (archived: boolean) => Promise<void>;
}) {
  const s = row.spool;
  const [confirmArchive, setConfirmArchive] = useState(false);
  const [archErr, setArchErr] = useState<string | null>(null);
  const [cloneN, setCloneN] = useState<number | null>(null);
  const [cloneBusy, setCloneBusy] = useState(false);
  const [weighed, setWeighed] = useState("");
  const [weighBusy, setWeighBusy] = useState(false);
  useEffect(() => {
    setConfirmArchive(false);
    setCloneN(null);
    setWeighed("");
  }, [s.id]);
  const weighedGrams = weighed.trim() === "" ? NaN : Number(weighed);
  const reweigh = async () => {
    if (!Number.isFinite(weighedGrams) || weighedGrams < 0) return;
    setWeighBusy(true);
    setArchErr(null);
    try {
      await onReweigh(weighedGrams);
      setWeighed("");
    } catch (e) {
      setArchErr(e instanceof Error ? e.message : String(e));
    } finally {
      setWeighBusy(false);
    }
  };
  const clone = async () => {
    if (cloneN == null) return;
    setCloneBusy(true);
    setArchErr(null);
    try {
      await onClone(cloneN);
      setCloneN(null);
    } catch (e) {
      setArchErr(e instanceof Error ? e.message : String(e));
    } finally {
      setCloneBusy(false);
    }
  };
  const archive = async () => {
    if (!s.archived && !confirmArchive) {
      setConfirmArchive(true);
      return;
    }
    setArchErr(null);
    try {
      await onArchive(!s.archived);
      setConfirmArchive(false);
    } catch (e) {
      setArchErr(e instanceof Error ? e.message : String(e));
    }
  };
  const isLow = s.remaining_weight != null && s.remaining_weight < LOW_GRAMS;
  const colours = s.multi_color_hexes.length > 1 ? s.multi_color_hexes.map((h) => `#${h}`).join(" ") : s.color_hex ? `#${s.color_hex}` : "no colour";
  const facts: [string, string][] = [
    ["Colour", `${colourKind(s)} · ${colours}`],
    ["Where", whereLabel(s, row.loaded)],
    ["Location", s.location || "—"],
    ["Diameter", `${s.diameter} mm`],
    ["Nozzle / bed", `${s.extruder_temp ?? "—"} / ${s.bed_temp ?? "—"} °C`],
    ["Price", s.price != null ? s.price.toFixed(2) : "—"],
    ["Lot", s.lot_nr || "—"],
    ["Last used", s.last_used ? new Date(s.last_used).toLocaleString() : "Never"],
    ["Abrasive", s.abrasive ? "Yes" : "No"],
  ];
  if (s.comment) facts.push(["Comment", s.comment]);
  return (
    <div className="spool-insp">
      <div className="spool-insp__head">
        <SpoolSwatch spool={s} size={44} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div className="fil-eyebrow">Spool #{s.id}</div>
          <h2 className="spool-insp__name">{s.name}</h2>
          <div className="fil-sub" style={{ fontSize: 13 }}>
            {s.vendor ?? "No vendor"} · {materialLabel(s)}
          </div>
        </div>
        <button type="button" className="fil-close" aria-label="Close inspector" onClick={onClose}>
          ✕
        </button>
      </div>

      <div className="spool-insp__box">
        <div className="fil-bar fil-bar--big" aria-hidden="true">
          <div className={`fil-bar__fill${isLow ? " fil-bar__fill--low" : ""}`} style={{ width: `${Math.round(leftFraction(s) * 100)}%` }} />
        </div>
        <div className="spool-insp__split">
          <span className={isLow ? "fil-left--low" : undefined}>{leftLabel(s)} left</span>
          <span className="fil-sub">used {grams(s.used_weight)}</span>
          <span className="fil-sub">of {grams(s.initial_weight)}</span>
        </div>
      </div>

      <div className="spool-insp__actions">
        <button type="button" className="fil-btn fil-btn--primary" onClick={onLoad}>
          Load onto…
        </button>
        <button type="button" className="fil-btn" onClick={onEdit}>
          Edit spool
        </button>
        <button type="button" className="fil-btn" onClick={onEditFilament}>
          Edit filament
        </button>
        <button type="button" className="fil-btn" aria-expanded={cloneN != null} onClick={() => setCloneN(cloneN == null ? 1 : null)}>
          Clone…
        </button>
        {cloneN != null && (
          <div className="spool-insp__clone" style={{ gridColumn: "1 / -1" }}>
            <span className="fil-sub">Copies (same filament, weights, location, lot; full):</span>
            <div className="ns-qty__ctl">
              <button type="button" className="fil-btn fil-btn--small" aria-label="Fewer" disabled={cloneN <= 1} onClick={() => setCloneN(cloneN - 1)}>
                −
              </button>
              <output className="ns-qty__n">{cloneN}</output>
              <button type="button" className="fil-btn fil-btn--small" aria-label="More" disabled={cloneN >= 50} onClick={() => setCloneN(cloneN + 1)}>
                +
              </button>
            </div>
            <button type="button" className="fil-btn fil-btn--small" disabled={cloneBusy} onClick={() => void clone()}>
              {cloneBusy ? "Cloning…" : `Clone ${cloneN}×`}
            </button>
          </div>
        )}
        <button
          type="button"
          className="fil-btn"
          style={{ gridColumn: "1 / -1" }}
          onClick={() => void archive()}
        >
          {s.archived ? "Unarchive" : confirmArchive ? `Archive #${s.id}? Click again to confirm` : "Archive"}
        </button>
      </div>
      {row.loaded.length > 0 && !s.archived && confirmArchive && (
        <p className="fil-muted">It stays loaded on {row.loaded.map((l) => `${l.printer_name} ${l.label}`).join(", ")} until you unload it.</p>
      )}
      {archErr && <p className="fil-note fil-note--bad" role="alert">{archErr}</p>}

      <section aria-label="Reweigh" className="spool-insp__box">
        <h3>Reweigh</h3>
        <span className="fil-sub">
          {s.remaining_min != null && s.remaining_max != null
            ? `Foreman's estimate is ${leftLabel(s)}. Weigh the filament and enter it to make it exact.`
            : "Weigh the filament on the spool and enter it here; the estimate becomes exact."}
        </span>
        {row.loaded[0]?.usage_label && <span className="fil-sub">Use is {row.loaded[0].usage_label}.</span>}
        <div style={{ display: "flex", gap: "var(--fw-space-2)", alignItems: "center" }}>
          <input
            className="fil-input"
            type="number"
            inputMode="decimal"
            min={0}
            step="any"
            aria-label="Filament left, in grams"
            placeholder="g left"
            value={weighed}
            onChange={(e) => setWeighed(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && void reweigh()}
            style={{ width: 110 }}
          />
          <button type="button" className="fil-btn" disabled={weighBusy || !Number.isFinite(weighedGrams) || weighedGrams < 0} onClick={() => void reweigh()}>
            {weighBusy ? "Saving…" : "Reweigh"}
          </button>
        </div>
      </section>

      <section aria-label="Weigh" className="spool-insp__box">
        <div style={{ display: "flex", alignItems: "center", gap: "var(--fw-space-2)" }}>
          <h3>Weigh · scale</h3>
          <span className="fil-sub">○ no scale yet</span>
        </div>
        <span className="fil-sub">
          Put the spool on a Teamster scale to update what is left. Devices arrive in a later session.
        </span>
        <button type="button" className="fil-btn" disabled>
          Use scale weight
        </button>
      </section>

      <div className="spool-insp__box spool-insp__colour">
        <SpoolSwatch spool={s} size={24} />
        <span style={{ flex: 1 }}>{colours}</span>
        <button type="button" className="fil-btn fil-btn--small" disabled title="TD1 colorimeter comes with devices">
          Measure
        </button>
      </div>

      <div className="spool-insp__box" style={{ gap: 2 }}>
        {facts.map(([k, v]) => (
          <div key={k} className="spool-insp__fact">
            <span>{k}</span>
            <span>{v}</span>
          </div>
        ))}
      </div>


    </div>
  );
}

// ── Edit (spool fields only; the filament has its own form) ──────────────────

function EditSpoolPanel({ row, onClose, onSaved }: { row: SpoolRow; onClose: () => void; onSaved: () => void }) {
  const s = row.spool;
  const [location, setLocation] = useState(s.location ?? "");
  const [lot, setLot] = useState(s.lot_nr ?? "");
  const [comment, setComment] = useState(s.comment ?? "");
  const [price, setPrice] = useState(s.price != null ? String(s.price) : "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const p = price.trim() === "" ? null : Number(price);
      if (p !== null && (!Number.isFinite(p) || p < 0)) throw new Error("Price must be a number, 0 or more.");
      await spools.edit(s.id, { location, lot_nr: lot, comment, price: p, archived: null });
      onSaved();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setBusy(false);
    }
  };

  return (
    <div className="spool-insp">
      <div className="spool-insp__head">
        <SpoolSwatch spool={s} size={44} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div className="fil-eyebrow">Edit spool #{s.id}</div>
          <h2 className="spool-insp__name">{s.name}</h2>
        </div>
        <button type="button" className="fil-close" aria-label="Close" onClick={onClose}>
          ✕
        </button>
      </div>
      <label className="fil-field">
        <span className="fil-field__label">Location</span>
        <input className="fil-input" value={location} onChange={(e) => setLocation(e.target.value)} placeholder="Shelf A1" />
      </label>
      <label className="fil-field">
        <span className="fil-field__label">Lot number</span>
        <input className="fil-input" value={lot} onChange={(e) => setLot(e.target.value)} />
      </label>
      <label className="fil-field">
        <span className="fil-field__label">Price</span>
        <input className="fil-input" inputMode="decimal" value={price} onChange={(e) => setPrice(e.target.value)} />
      </label>
      <label className="fil-field">
        <span className="fil-field__label">Comment</span>
        <input className="fil-input" value={comment} onChange={(e) => setComment(e.target.value)} />
      </label>
      <p className="fil-muted">Material, colour and vendor live on the filament: use Edit filament.</p>
      {error && <p className="fil-note fil-note--bad" role="alert">{error}</p>}
      <div style={{ flex: 1 }} />
      <div className="load-panel__foot">
        <button type="button" className="fil-btn fil-btn--primary" disabled={busy} onClick={() => void save()}>
          {busy ? "Saving…" : "Save spool"}
        </button>
        <button type="button" className="fil-btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </div>
  );
}
