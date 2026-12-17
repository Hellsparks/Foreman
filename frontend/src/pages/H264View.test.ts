import { describe, expect, it } from "vitest";
import { parseRecords } from "./H264View";

/** The server's layout (bambu_video::record). */
function rec(key: boolean, ts: number, codec: string, data: number[]): number[] {
  const c = [...new TextEncoder().encode(key ? codec : "")];
  const len = data.length;
  return [key ? 1 : 0, ts >>> 24, (ts >>> 16) & 255, (ts >>> 8) & 255, ts & 255, c.length, ...c, len >>> 24, (len >>> 16) & 255, (len >>> 8) & 255, len & 255, ...data];
}

describe("parseRecords", () => {
  it("reads whole records and keeps a partial one for the next chunk", () => {
    const a = rec(true, 0x01020304, "avc1.641029", [0, 0, 0, 1, 0x65]);
    const b = rec(false, 7, "", [0, 0, 0, 1, 0x41, 9]);
    const all = new Uint8Array([...a, ...b]);
    const first = parseRecords(all.subarray(0, a.length + 3));
    expect(first.records).toHaveLength(1);
    expect(first.records[0]).toMatchObject({ key: true, ts: 0x01020304, codec: "avc1.641029" });
    expect([...first.records[0].data]).toEqual([0, 0, 0, 1, 0x65]);
    expect(first.rest.length).toBe(3);
    const second = parseRecords(new Uint8Array([...first.rest, ...all.subarray(a.length + 3)]));
    expect(second.records).toHaveLength(1);
    expect(second.records[0]).toMatchObject({ key: false, ts: 7, codec: "" });
    expect(second.rest.length).toBe(0);
  });
});
