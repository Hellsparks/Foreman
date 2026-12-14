/**
 * Toolhead position and homed state for the Controls panel, as Mainsail shows
 * them. Only what the printer reports: no position, no readout; no homed state,
 * no colouring.
 */
import type { Motion } from "../api/types/Motion";

const AXES = ["X", "Y", "Z"] as const;
export type Axis = (typeof AXES)[number];

/** `true` when every one of `axes` is homed; `null` when the printer doesn't say. */
export function homed(motion: Motion | undefined, axes: readonly Axis[]): boolean | null {
  const h = motion?.homed;
  return h ? axes.every((a) => h[AXES.indexOf(a)]) : null;
}

/** Class and tooltip of a Home button. */
export function homeButton(motion: Motion | undefined, axes: readonly Axis[]) {
  const is = homed(motion, axes);
  if (is === null) return { className: "", title: undefined };
  const names = axes.join(" ");
  return is
    ? { className: " jog-btn--homed", title: `${names} homed` }
    : { className: " jog-btn--unhomed", title: `${names} not homed` };
}

/** Class and tooltip of a move button: flagged while its axis is not homed. */
export function moveButton(motion: Motion | undefined, axis: Axis) {
  return homed(motion, [axis]) === false
    ? { className: " jog-btn--flag", title: `${axis} is not homed` }
    : { className: "", title: undefined };
}

export function PositionReadout({ motion }: { motion: Motion | undefined }) {
  if (!motion) return null;
  const cells = AXES.flatMap((axis, i) => {
    const value = motion.position[i];
    return value === null ? [] : [{ axis, value, is: homed(motion, [axis]) }];
  });
  const unhomed = AXES.filter((a) => homed(motion, [a]) === false);
  return (
    <div className="motion" role="group" aria-label="Toolhead position">
      {cells.length > 0 && (
        <>
          <div className="motion__cells">
            {cells.map(({ axis, value, is }) => (
              <div key={axis} className={`motion__cell${is === null ? "" : is ? " motion__cell--homed" : " motion__cell--unhomed"}`}>
                <span>{axis}</span>
                <b>{value.toFixed(2)}</b>
              </div>
            ))}
          </div>
          {motion.absolute !== null && (
            <span className="motion__mode">{motion.absolute ? "Absolute" : "Relative"} position, mm</span>
          )}
        </>
      )}
      {unhomed.length > 0 && <span className="motion__warning">⚠ Not homed: {unhomed.join(" ")}</span>}
    </div>
  );
}
