//! Resizing a cortical area in the genome and the connectome together

use super::{GenomeConnectomeEditError, GenomeDesigner};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::motor::CTMotorEnum;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::processing::CTProcessingEnum;
use crate::basis::cortical_area::sensor::CTSensorEnum;
use crate::basis::cortical_area::{CorticalSubType, CorticalTypedEnum, CorticalTypedGenerator};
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
    ConnectomeReshapeResultantCorticalAreaResize, ConnectomeReshapeStepCorticalAreaResize, ConnectomeReshapeStepResultantEnum, ResizeMemories,
};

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
    #[error("Cortical area {0} is a memory area, a source of one or a twin")]
    ResizeAreaFeedsMemory(CorticalIdentifier),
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

/// One mapping entry of the resized area, made again for the new size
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
    /// `channels` is for the areas of units only, which keep the number they have if it is not given. Their width is shared evenly by them
    pub(crate) fn check_resize(
        &self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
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
        // TODO editing memory areas has to lift this. A twin has to be resized with its source, and what a memory area stored names
        //  neurons by their place
        if CSTProcessingMemory::owns_cortical_identifier(id) || self.memory_inputs.iter().any(|(input_id, input)| input_id.source == *id || input.twin == Some(*id)) {
            return Err(Error::ResizeAreaFeedsMemory(*id));
        }
        if unit_area.is_none() && matches!(id, CorticalIdentifier::Sensor(_) | CorticalIdentifier::Motor(_)) {
            return Err(Error::UnitAreaNotResizable(*id));
        }
        if self.is_used_by_agent(id) {
            return Err(Error::AreaUsedByAgent(*id));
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
        Ok(ResizeNeeded::Neurons(new_unit_area))
    }

    /// Gives a cortical area new dimensions, in the connectome then the genome, then resumes the connectome. Its neurons are made again
    /// with the settings it has, and every mapping entry from or to it is made again from its connectivity rule for the new layouts,
    /// with what was learned in them lost. The area goes to the end of the visualization. The genome is unchanged on an error
    pub(crate) async fn resize_cortical_area(
        &mut self,
        id: &CorticalIdentifier,
        dimensions: [u32; 3],
        channels: Option<NonZeroU16>,
        neurons_per_voxel: Option<u32>,
    ) -> Result<(), ResizeCorticalAreaError<FIQ>> {
        use ResizeCorticalAreaError as Error;
        let new_unit_area = match self.check_resize(id, dimensions, channels, neurons_per_voxel)? {
            ResizeNeeded::Nothing => return Ok(()),
            ResizeNeeded::ChannelsOnly(unit_area) => {
                if let Some((area, _)) = self.cortical_areas.get_mut(id) {
                    area.unit_area = Some(unit_area);
                }
                return Ok(());
            }
            ResizeNeeded::Neurons(unit_area) => unit_area,
        };
        let new_layout = NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(voxel_dimensions::<FIQ>(dimensions).ok_or(Error::InvalidDimensions)?);
        let (area, context) = &self.cortical_areas[id];
        let area_index = context.cortical_area_index;
        let new_neurogenesis = resized_neurogenesis(&area.neurogenesis, &new_layout).ok_or(Error::InvalidDimensions)?;
        let mut rebuilt = self.rebuilt_entries(id, &new_layout)?;

        let step = ConnectomeReshapeStepCorticalAreaResize {
            areas: vec![(area_index, NMEnum::from(new_neurogenesis.clone().into_storage_or_generator::<FIQ>()))],
            mappings: rebuilt.iter_mut().filter_map(|entry| Some((entry.bundle, entry.for_connectome.take()?, entry.delay))).collect(),
            memories: ResizeMemories::Refuse,
        };
        let edit_paused = self.edit_will_pause();
        let sent = self.request_edit(step.into()).await;
        let moved = match sent {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaResize(ConnectomeReshapeResultantCorticalAreaResize { moved, .. }))) if moved.len() == 1 => moved,
            Ok(_) => {
                let _ = self.resume_after_edit(edit_paused).await;
                return Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse).into());
            }
            Err(error) => {
                let _ = self.resume_after_edit(edit_paused).await;
                return Err(error.into());
            }
        };

        // Changes in maps that can't fail. One area was sent, so there is one place
        let moved = &moved[0];
        if let Some((area, context)) = self.cortical_areas.get_mut(id) {
            area.neurogenesis = new_neurogenesis;
            area.unit_area = new_unit_area;
            if let Some(start) = moved.new_start {
                context.visualization_array_read_start_index = CorticalAreaVisualizationContext::DimensionalVoxelIndex(start);
            }
        }
        for entry in rebuilt {
            if let Some((container, _)) = self.mappings_voxel_to_voxel.get_mut(&entry.mapping) {
                let Some(old) = container.get_mappings().get(&entry.entry) else { continue };
                let rule = old.connectivity_rule_id();
                container.get_mappings_mut().insert(entry.entry, CorticalMappingEntryContainer::new(rule, entry.for_genome, entry.delay));
            }
        }
        self.move_visualization_starts(moved.freed_start, moved.freed_bytes, moved.visualization_change_counter, Some(id));
        Ok(self.resume_after_edit(edit_paused).await?)
    }

    /// Every mapping entry from or to the area, ordered by the index it has in the connectome, made again for the new layout
    fn rebuilt_entries(&self, id: &CorticalIdentifier, new_layout: &NeuronLayoutVoxel<FIQ>) -> Result<Vec<RebuiltEntry<FIQ>>, ResizeCorticalAreaError<FIQ>> {
        use ResizeCorticalAreaError as Error;
        let mut rebuilt: Vec<RebuiltEntry<FIQ>> = Vec::new();
        for (mapping_id, (container, mapping_context)) in &self.mappings_voxel_to_voxel {
            if mapping_id.source != *id && mapping_id.destination != *id {
                continue;
            }
            for (entry_id, entry) in container.get_mappings() {
                let Some(bundle) = mapping_context.axon_bundle_indexes.get(entry_id) else { return Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse).into()) };
                let rule = self.connectivity_rules.get(&entry.connectivity_rule_id()).ok_or(Error::RuleCannotSpawnMapper)?;
                let (old_source, old_destination) = mapper_layouts(entry.synapse_model_parameters());
                let source = if mapping_id.source == *id { new_layout.clone() } else { old_source };
                let destination = if mapping_id.destination == *id { new_layout.clone() } else { old_destination };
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
