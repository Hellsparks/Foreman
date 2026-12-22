// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ColourField from "./ColourField";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
const onChange = vi.fn();
const onCommit = vi.fn();

function Host() {
  const [c, setC] = useState("#808080");
  return (
    <ColourField
      aria-label="Accent"
      value={c}
      presets={["#5C6BC8"]}
      onCommit={onCommit}
      onChange={(hex) => {
        setC(hex);
        onChange(hex);
      }}
    />
  );
}

const q = <T extends HTMLElement>(sel: string) => document.querySelector<T>(sel)!;
const type = (text: string) =>
  act(() => {
    const el = q<HTMLInputElement>(".ui-colour__hex");
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, text);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
const key = (kind: "keydown" | "keyup", k: string) => act(() => void q(".ui-colour__area").dispatchEvent(new KeyboardEvent(kind, { key: k, bubbles: true })));

beforeEach(() => {
  vi.clearAllMocks();
  const host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root.render(<Host />));
  act(() => q("button").click());
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

describe("ColourField", () => {
  it("a typed code counts as soon as it is whole", () => {
    type("#E045");
    expect(onChange).not.toHaveBeenCalled();
    type("e0457b");
    expect(onChange).toHaveBeenLastCalledWith("#E0457B");
    expect(onCommit).toHaveBeenLastCalledWith("#E0457B");
    expect(q("button").getAttribute("aria-label")).toBe("Accent: #E0457B");
  });

  it("arrow keys move live and commit once, on release", () => {
    key("keydown", "ArrowUp");
    key("keydown", "ArrowUp");
    expect(onChange).toHaveBeenCalledTimes(2);
    expect(onCommit).not.toHaveBeenCalled();
    key("keyup", "ArrowUp");
    expect(onCommit).toHaveBeenCalledTimes(1);
    key("keyup", "ArrowUp"); // nothing moved since
    expect(onCommit).toHaveBeenCalledTimes(1);
  });

  it("the hue survives a trip through grey", () => {
    type("#5C6BC8");
    const hue = q<HTMLInputElement>(".ui-colour__hue").value;
    for (let i = 0; i < 110; i++) key("keydown", "ArrowLeft");
    expect(q<HTMLInputElement>(".ui-colour__hex").value).toBe("#C8C8C8");
    expect(q<HTMLInputElement>(".ui-colour__hue").value).toBe(hue);
  });

  it("a preset is one tap", () => {
    act(() => q<HTMLButtonElement>(".ui-colour__preset").click());
    expect(onCommit).toHaveBeenCalledWith("#5C6BC8");
  });
});
