import { FACETS, project, type Vec } from "./cube";
import "./NavCube.css";

interface Props {
  alpha: number;
  beta: number;
  onLook: (normal: Vec) => void;
}

const SCALE = 100;

/** Shows which way the view faces; a face, edge or corner turns it that way. */
export default function NavCube({ alpha, beta, onLook }: Props) {
  const view = project(alpha, beta);
  const at = (p: Vec) => view.flat(p).map((v) => v * SCALE);
  return (
    <svg className="gv__cube" viewBox="-175 -175 350 350" role="group" aria-label="View direction">
      {FACETS.filter((f) => view.visible(f.normal)).map((f) => {
        const text = f.text;
        const [rx, ry] = text ? view.flat(text.right) : [0, 0];
        const [dx, dy] = text ? view.flat(text.down) : [0, 0];
        const [x, y] = text ? at(f.normal) : [0, 0];
        return (
          <g
            key={f.name}
            className={`gv__facet gv__facet--${f.kind}`}
            role="button"
            aria-label={`View from ${f.name}`}
            tabIndex={f.kind === "face" ? 0 : -1}
            onClick={() => onLook(f.normal)}
            onKeyDown={(e) => {
              if (e.key !== "Enter" && e.key !== " ") return;
              e.preventDefault();
              onLook(f.normal);
            }}
          >
            <polygon points={f.points.map((p) => at(p).join(",")).join(" ")} />
            {text && (
              <text transform={`matrix(${rx} ${ry} ${dx} ${dy} ${x} ${y})`} textAnchor="middle" dominantBaseline="central">
                {f.name}
              </text>
            )}
          </g>
        );
      })}
    </svg>
  );
}
