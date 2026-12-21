//! The modulators of an old genome: what each becomes, and what the lists of areas and connections make of them.
//!
//! A driver that a modulator made for itself (an area whose old id starts with `g`) ran the effect in the old core: it fired on for as
//! long as its fire limit said, and then rested. That is its spike train. Here the modulator counts, so it takes both from the area
//! (`modulator_engine.rs`), whatever the modulator itself says, as the old core never compares the two. Only an existing area counts
//! every fire.

use crate::areas::OwnDriverTiming;
use crate::constants::*;
use crate::ids;
use crate::input::{read, read_text, GenomeV7, Lenient, ListEntryV7, ModulatorV7, ModulatorsV7};
use feagi_basis::feagi_id::feagi_id::FeagiID;
use feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorStrength, ModulatorTarget, ModulatorTiming};
use feagi_genome::basis::modulator::ModulatorID;
use std::collections::{BTreeMap, BTreeSet};

/// What the plan needs to know of the area a modulator names as its driver
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DriverArea {
    /// It is not in the file, or not converted
    NotThere,
    /// An area that is there for something else too
    Existing,
    /// The area the modulator made for itself
    Own(OwnDriverTiming),
}

/// What a carried modulator watches, by old id
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlannedDriver {
    Nothing,
    Existing(String),
    Own(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CarriedModulator {
    pub id: ModulatorID,
    pub settings: ModulatorSettings,
    pub driver: PlannedDriver,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlannedModulator {
    Carried(CarriedModulator),
    LeftOut {
        reason: &'static str,
        /// What its kind acts on, if the kind is known
        target: Option<ModulatorTarget>,
    },
}

/// Every modulator of a genome, by name
#[derive(Debug, Default)]
pub struct ModulatorPlan {
    pub modulators: BTreeMap<String, PlannedModulator>,
    /// The name of the modulator each area was made by, for those that are carried
    pub by_own_driver: BTreeMap<String, String>,
}

/// A list of an area or a connection, as the new genome holds it
#[derive(Debug, Default, PartialEq)]
pub struct ConvertedList {
    pub ids: Vec<ModulatorID>,
    pub notes: Vec<String>,
    /// It names a modulator that acts on what lists it, and that is left out
    pub misses_one: bool,
}

/// The kinds by the names of the old core (`modulator.rs` of `feagi-structures`). None for the two that wait for memory features
fn kind_of(name: &str) -> Result<Option<ModulatorKind>, &'static str> {
    Ok(Some(match name {
        "neuro.firing_threshold" => ModulatorKind::FiringThreshold,
        "neuro.leak" => ModulatorKind::Leak,
        "neuro.constant_leak" => ModulatorKind::ConstantLeak,
        "neuro.firing_probability" => ModulatorKind::FiringProbability,
        "synaptic.transmission_gain" => ModulatorKind::TransmissionGain,
        "synaptic.gate" => ModulatorKind::Gate,
        "synaptic.reward" => ModulatorKind::Reward,
        "synaptic.learning_rate" => ModulatorKind::LearningRate,
        "memory.formation" => ModulatorKind::MemoryFormation,
        "memory.freeze" => ModulatorKind::MemoryFreeze,
        "memory.capture" | "memory.forget" => return Ok(None),
        _ => return Err(SKIP_MODULATOR_KIND),
    }))
}

/// How long the effect lasts and the pause after it, from the area the modulator made for itself
fn timing_of(driver: OwnDriverTiming) -> Result<ModulatorTiming, &'static str> {
    if !driver.has_spike_train {
        // It fires as it is stimulated, like an existing area, and rests after each fire. A limit would make it pause after a run of fires, which is no duration
        return match driver.fire_limit {
            0 => Ok(ModulatorTiming {
                duration_bursts: 1,
                pause_bursts: driver.rest_bursts,
            }),
            _ => Err(SKIP_MODULATOR_DRIVER_LIMIT),
        };
    }
    let duration_bursts = u16::try_from(driver.fire_limit)
        .ok()
        .filter(|limit| *limit > 0)
        .ok_or(SKIP_MODULATOR_SETTINGS)?;
    // After the last fire of a train the old driver was silent for at least one burst
    Ok(ModulatorTiming {
        duration_bursts,
        pause_bursts: driver.rest_bursts.max(1),
    })
}

fn settings_of(raw: &ModulatorV7, kind: ModulatorKind, timing: ModulatorTiming) -> Result<ModulatorSettings, &'static str> {
    let percent = read(&raw.magnitude_percent).ok_or(SKIP_MODULATOR_SETTINGS)? as f32;
    let strength = match read(&raw.graded) {
        Some(true) => ModulatorStrength::Graded {
            full_scale: read(&raw.full_scale_potential).ok_or(SKIP_MODULATOR_SETTINGS)? as f32,
        },
        _ => ModulatorStrength::Fixed,
    };
    ModulatorSettings::new(kind, percent, strength, timing).map_err(|_| SKIP_MODULATOR_SETTINGS)
}

/// The modulators that a classifier takes its reward from
fn named_by_classifiers(genome: &GenomeV7) -> BTreeSet<&str> {
    let classifiers = genome.classifiers.as_ref().and_then(Lenient::get);
    let lists = classifiers
        .into_iter()
        .flat_map(|classifiers| classifiers.values())
        .filter_map(|classifier| classifier.reward_modulator_ids.as_ref());
    lists.filter_map(ModulatorsV7::names).flatten().collect()
}

/// Reads every modulator of the genome. `driver_area` says what the area of an old id is
pub fn plan_modulators(genome: &GenomeV7, driver_area: impl Fn(&str) -> DriverArea) -> ModulatorPlan {
    let mut plan = ModulatorPlan::default();
    let Some(modulators) = genome.modulators.as_ref().and_then(Lenient::get) else {
        return plan;
    };
    let of_classifiers = named_by_classifiers(genome);
    let mut taken: BTreeSet<[u8; 8]> = BTreeSet::new();
    for (name, raw) in modulators {
        let id = ModulatorID::from_id_bytes(ids::unique_id::<8>(ID_LABEL_MODULATOR, &[name.as_bytes()], &mut taken));
        let kind = match read_text(&raw.kind).ok_or(SKIP_MODULATOR_KIND).and_then(kind_of) {
            Ok(kind) => kind,
            Err(reason) => {
                plan.modulators.insert(name.clone(), PlannedModulator::LeftOut { reason, target: None });
                continue;
            }
        };
        let planned = match kind {
            None => Err(SKIP_MODULATOR_WAITS),
            Some(kind) => carry(raw, id, kind, &driver_area, &plan.by_own_driver),
        };
        let planned = match planned {
            Ok(mut carried) => {
                if of_classifiers.contains(name.as_str()) {
                    carried.notes.push(NOTE_MODULATOR_OF_CLASSIFIER.to_string());
                }
                if let PlannedDriver::Own(driver) = &carried.driver {
                    plan.by_own_driver.insert(driver.clone(), name.clone());
                }
                PlannedModulator::Carried(carried)
            }
            Err(reason) => PlannedModulator::LeftOut {
                reason,
                target: Some(kind.map_or(ModulatorTarget::MemoryArea, ModulatorKind::target)),
            },
        };
        plan.modulators.insert(name.clone(), planned);
    }
    plan
}

fn carry(
    raw: &ModulatorV7,
    id: ModulatorID,
    kind: ModulatorKind,
    driver_area: &impl Fn(&str) -> DriverArea,
    taken_drivers: &BTreeMap<String, String>,
) -> Result<CarriedModulator, &'static str> {
    let said = [&raw.effect_duration_bursts, &raw.rest_bursts].map(read);
    let named = read_text(&raw.driver_cortical_id);
    let mut notes = Vec::new();
    let (driver, timing) = match named.map(|old_id| (old_id, driver_area(old_id))) {
        None | Some((_, DriverArea::NotThere)) => {
            notes.push(NOTE_MODULATOR_NO_DRIVER.to_string());
            (PlannedDriver::Nothing, ModulatorTiming::EVERY_FIRE)
        }
        Some((old_id, DriverArea::Existing)) => {
            if said != [Some(1), Some(0)] {
                notes.push(NOTE_MODULATOR_EXISTING_DRIVER.to_string());
            }
            (PlannedDriver::Existing(old_id.to_string()), ModulatorTiming::EVERY_FIRE)
        }
        Some((old_id, DriverArea::Own(timing))) => {
            if taken_drivers.contains_key(old_id) {
                return Err(SKIP_MODULATOR_DRIVER_TAKEN);
            }
            let runs = timing_of(timing)?;
            if let Some(duration) = said[0].filter(|duration| *duration != u64::from(runs.duration_bursts)) {
                notes.push(format!(
                    "the modulator says its effect lasts {duration} bursts and its driver area {}, which is what the old core runs",
                    runs.duration_bursts
                ));
            }
            (PlannedDriver::Own(old_id.to_string()), runs)
        }
    };
    Ok(CarriedModulator {
        id,
        settings: settings_of(raw, kind, timing)?,
        driver,
        notes,
    })
}

impl ModulatorPlan {
    /// The carried modulators, by name
    pub fn carried(&self) -> impl Iterator<Item = (&String, &CarriedModulator)> {
        self.modulators.iter().filter_map(|(name, planned)| match planned {
            PlannedModulator::Carried(carried) => Some((name, carried)),
            PlannedModulator::LeftOut { .. } => None,
        })
    }

    /// A list of something the kinds for `target` act on, in its order. The old core drops names it does not know, and a modulator that acts
    /// on something else does nothing there
    pub fn list(&self, list: Option<&ModulatorsV7>, target: Option<ModulatorTarget>) -> ConvertedList {
        let mut converted = ConvertedList::default();
        for name in list.and_then(ModulatorsV7::names).into_iter().flatten() {
            let (of_kind, id) = match self.modulators.get(name) {
                None => {
                    converted.notes.push(format!(
                        "it names the modulator {name:?}, which is not in the file, and runs without it, as in the old core"
                    ));
                    continue;
                }
                Some(PlannedModulator::LeftOut { target, .. }) => (*target, None),
                Some(PlannedModulator::Carried(carried)) => (Some(carried.settings.kind().target()), Some(carried.id)),
            };
            if of_kind.is_some() && of_kind != target {
                converted.notes.push(format!(
                    "the modulator {name:?} it names acts on something else, and is not on its list here"
                ));
                continue;
            }
            match id {
                None => {
                    converted.misses_one = true;
                    converted.notes.push(format!("the modulator {name:?} it names is not carried"));
                }
                Some(id) if converted.ids.contains(&id) => converted
                    .notes
                    .push(format!("it names the modulator {name:?} twice, and lists it once here")),
                Some(id) => converted.ids.push(id),
            }
        }
        converted
    }

    /// The drivers, by old id, of the rewards in a list
    pub fn reward_drivers<'a>(&'a self, list: Option<&'a ModulatorsV7>) -> impl Iterator<Item = &'a str> {
        let names = list.and_then(ModulatorsV7::names).into_iter().flatten();
        names.filter_map(|name| match self.modulators.get(name) {
            Some(PlannedModulator::Carried(CarriedModulator {
                settings,
                driver: PlannedDriver::Existing(area) | PlannedDriver::Own(area),
                ..
            })) if settings.kind() == ModulatorKind::Reward => Some(area.as_str()),
            _ => None,
        })
    }
}

impl ModulatorsV7 {
    /// The names in a list, as the old core reads them: anything that is not text is left out. None if it is no list at all
    pub fn names(&self) -> Option<impl Iterator<Item = &str>> {
        let ModulatorsV7::List(list) = self else { return None };
        Some(list.iter().filter_map(|entry| match entry {
            ListEntryV7::Text(name) => Some(name.as_str()),
            ListEntryV7::Other(_) => None,
        }))
    }
}
