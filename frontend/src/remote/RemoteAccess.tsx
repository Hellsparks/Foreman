/**
 * Settings → Remote access: reach Foreman from the phone over HTTPS with
 * Tailscale Serve. The page only reads and explains; the owner runs the
 * commands.
 */
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { remoteApi, type RemoteAccess as Overview, type RemoteCheck } from "../api/remote";
import { Button, ExternalLink, StatusChip, type Tone } from "../ui";
import "./remote.css";

export const DOWNLOAD_URL = "https://tailscale.com/download";
export const DNS_ADMIN_URL = "https://login.tailscale.com/admin/dns";
export const SERVE_DOCS_URL = "https://tailscale.com/docs/features/tailscale-serve";

const STATES: Record<Overview["state"], { tone: Tone; symbol: string; word: string; next: string }> = {
  running: { tone: "ok", symbol: "✓", word: "Connected", next: "" },
  missing: { tone: "off", symbol: "○", word: "Not installed", next: "Install Tailscale on this machine (step 1)." },
  stopped: { tone: "warn", symbol: "‖", word: "Not running", next: "Start Tailscale on this machine, then refresh." },
  needs_login: { tone: "warn", symbol: "‖", word: "Signed out", next: "Sign in to Tailscale on this machine, then refresh." },
  needs_approval: {
    tone: "warn",
    symbol: "‖",
    word: "Waiting for approval",
    next: "Approve this machine in the Tailscale admin console, then refresh.",
  },
  error: { tone: "bad", symbol: "✖", word: "Can't read Tailscale", next: "" },
};

/** `https://farm.ts.net:8443/docs`: where something already published answers. */
function servedAt(name: string | null, e: Overview["serving"][number]): string {
  const port = e.port === 443 ? "" : `:${e.port}`;
  return e.target.startsWith("tcp://") ? `${name ?? "this machine"}${port}` : `https://${name ?? "this machine"}${port}${e.path === "/" ? "" : e.path}`;
}

/** Also works over plain HTTP on the LAN, where `navigator.clipboard` is missing. */
function CopyRow({ text, label }: { text: string; label: string }) {
  const [state, setState] = useState<"idle" | "copied" | "selected">("idle");
  const code = useRef<HTMLElement>(null);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setState("copied");
      return;
    } catch {
      /* no clipboard here: select the text and try the old way */
    }
    const sel = window.getSelection();
    if (!code.current || !sel) return;
    const range = document.createRange();
    range.selectNodeContents(code.current);
    sel.removeAllRanges();
    sel.addRange(range);
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
    setState(ok ? "copied" : "selected");
  };

  return (
    <div className="remote__copy">
      <code ref={code}>{text}</code>
      <Button variant="small" onClick={() => void copy()} aria-label={`Copy ${label}`}>
        {state === "copied" ? "Copied" : state === "selected" ? "Selected" : "Copy"}
      </Button>
    </div>
  );
}

function Step({ n, title, children }: { n: number; title: string; children: ReactNode }) {
  return (
    <li className="remote__step">
      <h3 className="remote__step-title">
        <span className="remote__num" aria-hidden="true">
          {n}
        </span>
        {title}
      </h3>
      {children}
    </li>
  );
}

export default function RemoteAccess() {
  const [info, setInfo] = useState<Overview | null>(null);
  const [error, setError] = useState("");
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<RemoteCheck | null>(null);

  const load = useCallback(async () => {
    setError("");
    try {
      setInfo(await remoteApi.overview());
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const check = async () => {
    setChecking(true);
    setResult(null);
    try {
      setResult(await remoteApi.check());
      await load();
    } catch (e) {
      setResult({ ok: false, url: null, message: e instanceof Error ? e.message : String(e) });
    } finally {
      setChecking(false);
    }
  };

  const state = info ? STATES[info.state] : null;
  const secure = window.location.protocol === "https:";

  return (
    <section aria-labelledby="remote-heading" className="remote">
      <h2 id="remote-heading" className="remote__heading">
        Remote access
      </h2>
      <p className="remote__hint">
        Open Foreman on your phone from anywhere, over HTTPS, with Tailscale. Only devices signed in to your Tailscale
        network can reach it, and Foreman still asks them to sign in.
      </p>

      {error && (
        <p className="remote__error" role="alert">
          {error}
        </p>
      )}

      <div className="remote__status">
        <div className="remote__status-head">
          <b>Tailscale on the Foreman machine</b>
          {state ? (
            <StatusChip tone={state.tone} symbol={state.symbol} word={state.word} />
          ) : (
            <span className="remote__hint">{error ? "" : "Looking…"}</span>
          )}
          <Button variant="small" onClick={() => void load()}>
            Refresh
          </Button>
        </div>
        {state?.next && <p className="remote__hint">{state.next}</p>}
        {info?.detail && <p className="remote__hint remote__mono">{info.detail}</p>}
        {info?.dns_name && (
          <dl className="remote__facts">
            <dt>Machine name</dt>
            <dd>{info.dns_name}</dd>
            {info.tailnet && (
              <>
                <dt>Tailnet</dt>
                <dd>{info.tailnet}</dd>
              </>
            )}
          </dl>
        )}
        {info?.url && (
          <>
            <p className="remote__label">Address for your phone</p>
            <CopyRow text={info.url} label="address" />
          </>
        )}
        {secure && <p className="remote__hint">✓ This page is already on a secure (HTTPS) address.</p>}
      </div>

      <ol className="remote__steps">
        <Step n={1} title="Install Tailscale">
          <p>
            On the Foreman machine and on your phone, then sign in to the same account on both.{" "}
            <ExternalLink href={DOWNLOAD_URL}>Download Tailscale</ExternalLink>
          </p>
          <CopyRow text={DOWNLOAD_URL} label="download link" />
        </Step>
        <Step n={2} title="Turn on HTTPS certificates">
          <p>
            In the admin console's DNS page, turn on MagicDNS, then HTTPS Certificates.{" "}
            <ExternalLink href={DNS_ADMIN_URL}>Open the DNS page</ExternalLink>
          </p>
          {info?.state === "running" && (
            <p className="remote__hint" data-testid="certs">
              {info.https_certs ? "✓ Certificates are on for this machine." : "○ Certificates are not on yet."}
              {info.magic_dns ? "" : " MagicDNS is off."}
            </p>
          )}
        </Step>
        <Step n={3} title="Publish Foreman inside your tailnet">
          {info?.published ? (
            <p data-testid="published">
              ✓ Foreman is already published at <code className="remote__mono">{info.url}</code>. There is nothing to run.
            </p>
          ) : (
            <>
              <p>
                Run this on the Foreman machine. It stays set after a restart.{" "}
                <ExternalLink href={SERVE_DOCS_URL}>About Tailscale Serve</ExternalLink>
              </p>
              {info?.serve_command ? <CopyRow text={info.serve_command} label="serve command" /> : null}
            </>
          )}
          {info?.state === "running" && info.port_note && (
            <p className="remote__hint" data-testid="port-note">
              {info.port_note}
            </p>
          )}
          {info?.state === "running" && info.serving.length > 0 && (
            <>
              <p className="remote__label">Already published on this machine (this page never changes it)</p>
              <ul className="remote__serving" data-testid="serving">
                {info.serving.map((e) => (
                  <li key={`${e.port}${e.path}`}>
                    <code className="remote__mono">{servedAt(info.dns_name, e)}</code> → <code className="remote__mono">{e.target}</code>
                  </li>
                ))}
              </ul>
            </>
          )}
          <p className="remote__hint">On Linux, if it says access denied, run this once and try again:</p>
          <CopyRow text="sudo tailscale set --operator=$USER" label="operator command" />
          <p className="remote__hint">
            Use <code>serve</code>, not <code>funnel</code>: funnel would put Foreman on the public internet.
          </p>
        </Step>
        <Step n={4} title="Check it, then add it to your phone">
          <Button variant="primary" onClick={() => void check()} disabled={checking}>
            {checking ? "Checking…" : "Check"}
          </Button>
          {result && (
            <div className="remote__result" role="status">
              <StatusChip
                tone={result.ok ? "ok" : "bad"}
                symbol={result.ok ? "✓" : "✖"}
                word={result.ok ? "OK" : "Failed"}
              />
              <span>{result.message}</span>
            </div>
          )}
          <p className="remote__hint">
            The first check can take half a minute while the certificate is made. Then open the address on your phone,
            sign in, and add it to the home screen from the browser menu.
          </p>
        </Step>
      </ol>
    </section>
  );
}
