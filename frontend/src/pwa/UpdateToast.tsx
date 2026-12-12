import { dismissUpdate, reloadToUpdate, useUpdateReady } from "./update";
import "./pwa.css";

export default function UpdateToast() {
  if (!useUpdateReady()) return null;
  return (
    <div role="status" aria-live="polite" className="ui-toast-stack pwa-update">
      <div className="ui-toast">
        <span className="ui-toast__text">Update ready</span>
        <button type="button" className="ui-toast__undo" onClick={reloadToUpdate}>
          Reload
        </button>
        <button type="button" className="ui-toast__dismiss" aria-label="Dismiss notification" onClick={dismissUpdate}>
          ✕
        </button>
      </div>
    </div>
  );
}
