/**
 * "Connect your slicer": the URL and key to paste into a slicer, the steps, and
 * the last file it sent. Used on a printer's Config tab (one printer) and in
 * Settings → Slicers (all of them).
 */
import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { api } from "../api/client";
import type { ApiKey } from "../api/types/ApiKey";
import type { SlicerOverview } from "../api/types/SlicerOverview";
import type { SlicerPrinter } from "../api/types/SlicerPrinter";
import { Button, relTime } from "../ui";
import "./slicer.css";

const POLL_MS = 5000;

/** Server addresses, the one this page was opened on first (it is known to work from here). */
export function orderUrls(urls: string[], here: string): string[] {
  const mine = urls.find((u) => u === here);
  return mine ? [mine, ...urls.filter((u) => u !== mine)] : urls;
}

function useSlicers(): { data: SlicerOverview | null; error: string } {
  const [data, setData] = useState<SlicerOverview | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    const load = () =>
      api
        .slicers()
        .then((d) => {
          if (!live) return;
          setData(d);
          setError("");
        })
        .catch((e: unknown) => live && setError(e instanceof Error ? e.message : String(e)));
    void load();
    const timer = window.setInterval(load, POLL_MS);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, []);
  return { data, error };
}

/** A read-only value with a Copy button. Plain http on the LAN has no clipboard: select instead. */
export function CopyField({ label, value }: { label: string; value: string }) {
  const [state, setState] = useState<"" | "copied" | "manual">("");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(value);
      setState("copied");
    } catch {
      setState("manual");
    }
  };
  return (
    <div className="slicer-copy">
      <label className="slicer-copy__label">
        {label}
        <input readOnly value={value} onFocus={(e) => e.currentTarget.select()} />
      </label>
      <Button onClick={copy} aria-label={`Copy ${label}`}>
        {state === "copied" ? "Copied" : "Copy"}
      </Button>
      {state === "manual" && (
        <span role="status" className="slicer-muted">
          Can't copy from here. Select the text and copy it.
        </span>
      )}
    </div>
  );
}

/**
 * Foreman keeps only a hash of a key, so an old one can't be shown again: list
 * the slicer keys by prefix and offer a new one.
 */
function SlicerKey() {
  const [keys, setKeys] = useState<ApiKey[] | null>(null);
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    api
      .listApiKeys()
      .then((all) => setKeys(all.filter((k) => k.name.startsWith("Slicer"))))
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  }, []);

  const make = async () => {
    setBusy(true);
    setError("");
    try {
      const res = await api.createApiKey("Slicer");
      setSecret(res.secret);
      setKeys((prev) => [res.key, ...(prev ?? [])]);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="slicer-key">
      {secret ? (
        <>
          <CopyField label="API key" value={secret} />
          <p className="slicer-muted">Shown once. Paste it into your slicer now.</p>
        </>
      ) : (
        <>
          {keys && keys.length > 0 && (
            <p className="slicer-muted">
              Slicer key already made: {keys.map((k) => `${k.name} (${k.prefix}…)`).join(", ")}. Foreman can't show it
              again. Make a new one if you don't have it; the old one keeps working.
            </p>
          )}
          <Button variant="primary" onClick={make} disabled={busy || keys === null}>
            {keys && keys.length > 0 ? "Make a new slicer key" : "Make a slicer key"}
          </Button>
        </>
      )}
      {error && (
        <p role="alert" className="slicer-error">
          {error}
        </p>
      )}
    </div>
  );
}

function Steps({ bambu, allowPrint }: { bambu: boolean | null; allowPrint: boolean }) {
  return (
    <>
      <h3 className="slicer-h3">OrcaSlicer</h3>
      <ol className="slicer-steps">
        {bambu !== false && (
          <li>
            {bambu === null && "Bambu printers: "}
            Edit the printer profile, turn on <b>Use 3rd-party print host</b> and <b>Use 3MF instead of G-code</b>.
          </li>
        )}
        <li>
          Open <b>Physical printer</b> (the connection button next to the printer).
        </li>
        <li>
          Host type <b>Octo/Klipper</b> (OctoPrint). Paste the URL and the API key.
        </li>
        <li>
          Press <b>Test</b>, then <b>OK</b>.
        </li>
      </ol>
      <dl className="slicer-sends">
        <dt>Upload</dt>
        <dd>The file goes to the Library, in "Slicer inbox".</dd>
        <dt>Upload and print</dt>
        <dd>
          {allowPrint ? (
            "The file joins this printer's queue. It is checked against the printer before it starts."
          ) : (
            <>
              Off now: the file is only stored. Turn on "Allow print from slicer" in{" "}
              <Link to="/settings/security">Security &amp; access</Link>.
            </>
          )}
        </dd>
      </dl>
    </>
  );
}

/** "Did it work?": the last file this printer's URL received. */
export function LastUpload({ printer, now }: { printer: SlicerPrinter; now?: number }) {
  const up = printer.last_upload;
  if (!up) {
    return (
      <p className="slicer-last slicer-muted">
        Nothing received yet. Upload a file from the slicer and it shows here.
      </p>
    );
  }
  return (
    <p className="slicer-last">
      <span className="slicer-last__ok">✓ Received</span> <b>{up.file}</b>{" "}
      <time dateTime={up.at} title={new Date(up.at).toLocaleString()}>
        {relTime(up.at, now)}
      </time>
      {up.queued && " · queued"}
      {up.note && <span className="slicer-last__note">{up.note}</span>}
    </p>
  );
}

function urlsFor(data: SlicerOverview, path: string): string[] {
  return orderUrls(data.urls, window.location.origin).map((u) => `${u}${path}`);
}

function PrinterUrl({ data, printer }: { data: SlicerOverview; printer: SlicerPrinter }) {
  const [main, ...others] = urlsFor(data, printer.path);
  if (!main) return <p className="slicer-muted">No network address found for this server.</p>;
  return (
    <>
      <CopyField label="URL" value={main} />
      {others.length > 0 && (
        <details className="slicer-others">
          <summary>Other addresses</summary>
          {others.map((u) => (
            <CopyField key={u} label="URL" value={u} />
          ))}
        </details>
      )}
    </>
  );
}

/** One printer, for its Config tab. */
export default function ConnectSlicer({ printerId, bambu }: { printerId: number; bambu: boolean }) {
  const { data, error } = useSlicers();
  const printer = data?.printers.find((p) => p.id === printerId);
  return (
    <section className="slicer-box" aria-label="Connect your slicer">
      <h2 className="slicer-h2">Connect your slicer</h2>
      {error && (
        <p role="alert" className="slicer-error">
          {error}
        </p>
      )}
      {data && printer && (
        <>
          <PrinterUrl data={data} printer={printer} />
          <SlicerKey />
          <Steps bambu={bambu} allowPrint={data.allow_slicer_print} />
          <h3 className="slicer-h3">Test connection</h3>
          <LastUpload printer={printer} />
        </>
      )}
    </section>
  );
}

/** Settings → Slicers: one key and set of steps, then every printer's URL. */
export function SlicerSettings() {
  const { data, error } = useSlicers();
  return (
    <section aria-labelledby="slicers-heading">
      <h2 id="slicers-heading" className="slicer-h2">
        Slicers
      </h2>
      {error && (
        <p role="alert" className="slicer-error">
          {error}
        </p>
      )}
      {data && (
        <>
          <div className="slicer-box">
            <SlicerKey />
            <Steps bambu={null} allowPrint={data.allow_slicer_print} />
          </div>
          {data.printers.length === 0 && <p className="slicer-muted">Add a printer first.</p>}
          {data.printers.map((p) => (
            <div key={p.id} className="slicer-box" role="group" aria-label={p.name}>
              <h3 className="slicer-h3">{p.name}</h3>
              <PrinterUrl data={data} printer={p} />
              <LastUpload printer={p} />
            </div>
          ))}
        </>
      )}
    </section>
  );
}
