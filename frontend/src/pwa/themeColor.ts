/** Keeps <meta name="theme-color"> (the phone's status bar) on the active scheme's background. */
import { THEME_APPLIED_EVENT } from "../theme/events";

export function syncThemeColor(): void {
  const meta = document.querySelector('meta[name="theme-color"]');
  if (!meta) return;
  const root = document.documentElement;
  const apply = () => {
    const bg = getComputedStyle(root).getPropertyValue("--fw-background").trim();
    if (bg) meta.setAttribute("content", bg);
  };
  apply();
  new MutationObserver(apply).observe(root, {
    attributes: true,
    attributeFilter: ["data-fw-theme", "data-fw-mode", "style"],
  });
  window.addEventListener(THEME_APPLIED_EVENT, apply);
}
