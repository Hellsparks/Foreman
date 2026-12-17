import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, ApiError, UNAUTHORIZED_EVENT, type ServerInfo } from "../api/client";
import { usersApi, type Catalogue, type Me } from "../api/users";
import { AuthShell, LoginView, SetupView } from "./AuthScreens";
import { ChangePasswordView, JoinView, joinToken } from "./JoinScreens";
import { makePerms, PermsProvider } from "./permissions";
import "./Auth.css";

interface AuthValue {
  username: string;
  /** Role, permissions, name; `null` only in old tests. */
  me: Me | null;
  logout: () => Promise<void>;
  /** Re-read `/me` (after a name or password change). */
  refresh: () => Promise<void>;
}

const AuthContext = createContext<AuthValue | null>(null);

/** Signed-in person + logout. Only usable below `<AuthGate>`. */
export function useAuth(): AuthValue {
  const v = useContext(AuthContext);
  if (!v) throw new Error("useAuth outside AuthGate");
  return v;
}

type Phase =
  | { kind: "loading" }
  | { kind: "offline"; message: string }
  | { kind: "setup"; info: ServerInfo }
  | { kind: "login"; info: ServerInfo }
  | { kind: "join"; info: ServerInfo; token: string }
  | { kind: "ready"; info: ServerInfo; me: Me };

/** Desktop-app hooks; the browser uses none of these (cookie session, same origin). */
export interface DesktopAuth {
  /** Shown in the frame and server row. */
  address: string;
  /** Store the bearer token from login/setup. */
  onToken: (token: string) => Promise<void> | void;
  /** The token stopped working (logout, expiry, revoked). Mode A mints a new one here. */
  onSignedOut: () => Promise<void> | void;
  onChangeServer?: () => void;
  /** Mode A: prefill the code the embedded server generated. */
  setupCode?: string;
  /** Mode A + "Let other devices connect": show setup even though the app token works. */
  forceSetup?: boolean;
}

/** Shows Setup, Sign-in or an invite page until the server accepts our session. */
export default function AuthGate({ children, desktop }: { children: ReactNode; desktop?: DesktopAuth }) {
  const [phase, setPhase] = useState<Phase>({ kind: "loading" });
  const [catalogue, setCatalogue] = useState<Catalogue | null>(null);
  const desktopRef = useRef(desktop);
  desktopRef.current = desktop;

  const resolve = useCallback(async () => {
    let info: ServerInfo;
    try {
      info = await api.serverInfo();
    } catch (e) {
      setPhase({ kind: "offline", message: e instanceof Error ? e.message : String(e) });
      return;
    }
    if (info.needs_setup && desktopRef.current?.forceSetup) {
      setPhase({ kind: "setup", info });
      return;
    }
    // An invite or reset link opened in the browser: that page, signed in or not.
    const token = desktopRef.current ? null : joinToken(window.location);
    if (token && !info.needs_setup) {
      setPhase({ kind: "join", info, token });
      return;
    }
    try {
      const me = await usersApi.me();
      setPhase({ kind: "ready", info, me });
      usersApi.catalogue().then(setCatalogue).catch(() => {});
    } catch (e) {
      // 403 = unclaimed server (only health, info and setup answer).
      if (e instanceof ApiError && (e.status === 401 || (e.status === 403 && info.needs_setup))) {
        setPhase(info.needs_setup ? { kind: "setup", info } : { kind: "login", info });
      } else {
        setPhase({ kind: "offline", message: e instanceof Error ? e.message : String(e) });
      }
    }
  }, []);

  useEffect(() => {
    void resolve();
  }, [resolve]);

  // Any protected call that comes back 401 (session expired, revoked, server
  // reset, account disabled) drops us back to the sign-in screen.
  useEffect(() => {
    const onUnauthorized = async () => {
      setPhase((p) => (p.kind === "ready" ? { kind: "loading" } : p));
      await desktopRef.current?.onSignedOut();
      await resolve();
    };
    const handler = () => void onUnauthorized();
    window.addEventListener(UNAUTHORIZED_EVENT, handler);
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, handler);
  }, [resolve]);

  const logout = useCallback(async () => {
    await api.logout().catch(() => {});
    await desktopRef.current?.onSignedOut();
    await resolve();
  }, [resolve]);

  const refresh = useCallback(async () => {
    try {
      const me = await usersApi.me();
      setPhase((p) => (p.kind === "ready" ? { ...p, me } : p));
    } catch {
      await resolve();
    }
  }, [resolve]);

  const signedIn = async (token: string | undefined) => {
    if (token) await desktopRef.current?.onToken(token);
    await resolve();
  };

  const me = phase.kind === "ready" ? phase.me : null;
  const perms = useMemo(() => makePerms(me, catalogue), [me, catalogue]);

  const addr = desktop?.address ?? window.location.host;
  const common = {
    addr,
    returnToken: !!desktop,
    onChange: desktop?.onChangeServer,
  };

  switch (phase.kind) {
    case "loading":
      return <AuthShell label={addr} crumb="Connecting" />;
    case "offline":
      return (
        <AuthShell label="Not connected" crumb="Connection">
          <div className="auth__form">
            <h1 className="auth__title">Can't reach the server</h1>
            <div role="alert" className="auth__alert">{phase.message}</div>
            <div className="auth__actions">
              <button type="button" className="auth__btn auth__btn--pri" onClick={() => void resolve()}>
                Try again
              </button>
              {desktop?.onChangeServer && (
                <button type="button" className="auth__btn" onClick={desktop.onChangeServer}>
                  Switch server
                </button>
              )}
            </div>
          </div>
        </AuthShell>
      );
    case "setup":
      return (
        <SetupView
          info={phase.info}
          {...common}
          prefillCode={desktop?.setupCode}
          onDone={(_, t) => void signedIn(t)}
        />
      );
    case "login":
      return <LoginView info={phase.info} {...common} onDone={(_, t) => void signedIn(t)} />;
    case "join":
      return (
        <JoinView
          info={phase.info}
          addr={addr}
          token={phase.token}
          onDone={() => {
            window.history.replaceState(null, "", "/fleet");
            void resolve();
          }}
          onCancel={() => {
            window.history.replaceState(null, "", "/");
            void resolve();
          }}
        />
      );
    case "ready":
      if (phase.me.must_change_password) {
        return <ChangePasswordView addr={addr} me={phase.me} onDone={() => void refresh()} onLogout={() => void logout()} />;
      }
      return (
        <AuthContext.Provider value={{ username: phase.me.username, me: phase.me, logout, refresh }}>
          <PermsProvider value={perms}>{children}</PermsProvider>
        </AuthContext.Provider>
      );
  }
}
