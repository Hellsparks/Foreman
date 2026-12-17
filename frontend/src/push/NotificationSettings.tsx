/**
 * Settings → Notifications: turn push on for this phone or browser, pick what
 * each device is told about, and send a test.
 */
import { useCallback, useEffect, useState } from "react";
import { pushApi, type PushDevice, type PushOverview } from "../api/push";
import { Button, Checkbox, StatusChip, relTime } from "../ui";
import { currentEndpoint, disable, enable, support, type Support } from "./device";
import PrinterNotifySettings from "./PrinterNotifySettings";
import "./push.css";

export const EVENT_LABELS: [string, string][] = [
  ["print_done", "Print done: clear the plate"],
  ["error", "Printer error"],
  ["waiting", "Printer waiting for you"],
  ["runout", "Filament runout"],
  ["offline", "Printer offline"],
];

const BLOCKED: Record<Exclude<Support, "ready">, string> = {
  "desktop-app": "The desktop app can't receive push. Open Foreman on your phone and turn notifications on there.",
  insecure: "Needs HTTPS. Open Foreman through its secure address (Settings → Remote access).",
  "ios-install": "On iPhone and iPad, first add Foreman to the Home Screen (Share → Add to Home Screen) and open it from there.",
  denied: "Notifications are blocked for Foreman. Allow them in the browser's or phone's settings, then reload.",
  unsupported: "This browser can't receive push notifications.",
};

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function NotificationSettings() {
  const [data, setData] = useState<PushOverview | null>(null);
  const [mine, setMine] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const state = support();

  const load = useCallback(async () => {
    try {
      const [overview, endpoint] = await Promise.all([pushApi.overview(), currentEndpoint().catch(() => null)]);
      setData(overview);
      setMine(endpoint);
    } catch (e) {
      setError(message(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const run = async (action: () => Promise<unknown>, done = "") => {
    setBusy(true);
    setError("");
    setNote("");
    try {
      await action();
      setNote(done);
    } catch (e) {
      setError(message(e));
    } finally {
      await load();
      setBusy(false);
    }
  };

  const here = data?.devices.find((d) => d.endpoint === mine) ?? null;

  const toggle = (device: PushDevice, event: string, on: boolean) =>
    run(() => pushApi.setEvents(device.id, on ? [...device.events, event] : device.events.filter((e) => e !== event)));

  return (
    <section aria-labelledby="push-heading" className="push">
      <h2 id="push-heading" className="push__heading">
        Notifications
      </h2>
      <p className="push__hint">
        Foreman tells your phone when a print needs you, also while the app is closed. Messages are encrypted and go
        through your phone maker's push service.
      </p>

      {state !== "ready" ? (
        <p className="push__box">{BLOCKED[state]}</p>
      ) : (
        !here && (
          <div className="push__box">
            <span>Notifications are off on this device.</span>
            <Button variant="primary" disabled={busy || !data} onClick={() => data && void run(() => enable(data.public_key))}>
              Notify this device
            </Button>
          </div>
        )
      )}

      {error && (
        <p className="push__error" role="alert">
          {error}
        </p>
      )}
      {note && (
        <p className="push__hint" role="status">
          {note}
        </p>
      )}

      {data?.devices.map((d) => (
        <article key={d.id} className="push__box" aria-label={d.label}>
          <div className="push__head">
            <b>{d.label}</b>
            {d.endpoint === mine && <StatusChip tone="ok" symbol="✓" word="This device" />}
            <span className="push__hint">{d.last_ok_at ? `last sent ${relTime(d.last_ok_at)}` : "nothing sent yet"}</span>
          </div>
          {d.last_error && <p className="push__error">{d.last_error}</p>}
          <fieldset className="push__events" disabled={busy}>
            <legend>Tell this device about</legend>
            {EVENT_LABELS.map(([event, label]) => (
              <Checkbox key={event} checked={d.events.includes(event)} onChange={(on) => void toggle(d, event, on)}>
                {label}
              </Checkbox>
            ))}
          </fieldset>
          <div className="push__actions">
            <Button disabled={busy} onClick={() => void run(() => pushApi.test(d.id), `Test sent to ${d.label}.`)}>
              Send test
            </Button>
            <Button variant="small" disabled={busy} onClick={() => void run(() => disable(d))}>
              Remove
            </Button>
          </div>
        </article>
      ))}

      <PrinterNotifySettings />
    </section>
  );
}
