// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import type { MakerworldUsage, ProfileVariant } from "../api/modelsWeb";
import {
  atLimit,
  categoryOptions,
  commercialOk,
  compact,
  duration,
  fitVerdict,
  modelFits,
  htmlToParagraphs,
  licenceShort,
  licenceTone,
  looksLikeLink,
  modelFromSerial,
  modelKey,
  usageFor,
  usageText,
} from "./logic";

const profile = (name: string, nozzle: number | null, also: string[] = []): ProfileVariant => ({
  id: "1",
  profile_id: null,
  title: "p",
  cover: null,
  is_default: true,
  printer: { code: "X", name, nozzle },
  also_fits: also.map((n) => ({ code: n, name: n, nozzle })),
  needs_ams: false,
  seconds: null,
  grams: null,
  filaments: [],
  plates: [],
  rating: null,
  rating_count: null,
  downloads: null,
  prints: null,
  size_bytes: null,
  imported_at: null,
});

const usage = (u: Partial<MakerworldUsage>): MakerworldUsage => ({
  account_id: 1,
  label: "Workshop",
  own: false,
  is_default: false,
  owner: null,
  today: 0,
  limit: null,
  blocked_until: null,
  ...u,
});

describe("licences", () => {
  it("commercial use follows the CC terms on both sites' spellings", () => {
    expect(["CC0", "BY", "BY-SA", "BY-ND", "CC-BY-SA", "cc by"].map(commercialOk)).toEqual([true, true, true, true, true, true]);
    expect(["BY-NC", "CC-BY-NC-SA", "Standard Digital File License", "", null].map(commercialOk)).toEqual([false, false, false, false, false]);
  });
  it("tones: ok for commercial, warn for non-commercial CC, bad for personal use", () => {
    expect([licenceTone("BY"), licenceTone("BY-NC-ND"), licenceTone("Standard Digital File License"), licenceTone(null)]).toEqual(["ok", "warn", "bad", "off"]);
    expect(licenceShort("Standard Digital File License")).toBe("SDFL");
    expect(licenceShort("CC-BY-NC-SA")).toBe("BY-NC-SA");
  });
});

describe("numbers and text", () => {
  it("compact counts and durations", () => {
    expect([compact(950), compact(1200), compact(12400), compact(2_500_000), compact(null)]).toEqual(["950", "1.2k", "12k", "2.5M", "–"]);
    expect([duration(1320), duration(3900), duration(7200), duration(null)]).toEqual(["22 min", "1 h 5 min", "2 h", null]);
  });
  it("links are told from searches", () => {
    expect(looksLikeLink("https://makerworld.com/en/models/1#profileId-2")).toBe(true);
    expect(looksLikeLink("cable clip")).toBe(false);
  });
  it("description HTML becomes plain paragraphs, scripts dropped", () => {
    expect(htmlToParagraphs("<p>One <b>bold</b></p><script>x()</script><ul><li>Two</li></ul>")).toEqual(["One bold", "Two"]);
    expect(htmlToParagraphs("")).toEqual([]);
  });
  it("category children are indented under their parent", () => {
    expect(categoryOptions([{ id: "1", name: "Tools", children: [{ id: "2", name: "Clips", children: [] }] }])).toEqual([
      ["1", "Tools"],
      ["2", " Clips"],
    ]);
  });
});

describe("fleet fit", () => {
  const fleet = [
    { name: "A1 #1", model: "A1", nozzle: 0.4 },
    { name: "HellX", model: "X1 Carbon", nozzle: 0.4 },
  ];
  it("model names match across spellings", () => {
    expect(modelKey("Bambu Lab X1 Carbon")).toBe(modelKey("X1C"));
    expect(modelFromSerial("01P00C123")).toBe("P1S");
    expect(modelFromSerial(null)).toBeNull();
  });
  it("fits, wrong nozzle, other printer", () => {
    expect(fitVerdict(profile("A1", 0.4), fleet)).toMatchObject({ tone: "ok", fits: true, text: "✔ Fits A1" });
    expect(fitVerdict(profile("P1S", 0.4, ["X1C"]), fleet)).toMatchObject({ tone: "ok", text: "✔ Fits X1 Carbon" });
    expect(fitVerdict(profile("A1", 0.2), fleet)).toMatchObject({ tone: "bad", fits: false });
    expect(fitVerdict(profile("H2D", 0.4), fleet)).toMatchObject({ tone: "warn", text: "⚠ Made for H2D. Slice for your printer." });
  });
  it("lists every printer it fits, its own model first", () => {
    const home = [
      { name: "X2D", model: "X2D", nozzle: 0.4 },
      { name: "bambu", model: "A1", nozzle: 0.4 },
    ];
    const v = fitVerdict(profile("A1", 0.4, ["X2D", "P1S"]), home);
    expect(v).toMatchObject({ fits: true, text: "✔ Fits A1 · X2D", printers: ["bambu (A1)", "X2D"] });
    // The model: X2D through both profiles, the A1 through one.
    expect(modelFits([profile("X2D", 0.4), profile("A1", 0.4, ["X2D"])], home)).toEqual([
      { printer: "X2D", profiles: 2 },
      { printer: "bambu (A1)", profiles: 1 },
    ]);
  });
});

describe("MakerWorld usage", () => {
  it("own account first, then the default", () => {
    const own = usage({ account_id: 2, own: true, label: "Mine", today: 3, limit: 8 });
    const def = usage({ is_default: true, owner: "Thomas" });
    expect(usageFor([def, own])).toBe(own);
    expect(usageFor([def])).toBe(def);
    expect(usageFor([usage({})])).toBeNull();
    expect(usageText(own)).toBe("3 of 8 downloads today · your account");
    expect(usageText(def)).toBe("0 downloads today · default: Workshop (Thomas's)");
  });
  it("limit reached by count or by a refusal", () => {
    expect(atLimit(usage({ today: 8, limit: 8 }))).toBe(true);
    expect(atLimit(usage({ today: 1, blocked_until: "2999-01-01T00:00:00Z" }))).toBe(true);
    expect(atLimit(usage({ today: 1, limit: 8 }))).toBe(false);
  });
});
