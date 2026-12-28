//! Editing the modulators of the genome and who lists them, and sending them to the connectome. That takes all of them and all their lists
//! at once

use super::{CorticalIDInnerRNGSTD, GenomeConnectomeEditError, GenomeDesigner};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMappingIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::containers::modulator::{check_modulator_list, ModulatorContainer, ModulatorListError};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::modulator_kinds_of_area;
use crate::basis::feagi_id::feagi_id::FeagiID;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepModulationReplace, ConnectomeReshapeStepResultantEnum, LearnedMappingModulation, ModulatorPlacement,
};
use std::collections::HashMap;

/// The lists of a set, each once however many targets use it
struct ModulatorLists<'a> {
    places: &'a HashMap<ModulatorID, usize>,
    /// What number each list got. List 0 is no modulators
    numbers: HashMap<&'a [ModulatorID], usize>,
    /// By number, from 1 on
    lists: Vec<Vec<usize>>,
}

impl<'a> ModulatorLists<'a> {
    fn number_of(&mut self, list: &'a [ModulatorID]) -> usize {
        *self.numbers.entry(list).or_insert_with(|| {
            self.lists.push(list.iter().map(|id| self.places[id]).collect());
            self.lists.len()
        })
    }
}

/// What is left out of a set for the time of an edit, as the connectome refuses to remove or resize what a modulator watches or acts on
#[derive(Clone, Copy)]
pub(super) enum LeftOut<'a> {
    Nothing,
    /// These areas start nothing and have no list, and neither have their connections
    Areas(&'a [CorticalIdentifier]),
    /// These mappings have no lists
    Mappings(&'a [CorticalMappingVoxelToVoxelIdentifier]),
}

impl LeftOut<'_> {
    fn has_area(&self, area: &CorticalIdentifier) -> bool {
        matches!(self, Self::Areas(areas) if areas.contains(area))
    }

    /// Of a mapping or a learned mapping
    fn has_connection(&self, source: &CorticalIdentifier, destination: &CorticalIdentifier) -> bool {
        match self {
            Self::Nothing => false,
            Self::Areas(areas) => areas.contains(source) || areas.contains(destination),
            Self::Mappings(mappings) => mappings
                .iter()
                .any(|mapping| mapping.source == *source && mapping.destination == *destination),
        }
    }
}

/// A modulator as it was sent: its settings and the area that drives it
type SentModulator<FIQ> = (ModulatorSettings, Option<EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>>);

/// The modulators and lists of one send, by what they are on in the connectome
pub(super) struct SentModulation<FIQ: FeagiIndexQuantization> {
    modulators: HashMap<ModulatorID, SentModulator<FIQ>>,
    areas: HashMap<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, Vec<ModulatorID>>,
    mappings: HashMap<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, Vec<ModulatorID>>,
    #[allow(clippy::type_complexity)]
    learned: HashMap<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>), Vec<ModulatorID>>,
}

impl<FIQ: FeagiIndexQuantization> Default for SentModulation<FIQ> {
    fn default() -> Self {
        Self { modulators: HashMap::new(), areas: HashMap::new(), mappings: HashMap::new(), learned: HashMap::new() }
    }
}

impl<FIQ: FeagiIndexQuantization> SentModulation<FIQ> {
    /// `ids` are in the order of the step
    fn of(ids: &[ModulatorID], step: &ConnectomeReshapeStepModulationReplace<FIQ>) -> Self {
        let list_of = |list: ModulatorListIndex<_>| step.lists[list.quant_to_usize() - 1].iter().map(|place| ids[place.quant_to_usize()]).collect();
        let axon_list_of = |list: ModulatorListIndex<_>| step.lists[list.quant_to_usize() - 1].iter().map(|place| ids[place.quant_to_usize()]).collect();
        Self {
            modulators: ids.iter().zip(&step.modulators).map(|(id, placement)| (*id, (placement.settings, placement.driver))).collect(),
            areas: step.areas.iter().map(|(area, list)| (*area, list_of(*list))).collect(),
            mappings: step.mappings.iter().map(|(bundle, list)| (*bundle, axon_list_of(*list))).collect(),
            learned: step.learned_mappings.iter().map(|learned| ((learned.source, learned.destination), axon_list_of(learned.list))).collect(),
        }
    }

    /// Whether a connectome that has this acts as one that has `wanted`. A modulator no longer wanted is on no list, so it acts on nothing
    fn holds(&self, wanted: &Self) -> bool {
        self.areas == wanted.areas
            && self.mappings == wanted.mappings
            && self.learned == wanted.learned
            && wanted.modulators.iter().all(|(id, modulator)| self.modulators.get(id) == Some(modulator))
    }
}

/// Something that lists a modulator
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feagi_genome) enum ModulatorUser {
    Area(CorticalIdentifier),
    /// One entry of the mapping between two areas
    Mapping {
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    },
    LearnedMapping {
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    },
}

/// Why an edit of a modulator, or of who lists it, was refused. Each, except `Connectome`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum EditModulatorError<FIQ: FeagiIndexQuantization> {
    #[error("Modulator {0} is not in this genome")]
    ModulatorNotFound(ModulatorID),
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    /// `users_of_modulator` gives them all
    #[error("The modulator has {users} users, so it can't be deleted. The first is {first:?}")]
    InUse { users: usize, first: ModulatorUser },
    #[error("The modulator has {users} users, which the new kind may not act on. The first is {first:?}")]
    KindInUse { users: usize, first: ModulatorUser },
    #[error("Another modulator has this name")]
    NameTaken,
    #[error("The modulator watches an area already. Make a new one for another area")]
    HasDriver,
    #[error("Cortical area {0} is the driver of another modulator")]
    AreaDrivesAnother(CorticalIdentifier),
    #[error("Cortical area {0} is used by something connected to the brain")]
    AreaUsedByAgent(CorticalIdentifier),
    #[error("The list of modulators is refused: {0}")]
    List(ModulatorListError),
    /// A brain could learn to reward itself
    #[error("Something learns into cortical area {0}, which would give a reward to something that learns")]
    LearningIntoRewardDriver(CorticalIdentifier),
    #[error(transparent)]
    InvalidCorticalID(#[from] CorticalIdentifierParseError),
    #[error("Tried to insert cortical area of ID {0}, but it already exists")]
    CollidingCorticalID(CorticalIdentifier),
    #[error("Tried to insert modulator {0}, but it already exists")]
    CollidingModulatorID(ModulatorID),
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    //region Looking up

    /// Everything that lists a modulator, areas first, in the same order each time
    pub(in crate::feagi_genome) fn users_of_modulator(&self, id: &ModulatorID) -> Vec<ModulatorUser> {
        let mut areas: Vec<CorticalIdentifier> = self
            .cortical_areas
            .iter()
            .filter(|(_, (area, _))| area.modulators.contains(id))
            .map(|(id, _)| *id)
            .collect();
        areas.sort_by_key(|area| area.to_bytes());
        let mut mappings = Vec::new();
        for (mapping_id, (mapping, _)) in &self.mappings_voxel_to_voxel {
            for _ in mapping.get_mappings().values().filter(|entry| entry.modulators().contains(id)) {
                mappings.push((mapping_id.source, mapping_id.destination));
            }
        }
        let learned = self.learned_mappings.iter().filter(|(_, learned)| learned.modulators.contains(id));
        let mut learned: Vec<_> = learned.map(|(learned_id, _)| (learned_id.source, learned_id.destination)).collect();
        for pairs in [&mut mappings, &mut learned] {
            pairs.sort_by_key(|(source, destination)| (source.to_bytes(), destination.to_bytes()));
        }
        let mappings = mappings
            .into_iter()
            .map(|(source, destination)| ModulatorUser::Mapping { source, destination });
        let learned = learned
            .into_iter()
            .map(|(source, destination)| ModulatorUser::LearnedMapping { source, destination });
        areas.into_iter().map(ModulatorUser::Area).chain(mappings).chain(learned).collect()
    }

    /// The modulators that watch one of these areas, by name
    pub(super) fn modulators_watching(&self, areas: &[CorticalIdentifier]) -> Vec<ModulatorID> {
        let mut watching: Vec<_> = self
            .modulators
            .iter()
            .filter(|(_, modulator)| modulator.driver.is_some_and(|driver| areas.contains(&driver)))
            .collect();
        watching.sort_by(|(_, left), (_, right)| left.name.cmp(&right.name));
        watching.into_iter().map(|(id, _)| *id).collect()
    }

    /// Every modulator that watches an area, by name. With [`Self::without_driver_among`] after an edit it says which lost theirs
    pub(in crate::feagi_genome) fn modulators_with_a_driver(&self) -> Vec<ModulatorID> {
        let mut watching: Vec<_> = self.modulators.iter().filter(|(_, modulator)| modulator.driver.is_some()).collect();
        watching.sort_by(|(_, left), (_, right)| left.name.cmp(&right.name));
        watching.into_iter().map(|(id, _)| *id).collect()
    }

    pub(in crate::feagi_genome) fn without_driver_among(&self, modulators: &[ModulatorID]) -> Vec<ModulatorID> {
        let is_without = |id: &&ModulatorID| self.modulators.get(id).is_some_and(|modulator| modulator.driver.is_none());
        modulators.iter().filter(is_without).copied().collect()
    }

    /// The names of the modulators of a list
    pub(in crate::feagi_genome) fn modulator_names(&self, list: &[ModulatorID]) -> Vec<String> {
        list.iter()
            .filter_map(|id| self.modulators.get(id))
            .map(|modulator| modulator.name.clone())
            .collect()
    }

    /// The modulators of these names. None if the genome has none of one of them
    pub(in crate::feagi_genome) fn modulators_named(&self, names: &[String]) -> Option<Vec<ModulatorID>> {
        names
            .iter()
            .map(|name| self.modulators.iter().find(|(_, modulator)| modulator.name == *name).map(|(id, _)| *id))
            .collect()
    }

    //endregion

    //region Checks

    pub(super) fn check_list(&self, list: &[ModulatorID], takes: impl Fn(ModulatorKind) -> bool) -> Result<(), ModulatorListError> {
        check_modulator_list(list, takes, |id| self.modulators.get(id).map(|modulator| modulator.settings.kind()))
    }

    /// Whether any kind of modulator acts on the area
    pub(in crate::feagi_genome) fn can_have_modulators(&self, area: &CorticalIdentifier) -> bool {
        self.get_editable_cortical_properties(area)
            .is_some_and(|properties| !modulator_kinds_of_area(area, &properties).is_empty())
    }

    /// Whether these modulators can act on the area
    pub(in crate::feagi_genome) fn check_area_modulators(&self, area: &CorticalIdentifier, list: &[ModulatorID]) -> Result<(), EditModulatorError<FIQ>> {
        let properties = self
            .get_editable_cortical_properties(area)
            .ok_or(EditModulatorError::CorticalAreaNotFound(*area))?;
        let kinds = modulator_kinds_of_area(area, &properties);
        self.check_list(list, |kind| kinds.contains(&kind))
            .map_err(EditModulatorError::List)
    }

    /// The area, if any, that something learns into while it gives a reward to something that learns. With the mapping of `replaced`, if
    /// given, as something else: a mapping that has these lists on what learns
    pub(super) fn learning_into_reward_driver(
        &self,
        replaced: Option<(CorticalMappingVoxelToVoxelIdentifier, &[&[ModulatorID]])>,
    ) -> Option<CorticalIdentifier> {
        reward_driver_among(&self.learners(replaced), |id| self.modulators.get(id))
    }

    /// Everything that learns: the area it ends in, and its list. `replaced` is as for [`Self::learning_into_reward_driver`]
    pub(super) fn learners<'a>(
        &'a self,
        replaced: Option<(CorticalMappingVoxelToVoxelIdentifier, &[&'a [ModulatorID]])>,
    ) -> Vec<(CorticalIdentifier, &'a [ModulatorID])> {
        let is_replaced = |source: CorticalIdentifier, destination: CorticalIdentifier| {
            replaced.is_some_and(|(mapping, _)| mapping.source == source && mapping.destination == destination)
        };
        let learned = self.learned_mappings.iter().filter(|(id, _)| !is_replaced(id.source, id.destination));
        let mut learners: Vec<(CorticalIdentifier, &[ModulatorID])> =
            learned.map(|(id, learned)| (id.destination, &learned.modulators[..])).collect();
        for (id, (mapping, _)) in &self.mappings_voxel_to_voxel {
            if is_replaced(id.source, id.destination) {
                continue;
            }
            let learning = mapping
                .get_mappings()
                .values()
                .filter(|entry| matches!(entry.synapse_model_parameters(), SMV2VData::Plastic(_)));
            learners.extend(learning.map(|entry| (id.destination, entry.modulators())));
        }
        if let Some((id, lists)) = replaced {
            learners.extend(lists.iter().map(|list| (id.destination, *list)));
        }
        learners
    }

    /// Whether the connectome can number the lists there are with this many more. Asked before an edit that ends with sending them
    pub(super) fn check_lists_fit(&self, more: usize) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let areas = self.cortical_areas.values().filter(|(area, _)| !area.modulators.is_empty()).count();
        let entries = self
            .mappings_voxel_to_voxel
            .values()
            .flat_map(|(mapping, _)| mapping.get_mappings().values());
        let learned = self.learned_mappings.values().filter(|learned| !learned.modulators.is_empty()).count();
        // Counts equal lists more than once, so it can only be too strict
        match areas + entries.filter(|entry| !entry.modulators().is_empty()).count() + learned + more > most_lists::<FIQ>() {
            true => Err(GenomeConnectomeEditError::TooManyModulators),
            false => Ok(()),
        }
    }

    //endregion

    //region Editing

    /// Sets the modulators that act on an area, in the order their effects are combined, then resumes the connectome. Effects that are running
    /// go on. The genome is unchanged on an error
    pub(in crate::feagi_genome) async fn set_area_modulators(&mut self, area: &CorticalIdentifier, list: Vec<ModulatorID>) -> Result<(), EditModulatorError<FIQ>> {
        self.check_area_modulators(area, &list)?;
        let Some((container, _)) = self.cortical_areas.get_mut(area) else {
            return Err(EditModulatorError::CorticalAreaNotFound(*area));
        };
        if container.modulators == list {
            return Ok(());
        }
        let before = std::mem::replace(&mut container.modulators, list);
        let edit_paused = self.edit_will_pause();
        let sent = self.send_modulators().await;
        if sent.is_err() {
            if let Some((container, _)) = self.cortical_areas.get_mut(area) {
                container.modulators = before;
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        sent?;
        Ok(resumed?)
    }

    /// Creates a modulator and resumes the connectome. `driver` is an area no modulator watches or made; without one it gets its own in the root.
    /// The genome is unchanged on an error.
    pub(in crate::feagi_genome) async fn create_modulator(
        &mut self,
        name: String,
        settings: ModulatorSettings,
        driver: Option<CorticalIdentifier>,
        driver_id: Option<CorticalIdentifier>,
    ) -> Result<ModulatorID, EditModulatorError<FIQ>> {
        let result = self.create_modulator_edit(name, settings, driver, driver_id).await;
        self.refresh_ports();
        result
    }

    async fn create_modulator_edit(
        &mut self,
        name: String,
        settings: ModulatorSettings,
        driver: Option<CorticalIdentifier>,
        driver_id: Option<CorticalIdentifier>,
    ) -> Result<ModulatorID, EditModulatorError<FIQ>> {
        use EditModulatorError as Error;
        self.check_name(&name)?;
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged.into());
        }
        if self.modulators.len() >= most_lists::<FIQ>() {
            return Err(GenomeConnectomeEditError::TooManyModulators.into());
        }
        if let Some(area) = &driver {
            self.check_new_driver(area)?;
        }
        let request = CSTProcessingModulatorDriver::new_default_spawning_request_for::<FIQ, NMFeagiLegacyQuantStandard32Bit>(());
        let own_driver = match driver {
            Some(_) => None,
            None => match driver_id {
                Some(id) => Some(id),
                None => Some(request.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD)?),
            },
        };
        if let Some(area) = own_driver.filter(|area| self.contains_cortical_area_id(area)) {
            return Err(Error::CollidingCorticalID(area));
        }
        let id = ModulatorID::new_random();
        if self.modulators.contains_key(&id) {
            return Err(Error::CollidingModulatorID(id));
        }

        let edit_paused = self.edit_will_pause();
        let mut result = Ok(());
        if let Some(area) = own_driver {
            let metadata = GenomeObjectMetadata::new(name.clone(), String::new());
            let root = self.root_brain_region.0.hierarchy.root_id;
            let neurogenesis = request.export_internal_neurogenesis();
            let container = CorticalAreaContainer::new(metadata, Default::default(), root, neurogenesis, None, Vec::new());
            result = self.insert_cortical_area(area, container).await;
        }
        if result.is_ok() {
            let driver = driver.or(own_driver);
            self.modulators.insert(id, ModulatorContainer { name, settings, driver });
            result = self.send_modulators().await;
            if result.is_err() {
                self.modulators.remove(&id);
                if let Some(area) = own_driver.filter(|_| !self.is_engine_damaged) {
                    // An area that no modulator owns can't stay
                    self.is_engine_damaged = self.delete_one_cortical_area(&area).await.is_err();
                }
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed?;
        Ok(id)
    }

    /// Changes a modulator and resumes. A driver can be added but not replaced; kind changes only while unlisted; new duration or pause ends
    /// a running effect. The genome is unchanged on an error.
    pub(in crate::feagi_genome) async fn change_modulator(
        &mut self,
        id: &ModulatorID,
        settings: ModulatorSettings,
        driver: Option<CorticalIdentifier>,
    ) -> Result<(), EditModulatorError<FIQ>> {
        use EditModulatorError as Error;
        let before = self.modulators.get(id).ok_or(Error::ModulatorNotFound(*id))?.clone();
        if before.settings.kind() != settings.kind() {
            let users = self.users_of_modulator(id);
            if let Some(first) = users.first() {
                return Err(Error::KindInUse {
                    users: users.len(),
                    first: *first,
                });
            }
        }
        let new_driver = match (driver, before.driver) {
            (Some(new), Some(old)) if new != old => return Err(Error::HasDriver),
            (Some(new), None) => Some(new),
            _ => None,
        };
        if let Some(area) = &new_driver {
            self.check_new_driver(area)?;
        }
        if before.settings == settings && new_driver.is_none() {
            return Ok(());
        }
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged.into());
        }
        let after = ModulatorContainer {
            name: before.name.clone(),
            settings,
            driver: new_driver.or(before.driver),
        };
        self.modulators.insert(*id, after);
        if let Some(area) = self.learning_into_reward_driver(None) {
            self.modulators.insert(*id, before);
            return Err(Error::LearningIntoRewardDriver(area));
        }

        let place = match before.settings.timing() == settings.timing() {
            true => None,
            false => self.modulator_places.remove(id),
        };
        let edit_paused = self.edit_will_pause();
        let sent = self.send_modulators().await;
        if sent.is_err() {
            self.modulators.insert(*id, before);
            self.modulator_places.extend(place.map(|place| (*id, place)));
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        sent?;
        Ok(resumed?)
    }

    /// Everything lists it by its ID, so only the name changes. The area it made to be its driver keeps its name
    pub(in crate::feagi_genome) fn rename_modulator(&mut self, id: &ModulatorID, name: String) -> Result<(), EditModulatorError<FIQ>> {
        self.check_name(&name)?;
        self.modulators.get_mut(id).ok_or(EditModulatorError::ModulatorNotFound(*id))?.name = name;
        Ok(())
    }

    fn check_name(&self, name: &str) -> Result<(), EditModulatorError<FIQ>> {
        match self.modulators.values().any(|modulator| modulator.name == name) {
            true => Err(EditModulatorError::NameTaken),
            false => Ok(()),
        }
    }

    /// Whether a modulator can be given this area to watch
    pub(super) fn check_new_driver(&self, area: &CorticalIdentifier) -> Result<(), EditModulatorError<FIQ>> {
        if !self.cortical_areas.contains_key(area) {
            return Err(EditModulatorError::CorticalAreaNotFound(*area));
        }
        if CSTProcessingModulatorDriver::owns_cortical_identifier(area) || !self.modulators_watching(&[*area]).is_empty() {
            return Err(EditModulatorError::AreaDrivesAnother(*area));
        }
        Ok(())
    }

    pub(super) fn set_driver(&mut self, id: &ModulatorID, driver: Option<CorticalIdentifier>) {
        if let Some(modulator) = self.modulators.get_mut(id) {
            modulator.driver = driver;
        }
    }

    /// Deletes a modulator that nothing lists, and with it the area it made to be its driver, then resumes the connectome. An area that was
    /// there before stays. There is no way to delete one that is in use. Everything is checked first, so a refusal changes nothing
    pub(in crate::feagi_genome) async fn delete_modulator(&mut self, id: &ModulatorID) -> Result<(), EditModulatorError<FIQ>> {
        let result = self.delete_modulator_edit(id).await;
        self.refresh_ports();
        result
    }

    async fn delete_modulator_edit(&mut self, id: &ModulatorID) -> Result<(), EditModulatorError<FIQ>> {
        use EditModulatorError as Error;
        let modulator = self.modulators.get(id).ok_or(Error::ModulatorNotFound(*id))?.clone();
        let users = self.users_of_modulator(id);
        if let Some(first) = users.first() {
            return Err(Error::InUse {
                users: users.len(),
                first: *first,
            });
        }
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged.into());
        }
        let mut areas: Vec<CorticalIdentifier> = modulator.get_own_driver().into_iter().collect();
        self.add_twins_that_go_along(&mut areas);
        if let Some(area) = areas.iter().find(|area| self.is_used_by_agent(area)) {
            return Err(Error::AreaUsedByAgent(*area));
        }

        let edit_paused = self.edit_will_pause();
        self.modulators.remove(id);
        let mut result = self.send_modulators_without(LeftOut::Areas(&areas)).await;
        if result.is_ok() {
            result = self.delete_areas_without_modulators(&areas).await;
        }
        if result.is_err() {
            self.modulators.insert(*id, modulator);
            let _ = self.restore_modulators().await;
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        Ok(resumed?)
    }

    //endregion

    //region Sending

    /// Sends all modulators but `left_out`, for edits the connectome refuses; all must be sent again after.
    /// Pauses the connectome: call `resume_connectome` after all edits.
    pub(super) async fn leave_out_modulators(&mut self, left_out: LeftOut<'_>) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        match self.has_modulators(left_out) {
            true => self.send_modulators_without(left_out).await,
            false => Ok(()),
        }
    }

    /// Whether a modulator watches or acts on any of it
    pub(super) fn has_modulators(&self, of: LeftOut<'_>) -> bool {
        self.modulators
            .values()
            .any(|modulator| modulator.driver.is_some_and(|driver| of.has_area(&driver)))
            || self
                .cortical_areas
                .iter()
                .any(|(id, (area, _))| !area.modulators.is_empty() && of.has_area(id))
            || self
                .learned_mappings
                .iter()
                .any(|(id, learned)| !learned.modulators.is_empty() && of.has_connection(&id.source, &id.destination))
            || self.mappings_voxel_to_voxel.iter().any(|(id, (mapping, _))| {
                of.has_connection(&id.source, &id.destination) && mapping.get_mappings().values().any(|entry| !entry.modulators().is_empty())
            })
    }

    /// Sends all modulators again after an edit that some were left out for. A refusal is no damage if the connectome already acts as with
    /// all of them. Else it may never burst again: without its list a connection passes everything on, also what a gate holds back
    pub(super) async fn restore_modulators(&mut self) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let Err(error) = self.send_modulators().await else {
            return Ok(());
        };
        let is_refusal = matches!(&error, GenomeConnectomeEditError::Edit(refusal) if !refusal.is_connectome_corrupted());
        if is_refusal && !self.is_engine_damaged && self.sent_holds_all() {
            return Ok(());
        }
        self.is_engine_damaged = true;
        Err(error)
    }

    /// Whether what was last sent acts as all modulators of the genome would now
    fn sent_holds_all(&self) -> bool {
        let (ids, places) = self.modulator_order();
        self.modulation_step(&ids, &places, LeftOut::Nothing)
            .is_ok_and(|step| self.sent_modulation.holds(&SentModulation::of(&ids, &step)))
    }

    /// The modulators in the order they are sent, and the place of each
    fn modulator_order(&self) -> (Vec<ModulatorID>, HashMap<ModulatorID, usize>) {
        // The order does not matter for what they do, so any that is the same at every start will do
        let mut ids: Vec<ModulatorID> = self.modulators.keys().copied().collect();
        ids.sort_by_key(|id| id.into_id_bytes());
        let places = ids.iter().enumerate().map(|(place, id)| (*id, place)).collect();
        (ids, places)
    }

    /// Sends all modulators and their lists; a running effect goes on if its driver is unchanged.
    /// Pauses the connectome: call `resume_connectome` after all edits.
    pub(super) async fn send_modulators(&mut self) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        self.send_modulators_without(LeftOut::Nothing).await
    }

    pub(super) async fn send_modulators_without(&mut self, left_out: LeftOut<'_>) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let (ids, places) = self.modulator_order();
        let step = self.modulation_step(&ids, &places, left_out)?;
        let sent = SentModulation::of(&ids, &step);
        match self.request_edit(step.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::ModulationReplace(_)) => {}
            _ => return Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
        self.modulator_places = places;
        self.sent_modulation = sent;
        Ok(())
    }

    pub(super) fn modulation_step(
        &self,
        ids: &[ModulatorID],
        places: &HashMap<ModulatorID, usize>,
        left_out: LeftOut<'_>,
    ) -> Result<ConnectomeReshapeStepModulationReplace<FIQ>, GenomeConnectomeEditError<FIQ>> {
        let index_of = |area: &CorticalIdentifier| self.cortical_areas[area].1.cortical_area_index;
        let modulators = ids.iter().map(|id| {
            let modulator = &self.modulators[id];
            ModulatorPlacement {
                settings: modulator.settings,
                driver: modulator.driver.as_ref().filter(|driver| !left_out.has_area(driver)).map(index_of),
                previous: self
                    .modulator_places
                    .get(id)
                    .map(|place| ModulatorIndex::quant_from_usize_unchecked(*place)),
            }
        });

        let mut lists = ModulatorLists {
            places,
            numbers: HashMap::new(),
            lists: Vec::new(),
        };
        let mut areas = Vec::new();
        for (_, (area, context)) in self
            .cortical_areas
            .iter()
            .filter(|(id, (area, _))| !area.modulators.is_empty() && !left_out.has_area(id))
        {
            areas.push((context.cortical_area_index, lists.number_of(&area.modulators)));
        }
        let mut mappings = Vec::new();
        for (_, (mapping, context)) in self
            .mappings_voxel_to_voxel
            .iter()
            .filter(|(id, _)| !left_out.has_connection(&id.source, &id.destination))
        {
            for (entry, container) in mapping.get_mappings().iter().filter(|(_, container)| !container.modulators().is_empty()) {
                mappings.push((context.axon_bundle_indexes[entry], lists.number_of(container.modulators())));
            }
        }
        let mut learned_mappings = Vec::new();
        let is_sent = |id: &CorticalMappingLearnedMappingIdentifier| !left_out.has_connection(&id.source, &id.destination);
        for (id, learned) in self
            .learned_mappings
            .iter()
            .filter(|(id, learned)| !learned.modulators.is_empty() && is_sent(id))
        {
            learned_mappings.push((id, lists.number_of(&learned.modulators)));
        }

        let most = most_lists::<FIQ>();
        if ids.len() > most || lists.lists.len() > most {
            return Err(GenomeConnectomeEditError::TooManyModulators);
        }
        Ok(ConnectomeReshapeStepModulationReplace {
            modulators: modulators.collect(),
            lists: lists
                .lists
                .into_iter()
                .map(|list| list.into_iter().map(ModulatorIndex::quant_from_usize_unchecked).collect())
                .collect(),
            areas: areas
                .into_iter()
                .map(|(area, list)| (area, ModulatorListIndex::quant_from_usize_unchecked(list)))
                .collect(),
            mappings: mappings
                .into_iter()
                .map(|(mapping, list)| (mapping, ModulatorListIndex::quant_from_usize_unchecked(list)))
                .collect(),
            learned_mappings: learned_mappings
                .into_iter()
                .map(|(id, list)| LearnedMappingModulation {
                    source: index_of(&id.source),
                    destination: index_of(&id.destination),
                    list: ModulatorListIndex::quant_from_usize_unchecked(list),
                })
                .collect(),
        })
    }

    //endregion
}

/// How many lists, or modulators, there can be, as each must have an index
pub(super) fn most_lists<FIQ: FeagiIndexQuantization>() -> usize {
    ModulatorListIndex::<FIQ::CorticalAreaIndexCountQuant>::QUANT_MAX_USIZE.min(ModulatorListIndex::<FIQ::AxonBundleIndexCountQuant>::QUANT_MAX_USIZE)
}

/// The area, if any, among those learned into that also gives a reward to something that learns
pub(super) fn reward_driver_among<'a>(
    learners: &[(CorticalIdentifier, &[ModulatorID])],
    modulator: impl Fn(&ModulatorID) -> Option<&'a ModulatorContainer>,
) -> Option<CorticalIdentifier> {
    let listed = learners.iter().flat_map(|(_, list)| list.iter()).filter_map(modulator);
    let mut drivers = listed
        .filter(|modulator| modulator.settings.kind() == ModulatorKind::Reward)
        .filter_map(|modulator| modulator.driver);
    drivers.find(|driver| learners.iter().any(|(destination, _)| destination == driver))
}
