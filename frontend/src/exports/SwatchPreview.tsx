/** Tools → Swatches: the generated STL in 3D, with the same viewer enlarged on demand. */
import { lazy, Suspense, useEffect, useMemo, useState } from "react";
import { exportsApi } from "../api/exports";
import ModelViewer from "../viewer/lazy";
import { parseStl } from "../viewer/stl";

const Stage = lazy(() =>
  import("./SwatchStage").catch(() => ({
    // An update replaced the files this page was built against.
    default: () => (
      <p className="sw-view__note" role="alert">
        The 3D view could not be loaded. Reload the page and try again.
      </p>
    ),
  })),
);

export default function SwatchPreview({ line1, line2, hex, blocked }: { line1: string; line2: string; hex: string | null; blocked: boolean }) {
  const [mesh, setMesh] = useState<ArrayBuffer | null>(null);
  const [stale, setStale] = useState(true);
  const [error, setError] = useState("");
  const [large, setLarge] = useState(false);

  // Wait for typing to stop: the server builds a mesh for every request.
  useEffect(() => {
    setStale(true);
    if (blocked || !(line1.trim() || line2.trim())) return;
    let live = true;
    const t = setTimeout(() => {
      exportsApi.swatchMesh(line1, line2).then(
        (data) => {
          if (!live) return;
          setMesh(data);
          setError("");
          setStale(false);
        },
        (e: unknown) => {
          if (live) setError(e instanceof Error ? e.message : String(e));
        },
      );
    }, 400);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [line1, line2, blocked]);

  const scene = useMemo(() => {
    if (!mesh) return null;
    try {
      return parseStl(mesh, hex);
    } catch {
      return null;
    }
  }, [mesh, hex]);

  return (
    <>
      <div className="sw-view" role="img" aria-label={`Swatch preview: ${line1} / ${line2}`} aria-busy={stale}>
        <Suspense fallback={null}>{scene && <Stage scene={scene} />}</Suspense>
        {(error || !scene) && (
          <p className="sw-view__note" role="status">
            {error || (blocked ? "No preview for this text." : "Building preview…")}
          </p>
        )}
      </div>
      <div className="tl-row">
        <span className="tl-mono tl-small tl-fg--muted">75 × 40 × 3 mm · text debossed 0.6 mm · Liberation Sans</span>
        <button type="button" className="tl-btn tl-btn--small sw-enlarge" disabled={!scene} onClick={() => setLarge(true)}>
          Enlarge
        </button>
      </div>
      {large && scene && <ModelViewer scene={scene} name={[line1, line2].map((l) => l.trim()).filter(Boolean).join(" · ")} onClose={() => setLarge(false)} />}
    </>
  );
}
