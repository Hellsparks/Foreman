import { describe, expect, it } from "vitest";
import { cameraUrlProblem } from "./CameraField";

describe("cameraUrlProblem", () => {
  it("takes http(s) snapshot/MJPEG URLs, refuses RTSP and bare hosts", () => {
    expect(cameraUrlProblem("")).toBeNull();
    expect(cameraUrlProblem("http://192.168.1.70/snapshot.jpg")).toBeNull();
    expect(cameraUrlProblem("https://admin:pw@cam.local:8443/mjpeg")).toBeNull();
    expect(cameraUrlProblem("rtsp://192.168.1.70/live")).toMatch(/RTSP/);
    expect(cameraUrlProblem("192.168.1.70/snap.jpg")).toMatch(/http:\/\//);
  });
});
