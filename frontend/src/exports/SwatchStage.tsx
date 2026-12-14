/** The small 3D swatch: redraws in place as the text changes, seen from above. Carries three.js. */
import { useEffect, useRef, useState } from "react";
import type { Scene } from "../viewer/scene";
import { createStage, type Stage } from "../viewer/stage";
import "../viewer/ModelViewer.css";

export default function SwatchStage({ scene }: { scene: Scene }) {
  const host = useRef<HTMLDivElement>(null);
  const stage = useRef<Stage | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(
    () => () => {
      stage.current?.dispose();
      stage.current = null;
    },
    [],
  );

  useEffect(() => {
    if (!host.current) return;
    if (stage.current) {
      stage.current.setModel(scene, 1);
      return;
    }
    try {
      stage.current = createStage(host.current, scene, { top: true, zoom: false });
      stage.current.showPlate(1);
    } catch {
      setFailed(true);
    }
  }, [scene]);

  return (
    <>
      <div ref={host} className="mv__canvas" />
      {failed && (
        <p className="mv__note" role="alert">
          This browser can't draw 3D (WebGL is off).
        </p>
      )}
    </>
  );
}
