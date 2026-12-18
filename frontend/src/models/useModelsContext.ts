/** What the Models section needs besides the sites: which MakerWorld account an import
 *  would use (and its daily count), the Printables sign-in, and the fleet's Bambu printers. */
import { useCallback, useEffect, useState } from "react";
import { api } from "../api/client";
import { myBambuApi, type BambuAccountView } from "../api/bambu";
import { modelsApi, type MakerworldDefaultAccount, type MakerworldUsage } from "../api/modelsWeb";
import { printablesApi, type PrintablesStatus } from "../api/printables";
import { modelFromSerial, type FleetPrinter } from "./logic";

export interface Accounts {
  /** Today's MakerWorld downloads of the accounts the caller may use. */
  usage: MakerworldUsage[];
  /** The caller's own Bambu accounts (none = MakerWorld uses the default). */
  mine: BambuAccountView[];
  /** The MakerWorld default an admin designated. */
  def: MakerworldDefaultAccount | null;
  printables: PrintablesStatus | null;
  loaded: boolean;
  reload: () => void;
}

/** How a MakerWorld import would go for this person (doc 24 W6a). */
export type MakerworldAccess =
  | { kind: "own" }
  | { kind: "default" }
  /** Their own account exists but needs signing in (or a code). */
  | { kind: "own_signed_out" }
  /** The default needs an admin to sign it in again. */
  | { kind: "default_signed_out" }
  | { kind: "none" };

const signedIn = (a: BambuAccountView) => a.state === "connected" || a.state === "expiring";

export function makerworldAccess(a: Pick<Accounts, "mine" | "def">): MakerworldAccess {
  if (a.mine.some(signedIn)) return { kind: "own" };
  if (a.mine.length) return { kind: "own_signed_out" };
  if (a.def) return a.def.signed_in ? { kind: "default" } : { kind: "default_signed_out" };
  return { kind: "none" };
}

export function useAccounts(): Accounts {
  const [usage, setUsage] = useState<MakerworldUsage[]>([]);
  const [mine, setMine] = useState<BambuAccountView[]>([]);
  const [def, setDef] = useState<MakerworldDefaultAccount | null>(null);
  const [printables, setPrintables] = useState<PrintablesStatus | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [rev, setRev] = useState(0);
  const reload = useCallback(() => setRev((r) => r + 1), []);

  useEffect(() => {
    let live = true;
    // Each part on its own: one refused call (no permission) leaves the rest.
    void Promise.allSettled([
      modelsApi.usage().then((u) => live && setUsage(u)),
      myBambuApi.list().then((m) => live && setMine(m)),
      modelsApi.settings().then((s) => live && setDef(s.makerworld_default)),
      printablesApi.status().then((p) => live && setPrintables(p)),
    ]).then(() => live && setLoaded(true));
    return () => {
      live = false;
    };
  }, [rev]);

  return { usage, mine, def, printables, loaded, reload };
}

/** The fleet's Bambu printers with model and nozzle, for "fits my printers". */
export function useFleet(): FleetPrinter[] {
  const [fleet, setFleet] = useState<FleetPrinter[]>([]);
  useEffect(() => {
    let live = true;
    api
      .listPrinters()
      .then(async (ps) => {
        const bambu = ps.filter((p) => p.firmware === "bambu");
        const rows = await Promise.all(
          bambu.map(async (p) => {
            const caps = await api.getCapabilities(Number(p.id)).catch(() => null);
            const model = caps?.printer_model ?? modelFromSerial(p.serial_number);
            return model ? { name: p.name, model, nozzle: caps?.nozzle_diameter ?? null } : null;
          }),
        );
        if (live) setFleet(rows.filter((r): r is FleetPrinter => r !== null));
      })
      // No fleet permission (Library-only people): no fit verdicts, nothing else changes.
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);
  return fleet;
}
