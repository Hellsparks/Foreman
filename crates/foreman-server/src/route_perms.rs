//! The route table (doc 22 "Enforcement"): every `/api`, `/ws` and `/slicer` route
//! declares what it needs. [`crate::auth::require_auth`] (and the MCP router's layer)
//! looks the matched route up here before the handler runs. **Deny by default**: a
//! route missing from this table answers 403, and `route_perms_tests` fails the build's
//! tests when `api_routes()` has a route this table doesn't name.

use axum::http::Method;
use foreman_core::permissions::Permission::{self, *};

/// What a route needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// No credentials (health, info, setup, sign-in, invite links).
    Open,
    /// Anyone signed in (their own session, `me`, password).
    Signed,
    Perm(Permission),
    /// `POST /api/printers/{id}/commands/{kind}`: depends on the kind.
    Command,
}

use Need::{Command as Cmd, Open as O, Signed as S};

const fn p(perm: Permission) -> Need {
    Need::Perm(perm)
}

/// `(method, route as registered, need)`.
pub const ROUTES: &[(&str, &str, Need)] = &[
    // Auth + people
    ("GET", "/api/health", O),
    ("GET", "/api/info", O),
    ("POST", "/api/auth/setup", O),
    ("POST", "/api/auth/login", O),
    ("POST", "/api/auth/link", O),
    ("POST", "/api/auth/link/redeem", O),
    ("POST", "/api/auth/logout", S),
    ("GET", "/api/auth/me", S),
    ("PATCH", "/api/auth/me", S),
    ("POST", "/api/auth/password", S),
    ("POST", "/api/auth/sign-out-everywhere", S),
    ("GET", "/api/auth/roles", S),
    ("POST", "/api/auth/url-token", S),
    ("GET", "/api/auth/api-keys", p(SelfApiKeys)),
    ("POST", "/api/auth/api-keys", p(SelfApiKeys)),
    ("DELETE", "/api/auth/api-keys/{id}", p(SelfApiKeys)),
    ("GET", "/api/users", p(UsersManage)),
    ("POST", "/api/users", p(UsersManage)),
    ("PATCH", "/api/users/{id}", p(UsersManage)),
    ("DELETE", "/api/users/{id}", p(UsersManage)),
    ("POST", "/api/users/{id}/reset", p(UsersManage)),
    ("POST", "/api/users/{id}/sign-out", p(UsersManage)),
    ("POST", "/api/users/invites", p(UsersManage)),
    ("DELETE", "/api/users/invites/{id}", p(UsersManage)),
    ("POST", "/api/users/invites/{id}/renew", p(UsersManage)),
    ("GET", "/api/audit", p(AuditView)),
    ("GET", "/api/settings/network", p(SettingsSystem)),
    ("PUT", "/api/settings/network", p(SettingsSystem)),
    ("GET", "/api/settings/server", S),
    ("PUT", "/api/settings/server", p(SettingsSystem)),
    // First-run setup: the wizard's state is read on every start, its steps are admin.
    ("GET", "/api/setup", S),
    ("POST", "/api/setup/step", p(SettingsSystem)),
    ("POST", "/api/setup/skip", p(SettingsSystem)),
    ("POST", "/api/setup/restart", p(SettingsSystem)),
    ("POST", "/api/setup/finish", p(SettingsSystem)),
    ("POST", "/api/setup/data/fresh", p(SettingsSystem)),
    ("POST", "/api/setup/data/detect-path", p(SettingsSystem)),
    ("POST", "/api/setup/data/detect-upload", p(SettingsSystem)),
    ("POST", "/api/setup/data/detect-url", p(SettingsSystem)),
    ("POST", "/api/setup/data/import", p(SettingsSystem)),
    ("POST", "/api/setup/data/discard", p(SettingsSystem)),
    ("POST", "/api/setup/discover", p(PrinterManage)),
    ("POST", "/api/setup/probe", p(PrinterManage)),
    ("POST", "/api/setup/printers", p(PrinterManage)),
    ("GET", "/api/setup/marlin-presets", p(PrinterManage)),
    ("POST", "/api/setup/slicer-key", p(PrinterManage)),
    ("POST", "/api/setup/backup", p(SettingsSystem)),
    // Fleet
    ("GET", "/api/printers", p(FleetView)),
    ("POST", "/api/printers", p(PrinterManage)),
    ("GET", "/api/search", p(FleetView)),
    ("GET", "/api/remote-access", p(SettingsSystem)),
    ("POST", "/api/remote-access/check", p(SettingsSystem)),
    // Notifications
    ("GET", "/api/push", p(SelfNotifications)),
    ("POST", "/api/push/subscriptions", p(SelfNotifications)),
    (
        "PATCH",
        "/api/push/subscriptions/{id}",
        p(SelfNotifications),
    ),
    (
        "DELETE",
        "/api/push/subscriptions/{id}",
        p(SelfNotifications),
    ),
    (
        "POST",
        "/api/push/subscriptions/{id}/test",
        p(SelfNotifications),
    ),
    ("GET", "/api/notifications", p(FleetView)),
    ("GET", "/api/printers/{id}/notifications", p(FleetView)),
    ("PUT", "/api/printers/{id}/notifications", p(PrinterManage)),
    // Library
    ("GET", "/api/library", p(LibraryView)),
    ("GET", "/api/library/trash", p(LibraryView)),
    ("GET", "/api/library/files/{id}", p(LibraryView)),
    ("GET", "/api/library/files/{id}/thumb", p(LibraryView)),
    ("GET", "/api/library/files/{id}/model", p(LibraryView)),
    ("GET", "/api/library/files/{id}/gcode", p(LibraryView)),
    ("GET", "/api/library/files/{id}/toolpath", p(LibraryView)),
    ("GET", "/api/library/files/{id}/download", p(LibraryView)),
    ("POST", "/api/library/upload", p(LibraryUpload)),
    ("POST", "/api/library/folders", p(LibraryUpload)),
    ("PATCH", "/api/library/entries/{id}", p(LibraryUpload)),
    ("DELETE", "/api/library/entries/{id}", p(LibraryDelete)),
    (
        "POST",
        "/api/library/entries/{id}/restore",
        p(LibraryDelete),
    ),
    ("POST", "/api/library/trash-many", p(LibraryDelete)),
    ("POST", "/api/library/restore-many", p(LibraryDelete)),
    ("GET", "/api/library/files/{id}/source", p(LibraryView)),
    // Models tab (doc 24): browsing reads like the Library; importing adds files.
    ("GET", "/api/models-web/sites", p(LibraryView)),
    ("GET", "/api/models-web/health", p(LibraryView)),
    ("GET", "/api/models-web/home/{site}", p(LibraryView)),
    ("GET", "/api/models-web/feed/{site}/{key}", p(LibraryView)),
    ("GET", "/api/models-web/categories/{site}", p(LibraryView)),
    ("GET", "/api/models-web/search/{site}", p(LibraryView)),
    ("GET", "/api/models-web/model/{site}/{id}", p(LibraryView)),
    ("GET", "/api/models-web/reviews/{site}/{id}", p(LibraryView)),
    ("POST", "/api/models-web/resolve-url", p(LibraryView)),
    ("GET", "/api/models-web/img", p(LibraryView)),
    ("POST", "/api/models-web/import", p(LibraryUpload)),
    (
        "POST",
        "/api/models-web/printables/hand-import",
        p(LibraryUpload),
    ),
    ("GET", "/api/models-web/makerworld/usage", p(LibraryView)),
    // The caller's own MakerWorld lists: their own token only (checked in the handler).
    (
        "GET",
        "/api/models-web/makerworld/mine/collections",
        p(LibraryView),
    ),
    (
        "GET",
        "/api/models-web/makerworld/mine/collections/{id}",
        p(LibraryView),
    ),
    (
        "GET",
        "/api/models-web/makerworld/mine/{list}",
        p(LibraryView),
    ),
    ("GET", "/api/settings/models-web", S),
    ("PUT", "/api/settings/models-web", p(SettingsSystem)),
    // A person's own Bambu account: anyone signed in, for their own rows only (the
    // handlers answer 404 for anyone else's; a shared account still needs PrinterManage).
    ("GET", "/api/me/printables", S),
    ("PUT", "/api/me/printables", S),
    ("DELETE", "/api/me/printables", S),
    ("GET", "/api/me/bambu/accounts", S),
    ("POST", "/api/me/bambu/accounts", S),
    ("DELETE", "/api/me/bambu/accounts/{id}", S),
    ("POST", "/api/me/bambu/accounts/{id}/signin", S),
    ("POST", "/api/me/bambu/accounts/{id}/code", S),
    ("POST", "/api/me/bambu/accounts/{id}/token", S),
    ("PUT", "/api/me/bambu/accounts/{id}/makerworld", S),
    ("GET", "/api/settings/library", p(LibraryView)),
    ("PUT", "/api/settings/library", p(SettingsSystem)),
    // Spools
    ("GET", "/api/spools", p(FilamentView)),
    ("POST", "/api/spools", p(FilamentEdit)),
    ("GET", "/api/spools/loaded", p(FilamentView)),
    ("GET", "/api/spools/locations", p(FilamentView)),
    ("PATCH", "/api/spools/{id}", p(FilamentEdit)),
    ("POST", "/api/spools/{id}/reweigh", p(FilamentEdit)),
    ("GET", "/api/spools/{id}/usage", p(FilamentView)),
    ("POST", "/api/spools/{id}/clone", p(FilamentEdit)),
    ("POST", "/api/jobs/{id}/attribute", p(FilamentEdit)),
    ("GET", "/api/settings/usage", p(FilamentView)),
    ("PUT", "/api/settings/usage", p(SettingsSystem)),
    // Filaments + vendors
    ("GET", "/api/filament/catalogue", p(FilamentView)),
    ("GET", "/api/filament/external", p(FilamentView)),
    ("GET", "/api/settings/catalogue", p(FilamentView)),
    ("PUT", "/api/settings/catalogue", p(SettingsSystem)),
    ("GET", "/api/vendors", p(FilamentView)),
    ("POST", "/api/vendors", p(FilamentCatalogue)),
    ("PATCH", "/api/vendors/{id}", p(FilamentCatalogue)),
    ("GET", "/api/filaments", p(FilamentView)),
    ("POST", "/api/filaments", p(FilamentCatalogue)),
    ("GET", "/api/filaments/{id}", p(FilamentView)),
    ("PATCH", "/api/filaments/{id}", p(FilamentCatalogue)),
    ("PUT", "/api/filaments/{id}/swatch", p(FilamentCatalogue)),
    ("GET", "/api/settings/filament", p(FilamentView)),
    ("PUT", "/api/settings/filament", p(SettingsSystem)),
    ("GET", "/api/settings/filament/preview", p(FilamentView)),
    // Templates + projects
    ("GET", "/api/templates", p(LibraryView)),
    ("POST", "/api/templates", p(ProjectsEdit)),
    ("GET", "/api/templates/{id}", p(LibraryView)),
    ("PUT", "/api/templates/{id}", p(ProjectsEdit)),
    ("DELETE", "/api/templates/{id}", p(ProjectsEdit)),
    ("GET", "/api/templates/{id}/plan", p(LibraryView)),
    ("GET", "/api/projects", p(LibraryView)),
    ("POST", "/api/projects", p(ProjectsEdit)),
    ("POST", "/api/projects/from-files", p(ProjectsEdit)),
    ("POST", "/api/projects/spool-options", p(ProjectsEdit)),
    ("GET", "/api/projects/{id}", p(LibraryView)),
    ("PATCH", "/api/projects/{id}", p(ProjectsEdit)),
    ("POST", "/api/projects/{id}/print-remaining", p(PrintStart)),
    ("PUT", "/api/projects/{id}/slots/{key}", p(ProjectsEdit)),
    ("PATCH", "/api/project-plates/{id}", p(ProjectsEdit)),
    ("POST", "/api/project-plates/{id}/done", p(ProjectsEdit)),
    // Inventory + locations
    ("GET", "/api/inventory", p(FilamentView)),
    ("PUT", "/api/inventory/{filament_id}", p(FilamentEdit)),
    ("DELETE", "/api/inventory/{filament_id}", p(FilamentEdit)),
    ("GET", "/api/spool-locations", p(FilamentView)),
    ("POST", "/api/spool-locations", p(FilamentEdit)),
    ("PATCH", "/api/spool-locations/{name}", p(FilamentEdit)),
    ("DELETE", "/api/spool-locations/{name}", p(FilamentEdit)),
    // Spools on printers, AMS
    ("GET", "/api/printers/{id}/spools", p(FilamentView)),
    (
        "GET",
        "/api/printers/{id}/spools/candidates",
        p(FilamentView),
    ),
    ("GET", "/api/printers/{id}/ams/{slot}", p(FilamentView)),
    (
        "POST",
        "/api/printers/{id}/ams/{slot}/assign",
        p(FilamentEdit),
    ),
    ("POST", "/api/printers/{id}/spools/check", p(FilamentView)),
    ("POST", "/api/printers/{id}/spools/load", p(FilamentEdit)),
    ("POST", "/api/printers/{id}/spools/unload", p(FilamentEdit)),
    ("POST", "/api/printers/{id}/spools/undo", p(FilamentEdit)),
    // Send + queue
    ("GET", "/api/send/check/{file_id}", p(LibraryView)),
    ("GET", "/api/send/files", p(LibraryView)),
    ("POST", "/api/send", p(PrintStart)),
    ("GET", "/api/queue", p(QueueView)),
    ("POST", "/api/queue", p(PrintStart)),
    ("DELETE", "/api/queue/{id}", p(PrintStart)),
    ("POST", "/api/queue/{id}/move", p(QueueManage)),
    ("POST", "/api/printers/{id}/queue/start-next", p(PrintStart)),
    ("POST", "/api/printers/{id}/plate-cleared", p(PrintStart)),
    // Calibration
    ("GET", "/api/calibration/skew", p(FleetView)),
    ("POST", "/api/calibration/skew/preview", p(CalibrationRun)),
    (
        "POST",
        "/api/calibration/skew/{id}/measurements",
        p(CalibrationRun),
    ),
    (
        "POST",
        "/api/calibration/skew/{id}/apply",
        p(CalibrationRun),
    ),
    (
        "POST",
        "/api/calibration/skew/{id}/clear",
        p(CalibrationRun),
    ),
    ("GET", "/api/calibration/skew/{id}/macros", p(FleetView)),
    (
        "POST",
        "/api/calibration/skew/{id}/macros",
        p(CalibrationRun),
    ),
    ("GET", "/api/calibration/models", p(FleetView)),
    ("GET", "/api/calibration/models/{id}/sliced", p(FleetView)),
    (
        "GET",
        "/api/calibration/models/{id}/slice-settings",
        p(FleetView),
    ),
    ("POST", "/api/calibration/flow/{id}", p(CalibrationRun)),
    (
        "POST",
        "/api/calibration/models/{id}/library",
        p(LibraryUpload),
    ),
    ("GET", "/api/calibration/shrinkage", p(FleetView)),
    (
        "POST",
        "/api/calibration/shrinkage/preview",
        p(CalibrationRun),
    ),
    ("POST", "/api/calibration/shrinkage/{id}", p(CalibrationRun)),
    // Shake&Tune
    ("GET", "/api/shaketune/overview", p(FleetView)),
    ("PUT", "/api/shaketune/settings", p(CalibrationRun)),
    ("GET", "/api/shaketune/runs", p(FleetView)),
    ("GET", "/api/shaketune/compare", p(FleetView)),
    ("GET", "/api/shaketune/trends", p(FleetView)),
    ("GET", "/api/shaketune/runs/{id}", p(FleetView)),
    ("PATCH", "/api/shaketune/runs/{id}", p(CalibrationRun)),
    ("GET", "/api/shaketune/runs/{id}/png", p(FleetView)),
    ("GET", "/api/shaketune/runs/{id}/raw", p(FleetView)),
    (
        "POST",
        "/api/shaketune/runs/{id}/recompute",
        p(CalibrationRun),
    ),
    (
        "POST",
        "/api/printers/{id}/shaketune/scan",
        p(CalibrationRun),
    ),
    // Exports + swatches (downloads)
    ("GET", "/api/exports", p(FilamentView)),
    ("POST", "/api/exports/orca", p(FilamentView)),
    ("POST", "/api/exports/hueforge", p(FilamentView)),
    ("GET", "/api/exports/spools.csv", p(FilamentView)),
    ("GET", "/api/exports/spoolman.json", p(FilamentView)),
    ("POST", "/api/swatch/fit", p(FilamentView)),
    ("POST", "/api/swatch/stl", p(FilamentView)),
    ("POST", "/api/swatch/batch", p(FilamentView)),
    // Bambu Cloud accounts
    ("GET", "/api/bambu/accounts", p(PrinterManage)),
    ("POST", "/api/bambu/accounts", p(PrinterManage)),
    ("DELETE", "/api/bambu/accounts/{id}", p(PrinterManage)),
    ("POST", "/api/bambu/accounts/{id}/signin", p(PrinterManage)),
    ("POST", "/api/bambu/accounts/{id}/code", p(PrinterManage)),
    (
        "POST",
        "/api/bambu/accounts/{id}/devices/{serial}/link",
        p(PrinterManage),
    ),
    (
        "DELETE",
        "/api/bambu/accounts/{id}/devices/{serial}/link",
        p(PrinterManage),
    ),
    ("GET", "/api/printers/{id}/cloud-history", p(QueueView)),
    ("POST", "/api/bambu/accounts/{id}/token", p(PrinterManage)),
    (
        "PUT",
        "/api/bambu/accounts/{id}/makerworld",
        p(PrinterManage),
    ),
    ("GET", "/api/bambu/accounts/{id}/devices", p(PrinterManage)),
    // Backup
    ("GET", "/api/backup", p(SettingsSystem)),
    ("PUT", "/api/backup/settings", p(SettingsSystem)),
    ("POST", "/api/backup/check-dir", p(SettingsSystem)),
    ("POST", "/api/backup/run", p(SettingsSystem)),
    ("POST", "/api/backup/inspect", p(SettingsSystem)),
    ("POST", "/api/backup/restore", p(SettingsSystem)),
    // Maintenance
    ("GET", "/api/maintenance", p(FleetView)),
    ("PUT", "/api/maintenance/settings", p(MaintenanceManage)),
    ("GET", "/api/maintenance/templates", p(FleetView)),
    (
        "POST",
        "/api/maintenance/from-templates",
        p(MaintenanceManage),
    ),
    ("POST", "/api/maintenance/tasks", p(MaintenanceManage)),
    ("PUT", "/api/maintenance/tasks/{id}", p(MaintenanceManage)),
    (
        "DELETE",
        "/api/maintenance/tasks/{id}",
        p(MaintenanceManage),
    ),
    (
        "POST",
        "/api/maintenance/tasks/{id}/done",
        p(MaintenanceLog),
    ),
    (
        "POST",
        "/api/maintenance/tasks/{id}/snooze",
        p(MaintenanceLog),
    ),
    ("GET", "/api/maintenance/history", p(FleetView)),
    ("DELETE", "/api/maintenance/history/{id}", p(MaintenanceLog)),
    // Jobs
    ("GET", "/api/jobs", p(QueueView)),
    ("GET", "/api/jobs/stats", p(QueueView)),
    ("GET", "/api/jobs/{id}", p(QueueView)),
    ("PATCH", "/api/jobs/{id}", p(PrintStart)),
    ("DELETE", "/api/jobs/{id}", p(QueueManage)),
    ("PUT", "/api/jobs/{id}/duration", p(PrintStart)),
    // Printer storage + transfers
    ("GET", "/api/locations", p(LibraryView)),
    ("GET", "/api/printers/{id}/storage", p(LibraryView)),
    ("GET", "/api/printers/{id}/storage/thumb", p(LibraryView)),
    ("GET", "/api/printers/{id}/storage/download", p(LibraryView)),
    ("GET", "/api/printers/{id}/storage/toolpath", p(LibraryView)),
    (
        "POST",
        "/api/printers/{id}/storage/folders",
        p(PrinterFiles),
    ),
    ("POST", "/api/printers/{id}/storage/rename", p(PrinterFiles)),
    ("POST", "/api/printers/{id}/storage/delete", p(PrinterFiles)),
    ("POST", "/api/printers/{id}/storage/upload", p(PrinterFiles)),
    ("GET", "/api/transfers", p(LibraryView)),
    ("POST", "/api/transfers", p(LibraryUpload)),
    ("POST", "/api/transfers/clear", p(LibraryUpload)),
    ("POST", "/api/transfers/{id}/cancel", p(LibraryUpload)),
    // OctoPrint-compatible slicer upload (slicer keys stay printer-bound, unchanged)
    ("GET", "/api/version", p(LibraryUpload)),
    ("GET", "/api/server", p(LibraryUpload)),
    ("POST", "/api/files/local", p(LibraryUpload)),
    ("GET", "/slicer/{id}/api/version", p(LibraryUpload)),
    ("GET", "/slicer/{id}/api/server", p(LibraryUpload)),
    ("POST", "/slicer/{id}/api/files/local", p(LibraryUpload)),
    ("GET", "/api/slicers", p(PrinterManage)),
    ("POST", "/api/slicers/{id}/key", p(PrinterManage)),
    // Slicing with OrcaSlicer (#107): slice = slicer.use, presets = slicer.presets,
    // a printer's slicing setup = printer.manage, the Orca path = settings.system.
    ("GET", "/api/slicing/status", p(SlicerUse)),
    ("POST", "/api/slicing/rescan", p(SlicerPresets)),
    ("PUT", "/api/slicing/config", p(SettingsSystem)),
    ("GET", "/api/slicing/presets", p(SlicerUse)),
    ("POST", "/api/slicing/presets/import", p(SlicerPresets)),
    ("POST", "/api/slicing/presets/upload", p(SlicerPresets)),
    ("GET", "/api/slicing/printers", p(SlicerUse)),
    ("GET", "/api/slicing/printers/{id}", p(SlicerUse)),
    ("PUT", "/api/slicing/printers/{id}", p(PrinterManage)),
    ("DELETE", "/api/slicing/printers/{id}", p(PrinterManage)),
    ("GET", "/api/slicing/printers/{id}/processes", p(SlicerUse)),
    ("GET", "/api/slicing/printers/{id}/gcode", p(SlicerUse)),
    ("PUT", "/api/slicing/printers/{id}/gcode", p(PrinterManage)),
    ("POST", "/api/slicing/inspect", p(SlicerUse)),
    ("POST", "/api/slicing/settings", p(SlicerUse)),
    ("GET", "/api/slicing/schema", p(SlicerUse)),
    ("GET", "/api/slicing/jobs", p(SlicerUse)),
    ("POST", "/api/slicing/jobs", p(SlicerUse)),
    ("GET", "/api/slicing/jobs/{id}", p(SlicerUse)),
    ("DELETE", "/api/slicing/jobs/{id}", p(SlicerUse)),
    ("POST", "/api/slicing/jobs/{id}/cancel", p(SlicerUse)),
    ("POST", "/api/slicing/jobs/{id}/save", p(SlicerUse)),
    ("POST", "/api/slicing/jobs/{id}/queue-plates", p(PrintStart)),
    ("GET", "/api/slicing/jobs/{id}/gcode", p(SlicerUse)),
    ("GET", "/api/slicing/jobs/{id}/toolpath", p(SlicerUse)),
    ("GET", "/api/slicing/jobs/{id}/file", p(SlicerUse)),
    ("POST", "/api/slicing/swatch", p(SlicerUse)),
    // Saved skins (#114): one shared list; everyone reads it, admins change it.
    ("GET", "/api/themes", S),
    ("POST", "/api/themes", p(SettingsSystem)),
    ("PUT", "/api/themes/{id}", p(SettingsSystem)),
    ("DELETE", "/api/themes/{id}", p(SettingsSystem)),
    // Printers: setup
    ("POST", "/api/printers/camera-test", p(PrinterManage)),
    ("PUT", "/api/printers/{id}", p(PrinterManage)),
    ("DELETE", "/api/printers/{id}", p(PrinterManage)),
    ("GET", "/api/printers/{id}/snapshot", p(CameraView)),
    ("GET", "/api/printers/{id}/stream", p(CameraView)),
    ("GET", "/api/printers/{id}/video", p(CameraView)),
    (
        "POST",
        "/api/printers/{id}/trust-new-cert",
        p(PrinterManage),
    ),
    ("GET", "/api/printers/{id}/paths", p(PrinterManage)),
    ("POST", "/api/printers/{id}/paths", p(PrinterManage)),
    ("PUT", "/api/printers/{id}/paths/{pid}", p(PrinterManage)),
    ("DELETE", "/api/printers/{id}/paths/{pid}", p(PrinterManage)),
    ("POST", "/api/printers/{id}/paths/reorder", p(PrinterManage)),
    (
        "POST",
        "/api/printers/{id}/paths/test-all",
        p(PrinterManage),
    ),
    ("GET", "/api/printers/{id}/active-path", p(FleetView)),
    (
        "POST",
        "/api/printers/{id}/paths/switch-back",
        p(PrinterManage),
    ),
    ("GET", "/api/printers/{id}/connect", p(PrinterManage)),
    ("POST", "/api/printers/{id}/connect", p(PrinterManage)),
    ("DELETE", "/api/printers/{id}/connect", p(PrinterManage)),
    ("GET", "/api/connect/registrations", p(PrinterManage)),
    // Printers: control
    ("POST", "/api/printers/{id}/commands/{kind}", Cmd),
    (
        "POST",
        "/api/printers/{id}/confirm-cancel",
        p(PrintControlOwn),
    ),
    ("GET", "/api/printers/{id}/capabilities", p(FleetView)),
    ("GET", "/api/printers/{id}/status", p(FleetView)),
    ("GET", "/api/printers/{id}/presets", p(FleetView)),
    ("POST", "/api/printers/{id}/presets", p(PrinterJog)),
    ("DELETE", "/api/printers/{id}/presets/{pid}", p(PrinterJog)),
    ("GET", "/api/printers/{id}/macro-favourites", p(FleetView)),
    (
        "POST",
        "/api/printers/{id}/macro-favourites",
        p(PrinterConsole),
    ),
    (
        "DELETE",
        "/api/printers/{id}/macro-favourites/{fid}",
        p(PrinterConsole),
    ),
    // Attention
    ("GET", "/api/attention", p(FleetView)),
    ("GET", "/api/attention/count", p(FleetView)),
    ("POST", "/api/attention/{id}/dismiss", p(FilamentEdit)),
    // SSH / SFTP / shell macros
    ("GET", "/api/ssh/public-key", p(PrinterManage)),
    ("GET", "/api/printers/{id}/ssh", p(PrinterManage)),
    ("PUT", "/api/printers/{id}/ssh", p(PrinterManage)),
    ("DELETE", "/api/printers/{id}/ssh", p(PrinterManage)),
    ("POST", "/api/printers/{id}/ssh/trust", p(PrinterManage)),
    ("POST", "/api/printers/{id}/ssh/test", p(PrinterManage)),
    ("GET", "/api/printers/{id}/ssh/host", p(PrinterManage)),
    (
        "POST",
        "/api/printers/{id}/ssh/install-key",
        p(PrinterManage),
    ),
    ("GET", "/api/printers/{id}/ssh/session", p(PrinterConsole)),
    (
        "DELETE",
        "/api/printers/{id}/ssh/session",
        p(PrinterConsole),
    ),
    ("GET", "/api/printers/{id}/files/roots", p(PrinterConsole)),
    ("GET", "/api/printers/{id}/files", p(PrinterConsole)),
    ("DELETE", "/api/printers/{id}/files", p(PrinterConsole)),
    ("GET", "/api/printers/{id}/files/read", p(PrinterConsole)),
    (
        "GET",
        "/api/printers/{id}/files/download",
        p(PrinterConsole),
    ),
    ("PUT", "/api/printers/{id}/files/write", p(PrinterConsole)),
    (
        "POST",
        "/api/printers/{id}/files/save-restart",
        p(PrinterConsole),
    ),
    ("POST", "/api/printers/{id}/files/upload", p(PrinterConsole)),
    ("POST", "/api/printers/{id}/files/mkdir", p(PrinterConsole)),
    ("POST", "/api/printers/{id}/files/rename", p(PrinterConsole)),
    ("GET", "/api/printers/{id}/shell-macros", p(PrinterConsole)),
    ("POST", "/api/printers/{id}/shell-macros", p(PrinterConsole)),
    (
        "PUT",
        "/api/printers/{id}/shell-macros/{mid}",
        p(PrinterConsole),
    ),
    (
        "DELETE",
        "/api/printers/{id}/shell-macros/{mid}",
        p(PrinterConsole),
    ),
    // WebSockets
    ("GET", "/ws/printers/{id}/terminal", p(PrinterConsole)),
    ("GET", "/ws/events", p(FleetView)),
    // MCP access per key
    ("GET", "/api/settings/mcp", p(SettingsSystem)),
    ("PUT", "/api/settings/mcp/keys/{id}", p(SettingsSystem)),
];

/// What `method` on the registered `route` needs; `None` = not in the table (deny).
/// HEAD is treated as GET.
pub fn need(method: &Method, route: &str) -> Option<Need> {
    let m = if method == Method::HEAD {
        "GET"
    } else {
        method.as_str()
    };
    ROUTES
        .iter()
        .find(|(rm, rp, _)| *rm == m && *rp == route)
        .map(|(_, _, n)| *n)
}

/// The permission a printer command needs, by its `kind` (the last path segment).
pub fn command_permission(kind: &str) -> Permission {
    match kind {
        "pause" | "resume" | "cancel" | "dialog" => PrintControlOwn,
        "emergency_stop" => PrintEstop,
        "motors_off" | "set_nozzle_temp" | "set_tool_temp" | "set_chamber_temp"
        | "set_bed_temp" | "home" | "jog" | "baby_step" | "extrude" | "set_light"
        | "set_speed_level" | "set_fan" => PrinterJog,
        // macro, gcode and anything unknown (the handler refuses those anyway).
        _ => PrinterConsole,
    }
}

/// The permission a request needs, `Ok(None)` when it needs none beyond its [`Need`]
/// (`Open`/`Signed`), `Err(())` when the route is not in the table.
pub fn required(method: &Method, route: &str, path: &str) -> Result<Option<Permission>, ()> {
    match need(method, route).ok_or(())? {
        Need::Open | Need::Signed => Ok(None),
        Need::Perm(p) => Ok(Some(p)),
        Need::Command => Ok(Some(command_permission(
            path.rsplit('/').next().unwrap_or_default(),
        ))),
    }
}
