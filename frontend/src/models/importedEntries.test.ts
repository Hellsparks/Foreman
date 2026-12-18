// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";

const listed: string[] = [];
const entry = (name: string, added: string) => ({ id: name.length, name, kind: "file", added_at: added, path: `Models/Printables/Tool Holder/${name}` });
vi.mock("../api/library", () => ({
  lib: {
    list: vi.fn(async (path: string) => {
      listed.push(path);
      return {
        entries: [
          entry("old.stl", "2026-12-01T10:00:00Z"),
          entry("holder.stl", "2026-12-18T01:50:38Z"),
          entry("holder-big.stl", "2026-12-18T01:50:39Z"),
        ],
      };
    }),
  },
}));
vi.mock("../hooks/useEventStream", () => ({ useEventStream: () => {} }));
vi.mock("../slicer/SlicerProvider", () => ({ useSlicer: () => ({ openSlicer: () => {} }) }));
vi.mock("../api/client", () => ({ request: vi.fn() }));

import { importedEntries } from "./useImports";

describe("which files an import brought in (Open / Slice in the toast)", () => {
  it("lists the folder of the first imported file and takes every new file", async () => {
    listed.length = 0;
    const got = await importedEntries({ dest_path: "Models/Printables/Tool Holder/holder.stl", created_at: "2026-12-18T01:50:37Z" });
    expect(listed).toEqual(["Models/Printables/Tool Holder"]);
    expect(got.map((e) => e.name)).toEqual(["holder.stl", "holder-big.stl"]);
  });

  it("an import over a file already there still finds that file", async () => {
    const got = await importedEntries({ dest_path: "Models/Printables/Tool Holder/old.stl", created_at: "2026-12-18T02:00:00Z" });
    expect(got.map((e) => e.name)).toEqual(["old.stl"]);
  });
});
