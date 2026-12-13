/** The G-code views, fetched when first opened so Babylon.js stays out of the main bundle. */
import { lazy, Suspense, type ComponentProps } from "react";

const failed = () => ({
  // An update replaced the files this page was built against.
  default: () => (
    <div className="fw-browser-banner fw-browser-banner--warn" role="alert">
      <span>The G-code view could not be loaded. Reload the page and try again.</span>
    </div>
  ),
});

const Library = lazy(() => import("./LibraryGcode").catch(failed));
const Tab = lazy(() => import("./PrinterGcodeTab").catch(failed));

const loading = (
  <div className="fw-browser-banner" role="status">
    Loading G-code view…
  </div>
);

export function LazyLibraryGcode(props: ComponentProps<typeof import("./LibraryGcode").default>) {
  return (
    <Suspense fallback={loading}>
      <Library {...props} />
    </Suspense>
  );
}

export function LazyPrinterGcodeTab(props: ComponentProps<typeof import("./PrinterGcodeTab").default>) {
  return (
    <Suspense fallback={loading}>
      <Tab {...props} />
    </Suspense>
  );
}
