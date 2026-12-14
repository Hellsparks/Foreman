/**
 * The Library's file inspector on phone: a full-screen sheet kept to about one
 * screen. Name and close, one meta line, preview, the two things you come for
 * (Send, view) with the rest under "⋯", then the facts as a key/value list.
 */
import { useState, type ReactNode } from "react";
import { Menu, type MenuItem } from "../ui/Popover";
import "./FileInspectorPhone.css";

export interface InspectorAction {
  label: string;
  onSelect: () => void;
  primary?: boolean;
  danger?: boolean;
}

interface Props {
  name: string;
  /** "GCODE · 4.2 MB · LIBRARY" */
  meta: string;
  preview: ReactNode;
  /** A line that must be seen ("printing now"). */
  notice?: string;
  actions: InspectorAction[];
  menu: MenuItem[];
  facts: { k: string; v: ReactNode }[];
  /** The rename field, while asked for. */
  extra?: ReactNode;
  onClose: () => void;
}

export default function FileInspectorPhone({ name, meta, preview, notice, actions, menu, facts, extra, onClose }: Props) {
  const [whole, setWhole] = useState(false);
  return (
    <aside className="fw-file-inspector fip" aria-label="File inspector">
      <div className="fip__head">
        <h3 className="fip__title">
          <button type="button" className="fip__name" data-whole={whole} aria-expanded={whole} title={name} onClick={() => setWhole((w) => !w)}>
            {name}
          </button>
        </h3>
        <button type="button" className="fip__icon" aria-label="Close" onClick={onClose}>
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
            <path d="M5 5l14 14M19 5L5 19" />
          </svg>
        </button>
      </div>
      <p className="fip__meta">{meta}</p>
      {preview}
      {notice && <p className="fip__notice">{notice}</p>}
      <div className="fip__actions">
        {actions.map((a) => (
          <button
            key={a.label}
            type="button"
            className={`fb-button${a.primary ? " fb-primary" : ""}${a.danger ? " fb-danger" : ""}`}
            onClick={a.onSelect}
          >
            {a.label}
          </button>
        ))}
        {menu.length > 0 && (
          <Menu
            label={`More actions for ${name}`}
            items={menu}
            trigger={(t) => (
              <button {...t} type="button" className="fip__icon fip__more" aria-label="More file actions">
                ⋯
              </button>
            )}
          />
        )}
      </div>
      {extra}
      <dl className="fip__facts">
        {facts.map((f) => (
          <div key={f.k} className="fip__fact">
            <dt>{f.k}</dt>
            <dd>{f.v}</dd>
          </div>
        ))}
      </dl>
    </aside>
  );
}
