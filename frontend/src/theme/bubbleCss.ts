/**
 * The Bubble skin's own CSS. Colours and corner radii are tokens (skins.ts) and reach every
 * component through theme/shape.css; this only adds what a token can't say: soft shadows
 * instead of hard frames, pill buttons, and room for round corners inside menus.
 */

const BUTTONS = [
  ".ui-btn", ".ui-icon-btn", ".ui-back-btn", ".ui-overflow-btn", ".topbar__btn", ".prj-btn", ".auth__btn", ".attn-btn", ".notify__btn",
  ".fil-btn", ".res-btn", ".cockpit-pbtn", ".svc-btn", ".jobs-btn", ".jobs-switch__btn", ".pf-btn", ".tl-btn", ".fleet-insp__btn",
  ".preset-btn", ".macro-btn", ".babystep-btn", ".printer-menu__btn", ".topbar__search-toggle",
  ".ui-page-head__more", ".ui-page-head__secondary", ".ui-page-head__primary", ".ui-filter-chip", ".ui-fbar__toggle", ".ui-toast__undo",
  ".cockpit-pchips__chip", ".pspools__chip", ".attn-chip", ".fb-button", ".webcam-bar__toggle", ".live-compact__btn", ".jog-btn",
  ".heater-row__off", ".jobs-card__more", ".fleet-card__menu-btn", ".fleet__form-submit", ".ui-empty__action", ".printer-config__save", ".pf-btn--primary", ".pf-btn--dashed",
  ".fil-close", ".fp-close", ".svc-insp__close", ".cmdk__close", ".attn-pop__close",
  ".ext-actions button", ".console-input button", ".printer-title__back", ".topbar__back",
].join(", ");
/** Buttons that say something with their colour keep it. */
const COLOURED = '[class*="--pri"], [class*="primary"], [class*="danger"], [class*="homed"], [class*="--flag"], .fil-selbar__go, .printer-config__save, .fleet__form-submit, .pf-btn--dashed,[aria-pressed="true"], [aria-checked="true"], [aria-selected="true"], [aria-current="page"]';
const FIELDS = [
  ".ui-input", ".ui-select", ".topbar__search", ".auth__input", ".console-input", ".fil-input", ".fp-input", ".fw-field", ".heater-row__input",
  ".lp__search", ".pf-input", ".prj-input", ".slx-input", ".ss-input", ".svc-input", ".tl-input",
  ".ui-fbar__field input", ".jh-search", ".jh-field input", ".sd-search", ".pfm-search",
].join(", ");
const SEGMENTS = ".fil-seg, .jh-seg__btn, .prj-seg, .svc-seg button, .cockpit-rate__btn, .slx-seg__opt, .step-btn, .ext-btn, .ui-fbar__chips .ui-fbar__chip";
const CARDS = [
  ".ui-panel", ".cockpit-card", ".cockpit-panel", ".live-panel", ".prj-sec", ".prj-card", ".tpl-card", ".fil-table-wrap", ".inv-tile", ".inv-sec",
  ".loc-card", ".jobs-card", ".jh-table-wrap", ".jh-kpi", ".jh-panel", ".svc-list", ".svc-box", ".tl-sec", ".tl-tile", ".mdl-card", ".su-card",
  ".ppl-row", ".attn-card", ".set-nav",
].join(", ");

export const BUBBLE_CSS = `/* Bubble: soft shadows, pill buttons, floating rows. */
html {
  --bub-tint: color-mix(in srgb, var(--fw-accent) 12%, transparent);
  --bub-tint-strong: color-mix(in srgb, var(--fw-accent) 22%, transparent);
  --bub-line: color-mix(in srgb, var(--fw-muted) 72%, var(--fw-raised));
  --fw-tracking-label: 0.03em;
}

/* Buttons: pills with a soft fill instead of an outline. */
html :is(${BUTTONS}) { border-radius: 999px; }
html :is(${BUTTONS}):not(${COLOURED}) { background: var(--bub-tint); border-color: transparent; }
html :is(${BUTTONS}):not(${COLOURED}, :disabled):hover { background: var(--bub-tint-strong); }
html :is(${BUTTONS})[class*="--primary"]:not(:disabled) { box-shadow: var(--bub-btn); }
html .fw-browser .fb-button { border-radius: 999px; }
html .fw-browser .fb-button:not(.fb-primary, [aria-pressed="true"]) { border-color: transparent; }
/* Buttons on the Config and Settings pages that carry their own style. */
html :is(.printer-config__cols, .set-section) button[style*="border-radius: var(--fw-radius);"] { border-radius: 999px !important; }

/* Rows of joined buttons: one pill. */
html :is(${SEGMENTS}):not(.nav-slot *):first-of-type { border-start-start-radius: 999px; border-end-start-radius: 999px; }
html :is(${SEGMENTS}):not(.nav-slot *):last-of-type { border-start-end-radius: 999px; border-end-end-radius: 999px; }
html :is(${SEGMENTS}):not(${COLOURED}, [class*="--on"], [class*="--active"]) { border-color: var(--bub-line); }

/* Spool fill: a soft bar; running low stays red. */
html .fil-bar { border-color: transparent; }
html .fil-bar__fill:not(.fil-bar__fill--low) { background: color-mix(in srgb, var(--fw-accent) 55%, var(--fw-surface)); }

/* Fields: a lighter edge (still 3:1 against the panel). */
html :is(${FIELDS}):not(:focus, :focus-within, [aria-invalid="true"]) { border-color: var(--bub-line); }
html .topbar__search { border-radius: 999px; padding-inline: 16px; }

/* Cards float. */
html :is(${CARDS}) { box-shadow: var(--bub-card); }
@media (max-width: 759px) { html .mdl-card { box-shadow: none; } }

/* Menus and lists: rows are pills inside the rounded box, not stripes across it. */
html .ui-menu__list, html .ui-select__list { padding: 6px; }
html .ui-menu__item { padding-inline: 12px; }
html .ui-menu__item--sub { padding-left: 24px; }
html .ui-menu__heading { padding-inline: 12px; }

/* "This one" is a tint. A bar down the edge bends around round corners. */
html :is(.slx-printer__opt[aria-current="true"], .slx-ss__opt[aria-current="true"], .slx-part--sel, .slx-row--changed, .su-choice--on, .cs-prow[aria-current="true"], .sd-row--focus, .set-choice[data-on]) { box-shadow: none; background: var(--bub-tint); }
html .cmdk__opt { border-left: 0; margin-inline: 8px; }
html .cmdk__opt--on { background: var(--bub-tint-strong); }
html :is(.cockpit-needs, .jobs-lane--fleet) { border-left-width: var(--fw-border-width); }
html :is(.res-pick, .sd-fix) { border-left: 0; border-radius: var(--fw-radius-item); background: var(--bub-tint); }
html .su-note { border-left: 0; border-radius: var(--fw-radius-item); }
/* A drawn run keeps its line's colour, as a small bar clear of the corners. */
html .res-item { position: relative; }
html .res-item[data-on] { box-shadow: none; }
html .res-item[data-on]::before { content: ""; position: absolute; left: 5px; top: 50%; width: 4px; height: 24px; margin-top: -12px; border-radius: 2px; background: var(--res-line); }

/* Library folders: solid and soft instead of outlined. */
html .fw-folder-back, html .fw-folder-back::before { border-color: transparent; background: color-mix(in srgb, var(--fw-accent) 62%, var(--fw-surface)); }
html .fw-folder-paper { border-color: transparent; }
html .fw-folder-front { border: 0; background: color-mix(in srgb, var(--fw-accent) 38%, var(--fw-raised)); box-shadow: var(--bub-card); }

/* Navigation: a filled pill marks where you are, instead of a bar on the edge. */
html .rail__link { margin: 2px 8px; padding: 0 10px; border-left: 0; border-radius: 14px; }
html .rail__link:hover { background: var(--bub-tint); }
html .rail__link[aria-current="page"] { background: var(--bub-tint-strong); }
html .set-nav { padding: 6px; }
html .set-nav__link { border: 0; border-radius: 14px; padding: 0 14px; }
html .set-nav__link + .set-nav__link { border-top: 0; }
html .set-nav__link:hover { background: var(--bub-tint); }
html .set-nav__link[aria-current="page"] { background: var(--bub-tint-strong); }
html .ths__skin[data-active] { box-shadow: none; background: var(--bub-tint); }

@media (max-width: 759px) {
  html .phone-nav { border-top: 0; box-shadow: 0 -4px 18px #0D0F1C1F; }
  html .phone-nav__btn { border-top: 0; border-radius: 18px; margin: 0 2px; }
  html .phone-nav__btn[aria-current="page"]:not(.phone-nav__btn--start) { background: var(--bub-tint-strong); }
  html .phone-nav__btn.phone-nav__btn--start { border-radius: 18px; margin: 0 4px; box-shadow: var(--bub-btn); }

  html .phone-sheet__list { padding: 6px 8px; }
  html :is(.phone-sheet__link, .ui-overflow-item) { border: 0; border-radius: 16px; }
  html .nav-slot .fw-browser-locations { border-radius: 16px; }
  html .phone-sheet__link[aria-current="page"] { background: var(--bub-tint-strong); }
  html .nav-slot [role="tablist"] > [role="tab"], html .nav-slot .prj-seg { border: 0; border-radius: 14px; }
  html .nav-slot [role="tablist"] > [role="tab"][aria-selected="true"] { background: var(--bub-tint-strong); }
}

html:root[data-fw-theme][data-fw-mode="light"] {
  --bub-card: 0 1px 2px #5C6BC814, 0 6px 18px #5C6BC814;
  --bub-btn: 0 2px 6px #5C6BC838;
  --fw-shadow-overlay: 0 4px 12px #3A3F5C1A, 0 18px 48px #3A3F5C29;
  --fw-scrim: #3A3F5C59;
}
html:root[data-fw-theme][data-fw-mode="dark"] {
  --bub-card: 0 1px 2px #0D0F1C33, 0 6px 18px #0D0F1C33;
  --bub-btn: 0 2px 8px #0D0F1C59;
  --fw-shadow-overlay: 0 4px 12px #0D0F1C59, 0 18px 48px #0D0F1C8C;
  --fw-scrim: #0D0F1C8C;
}

/* Code stays monospaced. */
code, pre, kbd, .console-output, .pf-editor, .pfm-editor, .pf-term, .code-area, .tl-code-inline, .mcp__snippet, .auth__mono {
  --fw-font-mono: "JetBrains Mono", ui-monospace, monospace;
  --fw-mono: "JetBrains Mono", ui-monospace, monospace;
}
`;
