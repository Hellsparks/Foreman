import { createContext } from "react";

/**
 * Phone: the current page's section switcher (its left EdgePanel) lives inside
 * the bottom bar's sheet. `slot` is the element there; `close` shuts the sheet.
 */
export const NavSlotContext = createContext<{ slot: HTMLElement | null; close: () => void } | null>(null);
