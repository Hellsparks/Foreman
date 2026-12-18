/** One model in a row or grid: cover, title, designer, licence / site / In Library badges.
 *  On phone the same card is a list row (CSS). */
import type { ReactNode } from "react";
import type { ModelCard } from "../api/modelsWeb";
import { useSignedUrl } from "../hooks/useSignedUrl";
import { compact, licenceShort, licenceTone, SITE_LABEL } from "./logic";

export function Badge({ tone, children }: { tone?: string; children: ReactNode }) {
  return <span className={`mdl-badge${tone ? ` mdl-badge--${tone}` : ""}`}>{children}</span>;
}

/** A site image through Foreman's proxy (signed in the desktop app). */
export function ProxiedImg({ src, alt, className, eager = false }: { src: string | null; alt: string; className?: string; eager?: boolean }) {
  const url = useSignedUrl(src);
  if (!url) return <span className={`mdl-img mdl-img--empty${className ? ` ${className}` : ""}`} aria-hidden={alt === "" ? true : undefined} />;
  return <img className={`mdl-img${className ? ` ${className}` : ""}`} src={url} alt={alt} loading={eager ? "eager" : "lazy"} decoding="async" />;
}

interface Props {
  card: ModelCard;
  selected: boolean;
  /** Both sites shown: name the site on the card. */
  showSite: boolean;
  onOpen: (card: ModelCard) => void;
}

export default function ModelTile({ card, selected, showSite, onOpen }: Props) {
  const lic = licenceShort(card.licence);
  const stats = [`↓ ${compact(card.downloads)}`, `♥ ${compact(card.likes)}`].join(" · ");
  return (
    <button
      type="button"
      className="mdl-card"
      aria-pressed={selected}
      aria-label={`${card.title} by ${card.designer.name}, licence ${lic}${card.in_library ? ", in Library" : ""}${card.paid ? ", paid" : ""}`}
      onClick={() => onOpen(card)}
    >
      <ProxiedImg src={card.cover} alt="" className="mdl-card__img" />
      <span className="mdl-card__body">
        <strong className="mdl-card__title">{card.title}</strong>
        <span className="mdl-card__by">by {card.designer.name || "unknown"}</span>
        <span className="mdl-card__badges">
          <Badge tone={licenceTone(card.licence)}>{lic}</Badge>
          {showSite && <Badge>{SITE_LABEL[card.site].toUpperCase()}</Badge>}
          {card.in_library && <Badge tone="ok">✔ IN LIBRARY</Badge>}
          {card.paid && <Badge tone="warn">PAID</Badge>}
        </span>
        <span className="mdl-card__stats mdl-mono">{stats}</span>
      </span>
    </button>
  );
}
