/**
 * Settings → Integrations → MakerWorld default account (doc 24 W6a, W12): the Bambu
 * account people without their own download MakerWorld models with. An admin picks a
 * shared account, or their own (only its owner can offer it), or none. Below it: today's
 * downloads per account against MakerWorld's daily limit.
 */
import { useCallback, useEffect, useState } from "react";
import { modelsApi, type MakerworldDefaultAccount, type MakerworldUsage, type ModelsWebSettings } from "../api/modelsWeb";
import { usePerms } from "../auth/permissions";
import { Button, ProgressBar, Radio, StatusChip } from "../ui";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

function optionText(a: MakerworldDefaultAccount): { title: string; sub: string } {
  return a.personal
    ? { title: `${a.label}${a.owner ? ` (${a.owner}'s own)` : ""}`, sub: "A personal Bambu account: everyone without their own uses its daily limit." }
    : { title: `${a.label} (shared)`, sub: "A Bambu account nobody owns, added under Bambu Cloud above." };
}

export default function MakerworldDefaultSettings() {
  const canPick = usePerms().can("settings.system");
  const [settings, setSettings] = useState<ModelsWebSettings | null>(null);
  const [usage, setUsage] = useState<MakerworldUsage[]>([]);
  const [choice, setChoice] = useState<number | null>(null);
  const [err, setErr] = useState("");
  const [saved, setSaved] = useState("");
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    modelsApi.settings().then(
      (s) => {
        setSettings(s);
        setChoice(s.makerworld_default?.account_id ?? null);
      },
      (e) => setErr(errText(e)),
    );
    modelsApi.usage().then(setUsage, () => {});
  }, []);
  useEffect(load, [load]);

  const save = async () => {
    setBusy(true);
    setErr("");
    setSaved("");
    try {
      const s = await modelsApi.setDefault(choice);
      setSettings(s);
      setSaved("Saved");
      modelsApi.usage().then(setUsage, () => {});
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  if (!settings) return err ? <p className="auth__hint bc__err" role="alert">{err}</p> : null;
  const current = settings.makerworld_default;
  const choices = settings.makerworld_choices;
  const picked = choices.find((c) => c.account_id === choice) ?? null;
  const changed = (current?.account_id ?? null) !== choice;

  return (
    <div className="bc" style={{ marginTop: "var(--fw-space-8)" }}>
      <h3 className="auth__cap bc__cap">MakerWorld default account</h3>
      <p className="auth__hint bc__intro">
        Used for MakerWorld downloads by people without their own Bambu account (Settings → Model sites). Downloads
        through it count against that account's daily limit.
      </p>
      {err && (
        <p className="auth__hint bc__err" role="alert">
          {err}
        </p>
      )}

      {choices.length === 0 ? (
        <p className="auth__hint">
          {current ? `The default is ${current.label}.` : "No default is set: people without their own account sign in to import."}{" "}
          {canPick
            ? "To offer one, add a shared Bambu account above, or sign in with your own under Settings → Model sites."
            : "Only people who may change system settings can pick it."}
        </p>
      ) : (
        <div className="bc__card">
          <fieldset className="bc__method" style={{ flexDirection: "column", alignItems: "stretch" }}>
            <legend className="ui-sr">Default account</legend>
            {choices.map((a) => {
              const t = optionText(a);
              return (
                <Radio key={a.account_id} name="mw-default" checked={choice === a.account_id} onChange={() => { setChoice(a.account_id); setSaved(""); }}>
                  <span style={{ display: "flex", flexDirection: "column", flex: 1 }}>
                    <strong>{t.title}</strong>
                    <span className="auth__hint">{t.sub}</span>
                  </span>
                  {a.signed_in ? <StatusChip tone="ok" symbol="●" word="Signed in" /> : <StatusChip tone="warn" symbol="◐" word="Needs sign-in" />}
                </Radio>
              );
            })}
            <Radio name="mw-default" checked={choice === null} onChange={() => { setChoice(null); setSaved(""); }}>
              <span style={{ display: "flex", flexDirection: "column", flex: 1 }}>
                <strong>No default</strong>
                <span className="auth__hint">People without their own account must sign in to import from MakerWorld.</span>
              </span>
            </Radio>
          </fieldset>
          {picked?.personal && (
            <p className="auth__hint" role="status" style={{ color: "var(--fw-warning)" }}>
              Everyone without their own account will download through your personal Bambu account, using its daily limit.
            </p>
          )}
          <div className="bc__actions">
            <Button variant="primary" disabled={busy || !changed} onClick={() => void save()}>
              {busy ? "Saving…" : "Save"}
            </Button>
            <span className="auth__hint" role="status">
              {saved}
            </span>
          </div>
        </div>
      )}

      {usage.length > 0 && (
        <div className="bc__card" style={{ marginTop: "var(--fw-space-3)" }}>
          <div className="bc__card-title">Today, per account</div>
          {usage.map((u) => (
            <div key={u.account_id} style={{ display: "grid", gridTemplateColumns: "1fr auto", gap: 4 }}>
              <span>
                {u.label}
                {u.is_default ? " · default" : ""}
                {u.own ? " · yours" : ""}
              </span>
              <span className="auth__mono">
                {u.today}
                {u.limit != null ? ` of ${u.limit}` : ""}
                {u.blocked_until ? " · limit reached" : ""}
              </span>
              <div style={{ gridColumn: "1 / -1" }}>
                <ProgressBar value={u.limit ? (u.today / u.limit) * 100 : 0} label={`${u.label}: downloads today`} />
              </div>
            </div>
          ))}
          <p className="auth__hint">
            MakerWorld doesn't publish its daily limit. Foreman learns it the first time a download is refused for it.
          </p>
        </div>
      )}
    </div>
  );
}
