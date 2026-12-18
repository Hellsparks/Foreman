/**
 * Settings → Model sites (every person, doc 24 W6, W6b): their own sign-ins for the
 * Models section. A Bambu account for MakerWorld downloads, and an optional Printables
 * sign-in (the desktop app opens printables.com's own login; web and phone paste the
 * token). The desktop app also imports from Printables without one (W6d).
 * Only the person can see or use them; the server keeps only the token, encrypted.
 */
import { useCallback, useEffect, useState, type FormEvent } from "react";
import { PASTE_STEPS, printablesApi, type PrintablesStatus } from "../api/printables";
import BambuCloudSettings from "../integrations/BambuCloudSettings";
import { Button, StatusChip } from "../ui";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function ModelSitesSection() {
  return (
    <section aria-labelledby="model-sites-heading" className="set-model-sites">
      <h2 id="model-sites-heading" style={{ font: "500 18px/1.3 var(--fw-sans)", margin: "0 0 var(--fw-space-2)", letterSpacing: "-0.02em" }}>
        Model sites
      </h2>
      <p className="auth__hint" style={{ margin: "0 0 var(--fw-space-4)" }}>
        Your own sign-ins for downloading in Models. Only you can see or use them. Foreman keeps only the access
        token, encrypted; never your password.
      </p>
      <BambuCloudSettings personal />
      <PrintablesSignIn />
    </section>
  );
}

function expiry(s: PrintablesStatus): string | null {
  const at = s.sign_in?.expires_at;
  if (!at) return null;
  const mins = Math.round((Date.parse(at) - Date.now()) / 60000);
  if (mins <= 0) return "expired";
  if (mins < 60) return `${mins} min left`;
  const h = Math.floor(mins / 60);
  return `${h} h ${mins % 60} min left`;
}

function PrintablesSignIn() {
  const [status, setStatus] = useState<PrintablesStatus | null>(null);
  const [err, setErr] = useState("");
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    printablesApi.status().then(setStatus, (e) => setErr(errText(e)));
  }, []);
  useEffect(load, [load]);

  const run = async (fn: () => Promise<PrintablesStatus | null | void>) => {
    setBusy(true);
    setErr("");
    try {
      const next = await fn();
      if (next) setStatus(next);
      else load();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const paste = (e: FormEvent) => {
    e.preventDefault();
    void run(async () => {
      const s = await printablesApi.save(token.trim());
      setToken("");
      return s;
    });
  };

  const usable = !!status?.usable;
  const left = status ? expiry(status) : null;
  return (
    <div className="bc" style={{ marginTop: "var(--fw-space-6)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: "var(--fw-space-3)", flexWrap: "wrap" }}>
        <h3 className="auth__cap bc__cap" style={{ margin: 0 }}>
          Printables
        </h3>
        {status &&
          (usable ? (
            <StatusChip tone="ok" symbol="●" word={`Signed in${left ? ` · ${left}` : ""}`} />
          ) : status.sign_in ? (
            <StatusChip tone="warn" symbol="◐" word={status.sign_in.rejected_at ? "Printables refused the sign-in" : "Sign-in expired"} />
          ) : (
            <StatusChip tone="off" symbol="○" word="Not signed in" />
          ))}
      </div>
      <p className="auth__hint bc__intro">
        {usable
          ? "Printables imports use your sign-in. Sign-ins from printables.com last only a few hours; Foreman tells you, only you, when it runs out."
          : printablesApi.windowAvailable
            ? "Optional. Without a sign-in, the desktop app imports from Printables through a window where you press Download yourself. A sign-in lets Foreman download the files you pick directly."
            : "Optional. In a browser, importing from Printables needs a sign-in. The Foreman desktop app imports without one: you press Download on the Printables page it opens."}
      </p>
      {err && (
        <p className="auth__hint bc__err" role="alert">
          {err}
        </p>
      )}
      <div className="bc__actions">
        {printablesApi.windowAvailable && (
          <Button variant={usable ? "secondary" : "primary"} disabled={busy} onClick={() => void run(() => printablesApi.signInWithWindow())}>
            {usable ? "Sign in again" : "Sign in to Printables"}
          </Button>
        )}
        {status?.sign_in && (
          <Button variant="danger" disabled={busy} onClick={() => void run(() => printablesApi.signOut())}>
            Sign out
          </Button>
        )}
      </div>
      {printablesApi.windowAvailable && (
        <p className="auth__hint">Opens Printables' own sign-in in a private window. Foreman reads only the sign-in token, then closes the window and forgets it.</p>
      )}
      <details style={{ marginTop: "var(--fw-space-3)" }} open={!printablesApi.windowAvailable && !usable}>
        <summary style={{ cursor: "pointer", minHeight: 32, fontWeight: 600 }}>
          {printablesApi.windowAvailable ? "Or paste a token" : "Paste a token (web and phone)"}
        </summary>
        <ol className="auth__hint" style={{ paddingLeft: 20 }}>
          {PASTE_STEPS.map((s) => (
            <li key={s}>{s}</li>
          ))}
        </ol>
        <form className="bc__form" onSubmit={paste} autoComplete="off" style={{ display: "flex", gap: "var(--fw-space-2)", alignItems: "flex-end", flexWrap: "wrap", maxWidth: 640 }}>
          <label className="auth__field" style={{ flex: "1 1 260px" }}>
            <span>Printables token</span>
            <input className="auth__input auth__mono" type="password" spellCheck={false} value={token} onChange={(e) => setToken(e.target.value)} />
          </label>
          <Button type="submit" disabled={busy || token.trim() === ""}>
            {busy ? "Checking…" : "Check and save"}
          </Button>
        </form>
      </details>
    </div>
  );
}
