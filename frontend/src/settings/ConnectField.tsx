/** Printer settings (Prusa printers): Foreman Connect. Foreman acts as the printer's
 *  Connect server, so the printer takes G-code (jog, home, temperatures, console),
 *  pushes live telemetry and lets Foreman answer the dialogs on its screen. Pair by
 *  the code the printer shows, or with a settings file for its USB drive. */
import { useCallback, useEffect, useState } from "react";
import { api, type ConnectRegistration, type ConnectState } from "../api/client";

const POLL_MS = 3000;

/** One line on the link, for the status row. */
export function linkText(s: ConnectState | null): string {
  if (!s) return "Checking…";
  if (s.link.live) {
    const how = s.link.mode === "websocket" ? "websocket" : "HTTP";
    return `Linked over ${how}${s.link.serial ? ` · ${s.link.serial}` : ""}${s.link.firmware ? ` · firmware ${s.link.firmware}` : ""}`;
  }
  if (s.paired) return "Paired, waiting for the printer to connect";
  return "Not paired";
}

/** Save text as a file in the browser. */
function download(name: string, text: string) {
  const url = URL.createObjectURL(new Blob([text], { type: "text/plain" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export default function ConnectField({
  printerId,
  onPairedChange,
  labelStyle,
  inputStyle,
  buttonStyle,
}: {
  printerId: number;
  /** Paired or unlinked: the printer list should be reloaded (controls change). */
  onPairedChange?: () => void;
  labelStyle: React.CSSProperties;
  inputStyle: React.CSSProperties;
  buttonStyle: React.CSSProperties;
}) {
  const [state, setState] = useState<ConnectState | null>(null);
  const [waiting, setWaiting] = useState<ConnectRegistration[]>([]);
  const [code, setCode] = useState("");
  const [host, setHost] = useState("");
  const [ini, setIni] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const refresh = useCallback(async () => {
    try {
      const [s, w] = await Promise.all([api.connectState(printerId), api.connectRegistrations()]);
      setState(s);
      setWaiting(w);
      setHost((h) => h || s.host);
    } catch (e) {
      setMsg({ ok: false, text: e instanceof Error ? e.message : String(e) });
    }
  }, [printerId]);

  // Opened from the Live tab (`?connect=<id>`): bring this section into view once it
  // has loaded (the sections above it load too and move it down).
  const loaded = state !== null;
  useEffect(() => {
    if (!loaded || new URLSearchParams(window.location.search).get("connect") !== String(printerId)) return;
    const t = setTimeout(
      () => document.getElementById(`connect-${printerId}`)?.scrollIntoView({ block: "center" }),
      300,
    );
    return () => clearTimeout(t);
  }, [loaded, printerId]);

  useEffect(() => {
    void refresh();
    const t = setInterval(() => void refresh(), POLL_MS);
    return () => clearInterval(t);
  }, [refresh]);

  const run = async (what: () => Promise<string>) => {
    setBusy(true);
    setMsg(null);
    try {
      setMsg({ ok: true, text: await what() });
      await refresh();
      onPairedChange?.();
    } catch (e) {
      setMsg({ ok: false, text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusy(false);
    }
  };

  const pairCode = (c: string) =>
    run(async () => {
      const r = await api.connectPair(printerId, { code: c.trim() });
      setCode("");
      setIni(null);
      return `Paired${r.serial ? ` with ${r.serial}` : ""}: the printer links within a few seconds`;
    });

  const makeIni = () =>
    run(async () => {
      const r = await api.connectPair(printerId, { host: host.trim() || undefined });
      if (!r.ini) throw new Error("the server sent no settings file");
      setIni(r.ini);
      download("prusa_printer_settings.ini", r.ini);
      return "Settings file saved: an earlier pairing of this printer no longer works";
    });

  const unlink = () =>
    run(async () => {
      await api.connectUnlink(printerId);
      setIni(null);
      return "Unlinked: the printer's token no longer works";
    });

  const live = !!state?.link.live;
  const small: React.CSSProperties = { fontSize: 12, color: "var(--fw-muted)" };

  return (
    <section
      id={`connect-${printerId}`}
      aria-label="Foreman Connect"
      style={{ display: "flex", flexDirection: "column", gap: "var(--fw-space-2)" }}
    >
      <span style={labelStyle}>
        Foreman Connect
        <span style={{ fontWeight: "normal", color: "var(--fw-muted)" }}>
          {" "}· Foreman as the printer's Connect server: jog, home, temperatures, console,
          live readings and answers to the printer's dialogs. Prusa Connect is not used.
        </span>
      </span>

      <span
        role="status"
        aria-label="Connect link"
        style={{ fontSize: 13, color: live ? "var(--fw-success)" : "var(--fw-muted)" }}
      >
        {linkText(state)}
      </span>
      {state?.warning && (
        <span style={{ fontSize: 12, color: "var(--fw-danger)" }}>{state.warning}</span>
      )}

      {/* Settings file: points the printer at Foreman (its Connect hostname can't be typed on the printer). */}
      <span style={small}>
        1. Save the settings file to the root of the printer's USB drive. 2. On the printer, open the
        Connect menu (Settings › Network): Load Settings, then switch Enabled on. The status turns
        Online and this line says Linked.
      </span>
      <div style={{ display: "flex", gap: "var(--fw-space-2)", flexWrap: "wrap", alignItems: "center" }}>
        <input
          aria-label="Foreman address for the printer"
          value={host}
          onChange={(e) => setHost(e.target.value)}
          placeholder="Foreman's address as the printer sees it"
          autoComplete="off"
          style={{ ...inputStyle, maxWidth: 220 }}
        />
        <button
          type="button"
          disabled={busy}
          onClick={() => void makeIni()}
          style={{ ...buttonStyle, background: "var(--fw-accent)", color: "var(--fw-on-accent)", borderColor: "var(--fw-accent)" }}
        >
          Pair: save settings file
        </button>
        {state?.paired && (
          <button type="button" disabled={busy} onClick={() => void unlink()} style={buttonStyle}>
            Unlink
          </button>
        )}
      </div>
      {ini && (
        <pre
          aria-label="Settings file"
          style={{
            margin: 0,
            padding: "var(--fw-space-2)",
            fontSize: 12,
            border: "var(--fw-border-width) solid var(--fw-border)",
            borderRadius: "var(--fw-radius)",
            whiteSpace: "pre-wrap",
          }}
        >
          {ini}
        </pre>
      )}

      {/* Pair by code: a printer already pointed at Foreman ("Add Printer to Connect"). */}
      <span style={small}>
        Already pointed at Foreman ({state ? `${state.host}:${state.port}` : "…"})? Add Printer to
        Connect on the printer shows a code: pair it here.
      </span>
      {waiting.length > 0 && (
        <ul aria-label="Printers waiting to be paired" style={{ margin: 0, paddingLeft: 18, fontSize: 13 }}>
          {waiting.map((w) => (
            <li key={w.code} style={{ marginBottom: "var(--fw-space-1)" }}>
              <code>{w.code}</code>
              {w.serial ? ` · ${w.serial}` : ""}
              {w.firmware ? ` · ${w.firmware}` : ""}{" "}
              <button type="button" disabled={busy} onClick={() => void pairCode(w.code)} style={buttonStyle}>
                Pair this printer
              </button>
            </li>
          ))}
        </ul>
      )}
      <div style={{ display: "flex", gap: "var(--fw-space-2)", flexWrap: "wrap", alignItems: "center" }}>
        <input
          aria-label="Code on the printer's screen"
          value={code}
          onChange={(e) => setCode(e.target.value)}
          placeholder="Code on the printer's screen"
          autoComplete="off"
          style={{ ...inputStyle, maxWidth: 220 }}
        />
        <button type="button" disabled={busy || !code.trim()} onClick={() => void pairCode(code)} style={buttonStyle}>
          Pair
        </button>
      </div>

      {msg && (
        <span role="alert" style={{ fontSize: 12, color: msg.ok ? "var(--fw-success)" : "var(--fw-danger)" }}>
          {msg.text}
        </span>
      )}
    </section>
  );
}
