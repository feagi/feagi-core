//! The modulators of the made up genome, and files whose modulators are damaged

use super::*;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::data::containers::modulator::ModulatorListError;

/// The areas that watch or are watched are of the legacy neuron model, or memory areas
const LEGACY: u8 = 4;

pub(super) fn modulator_id(number: u8) -> ModulatorID {
    ModulatorID::from_id_bytes([number, 1, 2, 3, 4, 5, 6, 7])
}

fn driver_id(number: u16) -> CorticalIdentifier {
    id_of::<CSTProcessingModulatorDriver>(number)
}

/// Every kind, both strengths, and all three sorts of driver, with numbers that no two of them share
fn made_up_modulators() -> Vec<(u8, ModulatorKind, f32, Option<f32>, (u16, u16), Option<CorticalIdentifier>)> {
    use ModulatorKind as Kind;
    let (legacy, big) = (area_id::<CSTProcessingInterconnect>(LEGACY), made_up_area("big"));
    vec![
        (1, Kind::FiringThreshold, 12.5, None, (1, 0), Some(legacy)),
        (2, Kind::Leak, -30.0, Some(4.5), (7, 1), Some(driver_id(2))),
        (3, Kind::ConstantLeak, 250.0, None, (65_535, 65_535), None),
        (4, Kind::FiringProbability, -99.0, Some(0.125), (2, 3), Some(legacy)),
        (5, Kind::TransmissionGain, 45.0, None, (5, 1), Some(driver_id(5))),
        (6, Kind::Gate, 100.0, None, (3, 0), Some(made_up_area("memory"))),
        (7, Kind::Reward, 80.0, Some(9.75), (20, 1), Some(driver_id(7))),
        (8, Kind::LearningRate, -100.0, None, (1, 1), Some(big)),
        (9, Kind::MemoryFormation, -50.0, None, (4, 2), Some(driver_id(9))),
        (10, Kind::MemoryFreeze, 0.5, None, (6, 4), Some(legacy)),
    ]
}

pub(super) fn add_made_up_modulators(builder: &mut GenomeBuilder<Fiq>) {
    let (root, region) = (*builder.get_root_region_id(), region_id(5));
    for (number, kind, percent, graded, (duration_bursts, pause_bursts), driver) in made_up_modulators() {
        let strength = graded.map_or(ModulatorStrength::Fixed, |full_scale| ModulatorStrength::Graded { full_scale });
        let settings = ModulatorSettings::new(
            kind,
            percent,
            strength,
            ModulatorTiming {
                duration_bursts,
                pause_bursts,
            },
        )
        .unwrap();
        let (id, name) = (modulator_id(number), format!("Modulator {number}"));
        let own = driver.filter(CSTProcessingModulatorDriver::owns_cortical_identifier);
        match own {
            None => builder.add_modulator(Some(id), name, settings, driver).unwrap(),
            Some(own) => {
                let place = i64::from(number);
                // In the root region and in an inner one
                let parent = if number % 2 == 1 { root } else { region };
                let area = CSTProcessingModulatorDriver::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(())
                    .export_internal_neurogenesis();
                builder
                    .add_modulator_with_own_driver(Some(id), name, settings, own, metadata("Driver"), position(place), parent, area)
                    .unwrap()
            }
        };
    }
    let list = |numbers: &[u8]| numbers.iter().map(|number| modulator_id(*number)).collect::<Vec<_>>();
    // Not in the order of the IDs, which has to stay
    builder
        .set_area_modulators(area_id::<CSTProcessingInterconnect>(LEGACY), list(&[4, 1, 3, 2]))
        .unwrap();
    builder.set_area_modulators(driver_id(5), list(&[1])).unwrap();
    builder.set_area_modulators(made_up_area("memory"), list(&[10, 9])).unwrap();
    let (big, small) = (made_up_area("big"), made_up_area("small"));
    builder
        .set_mapping_entry_modulators(big, small, MappingEntryID::from_id_bytes([30; 8]), list(&[6, 5]))
        .unwrap();
    builder
        .set_mapping_entry_modulators(
            big,
            small,
            MappingEntryID::from_id_bytes([made_up_plastic_properties()[0].0; 8]),
            list(&[8, 7]),
        )
        .unwrap();
    builder
        .set_learned_mapping_modulators(made_up_area("memory"), small, list(&[7, 5, 8]))
        .unwrap();
}

#[test]
fn every_field_of_every_modulator_survives_a_save_and_a_load() {
    let GenomeStorageLiteOrFull::Lite(genome) = load(&made_up_genome().to_file_bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(genome.get_modulators().len(), 10);
    for (number, kind, percent, graded, (duration_bursts, pause_bursts), driver) in made_up_modulators() {
        let modulator = &genome.get_modulators()[&modulator_id(number)];
        assert_eq!(modulator.get_name(), format!("Modulator {number}"));
        assert_eq!(modulator.get_driver(), driver);
        let settings = modulator.get_settings();
        assert_eq!((settings.kind(), settings.magnitude_percent()), (kind, percent));
        assert_eq!(
            settings.timing(),
            ModulatorTiming {
                duration_bursts,
                pause_bursts
            }
        );
        assert_eq!(
            settings.strength(),
            graded.map_or(ModulatorStrength::Fixed, |full_scale| ModulatorStrength::Graded { full_scale })
        );
    }
    let own = driver_id(7);
    assert!(genome.get_cortical_areas().contains_key(&own), "its driver is an area of the genome");
    assert_eq!(genome.get_modulators()[&modulator_id(7)].get_own_driver(), Some(own));
    let list = genome.get_cortical_areas()[&area_id::<CSTProcessingInterconnect>(LEGACY)].get_modulators();
    assert_eq!(list, [4, 1, 3, 2].map(modulator_id), "a list keeps its order");
}

/// The driver a modulator made for itself is only saved with its modulator, and the modulators are in the order of their IDs
#[test]
fn a_driver_is_saved_once_and_the_modulators_in_order() {
    let file = made_up_genome().to_file_bytes().unwrap();
    let saved = postcard::from_bytes::<GenomeStorageSaved<Fiq>>(&file[GENOME_FILE_HEADER_LENGTH..]).unwrap();
    assert!(!saved
        .areas
        .iter()
        .any(|area| CSTProcessingModulatorDriver::owns_cortical_identifier(&area.id)));
    let ids: Vec<ModulatorID> = saved.modulators.iter().map(|modulator| modulator.id).collect();
    assert_eq!(ids, (1..=10).map(modulator_id).collect::<Vec<_>>());
}

fn at(saved: &mut GenomeStorageSaved<Fiq>, number: u8) -> &mut SavedModulator<Fiq> {
    saved
        .modulators
        .iter_mut()
        .find(|modulator| modulator.id == modulator_id(number))
        .unwrap()
}

fn error_of(change: impl FnOnce(&mut GenomeStorageSaved<Fiq>)) -> GenomeFileLoadError {
    damaged_by(change).err().expect("the file is refused")
}

#[test]
fn settings_that_are_not_possible_are_an_error_at_load() {
    let settings_error = |change: fn(&mut SavedModulator<Fiq>)| match error_of(|saved| change(at(saved, 2))) {
        GenomeFileLoadError::ModulatorSettings { modulator, error } if modulator == modulator_id(2) => error,
        other => panic!("{other}"),
    };
    assert_eq!(
        settings_error(|modulator| modulator.strength_percent = f32::NAN),
        ModulatorSettingsError::MagnitudeNotFinite
    );
    assert_eq!(
        settings_error(|modulator| modulator.strength_percent = -100.5),
        ModulatorSettingsError::MagnitudeBelowMinus100
    );
    assert_eq!(
        settings_error(|modulator| modulator.graded = Some(0.0)),
        ModulatorSettingsError::FullScaleNotPositive
    );
    assert_eq!(
        settings_error(|modulator| modulator.timing.duration_bursts = 0),
        ModulatorSettingsError::DurationZero
    );
    let freeze = |modulator: &mut SavedModulator<Fiq>| (modulator.kind, modulator.strength_percent) = (ModulatorKind::MemoryFreeze, 0.0);
    assert_eq!(settings_error(freeze), ModulatorSettingsError::FreezeMagnitudeNotPositive);
}

/// An unknown driver is not the same as none: the file is damaged then
#[test]
fn drivers_that_are_not_possible_are_an_error_at_load() {
    let refused = |change: fn(&mut GenomeStorageSaved<Fiq>)| builder_error(error_of(change));
    let unknown = refused(|saved| at(saved, 1).driver = SavedModulatorDriver::Area(id_of::<CSTProcessingInterconnect>(60_000)));
    assert!(matches!(unknown, GenomeBuilderError::MissingCorticalID(_)), "{unknown}");
    let of_another = refused(|saved| at(saved, 6).driver = SavedModulatorDriver::Area(driver_id(5)));
    assert!(
        matches!(of_another, GenomeBuilderError::ModulatorDriverIsOfAnother(id) if id == driver_id(5)),
        "{of_another}"
    );
    let own = |saved: &mut GenomeStorageSaved<Fiq>, change: fn(&mut SavedArea<Fiq>)| {
        let SavedModulatorDriver::Own(area) = &mut at(saved, 5).driver else {
            panic!("it made its driver")
        };
        change(area);
    };
    let error = builder_error(error_of(|saved| {
        own(saved, |area| area.id = area_id::<CSTProcessingInterconnect>(LEGACY))
    }));
    assert!(matches!(error, GenomeBuilderError::NotAModulatorDriver(_)), "{error}");
    let error = builder_error(error_of(|saved| own(saved, |area| area.id = driver_id(7))));
    assert!(matches!(error, GenomeBuilderError::CollidingCorticalID(_)), "{error}");
    let error = builder_error(error_of(|saved| own(saved, |area| area.parent = region_id(42))));
    assert!(matches!(error, GenomeBuilderError::NonexistentParentBrainRegionID(_)), "{error}");
    // A driver among the areas, without a modulator
    let error = builder_error(error_of(|saved| {
        let SavedModulatorDriver::Own(area) = std::mem::replace(&mut at(saved, 5).driver, SavedModulatorDriver::Nothing) else {
            panic!("it made its driver")
        };
        saved.areas.push(area);
    }));
    assert!(
        matches!(error, GenomeBuilderError::ModulatorDriverWithoutModulator(id) if id == driver_id(5)),
        "{error}"
    );
    // Nothing to watch is fine
    let loaded = damaged_by(|saved| at(saved, 1).driver = SavedModulatorDriver::Nothing);
    let GenomeStorageLiteOrFull::Lite(genome) = loaded.unwrap() else {
        unreachable!()
    };
    assert_eq!(genome.get_modulators()[&modulator_id(1)].get_driver(), None);
}

#[test]
fn modulators_and_lists_that_do_not_fit_are_an_error_at_load() {
    let error = builder_error(error_of(|saved| at(saved, 3).id = modulator_id(1)));
    assert!(matches!(error, GenomeBuilderError::CollidingModulatorID(_)), "{error}");
    let error = builder_error(error_of(|saved| at(saved, 3).name = "Modulator 1".to_string()));
    assert!(matches!(error, GenomeBuilderError::CollidingModulatorName(name) if name == "Modulator 1"));
    let list_error = |change: fn(&mut GenomeStorageSaved<Fiq>)| match builder_error(error_of(change)) {
        GenomeBuilderError::ModulatorListRefused(error) => error,
        other => panic!("{other}"),
    };
    fn area(saved: &mut GenomeStorageSaved<Fiq>) -> &mut Vec<ModulatorID> {
        &mut saved
            .areas
            .iter_mut()
            .find(|area| area.id == area_id::<CSTProcessingInterconnect>(LEGACY))
            .unwrap()
            .modulators
    }
    assert_eq!(
        list_error(|saved| area(saved).push(modulator_id(77))),
        ModulatorListError::Unknown(modulator_id(77))
    );
    assert_eq!(
        list_error(|saved| area(saved).push(modulator_id(4))),
        ModulatorListError::ListedTwice(modulator_id(4))
    );
    assert_eq!(
        list_error(|saved| area(saved).push(modulator_id(6))),
        ModulatorListError::WrongTarget(modulator_id(6))
    );
    let first_entry = |saved: &mut GenomeStorageSaved<Fiq>| saved.mappings[0].modulators = vec![modulator_id(1)];
    assert_eq!(list_error(first_entry), ModulatorListError::WrongTarget(modulator_id(1)));
    let GenomeFileLoadError::LearnedMapping { error, .. } = error_of(|saved| saved.learned_mappings[0].modulators = vec![modulator_id(9)]) else {
        panic!()
    };
    assert!(
        matches!(error, GenomeBuilderError::ModulatorListRefused(ModulatorListError::WrongTarget(_))),
        "{error}"
    );
}
