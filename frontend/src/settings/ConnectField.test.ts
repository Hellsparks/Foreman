import { describe, expect, it } from "vitest";
import { linkText } from "./ConnectField";
import type { ConnectState } from "../api/client";

const base: ConnectState = {
  paired: false,
  link: { live: false, mode: null, last_seen_secs: null, serial: null, firmware: null },
  host: "10.0.0.5",
  port: 9090,
  warning: null,
};

describe("linkText", () => {
  it("says what the link is doing", () => {
    expect(linkText(null)).toBe("Checking…");
    expect(linkText(base)).toBe("Not paired");
    expect(linkText({ ...base, paired: true })).toBe("Paired, waiting for the printer to connect");
    expect(
      linkText({
        ...base,
        paired: true,
        link: { live: true, mode: "websocket", last_seen_secs: 1, serial: "SN1", firmware: "6.6.0" },
      }),
    ).toBe("Linked over websocket · SN1 · firmware 6.6.0");
    expect(linkText({ ...base, paired: true, link: { ...base.link, live: true, mode: "http" } })).toBe(
      "Linked over HTTP",
    );
  });
});
