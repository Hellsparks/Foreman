//! Permissions and preset roles (doc 22). One enum, `group.name` string ids; the
//! frontend gets the catalogue from `GET /api/auth/roles` and the caller's own set from
//! `GET /api/auth/me`. The server checks every route against [`Permission`]s.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! permissions {
    ($( $variant:ident = $id:literal, $group:literal, $label:literal; )*) => {
        /// Something a person may do. Grouped the way the app's pages are.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum Permission {
            $( $variant, )*
        }

        impl Permission {
            /// Every permission, in catalogue order.
            pub const ALL: &'static [Permission] = &[ $( Permission::$variant, )* ];

            /// Stable string id (`print.start`).
            pub const fn id(self) -> &'static str {
                match self { $( Permission::$variant => $id, )* }
            }

            /// Page group in the role view ("Printing").
            pub const fn group(self) -> &'static str {
                match self { $( Permission::$variant => $group, )* }
            }

            /// Short name for "Needs: …" ("Start prints").
            pub const fn label(self) -> &'static str {
                match self { $( Permission::$variant => $label, )* }
            }

            pub fn from_id(id: &str) -> Option<Permission> {
                match id { $( $id => Some(Permission::$variant), )* _ => None }
            }
        }
    };
}

permissions! {
    FleetView = "fleet.view", "Fleet", "See printers";
    CameraView = "camera.view", "Fleet", "See cameras";
    PrintStart = "print.start", "Printing", "Start prints";
    PrintControlOwn = "print.control_own", "Printing", "Pause, resume or cancel own prints";
    PrintControlAny = "print.control_any", "Printing", "Pause, resume or cancel others' prints";
    PrintEstop = "print.estop", "Printing", "Emergency stop";
    PrinterJog = "printer.jog", "Printer hands-on", "Move, home, heat and load filament";
    PrinterConsole = "printer.console", "Printer hands-on", "Console, macros, G-code and SSH";
    PrinterFiles = "printer.files", "Printer hands-on", "Manage files on printers";
    PrinterManage = "printer.manage", "Printer setup", "Add, edit and remove printers";
    QueueView = "queue.view", "Queue", "See the queue and history";
    QueueManage = "queue.manage", "Queue", "Re-order the queue and remove others' items";
    LibraryView = "library.view", "Library", "See the library";
    LibraryUpload = "library.upload", "Library", "Upload and organise files";
    LibraryDelete = "library.delete", "Library", "Delete files";
    SlicerUse = "slicer.use", "Slicer", "Slice files";
    SlicerPresets = "slicer.presets", "Slicer", "Edit shared slicer presets";
    FilamentView = "filament.view", "Filament", "See spools and filaments";
    FilamentEdit = "filament.edit", "Filament", "Edit spools and load filament";
    FilamentCatalogue = "filament.catalogue", "Filament", "Edit filaments, vendors and swatches";
    CalibrationRun = "calibration.run", "Calibration", "Run calibration";
    MaintenanceLog = "maintenance.log", "Maintenance & projects", "Log maintenance";
    MaintenanceManage = "maintenance.manage", "Maintenance & projects", "Plan maintenance tasks";
    ProjectsEdit = "projects.edit", "Maintenance & projects", "Edit projects";
    SelfNotifications = "self.notifications", "Self", "Own notifications";
    SelfApiKeys = "self.api_keys", "Self", "Own API keys";
    UsersManage = "users.manage", "Admin", "Manage people";
    SettingsSystem = "settings.system", "Admin", "System settings";
    AuditView = "audit.view", "Admin", "See the activity log";
}

impl Serialize for Permission {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Permission {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Permission::from_id(&s)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown permission {s}")))
    }
}

/// A set of permissions (bit per variant).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PermSet(u64);

impl PermSet {
    pub const EMPTY: PermSet = PermSet(0);

    pub const fn of(perms: &[Permission]) -> PermSet {
        let mut bits = 0u64;
        let mut i = 0;
        while i < perms.len() {
            bits |= 1 << perms[i] as u8;
            i += 1;
        }
        PermSet(bits)
    }

    pub fn all() -> PermSet {
        PermSet::of(Permission::ALL)
    }

    pub const fn has(self, p: Permission) -> bool {
        self.0 & (1 << p as u8) != 0
    }

    /// Every permission in `other` is also here.
    pub const fn covers(self, other: PermSet) -> bool {
        other.0 & !self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = Permission> {
        Permission::ALL
            .iter()
            .copied()
            .filter(move |p| self.has(*p))
    }

    pub fn ids(self) -> Vec<&'static str> {
        self.iter().map(Permission::id).collect()
    }
}

const VIEWER: &[Permission] = &[
    Permission::FleetView,
    Permission::CameraView,
    Permission::QueueView,
    Permission::LibraryView,
    Permission::FilamentView,
    Permission::SelfNotifications,
];

const OPERATOR_EXTRA: &[Permission] = &[
    Permission::PrintStart,
    Permission::PrintControlOwn,
    Permission::PrintEstop,
    Permission::PrinterJog,
    Permission::PrinterFiles,
    Permission::SlicerUse,
    Permission::FilamentEdit,
    Permission::LibraryUpload,
    Permission::MaintenanceLog,
    Permission::ProjectsEdit,
    Permission::SelfApiKeys,
];

/// A preset role. Custom roles come in phase 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Role {
    Owner,
    Admin,
    Operator,
    Viewer,
}

impl Role {
    pub const ALL: &'static [Role] = &[Role::Owner, Role::Admin, Role::Operator, Role::Viewer];

    pub const fn id(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Admin => "admin",
            Role::Operator => "operator",
            Role::Viewer => "viewer",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Role::Owner => "Owner",
            Role::Admin => "Admin",
            Role::Operator => "Operator",
            Role::Viewer => "Viewer",
        }
    }

    pub fn from_id(id: &str) -> Option<Role> {
        Role::ALL.iter().copied().find(|r| r.id() == id)
    }

    /// Higher is more. Owner 3, Admin 2, Operator 1, Viewer 0.
    pub const fn rank(self) -> u8 {
        match self {
            Role::Owner => 3,
            Role::Admin => 2,
            Role::Operator => 1,
            Role::Viewer => 0,
        }
    }

    /// Owner and Admin hold every permission (only the owner can hand over ownership,
    /// which is not a permission).
    pub fn permissions(self) -> PermSet {
        match self {
            Role::Owner | Role::Admin => PermSet::all(),
            Role::Operator => PermSet(PermSet::of(VIEWER).0 | PermSet::of(OPERATOR_EXTRA).0),
            Role::Viewer => PermSet::of(VIEWER),
        }
    }

    /// Owner/Admin: the roles that must never run out.
    pub const fn is_admin(self) -> bool {
        matches!(self, Role::Owner | Role::Admin)
    }

    /// `actor` may give someone this role: never Owner, and nothing above the actor's
    /// own role (doc 22: "assign only at or below your level").
    pub fn assignable_by(self, actor: Role) -> bool {
        self != Role::Owner && self.rank() <= actor.rank()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_round_trip() {
        let mut seen = std::collections::HashSet::new();
        for p in Permission::ALL {
            assert!(seen.insert(p.id()), "duplicate id {}", p.id());
            assert_eq!(Permission::from_id(p.id()), Some(*p));
            let json = serde_json::to_string(p).expect("ser");
            assert_eq!(json, format!("\"{}\"", p.id()));
        }
        assert!(Permission::ALL.len() <= 64, "PermSet is a u64");
        assert_eq!(Permission::from_id("nope"), None);
    }

    #[test]
    fn presets_match_doc_22() {
        let viewer = Role::Viewer.permissions();
        assert_eq!(
            viewer.ids(),
            vec![
                "fleet.view",
                "camera.view",
                "queue.view",
                "library.view",
                "filament.view",
                "self.notifications"
            ]
        );
        let op = Role::Operator.permissions();
        assert!(op.covers(viewer));
        for id in [
            "print.start",
            "print.control_own",
            "print.estop",
            "printer.jog",
            "printer.files",
            "slicer.use",
            "filament.edit",
            "library.upload",
            "maintenance.log",
            "projects.edit",
            "self.api_keys",
        ] {
            assert!(
                op.has(Permission::from_id(id).expect("id")),
                "operator {id}"
            );
        }
        for id in [
            "print.control_any",
            "printer.console",
            "printer.manage",
            "queue.manage",
            "library.delete",
            "users.manage",
            "settings.system",
        ] {
            assert!(
                !op.has(Permission::from_id(id).expect("id")),
                "operator not {id}"
            );
        }
        assert_eq!(Role::Admin.permissions(), PermSet::all());
        assert_eq!(Role::Owner.permissions(), PermSet::all());
    }

    #[test]
    fn assign_at_or_below_own_level() {
        assert!(Role::Admin.assignable_by(Role::Owner));
        assert!(Role::Admin.assignable_by(Role::Admin));
        assert!(Role::Viewer.assignable_by(Role::Operator));
        assert!(!Role::Admin.assignable_by(Role::Operator));
        assert!(!Role::Owner.assignable_by(Role::Owner));
        assert_eq!(Role::from_id("operator"), Some(Role::Operator));
        assert_eq!(Role::from_id("root"), None);
    }
}
