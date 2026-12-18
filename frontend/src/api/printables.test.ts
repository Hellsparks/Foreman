// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { cmd: string; args: unknown }[] = [];
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    if (cmd === "printables_download") return ["/cache/printables-downloads/1/clip.stl", "C:\\cache\\printables-downloads\\1\\all.zip"];
    if (cmd === "printables_take") return new TextEncoder().encode("solid a").buffer;
    return null;
  }),
}));
const sent: { url: string; body: FormData | undefined }[] = [];
vi.mock("./client", () => ({
  request: vi.fn(async (_m: string, url: string, _b: unknown, body?: FormData) => {
    sent.push({ url, body });
    return { folder: "Models/Printables/Clip", entries: [] };
  }),
}));

import { printablesApi } from "./printables";

describe("Printables download window (doc 24 W6d)", () => {
  beforeEach(() => {
    calls.length = 0;
    sent.length = 0;
  });

  it("takes each downloaded file once, by its own name", async () => {
    const files = await printablesApi.downloadWithWindow("359285");
    expect(calls[0]).toEqual({ cmd: "printables_download", args: { modelId: "359285" } });
    expect(calls.filter((c) => c.cmd === "printables_take")).toHaveLength(2);
    expect(files.map((f) => f.name)).toEqual(["clip.stl", "all.zip"]);
  });

  it("sends them to the model's hand import as file parts", async () => {
    const files = [new File(["a"], "clip.stl"), new File(["b"], "all.zip")];
    await printablesApi.handImport("359285", files);
    expect(sent[0].url).toBe("/api/models-web/printables/hand-import?model_id=359285");
    expect(sent[0].body?.getAll("file").map((f) => (f as File).name)).toEqual(["clip.stl", "all.zip"]);
  });
});
