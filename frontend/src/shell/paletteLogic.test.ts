import { describe, expect, it } from "vitest";
import type { SearchHit } from "../api/search";
import {
  ACTIONS,
  buildGroups,
  emptyGroups,
  loadRecent,
  matchActions,
  pushRecent,
  RECENT_KEY,
  RECENT_MAX,
  settingsActions,
  type Recent,
} from "./paletteLogic";

const hit = (kind: SearchHit["kind"], id: number, title: string): SearchHit => ({
  kind,
  id,
  title,
  subtitle: null,
  href: `/${kind}/${id}`,
  colours: [],
});

describe("matchActions", () => {
  it("needs every word, in label or keywords", () => {
    expect(matchActions(ACTIONS, "add spool").map((a) => a.id)).toEqual(["add-spool"]);
    expect(matchActions(ACTIONS, "create").map((a) => a.id)).toContain("new-project");
    expect(matchActions(ACTIONS, "add nothing")).toEqual([]);
    expect(matchActions(ACTIONS, "  ")).toEqual([]);
  });

  it("puts label prefixes first", () => {
    const ids = matchActions(ACTIONS, "go").map((a) => a.id);
    expect(ids[0]).toBe("go-fleet");
    // "Print history" answers to "jobs" through its keywords, after "Go to Jobs".
    const jobs = matchActions(ACTIONS, "jobs").map((a) => a.id);
    expect(jobs.indexOf("go-jobs")).toBeLessThan(jobs.indexOf("go-history"));
  });

  it("turns settings sections into actions", () => {
    const s = settingsActions([{ id: "backup", label: "Backup" }]);
    expect(s[0]).toMatchObject({ label: "Settings: Backup", href: "/settings/backup" });
    expect(matchActions(s, "backup").length).toBe(1);
  });
});

describe("buildGroups", () => {
  const hits = [hit("printer", 1, "HellV0"), hit("spool", 42, "#42 Black"), hit("task", 3, "Belt tension")];

  it("groups hits by kind in server order, actions last", () => {
    const g = buildGroups("black", hits, ACTIONS);
    expect(g.map((x) => x.label)).toEqual(["Printers", "Spools", "Service tasks"]);
  });

  it("adds a Mark done row after each task hit", () => {
    const tasks = buildGroups("belt", hits, ACTIONS).find((x) => x.label === "Service tasks");
    expect(tasks?.options.map((o) => o.type)).toEqual(["hit", "done"]);
    expect(tasks?.options[1]).toMatchObject({ type: "done", key: "done:3" });
  });

  it("puts actions first when one starts with the query", () => {
    const g = buildGroups("add sp", hits, ACTIONS);
    expect(g[0].label).toBe("Actions");
    expect(g[0].options[0]).toMatchObject({ type: "action", key: "action:add-spool" });
  });
});

describe("recent items", () => {
  const a: Recent = { type: "action", id: "send" };
  const h: Recent = { type: "hit", hit: hit("printer", 1, "HellV0") };

  it("moves a repeat to the top and caps the list", () => {
    let list = pushRecent([], a);
    list = pushRecent(list, h);
    list = pushRecent(list, a);
    expect(list).toEqual([a, h]);
    for (let i = 0; i < 20; i++) list = pushRecent(list, { type: "hit", hit: hit("job", i, `j${i}`) });
    expect(list.length).toBe(RECENT_MAX);
  });

  it("loads only well-formed entries and survives junk", () => {
    const store = (v: string | null) => ({ getItem: (k: string) => (k === RECENT_KEY ? v : null) });
    expect(loadRecent(store(JSON.stringify([a, h, { type: "hit" }, 5])))).toEqual([a, h]);
    expect(loadRecent(store("{not json"))).toEqual([]);
    expect(loadRecent(null)).toEqual([]);
  });

  it("shows recents, then actions, when the field is empty", () => {
    const g = emptyGroups([h, a, { type: "action", id: "gone" }], ACTIONS, 3);
    expect(g.map((x) => x.label)).toEqual(["Recent", "Actions"]);
    expect(g[0].options.map((o) => o.key)).toEqual(["recent:printer:1", "recent:action:send"]);
    expect(g[1].options.length).toBe(3);
    expect(emptyGroups([], ACTIONS)[0].label).toBe("Actions");
  });
});
