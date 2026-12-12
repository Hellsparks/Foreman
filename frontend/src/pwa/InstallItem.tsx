/** The "Install Foreman" row in Settings on a phone. Dismissible, never a popup. */
import { dismissInstall, promptInstall, useInstallOffer } from "./install";
import "./pwa.css";

export default function InstallItem() {
  const offer = useInstallOffer();
  if (!offer) return null;
  return (
    <section className="pwa-install" aria-label="Install Foreman">
      <div className="pwa-install__text">
        <strong>Install Foreman</strong>
        <span>
          {offer === "ios" && "Share → Add to Home Screen. "}
          {offer === "insecure" ? "Needs HTTPS or localhost; built-in HTTPS comes later." : "Needs HTTPS or localhost."}
        </span>
      </div>
      {offer === "prompt" && (
        <button type="button" className="fw-button" onClick={() => void promptInstall()}>
          Install
        </button>
      )}
      <button type="button" className="pwa-install__dismiss" aria-label="Dismiss install hint" onClick={dismissInstall}>
        ✕
      </button>
    </section>
  );
}
