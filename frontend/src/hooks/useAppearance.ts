import { useCallback, useEffect, useState } from "react";
import { THEME_APPLIED_EVENT } from "../theme/events";
import { effectiveMode, lockedMode, lockedModeNote, savedTheme } from "../theme/userTheme";

export const THEMES = ["fieldwork", "vector", "foundry", "olive"] as const;
export const MODES = ["light", "dark"] as const;

export type Theme = (typeof THEMES)[number];
export type Mode = (typeof MODES)[number];

const DEFAULT_THEME: Theme = "fieldwork";
const DEFAULT_MODE: Mode = "dark";

function readTheme(): Theme {
  const v = localStorage.getItem("fw-theme");
  return THEMES.includes(v as Theme) ? (v as Theme) : DEFAULT_THEME;
}

function readMode(): Mode {
  const v = localStorage.getItem("fw-mode");
  return MODES.includes(v as Mode) ? (v as Mode) : DEFAULT_MODE;
}

/** What is on screen: the owner's mode, unless the user theme is dark/light only. */
function applyAppearance(theme: Theme, mode: Mode) {
  const root = document.documentElement;
  root.setAttribute("data-fw-theme", theme);
  root.setAttribute("data-fw-mode", effectiveMode(mode, savedTheme()));
}

/**
 * Manages theme scheme + light/dark mode, persisted to localStorage. `mode` is the
 * owner's choice (kept while a one-mode theme is on); `locked` is the mode the user
 * theme forces, and `lockedNote` the sentence to show instead of the toggle.
 */
export function useAppearance() {
  const [theme, setThemeState] = useState<Theme>(readTheme);
  const [mode, setModeState] = useState<Mode>(readMode);
  const [userTheme, setUserTheme] = useState(savedTheme);

  // A theme file was imported or removed: re-read it.
  useEffect(() => {
    const onApplied = () => setUserTheme(savedTheme());
    window.addEventListener(THEME_APPLIED_EVENT, onApplied);
    return () => window.removeEventListener(THEME_APPLIED_EVENT, onApplied);
  }, []);

  const setTheme = useCallback((next: Theme) => {
    setThemeState(next);
    applyAppearance(next, readMode());
    localStorage.setItem("fw-theme", next);
  }, []);

  const setMode = useCallback((next: Mode) => {
    setModeState(next);
    localStorage.setItem("fw-mode", next);
    applyAppearance(readTheme(), next);
  }, []);

  return {
    theme,
    mode,
    setTheme,
    setMode,
    locked: lockedMode(userTheme),
    lockedNote: lockedModeNote(userTheme),
  };
}
