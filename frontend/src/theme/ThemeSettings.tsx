/**
 * Settings → Appearance: skins (saved theme files with their CSS, plus the built-in
 * slicer skins), export, custom.css, longest labels.
 *
 * Saved skins live on the server (api/themes.ts), so a skin imported once is there for
 * every browser and the desktop app; picking one applies it here and keeps a copy in this
 * browser so it shows before the server answers.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { Button, Checkbox, ColourField, Radio, SectionLabel } from "../ui";
import { saveBlob } from "../api/client";
import { themesApi, type SavedSkin } from "../api/themes";
import {
  applyTheme,
  contrastWarnings,
  cssProblem,
  customCssEnabled,
  effectiveMode,
  exportCurrent,
  hasTabularFigures,
  parseTheme,
  registerFonts,
  savedTheme,
  savedThemeId,
  saveTheme,
  schemeValue,
  setCustomCss,
  tokensFor,
  type ThemeMode,
  type UserTheme,
} from "./userTheme";
import { BUILTIN_SKINS, isBuiltin } from "./skins";
import {
  ACCENT_PRESETS,
  BACKGROUND_PRESETS,
  COLOURABLE,
  STANDARD_ID,
  coloured,
  saveColours,
  savedColours,
  type SkinColours,
} from "./skinColours";
import { announceThemeApplied } from "./events";
import { unavailableFonts } from "./fonts";
import LongestLabels from "./LongestLabels";
import "./theme-settings.css";

/** The mode on screen now (the owner's choice unless the theme insists). */
function currentMode(theme: UserTheme | null): ThemeMode {
  const chosen: ThemeMode = localStorage.getItem("fw-mode") === "light" ? "light" : "dark";
  return effectiveMode(chosen, theme);
}

/** Contrast, tabular-figure and missing-font warnings for an applied theme (the mode on screen). */
export async function themeWarnings(theme: UserTheme): Promise<string[]> {
  const failed = await registerFonts(theme.fonts);
  const warnings = failed.map(
    (f) => `Font file "${f}" did not load. Put it in the data folder under fonts/ (falls back to the next font in the list).`,
  );
  const unknown = unavailableFonts(theme.tokens, (theme.fonts ?? []).map((f) => f.family));
  if (unknown.length) {
    warnings.push(
      `Fonts not bundled with Foreman and not declared by the theme: ${unknown.join(", ")}. They show only if the system has them.`,
    );
  }
  const mode = currentMode(theme);
  const perMode = theme.light || theme.dark;
  warnings.push(...contrastWarnings(tokensFor(theme, mode), schemeValue).map((w) => (perMode ? `${mode} mode: ${w}` : w)));
  const mono = theme.tokens["--fw-font-mono"];
  if (mono) {
    await document.fonts.ready;
    if (!hasTabularFigures(mono)) {
      warnings.push(
        "The mono font has no tabular figures: temperatures and weights will jitter as they update.",
      );
    }
  }
  return warnings;
}

const slugOf = (name: string) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "theme";

function download(theme: UserTheme) {
  saveBlob(new Blob([JSON.stringify(theme, null, 2) + "\n"], { type: "application/json" }), `${slugOf(theme.name)}.json`);
}

/** A saved skin as a theme, or null when it no longer parses (then it isn't offered). */
function asTheme(s: SavedSkin): UserTheme | null {
  const r = parseTheme(JSON.stringify(s.theme));
  return r.ok ? r.theme : null;
}

/** A skin that takes your colours, without them (null = the standard look). */
const plainSkin = (key: string) => BUILTIN_SKINS.find((b) => b.id === key)?.theme ?? null;

/** Three dots: background, accent, text, in the mode on screen. */
function Preview({ theme }: { theme: UserTheme | null }) {
  const t = theme ? tokensFor(theme, currentMode(theme)) : {};
  const dot = (token: string) => (
    <span className="ths__dot" style={{ background: t[token] ?? schemeValue(token) }} aria-hidden="true" />
  );
  return (
    <span className="ths__preview">
      {dot("--fw-background")}
      {dot("--fw-accent-hover")}
      {dot("--fw-text")}
    </span>
  );
}

interface Row {
  id: string | null;
  theme: UserTheme | null;
  builtin: boolean;
  /** Where this skin's own colours are kept; absent = it takes none. */
  colourKey?: string;
}

/** Redraw when the scheme or light/dark changes: swatches show what is on screen. */
function useAppearanceTick() {
  const [, tick] = useState(0);
  useEffect(() => {
    const seen = new MutationObserver(() => tick((n) => n + 1));
    seen.observe(document.documentElement, { attributes: true, attributeFilter: ["data-fw-theme", "data-fw-mode"] });
    return () => seen.disconnect();
  }, []);
}

/** Your own accent and background on the skin in use. */
function SkinColourRow({ theme, name, colours, onChange, onCommit }: {
  theme: UserTheme | null;
  name: string;
  colours: SkinColours;
  onChange: (c: SkinColours) => void;
  onCommit: (c: SkinColours) => void;
}) {
  // Not picked yet: the colour on screen now.
  const onScreen = (token: string) => (theme && tokensFor(theme, currentMode(theme))[token]) || schemeValue(token);
  const field = (part: keyof SkinColours, label: string, token: string, presets: string[]) => (
    <span className="ths__colour">
      <ColourField
        aria-label={`${name} ${label.toLowerCase()}`}
        value={colours[part] ?? onScreen(token)}
        presets={presets}
        onChange={(hex) => onChange({ ...colours, [part]: hex })}
        onCommit={(hex) => onCommit({ ...colours, [part]: hex })}
      />
      <span>{label}</span>
    </span>
  );
  return (
    <div className="ths__colours" role="group" aria-label={`${name} colours`}>
      {field("accent", "Accent", "--fw-accent-hover", ACCENT_PRESETS)}
      {field("background", "Background", "--fw-background", BACKGROUND_PRESETS)}
      {(colours.accent || colours.background) && (
        <Button variant="small" onClick={() => onCommit({})} aria-label={`Reset ${name} colours`}>
          Reset
        </Button>
      )}
      <p className="ths__help ths__colours-help">
        One pick does light and dark: each gets a shade that keeps text and buttons readable. Kept in this browser; Duplicate saves
        it as a skin for all of them.
      </p>
    </div>
  );
}

export default function ThemeSettings() {
  const [active, setActive] = useState<string | null>(savedThemeId);
  const [current, setCurrent] = useState<UserTheme | null>(savedTheme);
  const [saved, setSaved] = useState<{ id: string; theme: UserTheme }[]>([]);
  const [listError, setListError] = useState<string | null>(null);
  const [errors, setErrors] = useState<string[]>([]);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [customCss, setCustomCssState] = useState(customCssEnabled);
  const [showLabels, setShowLabels] = useState(false);
  const [colours, setColours] = useState<Record<string, SkinColours>>(() => Object.fromEntries(COLOURABLE.map((k) => [k, savedColours(k)])));
  const fileRef = useRef<HTMLInputElement>(null);
  useAppearanceTick();

  const load = useCallback(async () => {
    try {
      const list = await themesApi.list();
      const ok = list.flatMap((s) => {
        const theme = asTheme(s);
        return theme ? [{ id: s.id, theme }] : [];
      });
      setSaved(ok);
      setListError(null);
      return ok;
    } catch (e) {
      setListError(e instanceof Error ? e.message : String(e));
      return null;
    }
  }, []);

  // First visit after the update: a theme applied here before skins were saved goes into the list once.
  useEffect(() => {
    void (async () => {
      const list = await load();
      const theme = savedTheme();
      if (!list || !theme || savedThemeId()) return;
      const same = list.find((s) => JSON.stringify(s.theme) === JSON.stringify(theme));
      try {
        const id = same?.id ?? (await themesApi.create(theme)).id;
        saveTheme(theme, id);
        setActive(id);
        if (!same) await load();
      } catch {
        /* stays applied in this browser; the list shows it as unsaved */
      }
    })();
  }, [load]);

  const apply = async (theme: UserTheme | null, id: string | null) => {
    setErrors([]);
    setWarnings([]);
    setNotice(null);
    applyTheme(theme);
    saveTheme(theme, id);
    if (!theme) void registerFonts([]);
    setCurrent(theme);
    setActive(id);
    announceThemeApplied();
    if (theme) {
      setWarnings(await themeWarnings(theme));
      announceThemeApplied(); // again, now that fonts are in
    }
  };

  /** Your colours on a built-in skin. While dragging (`done` false) only the page follows. */
  const recolour = (key: string, next: SkinColours, done: boolean) => {
    setColours((all) => ({ ...all, [key]: next }));
    saveColours(key, next);
    const theme = coloured(plainSkin(key), next);
    const id = theme ? key : null;
    if (done) return void apply(theme, id);
    applyTheme(theme);
    saveTheme(theme, id);
    setCurrent(theme);
    setActive(id);
  };

  const importFiles = async (files: File[]) => {
    setErrors([]);
    setWarnings([]);
    setNotice(null);
    const json = files.find((f) => /\.json$/i.test(f.name) || f.type === "application/json");
    const cssFile = files.find((f) => /\.css$/i.test(f.name));
    if (!json) {
      setErrors(["Pick a theme .json file (and optionally its .css)."]);
      return;
    }
    const raw = await json.text();
    let text = raw;
    if (cssFile) {
      const css = await cssFile.text();
      const problem = cssProblem(css);
      if (problem) {
        setErrors([`${cssFile.name}: ${problem}`]);
        return;
      }
      try {
        text = JSON.stringify({ ...JSON.parse(raw), css });
      } catch {
        /* parseTheme reports the bad JSON */
      }
    }
    const r = parseTheme(text);
    if (!r.ok) {
      setErrors(r.errors);
      return;
    }
    // Same name as a saved skin: this is a new version of it.
    const same = saved.find((s) => s.theme.name === r.theme.name);
    let id: string | null = null;
    let note: string;
    try {
      id = (same ? await themesApi.replace(same.id, r.theme) : await themesApi.create(r.theme)).id;
      note = same ? `Updated the saved skin "${r.theme.name}".` : `Saved "${r.theme.name}" to your skins.`;
      await load();
    } catch (e) {
      note = `Applied here, but not saved to your skins: ${e instanceof Error ? e.message : String(e)}`;
    }
    await apply(r.theme, id);
    setNotice(note);
  };

  const duplicate = async (theme: UserTheme) => {
    try {
      const copy = { ...theme, name: `${theme.name} copy`.slice(0, 80) };
      const s = await themesApi.create(copy);
      await load();
      setNotice(`Saved "${copy.name}". Export it to edit the file, then import it again to update it.`);
      return s;
    } catch (e) {
      setErrors([`Could not save a copy: ${e instanceof Error ? e.message : String(e)}`]);
      return null;
    }
  };

  const remove = async (id: string, name: string) => {
    try {
      await themesApi.remove(id);
      if (active === id) await apply(null, null);
      await load();
      setNotice(`Deleted "${name}".`);
    } catch (e) {
      setErrors([`Could not delete "${name}": ${e instanceof Error ? e.message : String(e)}`]);
    }
  };

  const standard = coloured(null, colours[STANDARD_ID]);
  const rows: Row[] = [
    { id: standard && STANDARD_ID, theme: standard, builtin: true, colourKey: STANDARD_ID },
    ...BUILTIN_SKINS.map((b) =>
      COLOURABLE.includes(b.id)
        ? { id: b.id, theme: coloured(b.theme, colours[b.id]), builtin: true, colourKey: b.id }
        : { id: b.id, theme: b.theme, builtin: true },
    ),
    ...saved.map((s) => ({ id: s.id, theme: s.theme, builtin: false })),
  ];
  // Applied here but in no list (not saved, or deleted elsewhere): still show it.
  const unlisted = current && !rows.some((r) => r.id !== null && r.id === active);
  const isActive = (r: Row) => (r.id === null ? !current : !!current && !unlisted && r.id === active);

  return (
    <div className="ths">
      <fieldset className="ths__group">
        <legend className="ths__legend">Skins</legend>
        <ul className="ths__skins" aria-label="Skins">
          {rows.map((r) => {
            const isStandard = r.colourKey === STANDARD_ID;
            const name = isStandard ? "Fieldwork (built in)" : r.theme!.name;
            const own = r.colourKey && (colours[r.colourKey].accent || colours[r.colourKey].background) ? "your colours" : null;
            const both = r.theme && (r.theme.light || r.theme.dark) ? "light + dark" : r.theme?.modes?.length === 1 ? `${r.theme.modes[0]} only` : null;
            return (
              <li key={r.colourKey ?? r.id} className="ths__skin" data-active={isActive(r) || undefined}>
                <Radio
                  name="fw-skin"
                  className="ths__pick"
                  checked={isActive(r)}
                  onChange={() => void apply(r.theme, r.id)}
                >
                  <Preview theme={r.theme} />
                  <span className="ths__skin-text">
                    <b>{name}</b>
                    <span className="ths__skin-meta">
                      {[isStandard ? "the scheme picked above" : r.builtin ? "built in" : "saved", both, r.theme?.css ? "custom CSS" : null, own]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                    {r.theme?.description && <span className="ths__skin-desc">{r.theme.description}</span>}
                  </span>
                </Radio>
                {r.theme && (
                  <span className="ths__skin-actions">
                    <Button variant="small" onClick={() => download(r.theme!)} aria-label={`Export ${name}`}>
                      Export
                    </Button>
                    {r.builtin ? (
                      <Button variant="small" onClick={() => void duplicate(r.theme!)} aria-label={`Duplicate ${name}`}>
                        Duplicate
                      </Button>
                    ) : (
                      <Button variant="small" onClick={() => void remove(r.id!, name)} aria-label={`Delete ${name}`}>
                        Delete
                      </Button>
                    )}
                  </span>
                )}
                {r.colourKey && isActive(r) && (
                  <SkinColourRow
                    theme={r.theme}
                    name={name}
                    colours={colours[r.colourKey]}
                    onChange={(c) => recolour(r.colourKey!, c, false)}
                    onCommit={(c) => recolour(r.colourKey!, c, true)}
                  />
                )}
              </li>
            );
          })}
          {unlisted && current && (
            <li className="ths__skin" data-active>
              <Radio name="fw-skin" className="ths__pick" checked onChange={() => undefined}>
                <Preview theme={current} />
                <span className="ths__skin-text">
                  <b>{current.name}</b>
                  <span className="ths__skin-meta">applied in this browser only, not in your saved skins</span>
                </span>
              </Radio>
              <span className="ths__skin-actions">
                <Button variant="small" onClick={() => download(current)}>
                  Export
                </Button>
              </span>
            </li>
          )}
        </ul>
        {listError && (
          <p className="ths__help" role="status">
            Saved skins could not be loaded ({listError}). Built-in skins still work.
          </p>
        )}
        <div className="ths__actions">
          <Button onClick={() => fileRef.current?.click()}>Import skin…</Button>
          <Button onClick={() => download(exportCurrent("My theme"))}>Export current</Button>
          <input
            ref={fileRef}
            type="file"
            accept=".json,application/json,.css,text/css"
            multiple
            hidden
            data-testid="theme-file"
            onChange={(e) => {
              const files = [...(e.target.files ?? [])];
              e.target.value = "";
              if (files.length) void importFiles(files);
            }}
          />
        </div>
        <p className="ths__help">
          A skin is a JSON file of token values (radius, spacing, control heights, body, mono and heading fonts,
          colours). Imported skins are saved on the server, so you can switch back and forth without importing
          again; importing one with the same name updates it. Colours for one mode go under <code>"light"</code> or{" "}
          <code>"dark"</code>; <code>"modes": ["dark"]</code> locks a skin to one mode. A skin can carry its own CSS
          in <code>"css"</code>, or pick its <code>.css</code> file together with the <code>.json</code>; it may not
          load anything from another site. Fonts: JetBrains Mono, Chakra Petch and Nunito come with Foreman; any other font
          needs a <code>.woff2</code> file in the server's data folder under <code>fonts/</code>, listed in the
          skin's <code>fonts</code>.
        </p>
        {notice && (
          <p className="ths__msg ths__msg--ok" role="status">
            {notice}
          </p>
        )}
        {errors.length > 0 && (
          <div className="ths__msg ths__msg--bad" role="alert">
            <b>Not imported:</b>
            <ul>{errors.map((e) => <li key={e}>{e}</li>)}</ul>
          </div>
        )}
        {warnings.length > 0 && (
          <div className="ths__msg ths__msg--warn" role="status">
            <b>Applied, with warnings:</b>
            <ul>{warnings.map((w) => <li key={w}>{w}</li>)}</ul>
          </div>
        )}
      </fieldset>

      <fieldset className="ths__group">
        <legend className="ths__legend">Data-folder custom CSS</legend>
        <Checkbox
          className="ths__check"
          checked={customCss}
          onChange={(on) => {
            setCustomCss(on);
            setCustomCssState(on);
            announceThemeApplied();
          }}
        >
          Load <code>custom.css</code> from the server's data folder
        </Checkbox>
        <p className="ths__help">
          Unsupported: it loads after the skin and its CSS, and can break any screen. Updates may change the class
          names it relies on. Turn it off here if something looks wrong. For CSS that belongs to one skin, put it in
          the skin instead.
        </p>
      </fieldset>

      <fieldset className="ths__group">
        <legend className="ths__legend">Longest labels</legend>
        <p className="ths__help">
          Renders the longest printer and filament names, the widest status chips and fixed-width buttons in
          the current theme, and flags anything that clips.
        </p>
        <div className="ths__actions">
          <Button aria-expanded={showLabels} onClick={() => setShowLabels((s) => !s)}>
            {showLabels ? "Hide check" : "Check longest labels"}
          </Button>
        </div>
        {showLabels && (
          <>
            <SectionLabel>Preview</SectionLabel>
            <LongestLabels />
          </>
        )}
      </fieldset>
    </div>
  );
}

export { isBuiltin };
