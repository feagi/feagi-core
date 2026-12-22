//! Resizing a cortical area in the genome and the connectome together

use super::{GenomeConnectomeEditError, GenomeDesigner};
use super::modulators::LeftOut;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::motor::CTMotorEnum;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::basis::cortical_area::processing::CTProcessingEnum;
use crate::basis::cortical_area::sensor::CTSensorEnum;
use crate::basis::cortical_area::{CorticalSubType, CorticalTypedEnum, CorticalTypedGenerator};
use crate::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingEntryContainer;
use crate::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use crate::basis::cortical_unit::{request_of_area, RequestError, UnitArea};
use core::num::NonZeroU16;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantEnum;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantEnum;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::{voxel_multiplier::SMV2VMultiplierQuantEnum, voxel_plastic::SMV2VPlasticQuantEnum, SMV2VData};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use feagi_connectome::connectome_basis::visualization::CorticalAreaVisualizationContext;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantCorticalAreaResize, ConnectomeReshapeStepCorticalAreaResize, ConnectomeReshapeStepResultantEnum, ForgottenMemories, ResizeMemories,
    MOST_AREAS_PER_RESIZE,
};
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMCorticalPropertiesTag;

/// The dimensions of an area with a single neuron per voxel. None if any are zero, or if there would be more neurons than can be
/// indexed
pub(crate) fn voxel_dimensions<FIQ: FeagiIndexQuantization>([x, y, z]: [u32; 3]) -> Option<DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>> {
    let number_neurons = u128::from(x) * u128::from(y) * u128::from(z);
    if number_neurons == 0 || number_neurons > FIQ::NeuronIndexCountQuant::QUANT_MAX_USIZE as u128 {
        return None;
    }
    Some(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x as usize, y as usize, z as usize, 1]))
}

/// Why a cortical area could not be resized. Each, except `Connectome`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(crate) enum ResizeCorticalAreaError<FIQ: FeagiIndexQuantization> {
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
    #[error(transparent)]
    Connectome(GenomeConnectomeEditError<FIQ>),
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
pub(crate) enum ResizeNeeded {
    /// The area is as asked for
    Nothing,
    /// It has the size, shared by another number of channels, which only the genome knows of
    ChannelsOnly(UnitArea),
    /// Its neurons and mappings are made again. With what it is for after, if it is of a unit
    Neurons(Option<UnitArea>),
}

/// A memory area that forgets if an area is resized, or if a memory area gets another temporal depth
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ForgettingMemoryArea {
    pub memory: CorticalIdentifier,
    /// The twin it has of the area, or of another twin of it
    pub twin: Option<CorticalIdentifier>,
    /// Whether it watches the area itself, or is it. Otherwise it watches a twin of it or another memory area that forgets
    pub learned_directly: bool,
}

/// What was done along with the resize of an area that feeds memory areas. Empty for any other
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ResizedForMemories {
    /// The twins of the area, which got its size
    pub(crate) twins: Vec<CorticalIdentifier>,
    /// The memory areas that forgot, and how many memories each held
    pub(crate) forgotten: Vec<(CorticalIdentifier, u32)>,
}

impl ResizedForMemories {
    /// Takes in what another resize did. An area that forgot for both is there once, with all it forgot, and so is a twin
    pub(crate) fn add(&mut self, other: Self) {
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

/// One mapping entry of a resized area, made again for the new size
struct RebuiltEntry<FIQ: FeagiIndexQuantization> {
    mapping: CorticalMappingVoxelToVoxelIdentifier,
    entry: MappingEntryID,
    bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    /// What the connectome gets
    for_connectome: Option<SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>>,
    /// What the genome keeps
    for_genome: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
    /// The delay of the entry, which the connectome and the genome keep
    delay: SynapticDelay,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Checks everything that can be known about resizing an area, changing nothing. If the area is as asked for already, there is nothing
    /// to do and nothing else matters.
    ///
    /// `channels` is for the areas of units only, which keep the number they have if it is not given. Their width is shared evenly by them.
    /// `memories` says whether memory areas may forget. If they may not, that is the last thing refused, so what may be asked for is
    /// possible otherwise
    pub(crate) fn check_resize(
        &self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
        memories: ResizeMemories,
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
            if self.is_used_by_agent(id) {
                return Err(Error::AreaUsedByAgent(*id));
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
        if let Some(used) = resized.iter().find(|area| self.is_used_by_agent(area)) {
            return Err(Error::AreaUsedByAgent(*used));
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
        if resized.len() > MOST_AREAS_PER_RESIZE || forgetting.len() > MOST_AREAS_PER_RESIZE {
            return Err(Error::TooManyAreas(*id));
        }
        if memories == ResizeMemories::Refuse && !forgetting.is_empty() {
            return Err(Error::ResizeForgetsMemories(*id));
        }
        Ok(ResizeNeeded::Neurons(new_unit_area))
    }

    /// The area, and every area that has its size: its twins, and theirs if a memory area watches them too
    fn areas_resized_with(&self, id: &CorticalIdentifier) -> Vec<CorticalIdentifier> {
        self.with_followers(vec![*id], |area| self.memory_inputs.iter().filter(move |(input_id, _)| input_id.source == area).filter_map(|(_, input)| input.twin).collect())
    }

    /// The memory areas whose memories can't stay once these areas have other neurons: those that watch one of them, and those that watch
    /// one of those, as the memories they saw are gone
    fn memory_areas_forgetting(&self, resized: &[CorticalIdentifier]) -> Vec<CorticalIdentifier> {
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
    pub(crate) fn memories_forgotten_with(&self, id: &CorticalIdentifier) -> Vec<ForgettingMemoryArea> {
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
    pub(crate) fn memories_forgotten_with_depth(&self, id: &CorticalIdentifier) -> Vec<ForgettingMemoryArea> {
        let watches_it = |memory: &CorticalIdentifier| self.memory_inputs.contains_key(&CorticalMappingMemoryInputIdentifier { source: *id, memory: *memory });
        let mut forgetting: Vec<ForgettingMemoryArea> = self
            .with_watching(vec![*id])
            .into_iter()
            .map(|memory| ForgettingMemoryArea { memory, twin: None, learned_directly: memory == *id || watches_it(&memory) })
            .collect();
        forgetting.sort_by_key(|area| !area.learned_directly);
        forgetting
    }

    /// The memory areas the connectome says forgot, and how many memories each held
    pub(super) fn named(&self, forgotten: &[ForgottenMemories<FIQ>]) -> Vec<(CorticalIdentifier, u32)> {
        forgotten
            .iter()
            .filter_map(|forgot| {
                let (memory, _) = self.cortical_areas.iter().find(|(_, (_, context))| context.cortical_area_index == forgot.memory_area)?;
                Some((*memory, forgot.memories))
            })
            .collect()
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

    /// Gives a cortical area new dimensions, in the connectome then the genome, then resumes the connectome. Its neurons are made again
    /// with the settings it has, and every mapping entry from or to it is made again from its connectivity rule for the new layouts,
    /// with what was learned in them lost. The area goes to the end of the visualization. A running effect of a modulator that
    /// watches the area or one of its twins ends. The genome is unchanged on an error.
    ///
    /// `properties` are new settings for the area, if it gets other neurons. If memory areas may forget, those that watch the area do, and
    /// its twins get its size, all in the same step
    pub(crate) async fn resize_cortical_area(
        &mut self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
        properties: Option<NMEnum<NMCorticalPropertiesTag>>,
        memories: ResizeMemories,
    ) -> Result<ResizedForMemories, ResizeCorticalAreaError<FIQ>> {
        let result = self
            .resize_cortical_area_edit(id, dimensions, channels, neurons_per_voxel, properties, memories)
            .await;
        self.refresh_ports();
        result
    }

    async fn resize_cortical_area_edit(
        &mut self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
        properties: Option<NMEnum<NMCorticalPropertiesTag>>,
        memories: ResizeMemories,
    ) -> Result<ResizedForMemories, ResizeCorticalAreaError<FIQ>> {
        use ResizeCorticalAreaError as Error;
        let new_unit_area = match self.check_resize(id, dimensions, channels, neurons_per_voxel, memories)? {
            ResizeNeeded::Nothing => return Ok(ResizedForMemories::default()),
            ResizeNeeded::ChannelsOnly(unit_area) => {
                if let Some((area, _)) = self.cortical_areas.get_mut(id) {
                    area.unit_area = Some(unit_area);
                }
                return Ok(ResizedForMemories::default());
            }
            ResizeNeeded::Neurons(unit_area) => unit_area,
        };
        let new_layout = NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(voxel_dimensions::<FIQ>(dimensions).ok_or(Error::InvalidDimensions)?);
        let resized = self.areas_resized_with(id);
        let mut new_neurogeneses: Vec<CorticalTypedGenerator<FIQ>> = Vec::with_capacity(resized.len());
        let mut areas = Vec::with_capacity(resized.len());
        let mut properties = properties;
        for resized_id in &resized {
            let (area, context) = self.cortical_areas.get(resized_id).ok_or(Error::CorticalAreaNotFound(*resized_id))?;
            let mut neurogenesis = resized_neurogenesis(&area.neurogenesis, &new_layout).ok_or(Error::InvalidDimensions)?;
            // The area itself is the first. Its twins keep their settings
            if let Some(properties) = properties.take() {
                neurogenesis = neurogenesis.with_editable_cortical_properties(properties).ok_or(Error::MismatchedNeuronModel(*resized_id))?;
            }
            areas.push((context.cortical_area_index, NMEnum::from(neurogenesis.clone().into_storage_or_generator::<FIQ>())));
            new_neurogeneses.push(neurogenesis);
        }
        let mut rebuilt = self.rebuilt_entries(&resized, &new_layout)?;

        let step = ConnectomeReshapeStepCorticalAreaResize {
            areas,
            mappings: rebuilt.iter_mut().filter_map(|entry| Some((entry.bundle, entry.for_connectome.take()?, entry.delay))).collect(),
            memories,
        };
        let edit_paused = self.edit_will_pause();
        let has_modulators = self.has_modulators(LeftOut::Areas(&resized));
        if let Err(error) = self.leave_out_modulators(LeftOut::Areas(&resized)).await {
            let _ = self.resume_after_edit(edit_paused).await;
            return Err(error.into());
        }
        let sent = match self.request_edit(step.into()).await {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaResize(resized))) => Ok(resized),
            Ok(_) => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
            Err(error) => Err(error),
        };
        let ConnectomeReshapeResultantCorticalAreaResize { moved, forgotten } = match sent {
            Ok(resized) => resized,
            Err(error) => {
                if has_modulators {
                    let _ = self.restore_modulators().await;
                }
                let _ = self.resume_after_edit(edit_paused).await;
                return Err(error.into());
            }
        };

        // Changes in maps that can't fail
        if let Some((area, _)) = self.cortical_areas.get_mut(id) {
            area.unit_area = new_unit_area;
        }
        for ((resized_id, neurogenesis), moved) in resized.iter().zip(new_neurogeneses).zip(&moved) {
            if let Some((area, context)) = self.cortical_areas.get_mut(resized_id) {
                area.neurogenesis = neurogenesis;
                if let Some(start) = moved.new_start {
                    context.visualization_array_read_start_index = CorticalAreaVisualizationContext::DimensionalVoxelIndex(start);
                }
            }
            // The old neurons went one area after the other, so the others move in that order
            self.move_visualization_starts(moved.freed_start, moved.freed_bytes, moved.visualization_change_counter, &resized);
        }
        let forgotten = self.named(&forgotten);
        for entry in rebuilt {
            if let Some((container, _)) = self.mappings_voxel_to_voxel.get_mut(&entry.mapping) {
                let Some(old) = container.get_mappings().get(&entry.entry) else { continue };
                let (rule, modulators) = (old.connectivity_rule_id(), old.modulators().to_vec());
                container.get_mappings_mut().insert(entry.entry, CorticalMappingEntryContainer::new(rule, entry.for_genome, entry.delay, modulators));
            }
        }
        if has_modulators {
            self.restore_modulators().await?;
        }
        self.resume_after_edit(edit_paused).await?;
        Ok(ResizedForMemories { twins: resized[1..].to_vec(), forgotten })
    }

    /// Every mapping entry from or to one of the areas, ordered by the index it has in the connectome, made again for their new layout
    fn rebuilt_entries(&self, resized: &[CorticalIdentifier], new_layout: &NeuronLayoutVoxel<FIQ>) -> Result<Vec<RebuiltEntry<FIQ>>, ResizeCorticalAreaError<FIQ>> {
        use ResizeCorticalAreaError as Error;
        let mut rebuilt: Vec<RebuiltEntry<FIQ>> = Vec::new();
        for (mapping_id, (container, mapping_context)) in &self.mappings_voxel_to_voxel {
            if !resized.contains(&mapping_id.source) && !resized.contains(&mapping_id.destination) {
                continue;
            }
            for (entry_id, entry) in container.get_mappings() {
                let Some(bundle) = mapping_context.axon_bundle_indexes.get(entry_id) else { return Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse).into()) };
                let rule = self.connectivity_rules.get(&entry.connectivity_rule_id()).ok_or(Error::RuleCannotSpawnMapper)?;
                let (old_source, old_destination) = mapper_layouts(entry.synapse_model_parameters());
                let source = if resized.contains(&mapping_id.source) { new_layout.clone() } else { old_source };
                let destination = if resized.contains(&mapping_id.destination) { new_layout.clone() } else { old_destination };
                let mapper = rule.0.spawn_mapper(source, destination).map_err(|error| match error {
                    ConnectivityRuleMapperInitError::TooManySynapses => Error::TooManySynapses,
                    _ => Error::RuleCannotSpawnMapper,
                })?;
                let generated = entry.synapse_model_parameters().copy_parameters().into_generator_with_mapper(mapper);
                let for_connectome: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> = generated.into();
                let for_genome = for_connectome.copy_as_generator();
                rebuilt.push(RebuiltEntry { mapping: *mapping_id, entry: *entry_id, bundle: *bundle, for_connectome: Some(for_connectome), for_genome, delay: entry.delay() });
            }
        }
        rebuilt.sort_by_key(|entry| entry.bundle.quant_to_usize());
        Ok(rebuilt)
    }
}

/// What an area of a unit is for once it has this size, if its unit can have it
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
    fn of<FIQ: FeagiIndexQuantization>(mapper: &ConnectivityRuleMapperEnum<FIQ>) -> (NeuronLayoutVoxel<FIQ>, NeuronLayoutVoxel<FIQ>) {
        (mapper.source_layout().clone(), mapper.destination_layout().clone())
    }
    match synapse {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => of(generator.connectivity_rule()),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => of(generator.connectivity_rule()),
    }
}

/// The neurogenesis of an area with another layout, and the settings it has. None if it is not of a kind that can have one
fn resized_neurogenesis<FIQ: FeagiIndexQuantization>(current: &CorticalTypedGenerator<FIQ>, new_layout: &NeuronLayoutVoxel<FIQ>) -> Option<CorticalTypedGenerator<FIQ>> {
    let mut resized = current.clone();
    use crate::basis::cortical_area::motor::unit_area::CSTMotorUnitAreaNMEnum as MotorModels;
    use crate::basis::cortical_area::processing::interconnect::CSTProcessingInterconnectNMEnum as Models;
    use crate::basis::cortical_area::sensor::unit_area::CSTSensorUnitAreaNMEnum as SensorModels;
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
