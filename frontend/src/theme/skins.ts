/**
 * Built-in skins: Bubble (soft and round), and four that match the slicers Foreman works
 * next to. Each has light and dark colours plus a little CSS of its own. The slicers' colours come from each slicer's own open-source
 * theme files (named in the description), nudged only where a pair failed the contrast
 * checks in userTheme.ts. Names only, no logos: not affiliated with the slicers' makers.
 *
 * Built-ins can't be deleted or edited; "Duplicate" saves a copy to edit.
 */
import type { UserTheme } from "./userTheme";
import { BUBBLE_CSS } from "./bubbleCss";

export interface BuiltinSkin {
  id: `builtin:${string}`;
  theme: UserTheme;
}

const BODY = "system-ui, \"Segoe UI\", Arial, sans-serif";

const ROUND = "\"Nunito\", system-ui, \"Segoe UI\", Arial, sans-serif";

export const BUILTIN_SKINS: BuiltinSkin[] = [
  {
    id: "builtin:bubble",
    theme: {
      name: "Bubble",
      description: "Soft and round: pastel colours, pill buttons, floating cards and a rounded font.",
      tokens: {
        "--fw-radius": "14px",
        "--fw-radius-panel": "20px",
        "--fw-radius-overlay": "22px",
        "--fw-radius-item": "12px",
        "--fw-radius-chip": "999px",
        "--fw-font-body": ROUND,
        "--fw-font-mono": ROUND,
      },
      light: {
        "--fw-background": "#F1F3FC",
        "--fw-surface": "#E6EAF9",
        "--fw-raised": "#FFFFFF",
        "--fw-text": "#3A3F5C",
        "--fw-muted": "#5C6284",
        "--fw-border": "#D9DEF3",
        "--fw-accent": "#5C6BC8",
        "--fw-accent-hover": "#5C6BC8",
        "--fw-on-accent": "#FFFFFF",
        "--fw-button-hover": "#4C5AB4",
        "--fw-focus": "#5C6BC8",
        "--fw-success": "#2C7257",
        "--fw-warning": "#855514",
        "--fw-danger": "#B03A5B",
        "--fw-info": "#3A67A8",
        "--fw-success-bg": "#DDF4E9",
        "--fw-warning-bg": "#FDEFD3",
        "--fw-danger-bg": "#FCE4EA",
        "--fw-info-bg": "#E0ECFC",
      },
      dark: {
        "--fw-background": "#1F2133",
        "--fw-surface": "#282B41",
        "--fw-raised": "#303450",
        "--fw-text": "#E8EAF8",
        "--fw-muted": "#AEB4D4",
        "--fw-border": "#434867",
        "--fw-accent": "#A9B6FA",
        "--fw-accent-hover": "#A9B6FA",
        "--fw-on-accent": "#232743",
        "--fw-button-hover": "#C2CBFF",
        "--fw-focus": "#C2CBFF",
        "--fw-success": "#A3E3C6",
        "--fw-warning": "#F8D79B",
        "--fw-danger": "#FFB3C4",
        "--fw-info": "#A8D0FA",
        "--fw-success-bg": "#294A46",
        "--fw-warning-bg": "#4A4138",
        "--fw-danger-bg": "#50344A",
        "--fw-info-bg": "#2D4468",
      },
      css: BUBBLE_CSS,
    },
  },
  {
    id: "builtin:orca",
    theme: {
      name: "Orca-style",
      description: "OrcaSlicer's palette: teal accent, slate tab bar, soft corners. Colours from OrcaSlicer's StateColor.cpp.",
      tokens: { "--fw-radius": "4px", "--fw-font-body": BODY },
      light: {
        "--fw-background": "#F8F8F8",
        "--fw-surface": "#F1F1F1",
        "--fw-raised": "#FFFFFF",
        "--fw-text": "#262E30",
        "--fw-muted": "#5E5E5E",
        "--fw-border": "#DBDBDB",
        "--fw-accent": "#009688",
        "--fw-accent-hover": "#00675B",
        "--fw-on-accent": "#FFFFFF",
        "--fw-button-hover": "#004D44",
        "--fw-focus": "#00675B",
        "--fw-success": "#00675B",
        "--fw-warning": "#A34700",
        "--fw-danger": "#B71C1C",
        "--fw-info": "#1A62B0",
        "--fw-success-bg": "#E5F0EE",
        "--fw-warning-bg": "#FFF1E5",
        "--fw-danger-bg": "#FDECEC",
        "--fw-info-bg": "#E8F2FC",
      },
      dark: {
        "--fw-background": "#2D2D31",
        "--fw-surface": "#242428",
        "--fw-raised": "#36363C",
        "--fw-text": "#EFEFF0",
        "--fw-muted": "#B3B3B5",
        "--fw-border": "#4A4A51",
        "--fw-accent": "#26A69A",
        "--fw-accent-hover": "#26A69A",
        "--fw-on-accent": "#0F1F1D",
        "--fw-button-hover": "#4DB6AC",
        "--fw-focus": "#26A69A",
        "--fw-success": "#7FD3C9",
        "--fw-warning": "#FFAA66",
        "--fw-danger": "#FF8A8A",
        "--fw-info": "#8CC4F5",
        "--fw-success-bg": "#223C3C",
        "--fw-warning-bg": "#3E2E22",
        "--fw-danger-bg": "#45262A",
        "--fw-info-bg": "#22313F",
      },
      css: `/* Orca-style: slate tab bar (light mode), teal selection, soft corners. */
[data-fw-mode="light"] .topbar {
  --fw-background: #3B4446;
  --fw-raised: #4A5456;
  --fw-surface: #323A3D;
  --fw-text: #EFEFF0;
  --fw-muted: #C3C7C8;
  --fw-border: #2C3335;
}
.rail__link[aria-current="page"] { color: var(--fw-accent-hover); }
.ui-btn, .ui-select, .ui-input { border-radius: 4px; }
`,
    },
  },
  {
    id: "builtin:bambu",
    theme: {
      name: "Bambu-style",
      description: "Bambu Studio's palette: green accent, rounded buttons, light grey panels. Colours from Bambu Studio's StateColor.hpp/.cpp.",
      tokens: { "--fw-radius": "6px", "--fw-font-body": BODY },
      light: {
        "--fw-background": "#F8F8F8",
        "--fw-surface": "#F1F1F1",
        "--fw-raised": "#FFFFFF",
        "--fw-text": "#262E30",
        "--fw-muted": "#5E5E5E",
        "--fw-border": "#E8E8E8",
        "--fw-accent": "#00AE42",
        "--fw-accent-hover": "#1B8844",
        "--fw-on-accent": "#FFFFFF",
        "--fw-button-hover": "#156B35",
        "--fw-focus": "#0078D4",
        "--fw-success": "#1B7A3E",
        "--fw-warning": "#A34700",
        "--fw-danger": "#D01B1B",
        "--fw-info": "#0067B8",
        "--fw-success-bg": "#EDFAF2",
        "--fw-warning-bg": "#FFF1E5",
        "--fw-danger-bg": "#FDECEC",
        "--fw-info-bg": "#E8F2FC",
      },
      dark: {
        "--fw-background": "#2D2D31",
        "--fw-surface": "#242428",
        "--fw-raised": "#36363C",
        "--fw-text": "#EFEFF0",
        "--fw-muted": "#B7B7BB",
        "--fw-border": "#4C4C55",
        "--fw-accent": "#21A452",
        "--fw-accent-hover": "#37B865",
        "--fw-on-accent": "#10201A",
        "--fw-button-hover": "#5CC985",
        "--fw-focus": "#479EF5",
        "--fw-success": "#6FD394",
        "--fw-warning": "#FFA366",
        "--fw-danger": "#FF8A94",
        "--fw-info": "#8EC3F8",
        "--fw-success-bg": "#1F3529",
        "--fw-warning-bg": "#3E2E22",
        "--fw-danger-bg": "#45262A",
        "--fw-info-bg": "#22313F",
      },
      css: `/* Bambu-style: green accent, pill buttons, green tint on the selected page. */
.ui-btn { border-radius: 999px; }
.rail__link[aria-current="page"] { background: var(--fw-success-bg); }
.ui-select, .ui-input { border-radius: 6px; }
`,
    },
  },
  {
    id: "builtin:prusa",
    theme: {
      name: "Prusa-style",
      description: "PrusaSlicer's palette: orange accent on grey, square corners. Colours from PrusaSlicer's WidgetsConfig.cpp.",
      tokens: { "--fw-radius": "2px", "--fw-font-body": BODY },
      light: {
        "--fw-background": "#EAEAEA",
        "--fw-surface": "#DEDEDE",
        "--fw-raised": "#F7F7F7",
        "--fw-text": "#0C0C0C",
        "--fw-muted": "#545454",
        "--fw-border": "#C4C4C4",
        "--fw-accent": "#ED6B21",
        "--fw-accent-hover": "#CB3D00",
        "--fw-on-accent": "#FFFFFF",
        "--fw-button-hover": "#A33100",
        "--fw-focus": "#3B5998",
        "--fw-success": "#15702F",
        "--fw-warning": "#8A5A00",
        "--fw-danger": "#C21807",
        "--fw-info": "#2E4A7D",
        "--fw-success-bg": "#E1F2E5",
        "--fw-warning-bg": "#F7EBD2",
        "--fw-danger-bg": "#F9E0DC",
        "--fw-info-bg": "#DCE3EE",
      },
      dark: {
        "--fw-background": "#2B2B2B",
        "--fw-surface": "#232323",
        "--fw-raised": "#363636",
        "--fw-text": "#FAFAFA",
        "--fw-muted": "#B4B4B4",
        "--fw-border": "#4E4E4E",
        "--fw-accent": "#FD6F28",
        "--fw-accent-hover": "#FD6F28",
        "--fw-on-accent": "#1A1A1A",
        "--fw-button-hover": "#FFB564",
        "--fw-focus": "#FFB564",
        "--fw-success": "#73DC67",
        "--fw-warning": "#FFDC00",
        "--fw-danger": "#FF7A6B",
        "--fw-info": "#9EB7E0",
        "--fw-success-bg": "#233A22",
        "--fw-warning-bg": "#3D3820",
        "--fw-danger-bg": "#45262A",
        "--fw-info-bg": "#2C3442",
      },
      css: `/* Prusa-style: orange marks the selected page and the primary action. */
.rail__link[aria-current="page"] { color: var(--fw-accent-hover); }
.rail__link[aria-current="page"] .rail__icon { color: var(--fw-accent); }
[data-fw-mode="light"] .rail { background: var(--fw-raised); }
`,
    },
  },
  {
    id: "builtin:cura",
    theme: {
      name: "Cura-style",
      description: "UltiMaker Cura's palette: blue accent, navy header bar. Colours from Cura's cura-light and cura-dark theme.json.",
      tokens: { "--fw-radius": "4px", "--fw-font-body": BODY },
      light: {
        "--fw-background": "#FAFAFA",
        "--fw-surface": "#F3F3F3",
        "--fw-raised": "#FFFFFF",
        "--fw-text": "#000E1A",
        "--fw-muted": "#5C5C5C",
        "--fw-border": "#D4D4D4",
        "--fw-accent": "#196EF0",
        "--fw-accent-hover": "#196EF0",
        "--fw-on-accent": "#FFFFFF",
        "--fw-button-hover": "#10469C",
        "--fw-focus": "#10469C",
        "--fw-success": "#1C7F39",
        "--fw-warning": "#9A4B0F",
        "--fw-danger": "#C41A23",
        "--fw-info": "#10469C",
        "--fw-success-bg": "#E9F5ED",
        "--fw-warning-bg": "#FFEBDD",
        "--fw-danger-bg": "#FBE8E9",
        "--fw-info-bg": "#E8F0FD",
      },
      dark: {
        "--fw-background": "#1F1F20",
        "--fw-surface": "#171717",
        "--fw-raised": "#39393A",
        "--fw-text": "#FFFFFF",
        "--fw-muted": "#C3C3C4",
        "--fw-border": "#555557",
        "--fw-accent": "#196EF0",
        "--fw-accent-hover": "#196EF0",
        "--fw-on-accent": "#FFFFFF",
        "--fw-button-hover": "#10469C",
        "--fw-focus": "#9CC3FF",
        "--fw-success": "#6CCB86",
        "--fw-warning": "#FDD13A",
        "--fw-danger": "#FF8A90",
        "--fw-info": "#9CC3FF",
        "--fw-success-bg": "#1F2C24",
        "--fw-warning-bg": "#403A24",
        "--fw-danger-bg": "#3B1F21",
        "--fw-info-bg": "#1E2A40",
      },
      css: `/* Cura-style: navy header bar, blue primary buttons, white panels. */
[data-fw-mode="light"] .topbar {
  --fw-background: #08073F;
  --fw-raised: #1A1960;
  --fw-surface: #13125A;
  --fw-text: #FFFFFF;
  --fw-muted: #C8CBE0;
  --fw-border: #1E1D5C;
}
[data-fw-mode="dark"] .topbar { --fw-background: #171717; }
.rail__link[aria-current="page"] { background: var(--fw-info-bg); }
[data-fw-mode="light"] .rail { background: var(--fw-raised); }
`,
    },
  },
];

export const isBuiltin = (id: string | null | undefined): boolean => !!id?.startsWith("builtin:");
