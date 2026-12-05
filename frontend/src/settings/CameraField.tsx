/** Printer settings: a camera set by hand (an IP camera next to a PrusaLink or Marlin
 *  printer, or any other). Test fetches one picture through Foreman and shows it. */
import { useEffect, useState } from "react";
import { api } from "../api/client";

/** Why a typed camera URL can't work, before asking the server (empty = no camera). */
export function cameraUrlProblem(url: string): string | null {
  const u = url.trim();
  if (!u) return null;
  if (/^rtsps?:\/\//i.test(u)) return "RTSP video can't be shown: use the camera's snapshot (JPEG) or MJPEG URL";
  if (!/^https?:\/\/[^\s/]+/i.test(u)) return "Enter an http:// URL of a snapshot or MJPEG stream";
  return null;
}

export default function CameraField({
  value,
  onChange,
  printerId,
  hasOwnCamera,
  labelStyle,
  inputStyle,
  buttonStyle,
}: {
  value: string;
  onChange: (v: string) => void;
  printerId: number;
  /** The printer's own software already reports a camera (Moonraker, OctoPrint). */
  hasOwnCamera: boolean;
  labelStyle: React.CSSProperties;
  inputStyle: React.CSSProperties;
  buttonStyle: React.CSSProperties;
}) {
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [preview, setPreview] = useState<string | null>(null);
  useEffect(() => () => {
    if (preview) URL.revokeObjectURL(preview);
  }, [preview]);

  const problem = cameraUrlProblem(value);
  const test = async () => {
    setBusy(true);
    setMsg(null);
    setPreview(null);
    try {
      const blob = await api.cameraTest(value.trim(), printerId);
      setPreview(URL.createObjectURL(blob));
      setMsg({ ok: true, text: `Camera works (${Math.max(1, Math.round(blob.size / 1024))} KB picture)` });
    } catch (e) {
      setMsg({ ok: false, text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "var(--fw-space-2)" }}>
      <label style={{ display: "flex", flexDirection: "column", gap: "var(--fw-space-1)" }}>
        <span style={labelStyle}>
          Camera
          <span style={{ fontWeight: "normal", color: "var(--fw-muted)" }}>
            {" "}· snapshot (JPEG) or MJPEG stream URL of an IP camera; login as http://user:password@…
            {hasOwnCamera ? " · replaces the printer's own camera" : ""}
          </span>
        </span>
        <input
          type="url"
          aria-label="Camera URL"
          autoComplete="off"
          value={value}
          onChange={(e) => {
            onChange(e.target.value);
            setMsg(null);
            setPreview(null);
          }}
          placeholder="http://192.168.1.70/snapshot.jpg (empty: no camera)"
          style={inputStyle}
        />
      </label>
      <div style={{ display: "flex", gap: "var(--fw-space-2)", flexWrap: "wrap", alignItems: "center" }}>
        <button type="button" onClick={() => void test()} disabled={busy || !value.trim() || !!problem} style={buttonStyle}>
          {busy ? "Testing…" : "Test camera"}
        </button>
        {(problem || msg) && (
          <span
            role="status"
            style={{ fontSize: 12, color: problem || !msg?.ok ? "var(--fw-danger)" : "var(--fw-success)" }}
          >
            {problem ?? msg?.text}
          </span>
        )}
      </div>
      {preview && (
        <img
          src={preview}
          alt="Camera test picture"
          style={{ maxWidth: 320, border: "var(--fw-border-width) solid var(--fw-border)", borderRadius: "var(--fw-radius)" }}
        />
      )}
    </div>
  );
}
