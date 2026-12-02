/**
 * One empty state (plan 09 phase B): one line, an optional action, sized to its
 * content. Never a full-height empty panel: the container around it shrinks.
 */
import type { ReactNode } from "react";
import { Link } from "react-router-dom";

interface Props {
  /** The one line. */
  children: ReactNode;
  action?: { label: string; onClick?: () => void; to?: string } | null;
  /** "ok" for good news ("Nothing due"), else neutral. */
  tone?: "neutral" | "ok";
  className?: string;
}

export default function EmptyState({ children, action, tone = "neutral", className }: Props) {
  return (
    <div className={`ui-empty${tone === "ok" ? " ui-empty--ok" : ""}${className ? ` ${className}` : ""}`} role="status">
      <span className="ui-empty__text">{children}</span>
      {action &&
        (action.to ? (
          <Link className="ui-empty__action" to={action.to}>
            {action.label}
          </Link>
        ) : (
          <button type="button" className="ui-empty__action" onClick={action.onClick}>
            {action.label}
          </button>
        ))}
    </div>
  );
}
