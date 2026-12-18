import { useEffect, useRef, useState } from "react";

/** One frame of `/api/printers/{id}/video` (see crates/foreman-server/src/bambu_video.rs). */
export interface VideoRecord {
  key: boolean;
  /** RTP timestamp, 90 kHz. */
  ts: number;
  /** `avc1.PPCCLL` on keyframes, else "". */
  codec: string;
  data: Uint8Array;
}

/** Whole records at the start of `buf`, and the bytes left over. */
export function parseRecords(buf: Uint8Array): { records: VideoRecord[]; rest: Uint8Array } {
  const records: VideoRecord[] = [];
  const view = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  let o = 0;
  for (;;) {
    if (buf.length - o < 6) break;
    const codecLen = buf[o + 5];
    const head = 6 + codecLen + 4;
    if (buf.length - o < head) break;
    const len = view.getUint32(o + 6 + codecLen);
    if (buf.length - o < head + len) break;
    records.push({
      key: (buf[o] & 1) !== 0,
      ts: view.getUint32(o + 1),
      codec: new TextDecoder().decode(buf.subarray(o + 6, o + 6 + codecLen)),
      data: buf.slice(o + head, o + head + len),
    });
    o += head + len;
  }
  return { records, rest: buf.slice(o) };
}

function concat(a: Uint8Array, b: Uint8Array): Uint8Array {
  if (a.length === 0) return b;
  const out = new Uint8Array(a.length + b.length);
  out.set(a);
  out.set(b, a.length);
  return out;
}

/**
 * The H.264 camera of an X1 / X2D / H2D: Foreman passes the printer's stream through
 * and the browser decodes it (WebCodecs).
 */
export default function H264View({ src, label }: { src: string | null; label: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const srcRef = useRef(src);
  srcRef.current = src;
  const [note, setNote] = useState<string | null>("Connecting to the camera…");
  const hasSrc = src !== null;

  useEffect(() => {
    if (!hasSrc) return;
    if (typeof VideoDecoder === "undefined") {
      setNote("This browser can't decode the printer's video. Open Foreman in Chrome, Edge or Firefox.");
      return;
    }
    const abort = new AbortController();
    let decoder: VideoDecoder | null = null;
    let codec = "";
    // RTP time wraps every ~13 h: count it up in microseconds instead.
    let lastTs: number | null = null;
    let time = 0;

    const draw = (frame: VideoFrame) => {
      const c = canvas.current;
      const ctx = c?.getContext("2d");
      if (c && ctx) {
        if (c.width !== frame.displayWidth) c.width = frame.displayWidth;
        if (c.height !== frame.displayHeight) c.height = frame.displayHeight;
        ctx.drawImage(frame, 0, 0);
        setNote(null);
      }
      frame.close();
    };

    const feed = (r: VideoRecord) => {
      if (r.key && r.codec && (r.codec !== codec || !decoder || decoder.state === "closed")) {
        decoder?.state !== "closed" && decoder?.close();
        decoder = new VideoDecoder({
          output: draw,
          error: () => {
            codec = "";
          },
        });
        decoder.configure({ codec: r.codec, optimizeForLatency: true });
        codec = r.codec;
      }
      if (!decoder || decoder.state !== "configured") return;
      if (lastTs !== null) time += (((r.ts - lastTs) >>> 0) * 100) / 9;
      lastTs = r.ts;
      // Frames pile up when the tab is hidden: drop to the next keyframe.
      if (decoder.decodeQueueSize > 30 && !r.key) return;
      decoder.decode(new EncodedVideoChunk({ type: r.key ? "key" : "delta", timestamp: Math.round(time), data: r.data }));
    };

    const run = async () => {
      while (!abort.signal.aborted) {
        const url = srcRef.current;
        try {
          if (!url) throw new Error("no address");
          const res = await fetch(url, { signal: abort.signal, credentials: "same-origin" });
          if (!res.ok || !res.body) {
            const body = await res.json().catch(() => null);
            throw new Error(body?.error ?? `the camera answered ${res.status}`);
          }
          const reader = res.body.getReader();
          let buf: Uint8Array = new Uint8Array(0);
          for (;;) {
            const { value, done } = await reader.read();
            if (done) break;
            const parsed = parseRecords(concat(buf, value));
            buf = parsed.rest;
            parsed.records.forEach(feed);
          }
          setNote("The camera stream ended. Reconnecting…");
        } catch (e) {
          if (abort.signal.aborted) return;
          setNote(`Camera: ${e instanceof Error ? e.message : String(e)}. Retrying…`);
        }
        await new Promise((r) => setTimeout(r, 3000));
      }
    };
    void run();
    return () => {
      abort.abort();
      if (decoder && decoder.state !== "closed") decoder.close();
    };
  }, [hasSrc]);

  return (
    <>
      <canvas ref={canvas} aria-label={label} role="img" hidden={note !== null} />
      {note && <span className="webcam-view__none">{note}</span>}
    </>
  );
}
