/**
 * Settings → People (doc 22 W1, W4): who can use Foreman and what they may do.
 * Add a person with a one-time invite link (+ QR), or a temporary password; change
 * a role, set an end date, disable, reset a password, sign out, delete.
 */
import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { usersApi, type Catalogue, type Invite, type LinkResult, type PeopleList, type Role, type User } from "../api/users";
import type { AuditEvent } from "../api/types/AuditEvent";
import { usePerms } from "../auth/permissions";
import { Button, confirmDialog, DateField, EmptyState, StatusChip, relTime, type Tone } from "../ui";
import Select from "../ui/Select";

const ROLE_LABEL: Record<Role, string> = { owner: "Owner", admin: "Admin", operator: "Operator", viewer: "Viewer" };

/** The two-line "can / can't" on the role cards. */
const ROLE_SUMMARY: Record<Role, [string, string]> = {
  owner: ["Everything, and can't be removed.", "—"],
  admin: ["Everything: printers, people, settings.", "Can't change the owner."],
  operator: ["Start, pause and cancel prints, jog, files, spools.", "Can't add printers, people or change settings."],
  viewer: ["Watch the fleet, cameras, queue, library and spools.", "Can't start or touch prints."],
};

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** SQLite `YYYY-MM-DD HH:MM:SS` (UTC) or RFC 3339 → epoch ms. */
function parseTs(ts: string): number {
  return Date.parse(ts.includes("T") ? ts : `${ts.replace(" ", "T")}Z`);
}

/** A DateField value → end of that day, local time, as RFC 3339. */
function dayEnd(day: string): string | null {
  if (!day) return null;
  const d = new Date(`${day}T23:59:59`);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

function dayOf(ts: string | null): string {
  if (!ts) return "";
  const d = new Date(parseTs(ts));
  if (Number.isNaN(d.getTime())) return "";
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

function status(u: User, now: number): { tone: Tone; symbol: string; word: string } {
  if (u.disabled_at) return { tone: "off", symbol: "○", word: "Disabled" };
  if (u.expires_at) {
    const left = parseTs(u.expires_at) - now;
    if (left <= 0) return { tone: "off", symbol: "○", word: "Access ended" };
    const days = Math.ceil(left / 86_400_000);
    if (days <= 14) return { tone: "warn", symbol: "◷", word: `Ends in ${days} d` };
  }
  return { tone: "ok", symbol: "●", word: "Active" };
}

/** People changes carry a sentence; request rows are "POST /api/…" with the HTTP status as summary. */
function eventText(ev: AuditEvent): string {
  if (ev.summary && !/^\d{3}$/.test(ev.summary)) return ev.summary;
  const failed = ev.summary && !ev.summary.startsWith("2") ? ` (${ev.summary})` : "";
  return `${ev.action}${failed}`;
}

/** "Link works 31 h more" / "Link expired" for an invite (unix seconds). */
function linkLeft(expires: number, now: number): string {
  const h = Math.floor((expires * 1000 - now) / 3_600_000);
  if (expires * 1000 <= now) return "Link expired";
  return h < 1 ? "Link works < 1 h more" : `Link works ${h} h more`;
}

function Avatar({ name }: { name: string }) {
  return (
    <span className="ppl-avatar" aria-hidden="true">
      {(name.trim()[0] ?? "?").toUpperCase()}
    </span>
  );
}

/** A link shown once: copy, QR, how long it works. */
function LinkCard({ link, title, onDone }: { link: LinkResult; title: string; onDone: () => void }) {
  const [copied, setCopied] = useState(false);
  const hours = Math.max(1, Math.round((link.expires_at * 1000 - Date.now()) / 3_600_000));
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(link.url);
      setCopied(true);
    } catch {
      /* clipboard blocked: the link is selectable */
    }
  };
  return (
    <div className="ppl-link" role="status">
      <b>{title}</b>
      {link.qr_svg && (
        // Server-rendered black/white SVG of the link (no script, no external refs).
        <div className="ppl-link__qr" aria-label="QR code of the link" role="img" dangerouslySetInnerHTML={{ __html: link.qr_svg }} />
      )}
      <code className="ppl-link__url">{link.url}</code>
      <span className="auth__hint">Valid {hours} h, works once. Open it on their phone or send it to them.</span>
      <div className="ppl-actions">
        <Button variant="primary" onClick={() => void copy()}>
          {copied ? "Copied" : "Copy link"}
        </Button>
        <Button onClick={onDone}>Done</Button>
      </div>
    </div>
  );
}

function RolePicker({ roles, value, onChange }: { roles: Role[]; value: Role; onChange: (r: Role) => void }) {
  return (
    <div className="ppl-roles" role="radiogroup" aria-label="Role">
      {roles.map((r) => (
        <label key={r} className="ppl-role" data-on={value === r || undefined}>
          <span className="ppl-role__head">
            <input className="ui-mark ui-mark--radio" type="radio" name="ppl-role" value={r} checked={value === r} onChange={() => onChange(r)} />
            <b>{ROLE_LABEL[r]}</b>
          </span>
          <span>✓ {ROLE_SUMMARY[r][0]}</span>
          <span className="ppl-role__no">✕ {ROLE_SUMMARY[r][1]}</span>
        </label>
      ))}
    </div>
  );
}

/** W1: name, role, optional end date → invite link (or a temporary password). */
function AddPerson({ roles, onDone, onCancel }: { roles: Role[]; onDone: () => void; onCancel: () => void }) {
  const [name, setName] = useState("");
  const [role, setRole] = useState<Role>(roles.includes("operator") ? "operator" : roles[roles.length - 1]);
  const [ends, setEnds] = useState("");
  const [temp, setTemp] = useState(false);
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [link, setLink] = useState<LinkResult | null>(null);
  const [made, setMade] = useState<User | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const ready = name.trim() !== "" && (!temp || (username.trim() !== "" && password.length >= 10));

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError("");
    try {
      if (temp) {
        setMade(
          await usersApi.create({
            username: username.trim(),
            display_name: name.trim(),
            password,
            role,
            expires_at: dayEnd(ends),
          }),
        );
      } else {
        setLink(await usersApi.invite({ display_name: name.trim(), role, access_ends: dayEnd(ends) }));
      }
    } catch (err) {
      setError(errText(err));
    } finally {
      setBusy(false);
    }
  };

  if (link) return <LinkCard link={link} title={`Invite for ${name.trim()} (${ROLE_LABEL[role]})`} onDone={onDone} />;
  if (made) {
    return (
      <div className="ppl-link" role="status">
        <b>{made.display_name} can sign in now</b>
        <span>
          Username <span className="auth__mono">{made.username}</span> with the temporary password you set. They pick their own
          at first sign-in.
        </span>
        <div className="ppl-actions">
          <Button variant="primary" onClick={onDone}>
            Done
          </Button>
        </div>
      </div>
    );
  }

  return (
    <form className="ppl-add" onSubmit={(e) => void submit(e)} aria-label="Add person">
      <label className="auth__field">
        <span>Name</span>
        <input className="auth__input" value={name} onChange={(e) => setName(e.target.value)} maxLength={64} autoFocus />
      </label>
      <RolePicker roles={roles} value={role} onChange={setRole} />
      <div className="auth__field">
        <span>Access ends (optional)</span>
        <DateField aria-label="Access ends" className="ui-select--block" placeholder="Never" value={ends} onChange={setEnds} />
      </div>
      {temp && (
        <div className="ppl-temp">
          <label className="auth__field">
            <span>Username</span>
            <input
              className="auth__input"
              value={username}
              onChange={(e) => setUsername(e.target.value.replace(/\s/g, ""))}
              autoCapitalize="none"
              spellCheck={false}
              autoComplete="off"
            />
          </label>
          <label className="auth__field">
            <span>Temporary password</span>
            <input
              type="text"
              className="auth__input auth__mono"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              autoComplete="off"
            />
            <span className="auth__hint">At least 10 characters. They change it at first sign-in.</span>
          </label>
        </div>
      )}
      {error && (
        <div role="alert" className="auth__alert">
          {error}
        </div>
      )}
      <div className="ppl-actions">
        <Button type="submit" variant="primary" disabled={!ready || busy}>
          {temp ? "Create person" : "Create invite link"}
        </Button>
        <Button onClick={onCancel}>Cancel</Button>
        <button type="button" className="ppl-textbtn" onClick={() => setTemp((t) => !t)}>
          {temp ? "Use an invite link instead" : "Set a temporary password instead"}
        </button>
      </div>
    </form>
  );
}

/** W4: one person's access and the danger zone. */
function PersonPanel({
  user,
  self,
  roles,
  onChanged,
}: {
  user: User;
  self: boolean;
  roles: Role[];
  onChanged: () => void;
}) {
  const perms = usePerms();
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [link, setLink] = useState<LinkResult | null>(null);
  const [events, setEvents] = useState<AuditEvent[] | null>(null);
  const owner = user.role === "owner";
  const canManage = !owner && !self && roles.includes(user.role);

  useEffect(() => {
    if (!perms.can("audit.view")) return;
    usersApi.audit({ user_id: user.id, limit: 8 }).then(setEvents, () => setEvents([]));
  }, [user.id, perms]);

  const run = async (what: () => Promise<unknown>, done?: string) => {
    setError("");
    setNote("");
    try {
      await what();
      if (done) setNote(done);
      onChanged();
    } catch (e) {
      setError(errText(e));
    }
  };

  return (
    <div className="ppl-panel">
      {owner && <p className="auth__hint">The owner can't be changed here. Owner password: run <span className="auth__mono">foreman-server reset-admin</span> on the server.</p>}
      {self && !owner && <p className="auth__hint">This is you. Change your own password under Security &amp; access.</p>}
      {canManage && (
        <>
          <div className="ppl-fields">
            <div className="auth__field">
              <label htmlFor={`ppl-role-${user.id}`}>Role</label>
              <Select<Role>
                id={`ppl-role-${user.id}`}
                block
                value={user.role}
                options={roles.map((r) => ({ value: r, label: ROLE_LABEL[r] }))}
                onChange={(r) =>
                  void run(() => usersApi.update(user.id, { role: r }), "Role changed; they were signed out.")
                }
              />
            </div>
            <div className="auth__field">
              <span>Access ends</span>
              <DateField
                aria-label="Access ends"
                className="ui-select--block"
                placeholder="Never"
                value={dayOf(user.expires_at)}
                onChange={(day) => {
                  const v = dayEnd(day);
                  if (dayOf(v) !== dayOf(user.expires_at)) void run(() => usersApi.update(user.id, { expires_at: v }));
                }}
              />
            </div>
          </div>
          {link && <LinkCard link={link} title={`Password reset link for ${user.display_name}`} onDone={() => setLink(null)} />}
          <div className="ppl-actions">
            <Button onClick={() => void run(async () => setLink(await usersApi.resetLink(user.id)))}>Reset password</Button>
            <Button
              onClick={() =>
                void run(async () => {
                  const r = await usersApi.signOut(user.id);
                  setNote(`Signed out of ${r.signed_out} device${r.signed_out === 1 ? "" : "s"}.`);
                })
              }
            >
              Sign out everywhere
            </Button>
            <Button onClick={() => void run(() => usersApi.update(user.id, { disabled: !user.disabled_at }))}>
              {user.disabled_at ? "Enable" : "Disable"}
            </Button>
            <Button
              variant="danger"
              onClick={async () => {
                if (await confirmDialog({ title: `Delete ${user.display_name}?`, body: "Their sessions and API keys stop working. This can't be undone.", action: "Delete", danger: true }))
                  void run(() => usersApi.remove(user.id));
              }}
            >
              Delete
            </Button>
          </div>
        </>
      )}
      {!canManage && !owner && !self && <p className="auth__hint">Only someone with a higher role can change this person.</p>}
      {note && <p className="auth__hint auth__hint--ok">{note}</p>}
      {error && (
        <div role="alert" className="auth__alert">
          {error}
        </div>
      )}
      {events && (
        <div className="ppl-activity">
          <span className="auth__cap">Recent activity</span>
          {events.length === 0 ? (
            <span className="auth__hint">Nothing yet.</span>
          ) : (
            <ul role="list">
              {events.map((ev) => (
                <li key={ev.id}>
                  <span className="ppl-activity__what">{eventText(ev)}</span>
                  <span className="auth__hint">{relTime(ev.at)}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}

/** Read-only grid: what each preset role may do, grouped like the catalogue. */
function RoleGrid({ catalogue }: { catalogue: Catalogue }) {
  const groups = useMemo(() => {
    const m = new Map<string, typeof catalogue.permissions>();
    catalogue.permissions.forEach((p) => m.set(p.group, [...(m.get(p.group) ?? []), p]));
    return [...m.entries()];
  }, [catalogue]);
  const roles = catalogue.roles;
  return (
    <div className="ppl-grid-frame">
      <table className="ppl-grid">
        <thead>
          <tr>
            <th scope="col">Permission</th>
            {roles.map((r) => (
              <th key={r.id} scope="col">
                {r.label}
              </th>
            ))}
          </tr>
        </thead>
        {groups.map(([group, ps]) => (
          <tbody key={group}>
            <tr>
              <th scope="rowgroup" colSpan={roles.length + 1} className="ppl-grid__group">
                {group}
              </th>
            </tr>
            {ps.map((p) => (
              <tr key={p.id}>
                <th scope="row">{p.label}</th>
                {roles.map((r) => (
                  <td key={r.id} aria-label={r.permissions.includes(p.id) ? "yes" : "no"}>
                    {r.permissions.includes(p.id) ? "✓" : "·"}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        ))}
      </table>
    </div>
  );
}

type Filter = "all" | Role | "invited";

export default function PeopleSection() {
  const [data, setData] = useState<PeopleList | null>(null);
  const [catalogue, setCatalogue] = useState<Catalogue | null>(null);
  const [error, setError] = useState("");
  const [adding, setAdding] = useState(false);
  const [open, setOpen] = useState<number | null>(null);
  const [filter, setFilter] = useState<Filter>("all");
  const [showRoles, setShowRoles] = useState(false);
  const [inviteLink, setInviteLink] = useState<{ id: number; link: LinkResult } | null>(null);

  const load = useCallback(() => {
    usersApi.list().then(setData, (e) => setError(errText(e)));
  }, []);
  useEffect(() => {
    load();
    usersApi.catalogue().then(setCatalogue, () => {});
  }, [load]);

  const now = Date.now();
  const users = data?.users ?? [];
  const invites = data?.invites ?? [];
  const shown = filter === "invited" ? [] : users.filter((u) => filter === "all" || u.role === filter);
  const shownInvites = filter === "all" || filter === "invited" ? invites : invites.filter((i) => i.role === filter);

  const counts: [Filter, string, number][] = [
    ["all", "All", users.length + invites.length],
    ...(["owner", "admin", "operator", "viewer"] as Role[]).map((r): [Filter, string, number] => [
      r,
      ROLE_LABEL[r],
      users.filter((u) => u.role === r).length,
    ]),
    ["invited", "Invited", invites.length],
  ];

  const inviteAction = async (i: Invite, what: "renew" | "cancel") => {
    setError("");
    try {
      if (what === "renew") setInviteLink({ id: i.id, link: await usersApi.renewInvite(i.id) });
      else if (await confirmDialog({ title: `Cancel the invite for ${i.display_name}?`, body: "The link stops working.", action: "Cancel invite", dismiss: "Keep it", danger: true })) {
        await usersApi.cancelInvite(i.id);
      }
      load();
    } catch (e) {
      setError(errText(e));
    }
  };

  return (
    <section aria-labelledby="people-heading">
      <h2 id="people-heading" className="ppl-h2">
        People
      </h2>

      <div className="ppl-toolbar">
        <div className="ppl-chips" role="group" aria-label="Filter by role">
          {counts
            .filter(([f, , n]) => f === "all" || n > 0)
            .map(([f, label, n]) => (
              <button key={f} type="button" className="ppl-chip" aria-pressed={filter === f} onClick={() => setFilter(f)}>
                {label} <span className="ppl-chip__n">{n}</span>
              </button>
            ))}
        </div>
        {!adding && (
          <Button variant="primary" onClick={() => setAdding(true)} disabled={!data || data.assignable_roles.length === 0}>
            Add person
          </Button>
        )}
      </div>

      {adding && data && (
        <AddPerson
          roles={data.assignable_roles}
          onCancel={() => setAdding(false)}
          onDone={() => {
            setAdding(false);
            load();
          }}
        />
      )}

      {error && (
        <div role="alert" className="auth__alert">
          {error}
        </div>
      )}

      {!data ? null : shown.length === 0 && shownInvites.length === 0 ? (
        <EmptyState>Nobody here.</EmptyState>
      ) : (
        <ul className="ppl-list" role="list">
          {shown.map((u) => {
            const st = status(u, now);
            const isOpen = open === u.id;
            return (
              <li key={u.id} className="ppl-row" data-open={isOpen || undefined}>
                <button
                  type="button"
                  className="ppl-row__head"
                  aria-expanded={isOpen}
                  onClick={() => setOpen(isOpen ? null : u.id)}
                >
                  <Avatar name={u.display_name} />
                  <span className="ppl-row__name">
                    <b>{u.display_name}</b>
                    <span className="auth__hint">
                      @{u.username}
                      {u.id === data.me ? " · you" : ""}
                    </span>
                  </span>
                  <span className="ppl-role-chip" data-role={u.role}>
                    {ROLE_LABEL[u.role]}
                  </span>
                  <span className="ppl-row__seen auth__hint">{u.last_seen_at ? relTime(u.last_seen_at) : "never"}</span>
                  <StatusChip tone={st.tone} symbol={st.symbol} word={st.word} />
                </button>
                {isOpen && <PersonPanel user={u} self={u.id === data.me} roles={data.assignable_roles} onChanged={load} />}
              </li>
            );
          })}
          {shownInvites.map((i) => (
            <li key={`i${i.id}`} className="ppl-row">
              <div className="ppl-row__head ppl-row__head--static">
                <Avatar name={i.display_name} />
                <span className="ppl-row__name">
                  <b>{i.display_name}</b>
                  <span className="auth__hint">{linkLeft(i.expires_at, now)}</span>
                </span>
                <span className="ppl-role-chip" data-role={i.role}>
                  {ROLE_LABEL[i.role]}
                </span>
                <span className="ppl-row__seen" />
                <StatusChip tone="info" symbol="✉" word="Invited" />
              </div>
              <div className="ppl-panel">
                {inviteLink?.id === i.id && (
                  <LinkCard link={inviteLink.link} title={`New invite link for ${i.display_name}`} onDone={() => setInviteLink(null)} />
                )}
                <div className="ppl-actions">
                  <Button variant="small" onClick={() => void inviteAction(i, "renew")}>
                    New link
                  </Button>
                  <Button variant="small" onClick={() => void inviteAction(i, "cancel")}>
                    Cancel invite
                  </Button>
                </div>
              </div>
            </li>
          ))}
        </ul>
      )}

      {catalogue && (
        <div className="ppl-rolesinfo">
          <button type="button" className="ppl-textbtn" aria-expanded={showRoles} onClick={() => setShowRoles((s) => !s)}>
            {showRoles ? "Hide" : "What each role can do"}
          </button>
          {showRoles && <RoleGrid catalogue={catalogue} />}
        </div>
      )}
    </section>
  );
}
