/**
 * Pre-app screens for people (doc 22): joining from an invite link, setting a new
 * password from a reset link, and the forced change after a temporary password.
 */
import { useEffect, useState, type FormEvent } from "react";
import type { ServerInfo } from "../api/client";
import { usersApi, type LinkInfo, type Me } from "../api/users";
import Checkbox from "../ui/Checkbox";
import { AuthShell } from "./AuthScreens";

const MIN_PASSWORD = 10;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** The token of an invite/reset link: `/join#fmi_…` (the fragment never reaches a server). */
export function joinToken(loc: Pick<Location, "pathname" | "hash">): string | null {
  if (loc.pathname !== "/join") return null;
  const t = decodeURIComponent(loc.hash.replace(/^#/, "")).trim();
  return t.startsWith("fmi_") ? t : null;
}

const ROLE_WORDS: Record<string, string> = {
  owner: "Owner",
  admin: "Admin",
  operator: "Operator",
  viewer: "Viewer",
};

function PasswordFields({
  pw,
  pw2,
  setPw,
  setPw2,
  label = "Password",
}: {
  pw: string;
  pw2: string;
  setPw: (v: string) => void;
  setPw2: (v: string) => void;
  label?: string;
}) {
  const ok = pw.length >= MIN_PASSWORD;
  return (
    <>
      <label className="auth__field">
        <span>{label}</span>
        <input type="password" className="auth__input" value={pw} onChange={(e) => setPw(e.target.value)} autoComplete="new-password" />
        <span className={pw.length === 0 ? "auth__hint" : ok ? "auth__hint auth__hint--ok" : "auth__hint auth__hint--warn"}>
          {pw.length === 0 ? "At least 10 characters." : ok ? "✓ Long enough" : `${MIN_PASSWORD - pw.length} more characters`}
        </span>
      </label>
      <label className="auth__field">
        <span>Repeat password</span>
        <input type="password" className="auth__input" value={pw2} onChange={(e) => setPw2(e.target.value)} autoComplete="new-password" />
        <span className={pw2 === pw ? "auth__hint auth__hint--ok" : "auth__hint auth__hint--warn"}>
          {pw2.length === 0 ? " " : pw2 === pw ? "✓ Matches" : "Does not match yet"}
        </span>
      </label>
    </>
  );
}

/** What the invited person sees on their phone: who invited them, as what; pick a username and password. */
export function JoinView({
  info,
  addr,
  token,
  onDone,
  onCancel,
}: {
  info: ServerInfo;
  addr: string;
  token: string;
  onDone: () => void;
  onCancel: () => void;
}) {
  const [link, setLink] = useState<LinkInfo | null>(null);
  const [bad, setBad] = useState("");
  const [username, setUsername] = useState("");
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const [remember, setRemember] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    usersApi.linkInfo(token).then(setLink, (e) => setBad(errText(e)));
  }, [token]);

  const invite = link?.kind === "invite";
  const ready = (!invite || username.trim() !== "") && pw.length >= MIN_PASSWORD && pw === pw2;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError("");
    try {
      await usersApi.redeem({
        token,
        username: invite ? username.trim() : undefined,
        password: pw,
        remember,
      });
      onDone();
    } catch (err) {
      setError(errText(err));
      setBusy(false);
    }
  };

  if (bad) {
    return (
      <AuthShell label={addr} crumb="Invite">
        <div className="auth__form">
          <h1 className="auth__title">This link doesn't work</h1>
          <div role="alert" className="auth__alert">{bad}</div>
          <div className="auth__actions">
            <button type="button" className="auth__btn auth__btn--pri" onClick={onCancel}>
              Go to sign in
            </button>
          </div>
        </div>
      </AuthShell>
    );
  }
  if (!link) return <AuthShell label={addr} crumb="Invite" />;

  const role = ROLE_WORDS[link.role] ?? link.role;
  return (
    <AuthShell label={addr} crumb={invite ? "Invite" : "New password"}>
      <form className="auth__form" onSubmit={(e) => void submit(e)}>
        <div>
          <h1 className="auth__title">{invite ? `Join ${info.name}` : `New password for ${link.display_name}`}</h1>
          <p className="auth__lead">
            {invite
              ? `${link.invited_by ?? "An admin"} invited ${link.display_name} as ${role}.`
              : `You sign in as ${link.username ?? link.display_name}. Pick a new password.`}
          </p>
        </div>
        {invite && (
          <label className="auth__field">
            <span>Username</span>
            <input
              type="text"
              className="auth__input"
              value={username}
              onChange={(e) => setUsername(e.target.value.replace(/\s/g, ""))}
              autoComplete="username"
              autoCapitalize="none"
              spellCheck={false}
              autoFocus
            />
          </label>
        )}
        <PasswordFields pw={pw} pw2={pw2} setPw={setPw} setPw2={setPw2} />
        {error && (
          <div role="alert" className="auth__alert">
            {error}
          </div>
        )}
        <Checkbox className="auth__check" checked={remember} onChange={setRemember}>
          <span>Keep me signed in on this device</span>
        </Checkbox>
        <div className="auth__actions">
          <button type="submit" className="auth__btn auth__btn--pri" disabled={!ready || busy}>
            {busy ? "Joining…" : invite ? "Join" : "Save and sign in"}
          </button>
        </div>
      </form>
    </AuthShell>
  );
}

/** After a temporary password: pick your own before anything else. */
export function ChangePasswordView({
  addr,
  me,
  onDone,
  onLogout,
}: {
  addr: string;
  me: Me;
  onDone: () => void;
  onLogout: () => void;
}) {
  const [current, setCurrent] = useState("");
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const ready = current !== "" && pw.length >= MIN_PASSWORD && pw === pw2;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError("");
    try {
      await usersApi.changePassword(current, pw);
      onDone();
    } catch (err) {
      setError(errText(err));
      setBusy(false);
    }
  };

  return (
    <AuthShell label={addr} crumb="New password">
      <form className="auth__form" onSubmit={(e) => void submit(e)}>
        <div>
          <h1 className="auth__title">Pick your own password</h1>
          <p className="auth__lead">Hi {me.display_name}. You signed in with a temporary password; set your own to continue.</p>
        </div>
        <label className="auth__field">
          <span>Temporary password</span>
          <input type="password" className="auth__input" value={current} onChange={(e) => setCurrent(e.target.value)} autoComplete="current-password" autoFocus />
        </label>
        <PasswordFields pw={pw} pw2={pw2} setPw={setPw} setPw2={setPw2} label="New password" />
        {error && (
          <div role="alert" className="auth__alert">
            {error}
          </div>
        )}
        <div className="auth__actions">
          <button type="submit" className="auth__btn auth__btn--pri" disabled={!ready || busy}>
            {busy ? "Saving…" : "Save and continue"}
          </button>
          <button type="button" className="auth__btn" onClick={onLogout}>
            Sign out
          </button>
        </div>
      </form>
    </AuthShell>
  );
}
