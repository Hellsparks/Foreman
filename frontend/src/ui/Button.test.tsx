import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import Button from "./Button";
import IconButton from "./IconButton";

describe("a class of your own is added to the button's look, never replaces it", () => {
  it("Button", () => {
    expect(renderToStaticMarkup(<Button variant="primary" className="wide">Go</Button>)).toContain('class="ui-btn ui-btn--primary wide"');
    expect(renderToStaticMarkup(<Button>Go</Button>)).toContain('class="ui-btn ui-btn--secondary"');
  });
  it("IconButton", () => {
    expect(renderToStaticMarkup(<IconButton className="far">×</IconButton>)).toContain('class="ui-icon-btn far"');
  });
});
