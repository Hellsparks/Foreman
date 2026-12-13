/** The parts of `@sindarius/gcodeviewer` (no types of its own) that Foreman calls. */
declare module "@sindarius/gcodeviewer" {
  interface Extent {
    min: number;
    max: number;
  }
  export default class GCodeViewer {
    constructor(canvas: HTMLCanvasElement);
    fileSize: number;
    engine: {
      resize(): void;
      stopRenderLoop(): void;
      dispose(): void;
      /** The drawing's scene, and the library's own view cube's. */
      scenes: { onPointerDown?: unknown; dispose(): void }[];
    };
    scene: { afterRender?: unknown };
    orbitCamera: {
      alpha: number;
      beta: number;
      onViewMatrixChangedObservable: { add(callback: () => void): void };
    };
    bed: {
      buildVolume: { x: Extent; y: Extent; z: Extent };
      setBedColor(color: string): void;
      setDelta(delta: boolean): void;
    };
    gcodeProcessor: {
      cancelLoad: boolean;
      loadingProgressCallback: ((progress: number) => void) | null;
      resetTools(): void;
      addTool(color: string, diameter: number): void;
      setColorMode(mode: number): void;
      setAlpha(ghost: boolean): void;
      updateFilePosition(position: number): void;
      forceRedraw(): void;
    };
    init(): Promise<void>;
    processFile(text: string): Promise<void>;
    reload(): Promise<void>;
    setBackgroundColor(color: string): void;
    setProgressColor(color: string): void;
    setZClipPlane(top: number, bottom: number): void;
    setCursorVisiblity(visible: boolean): void;
    updateToolPosition(position: { axes: "X" | "Y" | "Z"; position: number }[]): void;
    updateRenderQuality(quality: number): void;
    toggleTravels(visible: boolean): void;
    resetCamera(): void;
    forceRender(): void;
  }
}
