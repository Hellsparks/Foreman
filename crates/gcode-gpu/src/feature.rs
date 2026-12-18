//! What a slicer says a stretch of G-code is (wall, infill, support ...).

/// Fits in four bits; the order is the format's, so only add at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Feature {
    Unknown = 0,
    OuterWall = 1,
    InnerWall = 2,
    OverhangWall = 3,
    SolidInfill = 4,
    SparseInfill = 5,
    TopSurface = 6,
    BottomSurface = 7,
    Bridge = 8,
    GapFill = 9,
    Skirt = 10,
    Support = 11,
    SupportInterface = 12,
    Ironing = 13,
    PrimeTower = 14,
    Custom = 15,
}

impl Feature {
    pub const NAMES: [&'static str; 16] = [
        "Unknown",
        "Outer wall",
        "Inner wall",
        "Overhang wall",
        "Solid infill",
        "Sparse infill",
        "Top surface",
        "Bottom surface",
        "Bridge",
        "Gap fill",
        "Skirt / brim",
        "Support",
        "Support interface",
        "Ironing",
        "Prime tower",
        "Custom",
    ];

    /// The feature a `;TYPE:` (PrusaSlicer, Cura, SuperSlicer) or `; FEATURE:`
    /// (Orca, Bambu Studio) comment names. Unknown names give [`Feature::Unknown`].
    pub fn from_name(name: &str) -> Feature {
        let n = name.trim().to_ascii_lowercase().replace(['-', '_'], " ");
        let has = |s: &str| n.contains(s);
        if has("support") {
            if has("interface") || has("transition") || has("roof") || has("floor") {
                Feature::SupportInterface
            } else {
                Feature::Support
            }
        } else if has("overhang") {
            Feature::OverhangWall
        } else if has("bridge") {
            Feature::Bridge
        } else if has("ironing") {
            Feature::Ironing
        } else if has("gap") {
            Feature::GapFill
        } else if has("skirt") || has("brim") {
            Feature::Skirt
        } else if has("tower") || has("wipe") || has("prime") {
            Feature::PrimeTower
        } else if has("outer") || has("external") || has("wall outer") {
            Feature::OuterWall
        } else if has("wall") || has("perimeter") {
            Feature::InnerWall
        } else if has("top") {
            Feature::TopSurface
        } else if has("bottom") {
            Feature::BottomSurface
        } else if has("solid") || has("skin") {
            Feature::SolidInfill
        } else if has("infill") || has("fill") {
            Feature::SparseInfill
        } else if has("custom") {
            Feature::Custom
        } else {
            Feature::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Feature::*;
    use super::*;

    #[test]
    fn names_from_the_usual_slicers() {
        for (name, want) in [
            ("Outer wall", OuterWall),
            ("External perimeter", OuterWall),
            ("WALL-OUTER", OuterWall),
            ("Inner wall", InnerWall),
            ("Perimeter", InnerWall),
            ("WALL-INNER", InnerWall),
            ("Overhang wall", OverhangWall),
            ("Overhang perimeter", OverhangWall),
            ("Internal solid infill", SolidInfill),
            ("Solid infill", SolidInfill),
            ("SKIN", SolidInfill),
            ("Sparse infill", SparseInfill),
            ("Internal infill", SparseInfill),
            ("FILL", SparseInfill),
            ("Top surface", TopSurface),
            ("Top solid infill", TopSurface),
            ("Bottom surface", BottomSurface),
            ("Bridge", Bridge),
            ("Internal Bridge", Bridge),
            ("Bridge infill", Bridge),
            ("Gap infill", GapFill),
            ("Gap fill", GapFill),
            ("Skirt", Skirt),
            ("Brim", Skirt),
            ("SKIRT", Skirt),
            ("Support", Support),
            ("SUPPORT", Support),
            ("Support interface", SupportInterface),
            ("Support transition", SupportInterface),
            ("SUPPORT-INTERFACE", SupportInterface),
            ("Ironing", Ironing),
            ("Prime tower", PrimeTower),
            ("Wipe tower", PrimeTower),
            ("Custom", Custom),
            ("Something new", Unknown),
        ] {
            assert_eq!(Feature::from_name(name), want, "{name}");
        }
    }
}
