/** The right-hand model inspector (doc 24 W2–W6): gallery, licence, MakerWorld print
 *  profiles or Printables files, description, reviews, and the Import footer. On phone it
 *  is the full-screen detail page with the footer pinned. */
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import {
  modelsApi,
  type FileVariant,
  type ModelCard,
  type ModelDetail,
  type ModelReview,
  type ProfileVariant,
  type Site,
} from "../api/modelsWeb";
import { ApiError } from "../api/client";
import { printablesApi } from "../api/printables";
import { usePhone } from "../hooks/useMediaQuery";
import { AddMyBambuAccount, MyBambuCode } from "../integrations/BambuCloudSettings";
import { BackButton, Button, Checkbox, ExternalLink, Radio, Swatch } from "../ui";
import {
  atLimit,
  bytes,
  compact,
  duration,
  fitVerdict,
  modelFits,
  grams,
  htmlToParagraphs,
  licenceShort,
  licenceTone,
  SITE_LABEL,
  usageFor,
  usageText,
  type FleetPrinter,
} from "./logic";
import { Badge, ProxiedImg } from "./ModelTile";
import type { Imports } from "./useImports";
import { makerworldAccess, type Accounts } from "./useModelsContext";

export interface InspectTarget {
  site: Site;
  id: string;
  /** Preselect this MakerWorld profile (a pasted `#profileId-…` link). */
  profileId?: string | null;
  /** "Opened from a MakerWorld link." */
  note?: string | null;
}

interface Props {
  target: InspectTarget;
  /** The card that was opened, shown while the page loads. */
  card: ModelCard | null;
  fleet: FleetPrinter[];
  accounts: Accounts;
  imports: Imports;
  /** May import (library.upload). */
  canImport: boolean;
  onClose: () => void;
  /** "More by this designer". */
  onDesigner: (name: string) => void;
}

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));
const profiles = (d: ModelDetail) => d.variants.filter((v): v is { kind: "profile" } & ProfileVariant => v.kind === "profile");
const files = (d: ModelDetail) => d.variants.filter((v): v is { kind: "file" } & FileVariant => v.kind === "file");

function profileMeta(p: ProfileVariant): string {
  const plates = p.plates.length ? `${p.plates.length} plate${p.plates.length === 1 ? "" : "s"}` : null;
  const colours = p.filaments.length ? `${p.filaments.length} colour${p.filaments.length === 1 ? "" : "s"}` : null;
  const printer = p.printer ? `${p.printer.name || p.printer.code}${p.printer.nozzle ? ` · ${p.printer.nozzle} nozzle` : ""}` : null;
  return [printer, plates, duration(p.seconds), grams(p.grams), colours, p.needs_ams ? "AMS" : null].filter(Boolean).join(" · ");
}

export default function ModelInspector({ target, card, fleet, accounts, imports, canImport, onClose, onDesigner }: Props) {
  const phone = usePhone();
  const [detail, setDetail] = useState<ModelDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [rev, setRev] = useState(0);
  const [img, setImg] = useState(0);
  const [profile, setProfile] = useState<string | null>(null);
  const [openProfile, setOpenProfile] = useState<string | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [onlyFits, setOnlyFits] = useState(false);
  const [footErr, setFootErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [signingIn, setSigningIn] = useState(false);

  useEffect(() => {
    let live = true;
    setDetail(null);
    setError(null);
    setImg(0);
    setFootErr(null);
    setSigningIn(false);
    modelsApi.model(target.site, target.id).then(
      (d) => {
        if (!live) return;
        setDetail(d);
        const ps = profiles(d);
        // A MakerWorld link's #profileId-<n> carries the print profile's id (the variant id);
        // the profile's own setting id is accepted too.
        const byLink = target.profileId
          ? ps.find((p) => p.id === target.profileId) ?? ps.find((p) => p.profile_id === target.profileId)
          : undefined;
        setProfile(byLink?.id ?? d.default_variant ?? ps[0]?.id ?? null);
        setOpenProfile(null);
        // Printables: model files picked, G-code left out (it is for someone else's printer).
        setPicked(new Set(files(d).filter((f) => f.file_type !== "gcode" && f.file_type !== "sla").map((f) => f.id)));
      },
      (e) => live && setError(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [target.site, target.id, target.profileId, rev]);

  const shown = detail?.card ?? card;
  const site = target.site;
  const isMw = site === "makerworld";
  const images = detail ? (detail.images.length ? detail.images : detail.card.cover ? [detail.card.cover] : []) : card?.cover ? [card.cover] : [];
  const cur = images.length ? img % images.length : 0;

  const verdicts = useMemo(() => {
    const m = new Map<string, ReturnType<typeof fitVerdict>>();
    if (detail && fleet.length) for (const p of profiles(detail)) m.set(p.id, fitVerdict(p, fleet));
    return m;
  }, [detail, fleet]);

  const head = (
    <div className="mdl-insp__head">
      {phone ? (
        <BackButton label="Models" onClick={onClose} />
      ) : (
        <span className="mdl-label">
          MODEL / {SITE_LABEL[site].toUpperCase()} / #{target.id}
        </span>
      )}
      {!phone && (
        <Button variant="small" onClick={onClose} aria-label="Close model details">
          Close ✕
        </Button>
      )}
    </div>
  );

  if (error) {
    return (
      <aside className="mdl-insp" aria-label="Model detail">
        <div className="mdl-insp__scroll">
          {head}
          <div className="mdl-down" role="alert">
            <strong>Couldn't open this model.</strong>
            <span className="mdl-muted">{error}</span>
            <div className="mdl-row">
              <Button variant="primary" onClick={() => setRev((r) => r + 1)}>
                Try again
              </Button>
              {card?.url && <ExternalLink href={card.url} className="ui-btn ui-btn--secondary">Open on {SITE_LABEL[site]}</ExternalLink>}
            </div>
          </div>
        </div>
      </aside>
    );
  }

  const ps = detail ? profiles(detail) : [];
  const fs = detail ? files(detail) : [];
  const listed = onlyFits ? ps.filter((p) => verdicts.get(p.id)?.fits || p.id === profile) : ps;
  // The whole model: every printer of the fleet some profile fits.
  const fitsAll = isMw && fleet.length ? modelFits(ps, fleet) : [];
  const chosen = ps.find((p) => p.id === profile) ?? null;
  const lic = detail?.licence ?? null;
  const allow = (v: boolean | null, label: string) => (
    <Badge tone={v == null ? "off" : v ? "ok" : "bad"}>
      {v == null ? "?" : v ? "✔" : "✖"} {label}
    </Badge>
  );

  // ── footer ──────────────────────────────────────────────────────────────
  const start = async (slice: boolean, again = false) => {
    if (!detail) return;
    setBusy(true);
    setFootErr(null);
    try {
      if (isMw) {
        if (!chosen) return;
        await imports.start(detail.card, [chosen.id], `${chosen.title} · 3MF${chosen.size_bytes ? ` · ${bytes(chosen.size_bytes)}` : ""}`, slice, again);
      } else {
        const ids = fs.filter((f) => picked.has(f.id)).map((f) => f.id);
        await imports.start(detail.card, ids, `${ids.length} file${ids.length === 1 ? "" : "s"}`, slice, again);
      }
      accounts.reload();
    } catch (e) {
      const code = e instanceof ApiError ? e.code : null;
      if (code === "needs_sign_in" || code === "printables_signed_out" || code === "own_account_signed_out" || code === "default_signed_out") accounts.reload();
      setFootErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const openOn = shown?.url && (
    <ExternalLink href={shown.url} className="mdl-foot__site">
      Open on {SITE_LABEL[site]}
    </ExternalLink>
  );
  const locked = canImport ? {} : { disabled: true, title: "Needs: Upload to the Library" };

  let foot: ReactNode = null;
  if (detail && shown?.paid) {
    foot = (
      <>
        <p className="mdl-note mdl-note--warn" role="status">
          A paid or members-only model: get it on {SITE_LABEL[site]}. Foreman imports free downloads only.
        </p>
        <div className="mdl-foot__sub">{openOn}</div>
      </>
    );
  } else if (detail && isMw) {
    const access = makerworldAccess(accounts);
    const u = usageFor(accounts.usage);
    // Bambu sent a code: ask for it here, also after the page reloaded on the way back from the mail app.
    const waiting = accounts.mine.find((a) => a.code_channel);
    const codeForm = waiting && (
      <div className="mdl-signin" role="region" aria-label="Finish signing in">
        <strong>Finish signing in to Bambu</strong>
        <span className="mdl-muted">{waiting.email}</span>
        <MyBambuCode key={waiting.id} account={waiting} onChanged={accounts.reload} />
      </div>
    );
    if (codeForm && access.kind !== "own") {
      foot = codeForm;
    } else if (signingIn || access.kind === "none") {
      foot = (
        <div className="mdl-signin" role="region" aria-label="Sign in to download">
          <strong>MakerWorld needs a Bambu account to download.</strong>
          <span className="mdl-muted">
            No default account is set for this server. Sign in with your own; it is used only for your downloads.
          </span>
          {signingIn ? (
            <AddMyBambuAccount
              onCancel={() => setSigningIn(false)}
              onAdded={() => {
                setSigningIn(false);
                accounts.reload();
              }}
            />
          ) : (
            <div className="mdl-row">
              <Button variant="primary" onClick={() => setSigningIn(true)}>
                Sign in with Bambu
              </Button>
              <Link className="ui-btn ui-btn--secondary" to="/settings/model-sites">
                Model sites settings
              </Link>
            </div>
          )}
          <div className="mdl-foot__sub">
            <span>Google or Apple sign-in: paste a token instead. Foreman keeps only the token, encrypted, for you alone.</span>
            {openOn}
          </div>
        </div>
      );
    } else {
      const imported = !!chosen?.imported_at;
      const limited = atLimit(u);
      const note =
        access.kind === "own_signed_out"
          ? { tone: "warn", text: "Your Bambu account needs signing in again (Settings → Model sites)." }
          : access.kind === "default_signed_out"
            ? { tone: "warn", text: "The server's default MakerWorld account needs signing in again: ask an admin, or sign in with your own." }
            : limited && u
              ? {
                  tone: "warn",
                  text: `MakerWorld's daily download limit is reached for this account${u.limit != null ? ` (${u.today} of ${u.limit})` : ""}. Imports you start now wait and begin when the day turns.`,
                }
              : null;
      foot = (
        <>
          {/* Still signed in with the old token: the code and Import both show. */}
          {codeForm}
          {note && (
            <p className={`mdl-note mdl-note--${note.tone}`} role="status">
              {note.text}
            </p>
          )}
          <div className="mdl-row">
            <Button
              variant="primary"
              className="mdl-foot__main"
              disabled={busy || !chosen || !canImport}
              title={locked.title}
              onClick={() => void start(false)}
            >
              {busy ? "Starting…" : imported ? "In Library" : chosen ? `Import '${chosen.title}' (3MF)` : "Pick a print profile"}
            </Button>
            {imported && (
              <Button disabled={busy || !canImport} title={locked.title} onClick={() => void start(true)}>
                Slice
              </Button>
            )}
            {!imported ? (
              <Button disabled={busy || !chosen || !canImport} title={locked.title} onClick={() => void start(true)}>
                Slice
              </Button>
            ) : (
              <Button disabled={busy || !canImport} title={locked.title} onClick={() => void start(false, true)}>
                Import again
              </Button>
            )}
            {(access.kind === "default_signed_out" || access.kind === "own_signed_out") && (
              <Link className="ui-btn ui-btn--secondary" to="/settings/model-sites">
                Sign in
              </Link>
            )}
          </div>
          <div className="mdl-foot__sub">
            <span>{u ? usageText(u) : access.kind === "own" ? "Your Bambu account" : "Server default account"}</span>
            {openOn}
          </div>
        </>
      );
    }
  } else if (detail) {
    const pr = accounts.printables;
    const usable = !!pr?.usable;
    const n = fs.filter((f) => picked.has(f.id)).length;
    const allIn = n > 0 && fs.filter((f) => picked.has(f.id)).every((f) => f.imported_at);
    const signIn = async () => {
      setFootErr(null);
      try {
        if (await printablesApi.signInWithWindow()) accounts.reload();
      } catch (e) {
        setFootErr(errText(e));
      }
    };
    foot = usable ? (
      <>
        <div className="mdl-row">
          <Button variant="primary" className="mdl-foot__main" disabled={busy || n === 0 || !canImport} title={locked.title} onClick={() => void start(false)}>
            {busy ? "Starting…" : allIn ? "In Library · Open" : n === 0 ? "Pick files to import" : `Import ${n} file${n === 1 ? "" : "s"}`}
          </Button>
          <Button disabled={busy || n === 0 || !canImport} title={locked.title} onClick={() => void start(true)}>
            {allIn ? "Slice" : "Import & slice"}
          </Button>
        </div>
        <div className="mdl-foot__sub">
          <span>Signed in to Printables{pr?.sign_in?.expires_at ? ` · until ${new Date(pr.sign_in.expires_at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}` : ""}</span>
          {openOn}
        </div>
      </>
    ) : printablesApi.windowAvailable ? (
      // Desktop app without a sign-in (doc 24 W6d): the person downloads on the model's
      // own page in a Foreman window; Foreman picks the files up.
      <>
        <p className="mdl-note mdl-note--info" role="status">
          {pr?.sign_in ? "Your Printables sign-in has run out. " : ""}
          No account needed: the model&apos;s Printables page opens in a window. Press Download there, and Foreman puts the files in the Library.
        </p>
        <div className="mdl-row">
          <Button variant="primary" className="mdl-foot__main" disabled={busy || !canImport} title={locked.title} onClick={() => void imports.startByHand(detail.card, false)}>
            Download on Printables
          </Button>
          <Button disabled={busy || !canImport} title={locked.title} onClick={() => void imports.startByHand(detail.card, true)}>
            Download &amp; slice
          </Button>
        </div>
        <div className="mdl-foot__sub">
          <button type="button" className="mdl-linkbtn" onClick={() => void signIn()}>
            Sign in to import picked files directly
          </button>
          {openOn}
        </div>
      </>
    ) : (
      <>
        <p className="mdl-note mdl-note--info" role="status">
          {pr?.sign_in
            ? "Your Printables sign-in has run out. Sign in again to import here."
            : "Sign in to Printables to import here."}{" "}
          The Foreman desktop app imports without an account: you press Download on the Printables page it opens.
        </p>
        <div className="mdl-row">
          {shown?.url && (
            <ExternalLink href={shown.url} className="ui-btn ui-btn--primary mdl-foot__main">
              Open on Printables
            </ExternalLink>
          )}
          <Link className="ui-btn ui-btn--secondary" to="/settings/model-sites">
            Sign in to Printables
          </Link>
        </div>
      </>
    );
  }

  return (
    <aside className="mdl-insp" aria-label="Model detail">
      <div className="mdl-insp__scroll">
        {head}
        {target.note && (
          <p className="mdl-note mdl-note--info" role="status">
            {target.note}
          </p>
        )}

        <div className="mdl-gallery">
          <ProxiedImg src={images[cur] ?? null} alt={shown ? `${shown.title}, image ${cur + 1} of ${Math.max(images.length, 1)}` : ""} className="mdl-gallery__big" eager />
          {images.length > 1 && (
            <div className="mdl-gallery__strip">
              <Button variant="small" aria-label="Previous image" onClick={() => setImg((i) => (i + images.length - 1) % images.length)}>
                ‹
              </Button>
              <div className="mdl-gallery__thumbs">
                {images.slice(0, 8).map((src, i) => (
                  <button key={src} type="button" className="mdl-thumb" aria-label={`Image ${i + 1}`} aria-pressed={i === cur} onClick={() => setImg(i)}>
                    <ProxiedImg src={src} alt="" eager />
                  </button>
                ))}
              </div>
              <Button variant="small" aria-label="Next image" onClick={() => setImg((i) => (i + 1) % images.length)}>
                ›
              </Button>
            </div>
          )}
        </div>

        {shown && (
          <div>
            <h2 className="mdl-insp__title">{shown.title}</h2>
            <div className="mdl-muted mdl-small">
              by{" "}
              <button type="button" className="mdl-linkbtn" onClick={() => onDesigner(shown.designer.name)}>
                {shown.designer.name || "unknown"}
              </button>{" "}
              · ↓ {compact(shown.downloads)} · ♥ {compact(shown.likes)}
              {shown.prints != null ? ` · ${compact(shown.prints)} prints` : ""}
              {detail?.updated_at ? ` · updated ${new Date(detail.updated_at).toLocaleDateString()}` : ""}
            </div>
            {detail && detail.tags.length > 0 && (
              <div className="mdl-badges">
                {detail.tags.slice(0, 8).map((t) => (
                  <Badge key={t}>{t}</Badge>
                ))}
              </div>
            )}
          </div>
        )}

        {!detail && <p className="mdl-muted">Loading the model page…</p>}

        {detail && (
          <section className="mdl-lic" aria-label="Licence">
            <div className="mdl-lic__head">
              <span className="mdl-label">LICENCE</span>
              <Badge tone={licenceTone(lic?.code ?? detail.card.licence)}>{licenceShort(lic?.code ?? detail.card.licence)}</Badge>
            </div>
            <strong>{lic?.name ?? "Not stated"}</strong>
            <p className="mdl-small">{lic?.summary ?? `The uploader gave no licence Foreman knows. Check it on ${SITE_LABEL[site]} before you share or sell prints.`}</p>
            <div className="mdl-lic__allow">
              {allow(lic?.share ?? null, "Share")}
              {allow(lic?.remix ?? null, "Remix")}
              {allow(lic?.commercial ?? null, "Commercial")}
            </div>
            <div className="mdl-foot__sub">
              <span>As declared by the uploader. The model page is the authority.</span>
              {lic?.url && <ExternalLink href={lic.url}>Licence text</ExternalLink>}
            </div>
          </section>
        )}

        {detail && isMw && (
          <section aria-labelledby="mdl-profiles-h">
            <div className="mdl-sec__head">
              <h3 id="mdl-profiles-h">Print profiles</h3>
              {fleet.length > 0 && (
                <Checkbox compact checked={onlyFits} onChange={setOnlyFits}>
                  Fits my printers
                </Checkbox>
              )}
            </div>
            {ps.length === 0 && <p className="mdl-muted">This model has no print profiles to download.</p>}
            {ps.length > 0 && fleet.length > 0 && (
              <p className="mdl-small" aria-label="Fits your printers">
                {fitsAll.length
                  ? `Fits ${fitsAll.map((f) => `${f.printer} (${f.profiles} profile${f.profiles === 1 ? "" : "s"})`).join(" · ")}`
                  : "No profile fits your printers as it is: slice one for your printer."}
              </p>
            )}
            <div role="radiogroup" aria-label="Print profiles" className="mdl-variants">
              {listed.map((p) => {
                const v = verdicts.get(p.id) ?? null;
                const on = p.id === profile;
                return (
                  <div key={p.id} className="mdl-variant" data-on={on}>
                    <Radio
                      name={`mdl-profile-${target.id}`}
                      checked={on}
                      onChange={() => {
                        setProfile(p.id);
                        setOpenProfile(null);
                      }}
                      className="mdl-variant__pick"
                    >
                      <span className="mdl-variant__text">
                        <span className="mdl-variant__top">
                          <strong>{p.title}</strong>
                          <span className="mdl-mono mdl-muted">{p.rating != null ? `★ ${p.rating.toFixed(1)}` : ""}</span>
                        </span>
                        <span className="mdl-mono mdl-muted mdl-xs">{profileMeta(p)}</span>
                        {v && (
                          <span title={v.printers.length ? `Fits ${v.printers.join(", ")}` : undefined}>
                            <Badge tone={v.tone}>{v.text}</Badge>
                          </span>
                        )}
                        {p.imported_at && <Badge tone="ok">✔ IMPORTED {new Date(p.imported_at).toLocaleDateString()}</Badge>}
                      </span>
                    </Radio>
                    {on && (p.plates.length > 0 || p.filaments.length > 0) && (
                      <button type="button" className="mdl-linkbtn mdl-variant__more" aria-expanded={openProfile === p.id} onClick={() => setOpenProfile(openProfile === p.id ? null : p.id)}>
                        {openProfile === p.id ? "Hide plates and filaments" : "Plates and filaments"}
                      </button>
                    )}
                    {on && openProfile === p.id && (
                      <div className="mdl-variant__detail">
                        <span className="mdl-label">PLATES</span>
                        {p.plates.map((pl) => (
                          <div key={pl.index} className="mdl-plate">
                            <ProxiedImg src={pl.thumbnail} alt="" className="mdl-plate__img" eager />
                            <span>{pl.name || `Plate ${pl.index}`}</span>
                            <span className="mdl-mono">{[duration(pl.seconds), grams(pl.grams)].filter(Boolean).join(" · ")}</span>
                          </div>
                        ))}
                        <span className="mdl-label">FILAMENTS</span>
                        {p.filaments.map((f, i) => (
                          <div key={i} className="mdl-plate">
                            {f.colour ? <Swatch color={f.colour} size={14} /> : <Swatch kind="empty" size={14} />}
                            <span>
                              {f.material}
                              {f.colour ? ` ${f.colour}` : ""}
                            </span>
                            <span className="mdl-mono">{grams(f.grams) ?? ""}</span>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </section>
        )}

        {detail && !isMw && (
          <section aria-labelledby="mdl-files-h">
            <div className="mdl-sec__head">
              <h3 id="mdl-files-h">Files</h3>
              {fs.length > 1 && (
                <Button variant="small" onClick={() => setPicked(new Set(picked.size === fs.length ? [] : fs.map((f) => f.id)))}>
                  {picked.size === fs.length ? "Select none" : "Select all"}
                </Button>
              )}
            </div>
            {fs.length === 0 && <p className="mdl-muted">No downloadable files.</p>}
            <div role="group" aria-label="Files" className="mdl-variants">
              {fs.map((f) => (
                <div key={f.id} className="mdl-variant" data-on={picked.has(f.id)}>
                  <Checkbox
                    checked={picked.has(f.id)}
                    onChange={(on) => {
                      const next = new Set(picked);
                      if (on) next.add(f.id);
                      else next.delete(f.id);
                      setPicked(next);
                    }}
                    className="mdl-variant__pick"
                  >
                    <span className="mdl-variant__text">
                      <span className="mdl-variant__top">
                        <strong className="mdl-break">{f.name}</strong>
                        <span className="mdl-mono mdl-muted">{bytes(f.size_bytes) ?? ""}</span>
                      </span>
                      <span className="mdl-mono mdl-muted mdl-xs">
                        {f.file_type.toUpperCase()}
                        {f.folder ? ` · ${f.folder}` : ""}
                      </span>
                      {f.imported_at && <Badge tone="ok">✔ IMPORTED {new Date(f.imported_at).toLocaleDateString()}</Badge>}
                    </span>
                  </Checkbox>
                </div>
              ))}
            </div>
          </section>
        )}

        {detail && <Description html={detail.description_html} />}
        {detail && isMw && (detail.review_count ?? 0) > 0 && <Reviews site={site} id={detail.card.id} count={detail.review_count ?? 0} />}
      </div>

      {detail && (
        <div className="mdl-foot">
          {footErr && (
            <p className="mdl-note mdl-note--bad" role="alert">
              {footErr}
            </p>
          )}
          {foot}
        </div>
      )}
    </aside>
  );
}

function Description({ html }: { html: string }) {
  const paras = useMemo(() => htmlToParagraphs(html), [html]);
  if (!paras.length) return null;
  return (
    <details className="mdl-details">
      <summary>Description</summary>
      {paras.map((p, i) => (
        <p key={i} className="mdl-small">
          {p}
        </p>
      ))}
    </details>
  );
}

/** MakerWorld print reviews, fetched only when opened (one site request a page). */
function Reviews({ site, id, count }: { site: Site; id: string; count: number }) {
  const [items, setItems] = useState<ModelReview[] | null>(null);
  const [next, setNext] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const load = (cursor: string | null) =>
    modelsApi.reviews(site, id, cursor).then(
      (p) => {
        setItems((prev) => [...(cursor ? (prev ?? []) : []), ...p.items]);
        setNext(p.next);
      },
      (e) => setErr(errText(e)),
    );
  return (
    <details className="mdl-details" onToggle={(e) => (e.currentTarget as HTMLDetailsElement).open && items === null && void load(null)}>
      <summary>Reviews ({compact(count)})</summary>
      {err && <p className="mdl-note mdl-note--bad">{err}</p>}
      {items === null && !err && <p className="mdl-muted mdl-small">Loading…</p>}
      {items?.map((r) => (
        <div key={r.id} className="mdl-review">
          <div className="mdl-variant__top">
            <strong>{r.author.name}</strong>
            <span className="mdl-mono">{r.stars != null ? "★".repeat(r.stars) + "☆".repeat(Math.max(0, 5 - r.stars)) : ""}</span>
          </div>
          {r.variant_title && <div className="mdl-label">PROFILE: {r.variant_title}</div>}
          {r.text && <p className="mdl-small">{r.text}</p>}
        </div>
      ))}
      {next && (
        <Button variant="small" onClick={() => void load(next)}>
          Load more
        </Button>
      )}
    </details>
  );
}
