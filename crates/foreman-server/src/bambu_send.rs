//! What a Bambu needs on top of "upload, then start": the plate's filaments matched to
//! the slots the printer reports loaded (docs/12 step 3). Send and the queue both
//! start prints through [`resolve`].

use foreman_core::{
    domain::{FileMeta, FirmwareKind, Printer},
    driver::StartOptions,
    drivers::bambu_control,
    error::AppError,
    events::PrinterStatus,
};

/// `opts` with the filament slots filled in for a Bambu printer; any other printer
/// gets them back unchanged. The user's picks in `opts.slots` win, the rest are matched
/// by what each slot reports (material, then colour). A filament nothing loaded can
/// feed fails: the verdict's "Load matching spool" fix is the same advice.
pub fn resolve(
    printer: &Printer,
    meta: &FileMeta,
    status: Option<&PrinterStatus>,
    mut opts: StartOptions,
) -> Result<StartOptions, AppError> {
    if printer.firmware != FirmwareKind::Bambu {
        return Ok(opts);
    }
    if let Some(n) = opts.plate {
        if !meta.plates.iter().any(|p| p.index == n) {
            return Err(AppError::InvalidInput(format!(
                "this file has no plate {n} (it has {})",
                meta.plates
                    .iter()
                    .map(|p| p.index.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    let plate = meta.for_plate(opts.plate.or(Some(1)));
    let tools: Vec<_> = plate
        .tools
        .iter()
        .filter(|t| t.material.is_some())
        .cloned()
        .collect();
    let trays = status.map(|s| &s.ams_trays[..]).unwrap_or(&[]);
    opts.slots =
        bambu_control::match_slots(&tools, trays, &opts.slots).map_err(AppError::InvalidInput)?;
    Ok(opts)
}

/// `opts` with the MD5 of the library file filled in for a Bambu printer (every
/// `project_file` carries it); any other printer gets them back unchanged.
pub async fn with_md5(
    printer: &Printer,
    file: &std::path::Path,
    mut opts: StartOptions,
) -> Result<StartOptions, AppError> {
    if printer.firmware == FirmwareKind::Bambu {
        opts.md5 = Some(foreman_core::drivers::bambu_files::file_md5(file).await?);
    }
    Ok(opts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use foreman_core::{
        domain::{PlateSummary, ToolUsage},
        events::AmsTray,
    };

    fn bambu() -> Printer {
        Printer {
            id: 1,
            name: "A1".into(),
            firmware: FirmwareKind::Bambu,
            primary_url: Some("10.0.0.249".into()),
            api_key: None,
            serial_number: Some("03900000000".into()),
            connect_linked: false,
            access_code: None,
            username: None,
            marlin: None,
            camera_url: None,
            tls_fingerprint: None,
            tags: vec![],
            hardened_nozzle: false,
            slicer_profiles: vec![],
            sort_order: 0,
            fail_after_checks: 3,
            return_after_secs: 60,
            plate_clear: true,
            auto_start_from_queue: true,
            usage_reporter: Default::default(),
            bambu_account_id: None,
            bambu_firmware: Some("01.04.00.00".into()),
            lan_developer_mode: false,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }
    }

    fn tool(i: u32, m: &str, c: &str) -> ToolUsage {
        ToolUsage {
            index: i,
            material: Some(m.into()),
            colour: Some(c.into()),
            grams: Some(5.0),
            ..Default::default()
        }
    }

    fn two_plates() -> FileMeta {
        FileMeta {
            format: "3mf".into(),
            tools: vec![tool(0, "PLA", "#C52C18")],
            plates: vec![
                PlateSummary {
                    index: 1,
                    tools: vec![tool(0, "PLA", "#C52C18")],
                    ..Default::default()
                },
                PlateSummary {
                    index: 2,
                    tools: vec![tool(3, "PLA", "#000000")],
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    fn status(trays: Vec<(u32, &str, &str)>) -> PrinterStatus {
        PrinterStatus {
            ams_trays: trays
                .into_iter()
                .map(|(slot, m, c)| AmsTray {
                    slot,
                    color: Some(c.into()),
                    material: Some(m.into()),
                    remaining: None,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_chosen_plates_filaments_get_slots() {
        let st = status(vec![(0, "PLA", "C52C18"), (1, "PLA", "000000")]);
        // Plate 1 wants the red one, plate 2 (filament 4) the black one.
        let o = resolve(&bambu(), &two_plates(), Some(&st), StartOptions::default()).unwrap();
        assert_eq!(o.slots, vec![(0, 0)]);
        let o = resolve(
            &bambu(),
            &two_plates(),
            Some(&st),
            StartOptions {
                plate: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(o.slots, vec![(3, 1)]);
        // The user's pick wins.
        let o = resolve(
            &bambu(),
            &two_plates(),
            Some(&st),
            StartOptions {
                plate: Some(2),
                slots: vec![(3, 0)],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(o.slots, vec![(3, 0)]);
    }

    #[test]
    fn a_missing_plate_or_unloaded_filament_is_refused_with_the_reason() {
        let st = status(vec![(0, "PETG", "C52C18")]);
        let e = resolve(&bambu(), &two_plates(), Some(&st), StartOptions::default()).unwrap_err();
        assert_eq!(
            e.to_string(),
            "invalid input: filament 1 (PLA) isn't loaded"
        );
        let e = resolve(
            &bambu(),
            &two_plates(),
            Some(&st),
            StartOptions {
                plate: Some(9),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(e.to_string().contains("no plate 9 (it has 1, 2)"), "{e}");
        // Nothing reported yet: nothing is loaded.
        assert!(resolve(&bambu(), &two_plates(), None, StartOptions::default()).is_err());
    }

    #[test]
    fn other_printers_are_left_alone() {
        let mut p = bambu();
        p.firmware = FirmwareKind::Moonraker;
        let o = resolve(&p, &two_plates(), None, StartOptions::default()).unwrap();
        assert_eq!(o, StartOptions::default());
    }
}
