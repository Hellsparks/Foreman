import { describe, expect, it } from "vitest";
import { makePerms, pageNeeds } from "./permissions";
import { joinToken } from "./JoinScreens";

const me = (permissions: string[]) => ({
  username: "anna",
  kind: "session" as const,
  user_id: 2,
  display_name: "Anna",
  role: "operator" as const,
  role_label: "Operator",
  permissions,
  all_printers: true,
  printer_ids: [],
  expires_at: null,
  must_change_password: false,
});

describe("permissions", () => {
  it("can / canAny follow /me, labels come from the catalogue", () => {
    const p = makePerms(me(["fleet.view", "print.start"]), {
      permissions: [{ id: "printer.manage", group: "Printer setup", label: "Add and edit printers" }],
      roles: [],
    });
    expect(p.can("print.start")).toBe(true);
    expect(p.can("printer.manage")).toBe(false);
    expect(p.canAny(["calibration.run", "fleet.view"])).toBe(true);
    expect(p.canAny([])).toBe(true);
    expect(p.label("printer.manage")).toBe("Add and edit printers");
    expect(p.label("unknown.perm")).toBe("unknown.perm");
  });

  it("pages are matched by their first segment", () => {
    expect(pageNeeds("/printer/3")).toEqual(["fleet.view"]);
    expect(pageNeeds("/jobs")).toEqual(["queue.view"]);
    expect(pageNeeds("/settings/people")).toEqual([]);
    expect(pageNeeds("/nowhere")).toEqual([]);
  });

  it("an invite link carries its token in the fragment only", () => {
    expect(joinToken({ pathname: "/join", hash: "#fmi_abc" })).toBe("fmi_abc");
    expect(joinToken({ pathname: "/join", hash: "#other" })).toBeNull();
    expect(joinToken({ pathname: "/fleet", hash: "#fmi_abc" })).toBeNull();
  });
});
