// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import Checkbox from "./Checkbox";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

function Demo() {
  const [on, setOn] = useState(false);
  return <Checkbox checked={on} onChange={setOn}>Bed levelling</Checkbox>;
}

describe("Checkbox", () => {
  it("is the Fieldwork check control around a native input, named by its label", () => {
    act(() => root.render(<Demo />));
    const label = host.querySelector("label");
    expect(label?.className).toBe("fw-control fw-control--check");
    const input = host.querySelector("input");
    expect(input?.type).toBe("checkbox");
    expect(label?.textContent).toBe("Bed levelling");
    expect(input?.closest("label")).toBe(label);
  });

  it("keeps layout classes, compact mode and an aria-label for label-less cells", () => {
    act(() =>
      root.render(
        <Checkbox checked={false} onChange={() => {}} className="row-x" compact aria-label="Any colour may feed A" />,
      ),
    );
    const label = host.querySelector("label");
    expect(label?.className).toBe("fw-control fw-control--check ui-check--compact row-x");
    expect(host.querySelector("input")?.getAttribute("aria-label")).toBe("Any colour may feed A");
  });

  it("reports the new value when clicked", () => {
    act(() => root.render(<Demo />));
    const input = host.querySelector("input") as HTMLInputElement;
    expect(input.checked).toBe(false);
    act(() => input.click());
    expect(input.checked).toBe(true);
    act(() => input.click());
    expect(input.checked).toBe(false);
  });
});
