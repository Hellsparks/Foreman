/**
 * Models (doc 24): browse and search MakerWorld and Printables inside Foreman, open a
 * model, read its licence, pick a print profile or files, and import it into the Library.
 * Its own rail section below Library (owner, 2026-12-17). Every site request and image
 * goes through the server; the browser never talks to the sites.
 */
import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { ApiError } from "../api/client";
import {
  modelsApi,
  type FeedRow,
  type ModelCard,
  type ModelCategory,
  type ModelPage,
  type ModelSiteHealth,
  type Site,
  type SiteInfo,
} from "../api/modelsWeb";
import { usePerms } from "../auth/permissions";
import { OVERLAY_INSPECTOR_QUERY, usePhone } from "../hooks/useMediaQuery";
import { Button, EdgePanel, ExternalLink, FilterBar, type FilterDef } from "../ui";
import {
  categoryOptions,
  commercialCodes,
  commercialOk,
  interleave,
  looksLikeLink,
  recentImports,
  SITE_HOME,
  SITE_LABEL,
  usageFor,
  usageText,
} from "../models/logic";
import ModelInspector, { type InspectTarget } from "../models/ModelInspector";
import ModelTile from "../models/ModelTile";
import { ImportToasts, useImports } from "../models/useImports";
import { useAccounts, useFleet } from "../models/useModelsContext";
import "./Models.css";

type Pick = Site | "both";
const SITES: Site[] = ["makerworld", "printables"];
const PICKS: [Pick, string][] = [
  ["makerworld", "MakerWorld"],
  ["printables", "Printables"],
  ["both", "Both"],
];
const SITE_KEY = "foreman.models.site";
/** Cards per home row. */
const ROW = 5;

type View = { kind: "home" } | { kind: "feed"; site: Site; key: string; title: string } | { kind: "search"; query: string };

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));
/** The site answered with nothing Foreman can read, or not at all (W10). */
const siteTrouble = (e: unknown) =>
  e instanceof ApiError && (e.code === "site_unreachable" || e.code === "site_changed" || e.code === "site_challenge");

function readPick(): Pick {
  const v = localStorage.getItem(SITE_KEY);
  return v === "printables" || v === "both" ? v : "makerworld";
}

/** A site is down when its last failure is newer than its last success (W10). */
function downSites(health: ModelSiteHealth[]): Set<Site> {
  const out = new Set<Site>();
  for (const h of health) {
    const site: Site | null = /makerworld/.test(h.host) ? "makerworld" : /printables/.test(h.host) ? "printables" : null;
    if (!site || !h.last_error_at) continue;
    if (!h.last_ok_at || Date.parse(h.last_error_at) > Date.parse(h.last_ok_at)) out.add(site);
  }
  return out;
}

export default function Models() {
  const phone = usePhone();
  const perms = usePerms();
  const canImport = perms.can("library.upload");
  const [pick, setPickState] = useState<Pick>(readPick);
  const sites = useMemo(() => (pick === "both" ? SITES : [pick]), [pick]);
  const single: Site | null = pick === "both" ? null : pick;

  const [input, setInput] = useState("");
  const [view, setView] = useState<View>({ kind: "home" });
  const [category, setCategory] = useState("");
  const [sort, setSort] = useState("");
  const [commercial, setCommercial] = useState(false);
  const [info, setInfo] = useState<SiteInfo[]>([]);
  const [cats, setCats] = useState<Partial<Record<Site, ModelCategory[]>>>({});
  const [down, setDown] = useState<Set<Site>>(new Set());
  const [notice, setNotice] = useState<string | null>(null);
  const [target, setTarget] = useState<InspectTarget | null>(null);
  const [targetCard, setTargetCard] = useState<ModelCard | null>(null);
  const [imported, setImported] = useState<Set<string>>(new Set());
  const [recent, setRecent] = useState<ModelCard[]>(recentImports);

  const accounts = useAccounts();
  const fleet = useFleet();
  const imports = useImports(
    useCallback((card: ModelCard) => {
      setImported((prev) => new Set(prev).add(`${card.site}:${card.id}`));
      setRecent(recentImports());
    }, []),
  );

  useEffect(() => {
    modelsApi.sites().then(setInfo, () => {});
    modelsApi.health().then((h) => setDown(downSites(h)), () => {});
  }, []);
  useEffect(() => {
    if (!single || cats[single]) return;
    modelsApi.categories(single).then(
      (c) => setCats((prev) => ({ ...prev, [single]: c })),
      () => setCats((prev) => ({ ...prev, [single]: [] })),
    );
  }, [single, cats]);

  const setPick = (p: Pick) => {
    setPickState(p);
    localStorage.setItem(SITE_KEY, p);
    setCategory("");
    setSort("");
    if (view.kind === "feed") setView({ kind: "home" });
  };

  const markDown = useCallback((site: Site, e: unknown) => {
    if (siteTrouble(e)) setDown((prev) => new Set(prev).add(site));
  }, []);
  const markUp = useCallback((site: Site) => {
    setDown((prev) => {
      if (!prev.has(site)) return prev;
      const next = new Set(prev);
      next.delete(site);
      return next;
    });
  }, []);

  const open = (card: ModelCard) => {
    setNotice(null);
    setTargetCard(card);
    setTarget({ site: card.site, id: card.id });
  };

  // ── search box: words search, a pasted model link opens the model (W7) ───────
  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    const v = input.trim();
    setNotice(null);
    if (looksLikeLink(v)) {
      try {
        const p = await modelsApi.resolveUrl(v);
        if (pick !== "both" && pick !== p.site) setPick(p.site);
        setTargetCard(null);
        setTarget({
          site: p.site,
          id: p.model_id,
          profileId: p.profile_id,
          note: `Opened from a ${SITE_LABEL[p.site]} link.${p.profile_id ? " Its print profile is preselected." : ""}`,
        });
        setInput("");
      } catch (err) {
        setNotice(err instanceof ApiError && err.status === 422 ? "Foreman can't open links from this site yet. MakerWorld and Printables model links work." : errText(err));
      }
      return;
    }
    setView(v || category || sort || commercial ? { kind: "search", query: v } : { kind: "home" });
  };
  const goHome = () => {
    setInput("");
    setCategory("");
    setSort("");
    setView({ kind: "home" });
  };

  // Category or sort without words browses the site with them.
  const browse = (patch: { category?: string; sort?: string }) => {
    if (patch.category !== undefined) setCategory(patch.category);
    if (patch.sort !== undefined) setSort(patch.sort);
    if (view.kind !== "search") setView({ kind: "search", query: input.trim() });
  };

  const siteInfo = single ? info.find((i) => i.site === single) : undefined;
  const filters: FilterDef[] = [];
  if (single && (cats[single]?.length ?? 0) > 0) {
    filters.push({
      kind: "select",
      key: "category",
      label: "Category",
      options: [["", "All categories"], ...categoryOptions(cats[single] ?? [])],
      value: category,
      onChange: (v) => browse({ category: v }),
    });
  }
  filters.push({ kind: "toggle", key: "commercial", label: "Commercial use OK", pressed: commercial, onChange: setCommercial });
  if (siteInfo && siteInfo.search_sorts.length) {
    filters.push({
      kind: "select",
      key: "sort",
      label: "Sort",
      options: [["", view.kind === "search" && view.query ? "Best match" : "Site's order"], ...siteInfo.search_sorts.map((s): [string, string] => [s.key, s.label])],
      value: sort,
      onChange: (v) => browse({ sort: v }),
    });
  }

  const u = usageFor(accounts.usage);
  const pickedDown = sites.filter((s) => down.has(s));
  const tiles = (cards: ModelCard[]) =>
    cards.map((c) => {
      const card = imported.has(`${c.site}:${c.id}`) ? { ...c, in_library: true } : c;
      return (
        <ModelTile
          key={`${c.site}:${c.id}`}
          card={card}
          showSite={pick === "both"}
          selected={target?.site === c.site && target.id === c.id}
          onOpen={open}
        />
      );
    });

  const results =
    view.kind === "home" ? (
      <Home
        sites={sites}
        both={pick === "both"}
        commercial={commercial}
        recent={recent.filter((c) => sites.includes(c.site))}
        tiles={tiles}
        down={down}
        onMore={(site, row) => setView({ kind: "feed", site, key: row.key, title: row.title })}
        onDown={markDown}
        onUp={markUp}
      />
    ) : (
      <Grid
        key={JSON.stringify([view, sites, category, sort, commercial])}
        view={view}
        sites={view.kind === "feed" ? [view.site] : sites}
        category={category}
        sort={sort}
        commercial={commercial}
        info={info}
        tiles={tiles}
        onDown={markDown}
        onUp={markUp}
        onClear={() => {
          setCategory("");
          setCommercial(false);
        }}
      />
    );

  return (
    <div className="mdl-page">
      <h1 className="ui-sr">Models</h1>
      <div className="mdl-top">
      <div className="mdl-tools">
        <div role="group" aria-label="Site" className="ui-fbar__chips mdl-sites">
          {PICKS.map(([p, label]) => (
            <button key={p} type="button" className="ui-fbar__chip mdl-site" aria-pressed={pick === p} onClick={() => setPick(p)}>
              {label}
              {p !== "both" && down.has(p) && <span className="mdl-badge mdl-badge--warn">⚠ NOT REACHABLE</span>}
            </button>
          ))}
        </div>
        <form className="mdl-search" role="search" onSubmit={(e) => void submit(e)}>
          <label className="mdl-search__field">
            <span className="ui-sr">Search models or paste a link</span>
            <input
              className="ui-input"
              type="search"
              placeholder="Search models or paste a link"
              value={input}
              onChange={(e) => setInput(e.target.value)}
              onPaste={(e) => {
                const text = e.clipboardData.getData("text");
                if (looksLikeLink(text)) {
                  e.preventDefault();
                  setInput(text.trim());
                  // Open it right away: a pasted link is never a search.
                  setTimeout(() => document.getElementById("mdl-search-go")?.click(), 0);
                }
              }}
            />
          </label>
          <Button id="mdl-search-go" type="submit" variant="primary">
            Search
          </Button>
          {view.kind !== "home" && <Button onClick={goHome}>Back to home</Button>}
        </form>
        <FilterBar className="mdl-filters" label="Model filters" filters={filters} onClear={() => { setCategory(""); setSort(""); setCommercial(false); }} />
        {accounts.loaded && (
          <span
            className="mdl-label mdl-usage"
            title={u ? `MakerWorld: ${usageText(u)}` : "MakerWorld: not signed in"}
          >
            {u ? `MakerWorld · ${u.limit != null ? `${u.today}/${u.limit}` : u.today} today` : "MakerWorld: signed out"}
          </span>
        )}
      </div>
      </div>

      <div className="mdl-body" data-inspector={target != null}>
        <section className="mdl-results" aria-label="Results">
          {notice && (
            <p className="mdl-note mdl-note--info" role="status">
              {notice}
            </p>
          )}
          {pickedDown.length > 0 && view.kind === "home" && pickedDown.length === sites.length ? (
            <SiteDown sites={pickedDown} onRetry={() => { setDown(new Set()); }} />
          ) : (
            <>
              {pickedDown.length > 0 && (
                <p className="mdl-note mdl-note--warn" role="status">
                  {pickedDown.map((s) => SITE_LABEL[s]).join(" and ")} isn't answering right now; the rest works.
                </p>
              )}
              {results}
            </>
          )}
        </section>
        {target && (
          <EdgePanel side="right" label="Model details" open onOpenChange={(o) => !o && setTarget(null)} overlayQuery={OVERLAY_INSPECTOR_QUERY}>
            <ModelInspector
              target={target}
              card={targetCard}
              fleet={fleet}
              accounts={accounts}
              imports={imports}
              canImport={canImport}
              onClose={() => setTarget(null)}
              onDesigner={(name) => {
                setInput(name);
                setTarget(null);
                setView({ kind: "search", query: name });
              }}
            />
          </EdgePanel>
        )}
      </div>
      {!(phone && target) && <ImportToasts imports={imports} />}
    </div>
  );
}

function SiteDown({ sites, onRetry }: { sites: Site[]; onRetry: () => void }) {
  const names = sites.map((s) => SITE_LABEL[s]).join(" and ");
  return (
    <div className="mdl-down" role="alert">
      <strong>{names} isn't answering.</strong>
      <span className="mdl-muted">Foreman couldn't read {names} just now. Nothing in your Library is affected.</span>
      <div className="mdl-row">
        <Button variant="primary" onClick={onRetry}>
          Try again
        </Button>
        {sites.map((s) => (
          <ExternalLink key={s} href={SITE_HOME[s]} className="ui-btn ui-btn--secondary">
            Open {SITE_LABEL[s]}
          </ExternalLink>
        ))}
      </div>
    </div>
  );
}

// ── Home: each site's rows, loaded as they scroll into view ─────────────────────

interface HomeProps {
  sites: Site[];
  both: boolean;
  commercial: boolean;
  recent: ModelCard[];
  tiles: (cards: ModelCard[]) => ReactNode;
  down: Set<Site>;
  onMore: (site: Site, row: FeedRow) => void;
  onDown: (site: Site, e: unknown) => void;
  onUp: (site: Site) => void;
}

function Home({ sites, both, commercial, recent, tiles, down, onMore, onDown, onUp }: HomeProps) {
  const [rows, setRows] = useState<Partial<Record<Site, FeedRow[]>>>({});
  const [err, setErr] = useState<string | null>(null);
  // Asked once per site while this list is shown (a failure waits for Try again).
  const asked = useRef(new Set<Site>());
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    for (const s of sites) {
      if (rows[s] || down.has(s) || asked.current.has(s)) continue;
      asked.current.add(s);
      modelsApi.home(s).then(
        (r) => {
          if (!mounted.current) return;
          setRows((prev) => ({ ...prev, [s]: r }));
          onUp(s);
        },
        (e) => {
          if (!mounted.current) return;
          asked.current.delete(s);
          onDown(s, e);
          setErr(errText(e));
        },
      );
    }
  }, [sites, rows, down, onDown, onUp]);

  // Both: the first rows of each site, alternating.
  const list: { site: Site; row: FeedRow }[] = [];
  if (both) {
    const a = (rows.makerworld ?? []).slice(0, 3);
    const b = (rows.printables ?? []).slice(0, 3);
    for (let i = 0; i < Math.max(a.length, b.length); i++) {
      if (a[i]) list.push({ site: "makerworld", row: a[i] });
      if (b[i]) list.push({ site: "printables", row: b[i] });
    }
  } else {
    for (const r of rows[sites[0]] ?? []) list.push({ site: sites[0], row: r });
  }
  const shownRecent = commercial ? recent.filter((c) => commercialOk(c.licence)) : recent;

  return (
    <>
      {shownRecent.length > 0 && (
        <div className="mdl-home-row">
          <div className="mdl-home-row__head">
            <h2>Recently imported</h2>
            <span className="mdl-label">IN YOUR LIBRARY</span>
          </div>
          <div className="mdl-row-cards">{tiles(shownRecent.slice(0, ROW))}</div>
        </div>
      )}
      {list.length === 0 && !err && <p className="mdl-muted">Loading…</p>}
      {list.length === 0 && err && <p className="mdl-note mdl-note--bad" role="alert">{err}</p>}
      {list.map(({ site, row }) => (
        <HomeRow
          key={`${site}:${row.key}`}
          site={site}
          row={row}
          sub={both ? SITE_LABEL[site] : null}
          commercial={commercial}
          tiles={tiles}
          onMore={() => onMore(site, row)}
          onDown={onDown}
        />
      ))}
    </>
  );
}

function HomeRow({
  site,
  row,
  sub,
  commercial,
  tiles,
  onMore,
  onDown,
}: {
  site: Site;
  row: FeedRow;
  sub: string | null;
  commercial: boolean;
  tiles: (cards: ModelCard[]) => ReactNode;
  onMore: () => void;
  onDown: (site: Site, e: unknown) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [page, setPage] = useState<ModelPage | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [seen, setSeen] = useState(false);

  // One site request per row, only once the row is near the screen.
  useEffect(() => {
    const el = ref.current;
    if (!el || seen) return;
    if (typeof IntersectionObserver === "undefined") {
      setSeen(true);
      return;
    }
    const io = new IntersectionObserver((es) => es.some((x) => x.isIntersecting) && setSeen(true), { rootMargin: "300px" });
    io.observe(el);
    return () => io.disconnect();
  }, [seen]);
  useEffect(() => {
    if (!seen) return;
    let live = true;
    modelsApi.feed(site, row.key).then(
      (p) => live && setPage(p),
      (e) => {
        if (!live) return;
        setErr(errText(e));
        onDown(site, e);
      },
    );
    return () => {
      live = false;
    };
  }, [seen, site, row.key, onDown]);

  const cards = (page?.items ?? []).filter((c) => !commercial || commercialOk(c.licence)).slice(0, ROW);
  if (page && cards.length === 0) return null;
  return (
    <div className="mdl-home-row" ref={ref}>
      <div className="mdl-home-row__head">
        <h2>{row.title}</h2>
        {sub && <span className="mdl-label">{sub.toUpperCase()}</span>}
        <span className="mdl-flex" />
        <Button variant="small" onClick={onMore}>
          More →
        </Button>
      </div>
      {err ? (
        <p className="mdl-note mdl-note--bad">{err}</p>
      ) : page ? (
        <div className="mdl-row-cards">{tiles(cards)}</div>
      ) : (
        <div className="mdl-row-cards mdl-row-cards--loading" aria-busy="true">
          {Array.from({ length: ROW }, (_, i) => (
            <span key={i} className="mdl-card mdl-card--ghost" />
          ))}
        </div>
      )}
    </div>
  );
}

// ── Grid: a feed's "More", or a search; loads the next page on scroll ───────────

interface GridProps {
  view: Exclude<View, { kind: "home" }>;
  sites: Site[];
  category: string;
  sort: string;
  commercial: boolean;
  info: SiteInfo[];
  tiles: (cards: ModelCard[]) => ReactNode;
  onDown: (site: Site, e: unknown) => void;
  onUp: (site: Site) => void;
  onClear: () => void;
}

function Grid({ view, sites, category, sort, commercial, info, tiles, onDown, onUp, onClear }: GridProps) {
  const [cards, setCards] = useState<Record<string, ModelCard[]>>({});
  const [next, setNext] = useState<Record<string, string | null | undefined>>({});
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const sentinel = useRef<HTMLDivElement>(null);
  const busy = useRef(false);

  const fetchPage = useCallback(
    (site: Site, cursor: string | null) => {
      if (view.kind === "feed") return modelsApi.feed(site, view.key, cursor);
      const licences = commercial && site === "makerworld" ? commercialCodes(info.find((i) => i.site === site)?.licences ?? []) : [];
      return modelsApi.search(site, { query: view.query, category: sites.length === 1 ? category : null, sort: sites.length === 1 ? sort : null, licences, cursor });
    },
    [view, sites.length, category, sort, commercial, info],
  );

  const more = useCallback(async () => {
    if (busy.current) return;
    const todo = sites.filter((s) => next[s] !== null);
    if (!todo.length) return;
    busy.current = true;
    setLoading(true);
    setErr(null);
    const got = await Promise.all(
      todo.map((s) =>
        fetchPage(s, next[s] ?? null).then(
          (p) => {
            onUp(s);
            return [s, p] as const;
          },
          (e) => {
            onDown(s, e);
            setErr(errText(e));
            return [s, null] as const;
          },
        ),
      ),
    );
    setCards((prev) => {
      const out = { ...prev };
      for (const [s, p] of got) if (p) out[s] = [...(out[s] ?? []), ...p.items];
      return out;
    });
    setNext((prev) => {
      const out = { ...prev };
      // A failed page stops that site here (retry with "Load more").
      for (const [s, p] of got) out[s] = p ? p.next : prev[s] === undefined ? null : prev[s];
      return out;
    });
    busy.current = false;
    setLoading(false);
  }, [sites, next, fetchPage, onDown, onUp]);

  // First page.
  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void more();
  }, [more]);

  const hasMore = sites.some((s) => next[s] != null);
  useEffect(() => {
    const el = sentinel.current;
    if (!el || !hasMore || typeof IntersectionObserver === "undefined") return;
    const io = new IntersectionObserver((es) => es.some((x) => x.isIntersecting) && void more(), { rootMargin: "400px" });
    io.observe(el);
    return () => io.disconnect();
  }, [hasMore, more]);

  const all = sites.length === 2 ? interleave(cards.makerworld ?? [], cards.printables ?? []) : (cards[sites[0]] ?? []);
  const shown = commercial ? all.filter((c) => commercialOk(c.licence)) : all;
  const title = view.kind === "feed" ? view.title : view.query ? `Results for “${view.query}”` : "Browse";
  const where = sites.map((s) => SITE_LABEL[s].toUpperCase()).join(" + ");

  return (
    <>
      <div className="mdl-home-row__head">
        <h2>{title}</h2>
        <span className="mdl-label">
          {shown.length} MODELS{hasMore ? "+" : ""} · {where}
        </span>
      </div>
      {!loading && shown.length === 0 && !err && (
        <div className="mdl-empty" role="status">
          <strong>No models match.</strong>
          <span className="mdl-muted">Try other words, or remove a filter.</span>
          <Button onClick={onClear}>Clear filters</Button>
        </div>
      )}
      {err && <p className="mdl-note mdl-note--bad" role="alert">{err}</p>}
      <div className="mdl-grid">{tiles(shown)}</div>
      <div ref={sentinel} className="mdl-more">
        {loading ? (
          <span className="mdl-label">Loading…</span>
        ) : (
          hasMore && (
            <Button variant="small" onClick={() => void more()}>
              Load more
            </Button>
          )
        )}
      </div>
    </>
  );
}
