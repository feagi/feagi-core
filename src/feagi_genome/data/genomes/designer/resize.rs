//! Resizing a cortical area in the genome and the connectome together

use super::unit_owners::Locks;
use super::{GenomeConnectomeEditError, GenomeDesigner};
use super::modulators::LeftOut;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::motor::CTMotorEnum;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::processing::CTProcessingEnum;
use crate::feagi_genome::basis::cortical_area::sensor::CTSensorEnum;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalTypedEnum, CorticalTypedGenerator};
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMappingIdentifier;
use crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingEntryContainer;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use crate::feagi_genome::basis::cortical_unit::{request_of_area, RequestError, UnitArea};
use core::num::NonZeroU16;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::feagi_warn;
use crate::basis::neurons::{CorticalAreaNeuronCount, DimensionalCorticalAreaDimensions};
use crate::basis::observability::component;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutParameters};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::{voxel_multiplier::SMV2VMultiplierQuantEnum, voxel_plastic::SMV2VPlasticQuantEnum, SMV2VData};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::feagi_connectome::connectome_basis::visualization::CorticalAreaVisualizationContext;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseCount;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{
    ConnectomeEditCorticalAreaProperties, ConnectomeEditLearningSwitch, ConnectomeEditResultantEnum, LearnedMappingReport,
    LearningTarget,
};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    AreaRoom, ConnectomeReshapeStepCheckRoom, ConnectomeReshapeStepCorticalAreaResize, RoomStep, RoomToAddAgain, ConnectomeReshapeStepMemoryTemporalDepthSet, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMCorticalPropertiesTag;

/// The most memory areas that a resize, or a new temporal depth, may have forget. It bounds how long bursting stands still
pub(in crate::feagi_genome) const MOST_AREAS_PER_RESIZE: usize = 32;

/// The most areas one resize takes: the area and its twins. The engine resizes one per step, so this only bounds how long bursting
/// stands still. The number is that of the memory areas that can forget, as one reply names both
const MOST_AREAS_RESIZED_TOGETHER: usize = MOST_AREAS_PER_RESIZE;

/// What an edit does with memories that can't stay. For a resize, those of the memory areas that watch an area it resizes, as they name its
/// neurons by place. For a new temporal depth, those of the memory area itself, as none would be recognised again
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::feagi_genome) enum ResizeMemories {
    /// Refuse the edit
    Refuse,
    /// Forget every memory of those areas, and of the memory areas that watch them in turn, with everything learned at either end of them
    Forget,
}

/// The dimensions of an area with a single neuron per voxel. None if any are zero, or if there would be more neurons than can be
/// indexed
pub(in crate::feagi_genome) fn voxel_dimensions<FIQ: FeagiIndexQuantization>([x, y, z]: [u32; 3]) -> Option<DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>> {
    NeuronLayoutVoxel::<FIQ>::checked_dimensions([x, y, z, 1]).ok()
}

/// Why a cortical area could not be resized. Each, except `Connectome`, `TakenBack` and `NotTakenBack`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum ResizeCorticalAreaError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("Cortical area {0} is a core area")]
    CoreAreaNotResizable(CorticalIdentifier),
    #[error("Cortical area {0} is a memory area, which has no size, or a twin, which has the size of its source")]
    ResizeAreaFeedsMemory(CorticalIdentifier),
    #[error("Cortical area {0} is a source of a memory area, which would forget its memories")]
    ResizeForgetsMemories(CorticalIdentifier),
    #[error("More than {MOST_AREAS_PER_RESIZE} areas would be resized with cortical area {0}, or as many memory areas would forget")]
    TooManyAreas(CorticalIdentifier),
    #[error("The settings are not of the neuron model of cortical area {0}")]
    MismatchedNeuronModel(CorticalIdentifier),
    #[error("Cortical area {0} is a sensor or motor area, but not known to be of any unit")]
    UnitAreaNotResizable(CorticalIdentifier),
    #[error("Only an area of a sensor or motor unit has channels, which {0} is not")]
    AreaHasNoChannels(CorticalIdentifier),
    #[error("How many channels cortical area {0} has is not known")]
    ChannelsUnknown(CorticalIdentifier),
    #[error("A width of {width} can't be shared evenly by {channels} channels")]
    ChannelsDontDivideWidth { width: u32, channels: u16 },
    #[error("The unit of the area can't have this size: {0}")]
    UnitRefused(#[from] RequestError),
    #[error("Cortical area {0} was made by a modulator to be its driver, and is always one neuron")]
    AreaBelongsToModulator(CorticalIdentifier),
    #[error("Cortical area {0} is used by something connected to the brain")]
    AreaUsedByAgent(CorticalIdentifier),
    #[error("Cortical area {0} has an owner, which has to be forgotten first")]
    AreaOwned(CorticalIdentifier),
    #[error("The dimensions are zero, or give more neurons than can be indexed")]
    InvalidDimensions,
    #[error("Only one neuron per voxel is supported")]
    DensityNotSupported,
    #[error("The connectivity rule of a mapping of the area can't be built for the new size")]
    RuleCannotSpawnMapper,
    #[error("A mapping of the area would need more synapses than can be indexed at the new size")]
    TooManySynapses,
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    /// If this came while connections were taken off, the brain is damaged, and the genome still lists all of them
    #[error(transparent)]
    Connectome(GenomeConnectomeEditError<FIQ>),
    /// The connectome refused the new size after the connections were taken off
    #[error("{0}. The brain has its old size and connections again, but what the mappings of the resized areas had learned starts over")]
    TakenBack(GenomeConnectomeEditError<FIQ>),
    /// The connectome refused the new size, and then the way back too. The brain is damaged
    #[error("{0}. The brain could not get its old size and connections back")]
    NotTakenBack(GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<GenomeConnectomeEditError<FIQ>> for ResizeCorticalAreaError<FIQ> {
    fn from(error: GenomeConnectomeEditError<FIQ>) -> Self {
        match error {
            GenomeConnectomeEditError::EngineDamaged => Self::EngineDamaged,
            other => Self::Connectome(other),
        }
    }
}

/// What resizing an area comes to
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::feagi_genome) enum ResizeNeeded {
    /// The area is as asked for
    Nothing,
    /// It has the size, shared by another number of channels, which only the genome knows of
    ChannelsOnly(UnitArea),
    /// Its neurons and mappings are made again. With what it is for after, if it is of a unit
    Neurons(Option<UnitArea>),
}

/// A memory area that forgets if an area is resized, or if a memory area gets another temporal depth
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::feagi_genome) struct ForgettingMemoryArea {
    pub memory: CorticalIdentifier,
    /// The twin it has of the area, or of another twin of it
    pub twin: Option<CorticalIdentifier>,
    /// Whether it watches the area itself, or is it. Otherwise it watches a twin of it or another memory area that forgets
    pub learned_directly: bool,
}

/// What was done along with the resize of an area that feeds memory areas. Empty for any other
#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::feagi_genome) struct ResizedForMemories {
    /// The twins of the area, which got its size
    pub(in crate::feagi_genome) twins: Vec<CorticalIdentifier>,
    /// The memory areas that forgot, and how many memories each held
    pub(in crate::feagi_genome) forgotten: Vec<(CorticalIdentifier, u32)>,
}

impl ResizedForMemories {
    /// Takes in what another resize did. An area that forgot for both is there once, with all it forgot, and so is a twin
    pub(in crate::feagi_genome) fn add(&mut self, other: Self) {
        for (memory, memories) in other.forgotten {
            match self.forgotten.iter_mut().find(|(known, _)| *known == memory) {
                Some((_, sum)) => *sum = sum.saturating_add(memories),
                None => self.forgotten.push((memory, memories)),
            }
        }
        for twin in other.twins {
            if !self.twins.contains(&twin) {
                self.twins.push(twin);
            }
        }
    }
}

/// One mapping entry of a resized area, which is taken off and added again
struct RebuiltEntry<FIQ: FeagiIndexQuantization> {
    mapping: CorticalMappingVoxelToVoxelIdentifier,
    entry: MappingEntryID,
    bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    /// For the new size, and as it is, to go back to
    new: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
    old: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
    delay: SynapticDelay,
}

/// What is attached to the resized areas
struct Attached<FIQ: FeagiIndexQuantization> {
    /// Sorted by destination, and into one by axon bundle. They are added in this order in one step and removed in the reverse of it,
    /// so that the connectome hands each the index it had
    entries: Vec<RebuiltEntry<FIQ>>,
    /// The learned mappings into a resized area, with what the connectome knows of each
    learned: Vec<(CorticalMappingLearnedMappingIdentifier, LearnedMappingReport)>,
    /// The memory inputs from a resized area, those with a twin included
    inputs: Vec<(CorticalMappingMemoryInputIdentifier, Option<CorticalIdentifier>)>,
}

/// What of it the connectome has been given again. No mapping entries: their step comes last, and refuses all or none
struct Added {
    learned: Vec<CorticalMappingLearnedMappingIdentifier>,
    /// The first this many of the inputs
    inputs: usize,
}

impl Added {
    fn nothing() -> Self {
        Self { learned: Vec::new(), inputs: 0 }
    }
}

/// The new size of the resized areas, the area that was asked for first and then its twins
struct Resize<FIQ: FeagiIndexQuantization> {
    areas: Vec<CorticalIdentifier>,
    new: Vec<CorticalTypedGenerator<FIQ>>,
    old: Vec<CorticalTypedGenerator<FIQ>>,
    /// The new settings of the first area, and those it has
    properties: Option<(NMEnum<NMCorticalPropertiesTag>, NMEnum<NMCorticalPropertiesTag>)>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Checks a resize without changes; an unchanged request is fine. `channels` is for unit areas only and shares the width evenly.
    /// Forbidden forgetting (`memories`) is the last thing refused.
    pub(in crate::feagi_genome) fn check_resize(
        &self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
        memories: ResizeMemories,
    ) -> Result<ResizeNeeded, ResizeCorticalAreaError<FIQ>> {
        self.check_resize_by(id, dimensions, channels, neurons_per_voxel, memories, Locks::BY_HAND)
    }

    /// [`Self::check_resize`] for whoever `locks` says is asking
    fn check_resize_by(
        &self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
        memories: ResizeMemories,
        locks: Locks,
    ) -> Result<ResizeNeeded, ResizeCorticalAreaError<FIQ>> {
        use ResizeCorticalAreaError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        let (area, _) = self.cortical_areas.get(id).ok_or(Error::CorticalAreaNotFound(*id))?;
        let current = match area.neurogenesis.get_layout_cortical_context::<FIQ>() {
            CorticalLayoutContextEnum::Voxel(current) => Some(current),
            CorticalLayoutContextEnum::Linear(_) => None,
        };
        let unit_area = area.get_unit_area();
        if channels.is_some() && unit_area.is_none() {
            return Err(Error::AreaHasNoChannels(*id));
        }
        let is_same_size = match &current {
            Some(current) => (0..3).all(|axis| current.as_slice()[axis].quant_to_u32_unchecked() == dimensions[axis]),
            // A memory area is drawn as one voxel, whatever it has room for
            None => dimensions == [1, 1, 1],
        };
        let are_same_channels = channels.is_none() || channels == unit_area.and_then(|unit_area| unit_area.channels());
        if is_same_size && are_same_channels {
            return Ok(ResizeNeeded::Nothing);
        }
        if let (true, Some(unit_area)) = (is_same_size, &unit_area) {
            if self.is_used_besides(id, locks.ending) {
                return Err(Error::AreaUsedByAgent(*id));
            }
            if self.is_owned_by_another(id, locks.owner) {
                return Err(Error::AreaOwned(*id));
            }
            return Ok(ResizeNeeded::ChannelsOnly(resized_unit_area(id, unit_area, dimensions, channels)?));
        }

        if matches!(id, CorticalIdentifier::Foundation(_)) {
            return Err(Error::CoreAreaNotResizable(*id));
        }
        if CSTProcessingMemory::owns_cortical_identifier(id) || self.memory_inputs.values().any(|input| input.twin == Some(*id)) {
            return Err(Error::ResizeAreaFeedsMemory(*id));
        }
        if unit_area.is_none() && matches!(id, CorticalIdentifier::Sensor(_) | CorticalIdentifier::Motor(_)) {
            return Err(Error::UnitAreaNotResizable(*id));
        }
        if CSTProcessingModulatorDriver::owns_cortical_identifier(id) {
            return Err(Error::AreaBelongsToModulator(*id));
        }
        let resized = self.areas_resized_with(id);
        if let Some(used) = resized.iter().find(|area| self.is_used_besides(area, locks.ending)) {
            return Err(Error::AreaUsedByAgent(*used));
        }
        if let Some(owned) = resized.iter().find(|area| self.is_owned_by_another(area, locks.owner)) {
            return Err(Error::AreaOwned(*owned));
        }
        if voxel_dimensions::<FIQ>(dimensions).is_none() {
            return Err(Error::InvalidDimensions);
        }
        if neurons_per_voxel.is_some_and(|density| density != 1) {
            return Err(Error::DensityNotSupported);
        }
        if current.is_none() {
            return Err(Error::InvalidDimensions);
        }
        let new_unit_area = unit_area.map(|unit_area| resized_unit_area(id, &unit_area, dimensions, channels)).transpose()?;
        let forgetting = self.memory_areas_forgetting(&resized);
        if resized.len() > MOST_AREAS_RESIZED_TOGETHER || forgetting.len() > MOST_AREAS_PER_RESIZE {
            return Err(Error::TooManyAreas(*id));
        }
        if memories == ResizeMemories::Refuse && !forgetting.is_empty() {
            return Err(Error::ResizeForgetsMemories(*id));
        }
        Ok(ResizeNeeded::Neurons(new_unit_area))
    }

    /// Checks all of a resize that can be refused before the connectome is changed, for an owner's own unit: also that the rules
    /// of its mappings can be built. Gives the room it needs, if the neurons change. Memories are taken to be forgotten.
    /// `layouts` are the new ones of the resizes that are done before it, and this one's are added
    pub(super) fn check_planned_resize(
        &self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        locks: Locks,
        layouts: &mut Vec<(CorticalIdentifier, NeuronLayoutVoxel<FIQ>)>,
    ) -> Result<Option<RoomToAddAgain<FIQ>>, ResizeCorticalAreaError<FIQ>> {
        let needed = self.check_resize_by(id, dimensions, channels, None, ResizeMemories::Forget, locks)?;
        if !matches!(needed, ResizeNeeded::Neurons(_)) {
            return Ok(None);
        }
        let resized = self.areas_resized_with(id);
        layouts.extend(with_layout(&resized, &new_layout_of::<FIQ>(dimensions)?));
        let every: Vec<CorticalIdentifier> = layouts.iter().map(|(area, _)| *area).collect();
        let so_far = self.rebuilt_entries(&every, layouts)?;
        let entries = self.rebuilt_entries(&resized, layouts)?;
        self.room_needed(&resized, layouts, &entries, &so_far).map(Some)
    }

    /// The area, and every area that has its size: its twins, and theirs if a memory area watches them too
    pub(super) fn areas_resized_with(&self, id: &CorticalIdentifier) -> Vec<CorticalIdentifier> {
        self.with_followers(vec![*id], |area| self.memory_inputs.iter().filter(move |(input_id, _)| input_id.source == area).filter_map(|(_, input)| input.twin).collect())
    }

    /// The memory areas whose memories can't stay once these areas have other neurons: those that watch one of them, and those that watch
    /// one of those, as the memories they saw are gone
    pub(super) fn memory_areas_forgetting(&self, resized: &[CorticalIdentifier]) -> Vec<CorticalIdentifier> {
        self.with_watching(self.in_connectome_order(resized.iter().flat_map(|area| self.watching(*area)).collect()))
    }

    fn watching(&self, area: CorticalIdentifier) -> Vec<CorticalIdentifier> {
        self.memory_inputs.keys().filter(|input_id| input_id.source == area).map(|input_id| input_id.memory).collect()
    }

    /// The memory areas, and after them those that watch each, and so on
    fn with_watching(&self, memory_areas: Vec<CorticalIdentifier>) -> Vec<CorticalIdentifier> {
        self.with_followers(memory_areas, |area| self.watching(area))
    }

    /// The memory areas that forget if the area is resized, those that watch the area itself first
    pub(in crate::feagi_genome) fn memories_forgotten_with(&self, id: &CorticalIdentifier) -> Vec<ForgettingMemoryArea> {
        let resized = self.areas_resized_with(id);
        let twin_of = |memory: &CorticalIdentifier| {
            let twin_from = |source: &CorticalIdentifier| self.memory_inputs.get(&CorticalMappingMemoryInputIdentifier { source: *source, memory: *memory })?.twin;
            resized.iter().find_map(twin_from)
        };
        let watches_it = |memory: &CorticalIdentifier| self.memory_inputs.contains_key(&CorticalMappingMemoryInputIdentifier { source: *id, memory: *memory });
        let mut forgetting: Vec<ForgettingMemoryArea> = self
            .memory_areas_forgetting(&resized)
            .into_iter()
            .map(|memory| ForgettingMemoryArea { memory, twin: twin_of(&memory), learned_directly: watches_it(&memory) })
            .collect();
        forgetting.sort_by_key(|area| !area.learned_directly);
        forgetting
    }

    /// The memory areas that forget if this one gets another temporal depth: itself first, then those that learned from it, in turn
    pub(in crate::feagi_genome) fn memories_forgotten_with_depth(&self, id: &CorticalIdentifier) -> Vec<ForgettingMemoryArea> {
        let watches_it = |memory: &CorticalIdentifier| self.memory_inputs.contains_key(&CorticalMappingMemoryInputIdentifier { source: *id, memory: *memory });
        let mut forgetting: Vec<ForgettingMemoryArea> = self
            .with_watching(vec![*id])
            .into_iter()
            .map(|memory| ForgettingMemoryArea { memory, twin: None, learned_directly: memory == *id || watches_it(&memory) })
            .collect();
        forgetting.sort_by_key(|area| !area.learned_directly);
        forgetting
    }

    /// The areas, and after them those that follow from each, and so on. Each area once, as areas can follow from each other in a ring
    fn with_followers(&self, mut areas: Vec<CorticalIdentifier>, followers: impl Fn(CorticalIdentifier) -> Vec<CorticalIdentifier>) -> Vec<CorticalIdentifier> {
        let mut place = 0;
        while let Some(area) = areas.get(place).copied() {
            for follower in self.in_connectome_order(followers(area)) {
                if !areas.contains(&follower) {
                    areas.push(follower);
                }
            }
            place += 1;
        }
        areas
    }

    /// The areas in the order of the connectome, each once, so that the order doesn't depend on that of a map
    fn in_connectome_order(&self, mut areas: Vec<CorticalIdentifier>) -> Vec<CorticalIdentifier> {
        areas.sort_by_key(|area| self.cortical_areas.get(area).map(|(_, context)| context.cortical_area_index.quant_to_usize()));
        areas.dedup();
        areas
    }

    /// Resizes an area: takes off what is attached to it and its twins, replaces their neurons, and adds it all again. What their mappings
    /// learned is lost. `properties` apply with the new neurons. The genome is unchanged on an error
    pub(in crate::feagi_genome) async fn resize_cortical_area(
        &mut self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
        properties: Option<NMEnum<NMCorticalPropertiesTag>>,
        memories: ResizeMemories,
    ) -> Result<ResizedForMemories, ResizeCorticalAreaError<FIQ>> {
        let result = self
            .resize_cortical_area_edit(id, dimensions, channels, neurons_per_voxel, properties, memories, Locks::BY_HAND, true)
            .await;
        self.refresh_ports();
        result
    }

    /// For whoever `locks` says is asking. Without `forget_now` the memories are left to the caller, who has to have them
    /// forgotten before the brain bursts again
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn resize_cortical_area_edit(
        &mut self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
        properties: Option<NMEnum<NMCorticalPropertiesTag>>,
        memories: ResizeMemories,
        locks: Locks<'_>,
        forget_now: bool,
    ) -> Result<ResizedForMemories, ResizeCorticalAreaError<FIQ>> {
        use ResizeCorticalAreaError as Error;
        let new_unit_area = match self.check_resize_by(id, dimensions, channels, neurons_per_voxel, memories, locks)? {
            ResizeNeeded::Nothing => return Ok(ResizedForMemories::default()),
            ResizeNeeded::ChannelsOnly(unit_area) => {
                if let Some((area, _)) = self.cortical_areas.get_mut(id) {
                    area.unit_area = Some(unit_area);
                }
                return Ok(ResizedForMemories::default());
            }
            ResizeNeeded::Neurons(unit_area) => unit_area,
        };

        // Everything that can be refused here is made before the connectome is changed
        let new_layout = new_layout_of::<FIQ>(dimensions)?;
        let resize = self.new_neurons(id, &new_layout, properties)?;
        let mut attached = self.attached_to(&resize.areas, &new_layout).await?;
        let again = self.room_needed(&resize.areas, &with_layout(&resize.areas, &new_layout), &attached.entries, &attached.entries)?;
        let room = ConnectomeReshapeStepCheckRoom { steps: vec![RoomStep::AddAgain(again)] };

        let edit_paused = self.edit_will_pause();
        self.hold_connectome().await?;
        let result = self.resize_paused(&resize, room, &mut attached, forget_now).await;
        let resumed = self.resume_after_edit(edit_paused).await;
        let forgotten = result?;
        resumed?;

        if let Some((area, _)) = self.cortical_areas.get_mut(id) {
            area.unit_area = new_unit_area;
        }
        Ok(ResizedForMemories { twins: resize.areas[1..].to_vec(), forgotten })
    }

    /// Does the resize with the bursts stopped. Gives the memory areas that forgot
    async fn resize_paused(
        &mut self,
        resize: &Resize<FIQ>,
        room: ConnectomeReshapeStepCheckRoom<FIQ>,
        attached: &mut Attached<FIQ>,
        forget_now: bool,
    ) -> Result<Vec<(CorticalIdentifier, u32)>, ResizeCorticalAreaError<FIQ>> {
        // The settings first, as they say how long the spike trains are, which the room question counts
        if let Some((new, _)) = &resize.properties {
            self.send_properties(&resize.areas[0], new.clone()).await?;
        }
        let mut ready = match self.request_edit(room.into()).await {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CheckRoom(_))) => Ok(()),
            Ok(_) => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
            Err(error) => Err(error),
        };
        let has_modulators = self.has_modulators(LeftOut::Areas(&resize.areas));
        if ready.is_ok() {
            ready = self.leave_out_modulators(LeftOut::Areas(&resize.areas)).await;
        }
        if let Err(error) = ready {
            self.restore_properties(resize).await;
            return Err(error.into());
        }

        let result = self.swap_neurons(resize, attached, forget_now).await;
        // Also after going back, as the modulators were left out
        let restored = if has_modulators { self.restore_modulators().await } else { Ok(()) };
        let forgotten = result?;
        restored?;
        Ok(forgotten)
    }

    /// Takes off, resizes and adds again. If the connectome refuses a new size or an add, goes back to the old size
    async fn swap_neurons(&mut self, resize: &Resize<FIQ>, attached: &mut Attached<FIQ>, forget_now: bool) -> Result<Vec<(CorticalIdentifier, u32)>, ResizeCorticalAreaError<FIQ>> {
        let bundles = attached.entries.iter().map(|entry| entry.bundle).collect();
        let learned: Vec<_> = attached.learned.iter().map(|(pair, _)| *pair).collect();
        let mut has_changed = false;
        if let Err(error) = self.take_off(bundles, &learned, &attached.inputs, &mut has_changed).await {
            // As when deleting: a brain that lost only some of its connections is one nobody asked for
            if has_changed {
                self.is_engine_damaged = true;
            } else {
                self.restore_properties(resize).await;
            }
            return Err(error.into());
        }

        let mut resized = 0;
        let mut added = Added::nothing();
        let mut done = self.resize_neurons(&resize.areas, &resize.new, &mut resized).await;
        if done.is_ok() {
            done = self.add_again(attached, false, &mut added).await;
        }
        if let Err(error) = done {
            feagi_warn!(component::GENOME, "A resize was refused, so the brain goes back to the old size: {}", error);
            if self.go_back(resize, resized, added, attached).await.is_err() {
                self.is_engine_damaged = true;
                return Err(ResizeCorticalAreaError::NotTakenBack(error));
            }
            self.note_bundles(attached);
            return Err(ResizeCorticalAreaError::TakenBack(error));
        }

        for (id, neurogenesis) in resize.areas.iter().zip(&resize.new) {
            if let Some((area, _)) = self.cortical_areas.get_mut(id) {
                area.neurogenesis = neurogenesis.clone();
            }
        }
        for entry in &attached.entries {
            if let Some((container, _)) = self.mappings_voxel_to_voxel.get_mut(&entry.mapping) {
                let Some(old) = container.get_mappings().get(&entry.entry) else { continue };
                let (rule, modulators) = (old.connectivity_rule_id(), old.modulators().to_vec());
                container.get_mappings_mut().insert(entry.entry, CorticalMappingEntryContainer::new(rule, copy_of(&entry.new), entry.delay, modulators));
            }
        }
        self.note_bundles(attached);

        if !forget_now {
            return Ok(Vec::new());
        }
        // Last, as nothing brings memories back
        match self.forget_memories_of(&self.memory_areas_forgetting(&resize.areas)).await {
            Ok(forgotten) => Ok(forgotten),
            Err(error) => {
                // Memories would name places that hold other neurons now
                self.is_engine_damaged = true;
                Err(error.into())
            }
        }
    }

    /// Undoes a resize that got this far
    async fn go_back(&mut self, resize: &Resize<FIQ>, resized: usize, added: Added, attached: &mut Attached<FIQ>) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        self.take_off(Vec::new(), &added.learned, &attached.inputs[..added.inputs], &mut false).await?;
        self.resize_neurons(&resize.areas[..resized], &resize.old[..resized], &mut 0).await?;
        if let Some((_, old)) = &resize.properties {
            self.send_properties(&resize.areas[0], old.clone()).await?;
        }
        self.add_again(attached, true, &mut Added::nothing()).await
    }

    /// Removes from the connectome only. The bundles are given in the order they are added, and go in the reverse of it
    async fn take_off(
        &mut self,
        mut bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
        learned: &[CorticalMappingLearnedMappingIdentifier],
        inputs: &[(CorticalMappingMemoryInputIdentifier, Option<CorticalIdentifier>)],
        has_changed: &mut bool,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        bundles.reverse();
        let has_bundles = !bundles.is_empty();
        // In one step, as each step moves every synapse behind what it cuts
        self.remove_axon_bundles(bundles).await?;
        *has_changed |= has_bundles;
        for pair in learned {
            self.remove_learned_mapping_from_connectome(self.index_of(&pair.source), self.index_of(&pair.destination)).await?;
            *has_changed = true;
        }
        for (input, _) in inputs {
            self.remove_memory_input_from_connectome(self.index_of(&input.source), self.index_of(&input.memory)).await?;
            *has_changed = true;
        }
        Ok(())
    }

    /// Gives each area its new neurons. `resized` counts those that have them
    async fn resize_neurons(
        &mut self,
        areas: &[CorticalIdentifier],
        neurogeneses: &[CorticalTypedGenerator<FIQ>],
        resized: &mut usize,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        for (id, neurogenesis) in areas.iter().zip(neurogeneses) {
            let step = ConnectomeReshapeStepCorticalAreaResize {
                area: self.index_of(id),
                cortical_area_neurogenesis: NMEnum::from(neurogenesis.clone().into_storage_or_generator::<FIQ>()),
            };
            let ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaResize(answer)) = self.request_edit(step.into()).await? else {
                return Err(FeagiRequestResponseError::UnexpectedResponse.into());
            };
            *resized += 1;
            let moved = answer.moved;
            self.move_visualization_starts(moved.freed_start, moved.freed_bytes, moved.visualization_change_counter, core::slice::from_ref(id));
            if let (Some(start), Some((_, context))) = (moved.new_start, self.cortical_areas.get_mut(id)) {
                context.visualization_array_read_start_index = CorticalAreaVisualizationContext::DimensionalVoxelIndex(start);
            }
        }
        Ok(())
    }

    /// Adds everything to the connectome: the memory inputs, the learned mappings, then every mapping entry in one step
    async fn add_again(&mut self, attached: &mut Attached<FIQ>, is_old_size: bool, added: &mut Added) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        for (input, twin) in &attached.inputs {
            let twin_index = twin.map(|twin| self.index_of(&twin));
            self.add_memory_input_to_connectome(input.source, self.index_of(&input.source), self.index_of(&input.memory), twin_index).await?;
            added.inputs += 1;
        }
        // Those into one area in a row, as that keeps its input slots in one place
        let destinations = attached.learned.iter().map(|(pair, _)| pair.destination).collect();
        for destination in self.in_connectome_order(destinations) {
            for (pair, report) in attached.learned.iter().filter(|(pair, _)| pair.destination == destination) {
                let Some(learned) = self.learned_mappings.get(pair).cloned() else { continue };
                let (source_index, destination_index) = (self.index_of(&pair.source), self.index_of(&pair.destination));
                self.add_learned_mapping_to_connectome(source_index, destination_index, &learned, report.links_refused, report.was_ever_full).await?;
                added.learned.push(*pair);
                if report.is_learning_frozen {
                    let target = LearningTarget::LearnedMapping { source: source_index, destination: destination_index };
                    self.request_edit(ConnectomeEditLearningSwitch { target, is_frozen: true }.into()).await?;
                }
            }
        }
        let mappings = attached.entries.iter().map(|entry| ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: self.index_of(&entry.mapping.source),
            destination_index: self.index_of(&entry.mapping.destination),
            synaptogenesis: copy_of(if is_old_size { &entry.old } else { &entry.new }).into(),
            delay: entry.delay,
        });
        let bundles = self.add_mapping_entries_to_connectome(mappings.collect()).await?;
        for (entry, bundle) in attached.entries.iter_mut().zip(bundles) {
            entry.bundle = bundle;
        }
        Ok(())
    }

    fn note_bundles(&mut self, attached: &Attached<FIQ>) {
        for entry in &attached.entries {
            if let Some((_, context)) = self.mappings_voxel_to_voxel.get_mut(&entry.mapping) {
                context.axon_bundle_indexes.insert(entry.entry, entry.bundle);
            }
        }
    }

    /// Has each of these memory areas forget, by giving it the temporal depth it has, which does nothing else to it. Gives how many
    /// memories each held, which can be none
    pub(super) async fn forget_memories_of(&mut self, memory_areas: &[CorticalIdentifier]) -> Result<Vec<(CorticalIdentifier, u32)>, GenomeConnectomeEditError<FIQ>> {
        let mut forgotten = Vec::with_capacity(memory_areas.len());
        self.forget_memories_into(memory_areas, &mut forgotten).await?;
        Ok(forgotten)
    }

    /// As [`Self::forget_memories_of`], and `forgotten` holds those that forgot also after an error
    pub(super) async fn forget_memories_into(
        &mut self,
        memory_areas: &[CorticalIdentifier],
        forgotten: &mut Vec<(CorticalIdentifier, u32)>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        for memory in memory_areas {
            let Some(properties) = self.get_editable_cortical_properties(memory) else { continue };
            let step = ConnectomeReshapeStepMemoryTemporalDepthSet { memory_area: self.index_of(memory), new_properties: properties, may_forget: true };
            let ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::MemoryTemporalDepthSet(set)) = self.request_edit(step.into()).await? else {
                return Err(FeagiRequestResponseError::UnexpectedResponse.into());
            };
            forgotten.push((*memory, set.memories));
        }
        Ok(())
    }

    /// Has the memory areas behind one that forgot forget as well, as they know memories that are gone
    pub(super) async fn forget_memories_behind(&mut self, memory_area: &CorticalIdentifier) -> Result<Vec<(CorticalIdentifier, u32)>, GenomeConnectomeEditError<FIQ>> {
        // The area itself is listed first, and only there, also if memory areas watch each other in a ring
        let behind = self.with_watching(vec![*memory_area]).split_off(1);
        self.forget_memories_of(&behind).await
    }

    async fn send_properties(&mut self, id: &CorticalIdentifier, new_properties: NMEnum<NMCorticalPropertiesTag>) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let edit = ConnectomeEditCorticalAreaProperties { engine_cortical_index: self.index_of(id), new_properties };
        match self.request_edit(edit.into()).await? {
            ConnectomeEditResultantEnum::CorticalAreaProperties(_) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// For a resize that is refused before anything else changed
    async fn restore_properties(&mut self, resize: &Resize<FIQ>) {
        if let Some((_, old)) = &resize.properties {
            if self.send_properties(&resize.areas[0], old.clone()).await.is_err() {
                self.is_engine_damaged = true;
            }
        }
    }

    fn index_of(&self, id: &CorticalIdentifier) -> EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant> {
        self.cortical_areas[id].1.cortical_area_index
    }

    /// The neurons the area and its twins get, and those they have
    fn new_neurons(
        &self,
        id: &CorticalIdentifier,
        new_layout: &NeuronLayoutVoxel<FIQ>,
        properties: Option<NMEnum<NMCorticalPropertiesTag>>,
    ) -> Result<Resize<FIQ>, ResizeCorticalAreaError<FIQ>> {
        use ResizeCorticalAreaError as Error;
        let areas = self.areas_resized_with(id);
        let (mut new, mut old) = (Vec::with_capacity(areas.len()), Vec::with_capacity(areas.len()));
        let mut asked = properties;
        let mut properties = None;
        for resized_id in &areas {
            let (area, _) = self.cortical_areas.get(resized_id).ok_or(Error::CorticalAreaNotFound(*resized_id))?;
            let mut neurogenesis = resized_neurogenesis(&area.neurogenesis, new_layout).ok_or(Error::InvalidDimensions)?;
            // The area itself is the first. Its twins keep their settings
            if let Some(asked) = asked.take() {
                neurogenesis = neurogenesis.with_editable_cortical_properties(asked.clone()).ok_or(Error::MismatchedNeuronModel(*resized_id))?;
                properties = Some((asked, area.neurogenesis.copy_editable_cortical_properties()));
            }
            new.push(neurogenesis);
            old.push(area.neurogenesis.clone());
        }
        Ok(Resize { areas, new, old, properties })
    }

    /// Everything attached to the resized areas, with every mapping entry made again for the new size. What learned mappings have counted and
    /// whether they are frozen is asked of the connectome, as only it knows
    /// The mapping entries of the resized areas with their rules built for the new size, in the order they are added
    fn rebuilt_entries(
        &self,
        resized: &[CorticalIdentifier],
        layouts: &[(CorticalIdentifier, NeuronLayoutVoxel<FIQ>)],
    ) -> Result<Vec<RebuiltEntry<FIQ>>, ResizeCorticalAreaError<FIQ>> {
        use ResizeCorticalAreaError as Error;
        let mut entries: Vec<RebuiltEntry<FIQ>> = Vec::new();
        for (mapping_id, (container, mapping_context)) in &self.mappings_voxel_to_voxel {
            if !resized.contains(&mapping_id.source) && !resized.contains(&mapping_id.destination) {
                continue;
            }
            for (entry_id, entry) in container.get_mappings() {
                let Some(bundle) = mapping_context.axon_bundle_indexes.get(entry_id) else { return Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse).into()) };
                let rule = self.connectivity_rules.get(&entry.connectivity_rule_id()).ok_or(Error::RuleCannotSpawnMapper)?;
                let (old_source, old_destination) = mapper_layouts(entry.synapse_model_parameters());
                let source = layout_in(layouts, &mapping_id.source).cloned().unwrap_or(old_source);
                let destination = layout_in(layouts, &mapping_id.destination).cloned().unwrap_or(old_destination);
                let mapper = rule.0.spawn_mapper(source, destination).map_err(|error| match error {
                    ConnectivityRuleMapperInitError::TooManySynapses => Error::TooManySynapses,
                    _ => Error::RuleCannotSpawnMapper,
                })?;
                let new = entry.synapse_model_parameters().copy_parameters().into_generator_with_mapper(mapper);
                let old = copy_of(entry.synapse_model_parameters());
                entries.push(RebuiltEntry { mapping: *mapping_id, entry: *entry_id, bundle: *bundle, new, old, delay: entry.delay() });
            }
        }
        entries.sort_by_key(|entry| (self.index_of(&entry.mapping.destination).quant_to_usize(), entry.bundle.quant_to_usize()));
        Ok(entries)
    }

    async fn attached_to(&mut self, resized: &[CorticalIdentifier], new_layout: &NeuronLayoutVoxel<FIQ>) -> Result<Attached<FIQ>, ResizeCorticalAreaError<FIQ>> {
        let entries = self.rebuilt_entries(resized, &with_layout(resized, new_layout))?;

        let mut pairs: Vec<CorticalMappingLearnedMappingIdentifier> = self.learned_mappings.keys().filter(|pair| resized.contains(&pair.destination)).copied().collect();
        pairs.sort_by_key(|pair| (pair.source.to_bytes(), pair.destination.to_bytes()));
        let mut inputs: Vec<(CorticalMappingMemoryInputIdentifier, Option<CorticalIdentifier>)> = self
            .memory_inputs
            .iter()
            .filter(|(input_id, _)| resized.contains(&input_id.source))
            .map(|(input_id, input)| (*input_id, input.twin))
            .collect();
        inputs.sort_by_key(|(input_id, _)| (input_id.source.to_bytes(), input_id.memory.to_bytes()));
        let mut learned = Vec::with_capacity(pairs.len());
        for pair in pairs {
            let report = self.query_learned_mapping(pair.source, pair.destination).await?;
            learned.push((pair, report.ok_or_else(|| GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse))?));
        }
        Ok(Attached { entries, learned, inputs })
    }

    /// The question whether the connectome has room for all of it at the new size, so that a brain that would not fit is left alone.
    /// It is asked for every resize, a smaller one too: all that is added again counts on top of what is held, and no add after the first
    /// change may be refused. So near the limit a smaller size that would fit can be refused
    fn room_needed(
        &self,
        resized: &[CorticalIdentifier],
        layouts: &[(CorticalIdentifier, NeuronLayoutVoxel<FIQ>)],
        entries: &[RebuiltEntry<FIQ>],
        // All that are built for the new sizes by then, for what enters an area
        so_far: &[RebuiltEntry<FIQ>],
    ) -> Result<RoomToAddAgain<FIQ>, ResizeCorticalAreaError<FIQ>> {
        let synapses = |count: usize| SynapseCount::<FIQ::SynapseIndexCountQuant>::quant_try_from_usize(count).map_err(|_| ResizeCorticalAreaError::TooManySynapses);
        let mut affected = resized.to_vec();
        affected.extend(entries.iter().map(|entry| entry.mapping.destination));
        let affected = self.in_connectome_order(affected);

        let mut areas = Vec::with_capacity(affected.len());
        for area in &affected {
            let new_neurons = layout_in(layouts, area).filter(|_| resized.contains(area)).map(|layout| layout.get_number_neurons_to_allocate_for());
            let mut neurons = new_neurons.map_or(0, |neurons| neurons.quant_to_usize());
            let mut slots = 0usize;
            for (pair, (container, _)) in self.mappings_voxel_to_voxel.iter().filter(|(pair, _)| pair.destination == *area) {
                for (entry_id, entry) in container.get_mappings() {
                    let made_again = so_far.iter().find(|known| known.mapping == *pair && known.entry == *entry_id);
                    let mapper = mapper_of(made_again.map_or(entry.synapse_model_parameters(), |known| &known.new));
                    slots = slots.saturating_add(mapper.number_of_neuron_pairs().quant_to_usize());
                    neurons = mapper.destination_layout().get_number_neurons_to_allocate_for().quant_to_usize();
                }
            }
            let learned_into = self.learned_mappings.keys().filter(|pair| pair.destination == *area).count();
            areas.push(AreaRoom {
                area: self.index_of(area),
                new_neurons: new_neurons.unwrap_or(CorticalAreaNeuronCount::quant_from_usize_unchecked(0)),
                input_slots: synapses(slots.saturating_add(learned_into.saturating_mul(neurons)))?,
            });
        }

        let pairs = entries.iter().map(|entry| mapper_of::<FIQ>(&entry.new).number_of_neuron_pairs().quant_to_usize());
        let delays = entries.iter().map(|entry| entry.delay);
        let learned_delays = self.learned_mappings.iter().filter(|(pair, _)| resized.contains(&pair.destination)).map(|(_, learned)| learned.delay);
        Ok(RoomToAddAgain {
            areas,
            new_synapses: synapses(pairs.fold(0, usize::saturating_add))?,
            longest_delay: delays.chain(learned_delays).max().unwrap_or(SynapticDelay::SHORTEST),
        })
    }
}

/// The one layout for each of the areas
fn with_layout<FIQ: FeagiIndexQuantization>(areas: &[CorticalIdentifier], layout: &NeuronLayoutVoxel<FIQ>) -> Vec<(CorticalIdentifier, NeuronLayoutVoxel<FIQ>)> {
    areas.iter().map(|area| (*area, layout.clone())).collect()
}

fn layout_in<'a, FIQ: FeagiIndexQuantization>(
    layouts: &'a [(CorticalIdentifier, NeuronLayoutVoxel<FIQ>)],
    area: &CorticalIdentifier,
) -> Option<&'a NeuronLayoutVoxel<FIQ>> {
    layouts.iter().find(|(known, _)| known == area).map(|(_, layout)| layout)
}

/// What an area of a unit is for once it has this size, if its unit can have it
fn new_layout_of<FIQ: FeagiIndexQuantization>(dimensions: [u32; 3]) -> Result<NeuronLayoutVoxel<FIQ>, ResizeCorticalAreaError<FIQ>> {
    let dimensions = voxel_dimensions::<FIQ>(dimensions).ok_or(ResizeCorticalAreaError::InvalidDimensions)?;
    Ok(NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions))
}

fn resized_unit_area<FIQ: FeagiIndexQuantization>(
    id: &CorticalIdentifier,
    unit_area: &UnitArea,
    [x, y, z]: [u32; 3],
    channels: Option<NonZeroU16>,
) -> Result<UnitArea, ResizeCorticalAreaError<FIQ>> {
    use ResizeCorticalAreaError as Error;
    let channels = channels.or(unit_area.channels()).ok_or(Error::ChannelsUnknown(*id))?;
    let channel_count = u32::from(channels.get());
    if x % channel_count != 0 {
        return Err(Error::ChannelsDontDivideWidth { width: x, channels: channels.get() });
    }
    request_of_area(unit_area)
        .ok_or(Error::UnitAreaNotResizable(*id))?
        .with_channels(channels)
        .with_channel_size(unit_area.area(), [x / channel_count, y, z])?
        .check()?;
    UnitArea::new(unit_area.role(), unit_area.area(), unit_area.group(), Some(channels), unit_area.coding()).map_err(|_| Error::UnitAreaNotResizable(*id))
}

/// The layouts a mapping entry connects, from its connectivity rule mapper
fn mapper_layouts<FIQ: FeagiIndexQuantization>(synapse: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> (NeuronLayoutVoxel<FIQ>, NeuronLayoutVoxel<FIQ>) {
    let mapper = mapper_of(synapse);
    (mapper.source_layout().clone(), mapper.destination_layout().clone())
}

/// A second one of the synapses of a mapping entry, which can't be cloned
fn copy_of<FIQ: FeagiIndexQuantization>(synapse: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
    synapse.copy_parameters().into_generator_with_mapper(mapper_of(synapse).clone())
}

fn mapper_of<FIQ: FeagiIndexQuantization>(synapse: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> &ConnectivityRuleMapperEnum<FIQ> {
    match synapse {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => generator.connectivity_rule(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => generator.connectivity_rule(),
    }
}

/// The neurogenesis of an area with another layout, and the settings it has. None if it is not of a kind that can have one
pub(super) fn resized_neurogenesis<FIQ: FeagiIndexQuantization>(current: &CorticalTypedGenerator<FIQ>, new_layout: &NeuronLayoutVoxel<FIQ>) -> Option<CorticalTypedGenerator<FIQ>> {
    let mut resized = current.clone();
    use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitAreaNMEnum as MotorModels;
    use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnectNMEnum as Models;
    use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitAreaNMEnum as SensorModels;
    let layout = match &mut resized {
        CorticalTypedEnum::Processing(CTProcessingEnum::Interconnect(neurogenesis)) => match neurogenesis {
            Models::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
            Models::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
            Models::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
        },
        CorticalTypedEnum::Sensor(CTSensorEnum::UnitArea(neurogenesis)) => match neurogenesis {
            SensorModels::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
            SensorModels::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
            SensorModels::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
        },
        CorticalTypedEnum::Motor(CTMotorEnum::UnitArea(neurogenesis)) => match neurogenesis {
            MotorModels::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
            MotorModels::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
            MotorModels::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(generator)) => &mut generator.neuron_layout,
        },
        _ => return None,
    };
    *layout = new_layout.clone();
    Some(resized)
}
