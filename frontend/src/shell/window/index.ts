/**
 * Window chrome for the frameless desktop window: title bar drag + double-click
 * maximize, window buttons, and the 8 edge/corner resize zones.
 *
 * Protected (see CLAUDE.md). windowChrome.test.tsx guards it; if a layout change
 * makes those tests fail, fix the layout, not the tests.
 */
export { IS_TAURI, NO_DRAG, onTitleBarMouseDown } from "./titleBar";
export { default as WindowControls } from "./WindowControls";
export { default as ResizeEdges, RESIZE_ZONES } from "./ResizeEdges";
