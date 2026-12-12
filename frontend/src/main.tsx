import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./design/tokens.css";
import "./theme/theme.css";
import "./theme/fonts";
import "./ui/ui.css";
import "./ui/phone.css";
import "./ui/layout.css";
import "./ui/page.css";
import App from "./App";
import NativeUiWindow, { nativeUiParams } from "./nativeUi/NativeUiWindow";
import { initUserTheme } from "./theme/userTheme";

// Apply appearance from localStorage synchronously before React renders to
// prevent a flash of the default (Fieldwork light) scheme.  The defaults here
// must match the defaults in useAppearance.ts.
const root = document.documentElement;
root.setAttribute(
  "data-fw-theme",
  localStorage.getItem("fw-theme") ?? "fieldwork"
);
root.setAttribute(
  "data-fw-mode",
  localStorage.getItem("fw-mode") ?? "dark"
);

// User theme file + custom.css (Settings → Appearance), after the scheme.
initUserTheme();

const container = document.getElementById("root");
if (!container) throw new Error("Root element #root not found");

// A desktop native-UI popup window loads this same page with ?window=native-ui.
const nativeUi = nativeUiParams(window.location.search);

createRoot(container).render(
  <StrictMode>
    {nativeUi ? <NativeUiWindow params={nativeUi} /> : <App />}
  </StrictMode>
);
