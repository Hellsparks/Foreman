// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it } from "vitest";

import { homeButton, moveButton, PositionReadout } from "./motion";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const show = (node: React.ReactNode) => {
  const host = document.createElement("div");
  act(() => createRoot(host).render(node));
  return host;
};

describe("toolhead motion", () => {
  const klipper = { position: [1, 2.5, 10] as [number, number, number], absolute: true, homed: [true, true, false] as [boolean, boolean, boolean] };

  it("shows the position, the mode and which axes are not homed", () => {
    const host = show(<PositionReadout motion={klipper} />);
    expect([...host.querySelectorAll("b")].map((b) => b.textContent)).toEqual(["1.00", "2.50", "10.00"]);
    expect(host.querySelectorAll(".motion__cell--homed")).toHaveLength(2);
    expect(host.querySelector(".motion__cell--unhomed")?.textContent).toBe("Z10.00");
    expect(host.textContent).toContain("Absolute position");
    expect(host.textContent).toContain("Not homed: Z");
  });

  it("colours a Home button only when all its axes are homed, and flags moves on the others", () => {
    expect(homeButton(klipper, ["X", "Y"]).className).toBe(" jog-btn--homed");
    expect(homeButton(klipper, ["X", "Y", "Z"]).className).toBe(" jog-btn--unhomed");
    expect(moveButton(klipper, "X").className).toBe("");
    expect(moveButton(klipper, "Z")).toEqual({ className: " jog-btn--flag", title: "Z is not homed" });
  });

  it("invents nothing for a printer that reports only one of the two", () => {
    const prusa = { position: [null, null, 4] as [null, null, number], absolute: null, homed: null };
    const host = show(<PositionReadout motion={prusa} />);
    expect(host.textContent).toBe("Z4.00");
    expect(homeButton(prusa, ["Z"]).className).toBe("");
    expect(moveButton(prusa, "Z").className).toBe("");

    const bambu = { position: [null, null, null] as [null, null, null], absolute: null, homed: [false, false, false] as [boolean, boolean, boolean] };
    expect(show(<PositionReadout motion={bambu} />).textContent).toBe("⚠ Not homed: X Y Z");
    expect(show(<PositionReadout motion={undefined} />).textContent).toBe("");
  });
});
