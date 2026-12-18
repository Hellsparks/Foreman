/**
 * Settings (plan 09 phase B): a section list on the left, one section at a
 * time on the right. Each section has its own URL (/settings/backup).
 * Phone: /settings is the list; a section opens on its own with a back button.
 * Only the layout lives here; each section component owns what it does.
 */
import type { ReactNode } from "react";
import { Navigate, NavLink, useNavigate, useParams } from "react-router-dom";
import SecuritySettings from "../auth/SecuritySettings";
import ResonanceSettings from "../calibration/ResonanceSettings";
import BackupSettings from "../backup/BackupSettings";
import FilamentSettings from "../filament/FilamentSettings";
import RerunSetup from "../setup/RerunSetup";
import RemoteAccess from "../remote/RemoteAccess";
import NotificationSettings from "../push/NotificationSettings";
import BambuCloudSettings from "../integrations/BambuCloudSettings";
import MakerworldDefaultSettings from "../integrations/MakerworldDefaultSettings";
import ModelSitesSection from "../settings/ModelSitesSection";
import { AboutSettings, AppSettings } from "../desktop/AboutSettings";
import AppearanceSection from "../settings/AppearanceSection";
import PrintersSection from "../settings/PrintersSection";
import InstallItem from "../pwa/InstallItem";
import { SlicerSettings } from "../slicer/ConnectSlicer";
import SlicingSettings from "../slicer/SlicingSettings";
import { IS_TAURI } from "../shell/window";
import { usePhone } from "../hooks/useMediaQuery";
import { useSwipeBack } from "../ui/useSheetDismiss";
import { BackButton, PageHeader } from "../ui";
import PeopleSection from "../settings/PeopleSection";
import { SETTINGS_NEEDS, usePerms } from "../auth/permissions";
import "../settings/settings.css";

export interface SettingsSection {
  id: string;
  label: string;
  render: () => ReactNode;
}

export const SETTINGS_SECTIONS: SettingsSection[] = [
  { id: "appearance", label: "Appearance", render: () => <AppearanceSection /> },
  // Each person's own MakerWorld (Bambu) and Printables sign-ins for Models (doc 24 W6).
  { id: "model-sites", label: "Model sites", render: () => <ModelSitesSection /> },
  {
    id: "printers",
    label: "Printers",
    render: () => (
      <>
        <PrintersSection />
        <ResonanceSettings />
      </>
    ),
  },
  { id: "slicing", label: "Slicing", render: () => <SlicingSettings /> },
  { id: "slicers", label: "Slicers", render: () => <SlicerSettings /> },
  { id: "filament", label: "Filament", render: () => <FilamentSettings /> },
  {
    id: "integrations",
    label: "Integrations",
    render: () => (
      <section aria-labelledby="integrations-heading">
        <h2
          id="integrations-heading"
          style={{ font: "500 18px/1.3 var(--fw-sans)", margin: "0 0 var(--fw-space-4)", letterSpacing: "-0.02em" }}
        >
          Integrations
        </h2>
        <BambuCloudSettings />
        <MakerworldDefaultSettings />
      </section>
    ),
  },
  // Who can use Foreman and what they may do (doc 22).
  { id: "people", label: "People", render: () => <PeopleSection /> },
  // Sign-in, API keys and MCP (SecuritySettings includes McpSettings).
  { id: "security", label: "Security & access", render: () => <SecuritySettings /> },
  { id: "remote", label: "Remote access", render: () => <RemoteAccess /> },
  { id: "notifications", label: "Notifications", render: () => <NotificationSettings /> },
  { id: "backup", label: "Backup", render: () => <BackupSettings /> },
  { id: "setup", label: "Setup", render: () => <RerunSetup /> },
  {
    id: "about",
    label: "About",
    render: () => (
      <>
        {IS_TAURI && <AppSettings />}
        <AboutSettings />
      </>
    ),
  },
];

export const DEFAULT_SECTION = SETTINGS_SECTIONS[0].id;

export default function Settings() {
  const phone = usePhone();
  const swipeBack = useSwipeBack("/settings");
  const nav = useNavigate();
  const perms = usePerms();
  const id = (useParams()["*"] ?? "").split("/")[0];
  // Sections the person can't use are left out (doc 22 W2).
  const sections = SETTINGS_SECTIONS.filter((s) => perms.canAny(SETTINGS_NEEDS[s.id] ?? []));
  const current = sections.find((s) => s.id === id) ?? null;

  // Desktop always shows a section; an unknown one falls back to the first.
  if (!current && (!phone || id !== "")) return <Navigate to={`/settings/${phone ? "" : DEFAULT_SECTION}`} replace />;

  const list = (
    <nav className="set-nav" aria-label="Settings sections">
      {sections.map((s) => (
        <NavLink key={s.id} to={`/settings/${s.id}`} className="set-nav__link">
          {s.label}
          {phone && (
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <path d="M9 5l7 7-7 7" />
            </svg>
          )}
        </NavLink>
      ))}
    </nav>
  );

  return (
    <div className="set-page">
      <PageHeader title="Settings" section={current?.label} />
      {phone ? (
        current ? (
          <div className="set-section" aria-label={current.label} role="region" {...swipeBack}>
            <BackButton label="Settings" className="set-back" onClick={() => nav("/settings")} />
            {current.render()}
          </div>
        ) : (
          <>
            <InstallItem />
            {list}
          </>
        )
      ) : (
        <div className="set-layout">
          {list}
          {current && (
            <div className="set-section" aria-label={current.label} role="region">
              {current.render()}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
