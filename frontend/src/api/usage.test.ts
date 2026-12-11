import { describe, expect, it } from "vitest";
import { attributeJobOf, percentText, shareOf, wideSpoolOf } from "./usage";

describe("usage settings text", () => {
  it("shows shares as percent and reads them back", () => {
    expect(percentText(0.05)).toBe("5");
    expect(percentText(0.125)).toBe("12.5");
    expect(shareOf("5")).toBe(0.05);
    expect(shareOf("0")).toBe(0);
    expect(shareOf("100")).toBe(1);
  });

  it("refuses what is not a percentage", () => {
    expect(shareOf("")).toBeNull();
    expect(shareOf("abc")).toBeNull();
    expect(shareOf("-1")).toBeNull();
    expect(shareOf("101")).toBeNull();
  });

  it("reads the job or spool out of an attention kind", () => {
    expect(attributeJobOf("usage_attribute:42")).toBe(42);
    expect(attributeJobOf("usage_attribute:x")).toBeNull();
    expect(attributeJobOf("error")).toBeNull();
    expect(wideSpoolOf("usage_wide:7")).toBe(7);
    expect(wideSpoolOf("usage_attribute:7")).toBeNull();
  });
});
