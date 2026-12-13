/** The 3D view, fetched when first opened so three.js stays out of the main bundle. */
import { lazy, Suspense } from "react";

interface Props {
  fileId: number;
  name: string;
  onClose: () => void;
}

const Viewer = lazy(() =>
  import("./ModelViewer").catch(() => ({
    // An update replaced the files this page was built against.
    default: ({ onClose }: Props) => (
      <div className="fw-browser-banner fw-browser-banner--warn" role="alert">
        <span>The 3D view could not be loaded. Reload the page and try again.</span>
        <button type="button" className="ui-btn ui-btn--small" onClick={onClose}>
          Close
        </button>
      </div>
    ),
  })),
);

export default function LazyModelViewer(props: Props) {
  return (
    <Suspense fallback={<div className="fw-browser-banner" role="status">Loading 3D view…</div>}>
      <Viewer {...props} />
    </Suspense>
  );
}
