/**
 * Settings → Integrations → Bambu Cloud (doc 07 §B): many accounts, each signed in on
 * its own. Sign-in: email + password, then a 6-digit code if Bambu asks for one (email
 * or authenticator app, same form), or paste an existing access token. The browser never
 * sees the token, only "connected until <date>".
 */
import { createContext, useCallback, useContext, useEffect, useState, type FormEvent } from "react";
import { bambuApi, myBambuApi, type AccountCalls, type BambuAccountView, type DeviceRow, type Region } from "../api/bambu";
import { Button, Radio, Select, StatusChip } from "../ui";
import { canListDevices, codeDigits, codePrompt, deviceAction, isSixDigits, removeWarning, stateChip } from "./bambuLogic";
import "./BambuCloud.css";

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type Method = "password" | "token";

/** Shared accounts (Integrations) or the person's own (Model sites): same forms, other calls. */
/** Where a Bambu access token is, for accounts without a password (Google or Apple
 *  sign-in). The way community tools use; not an official Bambu route. */
export const BAMBU_TOKEN_STEPS = [
  "Sign in at makerworld.com in your browser.",
  "Open the developer tools (F12) → Storage (Firefox) or Application (Chrome) → Cookies → https://makerworld.com.",
  "Copy the value of the cookie named token and paste it above. It lasts a few months.",
];

const Calls = createContext<AccountCalls>(bambuApi);
/** A person's own account: no printers, no device list. */
const Personal = createContext(false);

interface Props {
  /** The signed-in person's own account (Settings → Model sites) instead of the shared ones. */
  personal?: boolean;
  /** Told after any change (sign-in, removal), e.g. to refresh what Models shows. */
  onChanged?: () => void;
}

export default function BambuCloudSettings({ personal = false, onChanged }: Props) {
  return (
    <Calls.Provider value={personal ? myBambuApi : bambuApi}>
      <Personal.Provider value={personal}>
        <AccountList personal={personal} onChanged={onChanged} />
      </Personal.Provider>
    </Calls.Provider>
  );
}

/** Add a person's own Bambu account in place (the Models footer when MakerWorld needs one). */
export function AddMyBambuAccount({ onCancel, onAdded }: { onCancel: () => void; onAdded: () => void }) {
  return (
    <Calls.Provider value={myBambuApi}>
      <Personal.Provider value>
        <AddAccount onCancel={onCancel} onAdded={onAdded} />
      </Personal.Provider>
    </Calls.Provider>
  );
}

/** Finish a person's own sign-in that waits for its code, in place (the Models footer).
 *  "Start over" asks for the password again, which sends a new code. */
export function MyBambuCode({ account, onChanged }: { account: BambuAccountView; onChanged: () => void }) {
  const [restart, setRestart] = useState(false);
  const done = () => {
    setRestart(false);
    onChanged();
  };
  return (
    <Calls.Provider value={myBambuApi}>
      <Personal.Provider value>
        {restart ? (
          <SigninForm account={account} onDone={done} onFailed={() => {}} onCancel={() => setRestart(false)} />
        ) : (
          <CodeForm account={account} onDone={done} onRestart={() => setRestart(true)} />
        )}
      </Personal.Provider>
    </Calls.Provider>
  );
}

function AccountList({ personal, onChanged }: Props) {
  const api = useContext(Calls);
  const [accounts, setAccounts] = useState<BambuAccountView[] | null>(null);
  const [error, setError] = useState("");
  const [adding, setAdding] = useState(false);

  const load = useCallback(async () => {
    try {
      setAccounts(await api.list());
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [api]);
  useEffect(() => {
    void load();
  }, [load]);
  const reload = useCallback(async () => {
    await load();
    onChanged?.();
  }, [load, onChanged]);

  const replace = (a: BambuAccountView) => {
    setAccounts((prev) => (prev ?? []).map((x) => (x.id === a.id ? a : x)));
    onChanged?.();
  };

  return (
    <div className="bc">
      <h3 className="auth__cap bc__cap">{personal ? "Bambu account · MakerWorld" : "Bambu Cloud"}</h3>
      <p className="auth__hint bc__intro">
        {personal
          ? "Your own Bambu account, for your MakerWorld downloads and your MakerWorld lists. Only you can use it. Your password is used once to get a token and is never stored."
          : "Sign in to one or more Bambu Lab accounts. Each account is independent: one failing or expiring never affects another. Your password is used once to get a token and is never stored."}
      </p>

      {error && <p className="auth__hint bc__err" role="alert">{error}</p>}
      {accounts === null && !error && <p className="auth__hint">Loading…</p>}
      {accounts?.length === 0 && !adding && (
        <p className="auth__hint">
          {personal
            ? "Not signed in. MakerWorld imports use the server's default account if an admin set one."
            : "No Bambu accounts yet."}
        </p>
      )}

      <div className="bc__list">
        {accounts?.map((a) => (
          <AccountCard
            key={a.id}
            account={a}
            onChange={replace}
            onRemoved={() => {
              setAccounts((prev) => (prev ?? []).filter((x) => x.id !== a.id));
              onChanged?.();
            }}
            onReload={reload}
          />
        ))}
      </div>

      {adding ? (
        <AddAccount
          onCancel={() => setAdding(false)}
          onAdded={() => {
            setAdding(false);
            void reload();
          }}
        />
      ) : (
        <Button variant="secondary" onClick={() => setAdding(true)} style={{ marginTop: "var(--fw-space-3)" }}>
          {personal ? (accounts?.length ? "Add another Bambu account…" : "Sign in with Bambu…") : "Add account…"}
        </Button>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Add account: who (label, region, email), then how (password or token)
// ---------------------------------------------------------------------------

function AddAccount({ onCancel, onAdded }: { onCancel: () => void; onAdded: () => void }) {
  const api = useContext(Calls);
  const personal = useContext(Personal);
  const [label, setLabel] = useState(personal ? "My Bambu account" : "");
  const [region, setRegion] = useState<Region>("global");
  const [email, setEmail] = useState("");
  const [method, setMethod] = useState<Method>("password");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setErr("");
    try {
      const a = await api.create({ label, region, email });
      // The account exists now; a failed sign-in shows on its card, not here.
      try {
        await (method === "password" ? api.signin(a.id, secret) : api.token(a.id, secret));
      } catch {
        /* recorded on the account */
      }
      setSecret("");
      onAdded();
    } catch (e2) {
      setErr(errText(e2));
      setBusy(false);
    }
  };

  return (
    <form className="bc__card bc__form" onSubmit={(e) => void submit(e)} autoComplete="off">
      <div className="bc__card-title">Add Bambu account</div>
      <div className="bc__grid">
        <label className="auth__field">
          <span>Label</span>
          <input className="auth__input" value={label} placeholder="e.g. Workshop" onChange={(e) => setLabel(e.target.value)} />
        </label>
        <label className="auth__field">
          <span>Region</span>
          <Select
            block
            value={region}
            onChange={setRegion}
            options={[
              { value: "global" as Region, label: "Global (bambulab.com)" },
              { value: "china" as Region, label: "China (bambulab.cn)" },
            ]}
          />
        </label>
        <label className="auth__field bc__wide">
          <span>Email</span>
          <input
            className="auth__input"
            type="email"
            required
            value={email}
            autoComplete="username"
            onChange={(e) => setEmail(e.target.value)}
          />
        </label>
      </div>
      <SecretFields method={method} setMethod={setMethod} secret={secret} setSecret={setSecret} />
      {err && <p className="auth__hint bc__err" role="alert">{err}</p>}
      <div className="bc__actions">
        <Button type="submit" variant="primary" disabled={busy || email.trim() === "" || secret === ""}>
          {busy ? "Signing in…" : method === "password" ? "Sign in" : "Check token"}
        </Button>
        <Button onClick={onCancel} disabled={busy}>Cancel</Button>
      </div>
    </form>
  );
}

function SecretFields({
  method,
  setMethod,
  secret,
  setSecret,
}: {
  method: Method;
  setMethod: (m: Method) => void;
  secret: string;
  setSecret: (s: string) => void;
}) {
  return (
    <>
      <fieldset className="bc__method">
        <legend className="ui-sr">Sign-in method</legend>
        <Radio name="bc-method" checked={method === "password"} onChange={() => { setMethod("password"); setSecret(""); }}>
          <span>Password</span>
        </Radio>
        <Radio name="bc-method" checked={method === "token"} onChange={() => { setMethod("token"); setSecret(""); }}>
          <span>Paste an access token</span>
        </Radio>
      </fieldset>
      {method === "password" ? (
        <label className="auth__field">
          <span>Password</span>
          <input
            className="auth__input"
            type="password"
            autoComplete="current-password"
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
          />
          <span className="auth__hint">
            Signed up with Google or Apple? Set a password in the Bambu app first, or paste a token instead.
          </span>
        </label>
      ) : (
        <label className="auth__field">
          <span>Access token</span>
          <input
            className="auth__input auth__mono"
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
          />
          <span className="auth__hint">Checked against your Bambu profile before it is saved.</span>
        </label>
      )}
      {method === "token" && (
        <div className="auth__hint">
          <p style={{ margin: "0 0 var(--fw-space-1)" }}>
            Easier: set a password on your Bambu account (Bambu Handy app or bambulab.com), then use Password.
          </p>
          <ol style={{ paddingLeft: 20, margin: 0 }}>
            {BAMBU_TOKEN_STEPS.map((s) => (
              <li key={s}>{s}</li>
            ))}
          </ol>
        </div>
      )}
    </>
  );
}

// ---------------------------------------------------------------------------
// One account
// ---------------------------------------------------------------------------

function AccountCard({
  account: a,
  onChange,
  onRemoved,
  onReload,
}: {
  account: BambuAccountView;
  onChange: (a: BambuAccountView) => void;
  onRemoved: () => void;
  onReload: () => Promise<void>;
}) {
  const chip = stateChip(a);
  const personal = useContext(Personal);
  const [reauth, setReauth] = useState(false);
  const [removing, setRemoving] = useState(false);
  // Bumped after each successful sign-in so the device list is fetched again.
  const [signins, setSignins] = useState(0);
  const signedIn = (next: BambuAccountView) => {
    setSignins((n) => n + 1);
    onChange(next);
  };
  // A person's own account serves no printers: nothing to list.
  const live = !personal && canListDevices(a);

  return (
    <div className="bc__card" aria-label={`Bambu account ${a.label}`}>
      <div className="bc__head">
        <div className="bc__who">
          <div className="bc__card-title">{a.label}</div>
          <div className="auth__hint">
            <span className="bc__region">{a.region === "china" ? "China" : "Global"}</span> · {a.email}
          </div>
        </div>
        <div className="bc__state">
          <StatusChip tone={chip.tone} symbol={chip.symbol} word={chip.word} />
          {chip.detail && <div className={`auth__hint bc__detail${chip.tone === "bad" ? " bc__err" : ""}`}>{chip.detail}</div>}
        </div>
      </div>

      {/* Not by state: an account re-authenticating keeps its old token's state (connected, expired…). */}
      {a.code_channel && !reauth && <CodeForm account={a} onDone={signedIn} onRestart={() => setReauth(true)} />}

      {live && <Devices key={signins} account={a} onReload={onReload} />}

      {reauth && (
        <SigninForm
          account={a}
          onDone={(next) => {
            setReauth(false);
            signedIn(next);
          }}
          onFailed={() => void onReload()}
          onCancel={() => setReauth(false)}
        />
      )}

      {removing ? (
        <RemoveConfirm account={a} onCancel={() => setRemoving(false)} onRemoved={onRemoved} />
      ) : (
        !reauth && (
          <div className="bc__actions">
            <Button variant="small" onClick={() => setReauth(true)}>
              {a.has_token ? "Re-authenticate" : "Sign in"}
            </Button>
            <Button variant="small" onClick={() => setRemoving(true)}>Remove…</Button>
          </div>
        )
      )}
    </div>
  );
}

function SigninForm({
  account,
  onDone,
  onFailed,
  onCancel,
}: {
  account: BambuAccountView;
  onDone: (a: BambuAccountView) => void;
  onFailed: () => void;
  onCancel: () => void;
}) {
  const api = useContext(Calls);
  const [method, setMethod] = useState<Method>("password");
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setErr("");
    try {
      const next = method === "password" ? await api.signin(account.id, secret) : await api.token(account.id, secret);
      setSecret("");
      onDone(next);
    } catch (e2) {
      // Never retried: show the error and wait for the user.
      setErr(errText(e2));
      setBusy(false);
      onFailed();
    }
  };

  return (
    <form className="bc__form bc__inner" onSubmit={(e) => void submit(e)} autoComplete="off">
      <input type="email" hidden readOnly value={account.email} autoComplete="username" />
      <SecretFields method={method} setMethod={setMethod} secret={secret} setSecret={setSecret} />
      {err && <p className="auth__hint bc__err" role="alert">{err}</p>}
      <div className="bc__actions">
        <Button type="submit" variant="primary" disabled={busy || secret === ""}>
          {busy ? "Signing in…" : method === "password" ? "Sign in" : "Check token"}
        </Button>
        <Button onClick={onCancel} disabled={busy}>Cancel</Button>
      </div>
    </form>
  );
}

function CodeForm({
  account,
  onDone,
  onRestart,
}: {
  account: BambuAccountView;
  onDone: (a: BambuAccountView) => void;
  onRestart: () => void;
}) {
  const api = useContext(Calls);
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setErr("");
    try {
      onDone(await api.code(account.id, code.trim()));
    } catch (e2) {
      setErr(errText(e2));
      setBusy(false);
    }
  };

  return (
    <form className="bc__form bc__inner" onSubmit={(e) => void submit(e)} autoComplete="off">
      <label className="auth__field">
        <span>Verification code</span>
        <input
          className="auth__input auth__input--code"
          inputMode="numeric"
          autoComplete="one-time-code"
          autoFocus
          value={code}
          onChange={(e) => setCode(codeDigits(e.target.value))}
        />
        <span className="auth__hint">{codePrompt(account.code_channel)}</span>
      </label>
      {err && <p className="auth__hint bc__err" role="alert">{err}</p>}
      <div className="bc__actions">
        <Button type="submit" variant="primary" disabled={busy || !isSixDigits(code)}>
          {busy ? "Checking…" : "Verify"}
        </Button>
        <Button variant="small" onClick={onRestart} disabled={busy}>Start over</Button>
      </div>
    </form>
  );
}

function Devices({ account, onReload }: { account: BambuAccountView; onReload: () => Promise<void> }) {
  const [devices, setDevices] = useState<DeviceRow[] | null>(null);
  const [linking, setLinking] = useState<string | null>(null);

  const link = async (d: DeviceRow, on: boolean) => {
    setLinking(d.dev_id);
    setErr("");
    try {
      if (on) await bambuApi.link(account.id, d.dev_id);
      else await bambuApi.unlink(account.id, d.dev_id);
      setDevices(await bambuApi.devices(account.id));
      await onReload();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setLinking(null);
    }
  };
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);

  const fetchList = useCallback(async () => {
    setBusy(true);
    setErr("");
    try {
      setDevices(await bambuApi.devices(account.id));
    } catch (e) {
      setErr(errText(e));
      setDevices(null);
    } finally {
      setBusy(false);
    }
  }, [account.id]);

  // Once per mount; the card remounts this after each successful sign-in. The account
  // row is reloaded afterwards so its state reflects this call (ok or token rejected).
  useEffect(() => {
    void fetchList().then(onReload);
  }, [fetchList, onReload]);

  return (
    <div className="bc__devices">
      <div className="bc__devices-head">
        <span className="auth__cap">Devices</span>
        <Button
          variant="small"
          disabled={busy}
          onClick={() => {
            void fetchList().then(onReload);
          }}
        >
          {busy ? "Loading…" : "Refresh"}
        </Button>
      </div>
      {err && <p className="auth__hint bc__err" role="alert">{err}</p>}
      {devices && devices.length === 0 && <p className="auth__hint">No printers are bound to this account.</p>}
      {devices && devices.length > 0 && (
        <table className="bc__table">
          <thead>
            <tr>
              <th scope="col">Name</th>
              <th scope="col">Model</th>
              <th scope="col">Serial</th>
              <th scope="col">Online</th>
              <th scope="col">Foreman printer</th>
            </tr>
          </thead>
          <tbody>
            {devices.map((d) => (
              <tr key={d.dev_id}>
                <td>{d.name || "—"}</td>
                <td>{d.dev_product_name ?? d.dev_model_name ?? "—"}</td>
                <td className="auth__mono">{d.dev_id}</td>
                <td>
                  {d.online ? (
                    <StatusChip tone="ok" symbol="●" word="Online" />
                  ) : (
                    <StatusChip tone="off" symbol="○" word="Offline" />
                  )}
                </td>
                <td>
                  {(() => {
                    const act = deviceAction(d);
                    const busyRow = linking === d.dev_id;
                    if (act.kind === "linked") {
                      return (
                        <span className="bc__linked">
                          <span>{act.label}</span>
                          <Button
                            variant="small"
                            disabled={linking !== null}
                            title="Remove this printer's Bambu Cloud path (the printer stays)"
                            onClick={() => void link(d, false)}
                          >
                            {busyRow ? "…" : "Unlink"}
                          </Button>
                        </span>
                      );
                    }
                    return (
                      <Button
                        variant="small"
                        disabled={linking !== null}
                        title={
                          act.kind === "attach"
                            ? "Give this printer a Bambu Cloud path (last, after its LAN paths)"
                            : "Add a Bambu printer for this device, watched over Bambu Cloud"
                        }
                        onClick={() => void link(d, true)}
                      >
                        {busyRow ? "…" : act.label}
                      </Button>
                    );
                  })()}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

function RemoveConfirm({
  account,
  onCancel,
  onRemoved,
}: {
  account: BambuAccountView;
  onCancel: () => void;
  onRemoved: () => void;
}) {
  const api = useContext(Calls);
  const personal = useContext(Personal);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const remove = async () => {
    setBusy(true);
    setErr("");
    try {
      await api.remove(account.id);
      onRemoved();
    } catch (e) {
      setErr(errText(e));
      setBusy(false);
    }
  };
  return (
    <div className="bc__inner bc__remove" role="group" aria-label={`Remove ${account.label}`}>
      <div className="bc__remove-text">
        <strong>Remove “{account.label}”?</strong>
        <div className="auth__hint">
          {personal ? "MakerWorld imports then use the server's default account, if there is one." : removeWarning(account)} The stored
          token is deleted.
        </div>
      </div>
      {err && <p className="auth__hint bc__err" role="alert">{err}</p>}
      <div className="bc__actions">
        <Button variant="danger" disabled={busy} onClick={() => void remove()}>
          {busy ? "Removing…" : "Remove account"}
        </Button>
        <Button onClick={onCancel} disabled={busy}>Cancel</Button>
      </div>
    </div>
  );
}
