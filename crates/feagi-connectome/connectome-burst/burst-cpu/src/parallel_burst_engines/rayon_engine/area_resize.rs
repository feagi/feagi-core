//! Gives an area with nothing attached new neurons. It keeps its index, its settings and its place in the area tables

use crate::parallel_burst_engines::rayon_engine::allocator::{CorticalAreaDetails, RayonConnectomeAllocator};
use crate::parallel_burst_engines::rayon_engine::connectome::{
    with_neurogenesis, with_neuron_model, RayonConnectome, RayonNeuronModel, RayonPhase3Visualization, RayonSynapseModel,
    RayonTableAxonBundleElement, RayonVisualizedAreaKind,
};
use crate::parallel_burst_engines::rayon_engine::firing::RayonFiring;
use crate::parallel_burst_engines::rayon_engine::mapping_allocator::{fits, number_neurons};
use crate::parallel_burst_engines::rayon_engine::memory_limit::{bytes_per_neuron, bytes_per_spike_train, Estimate};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantCorticalAreaResize, ConnectomeReshapeResultantVisualizationMoved, ConnectomeReshapeStep,
    ConnectomeReshapeStepCorticalAreaResize, ConnectomeReshapeStepHandler,
};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantAxonBundleReadOut, ConnectomeReshapeResultantCorticalAreaReadOut, ConnectomeReshapeStepAxonBundleReadOut,
    ConnectomeReshapeStepCorticalAreaReadOut, ReadOutPage, MOST_BYTES_PER_READ_OUT,
};
use connectome_basis::neuron_models::model_basis::payload_tag::{NMInternalDataTag, NeuronModelInternalData};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::NeuronModelCorticalQuantIndex;
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierQuantDefinition, SMV2VMultiplierQuantEnum};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{SMV2VPlasticQuantDefinition, SMV2VPlasticQuantEnum};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::{SMV2VData, SMV2VDefinition};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::VoxelToVoxelInternalPage;
use connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseIndex, SynapseModelSynapseQuantIndex, SynapseV2VModelDefinition};
use core::mem::size_of;
use core::ops::Range;
use connectome_basis::neuron_layout::{NeuronLayoutOf, NeuronLayoutParameters};
use connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::visualization::NeuronVisualizationVoxelByteIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Neurogenesis<FIQ> = NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalAreaResize<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepCorticalAreaResize<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepCorticalAreaResize<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let moved = self.resize_area(step.area, step.cortical_area_neurogenesis, data)?;
        Ok(ConnectomeReshapeResultantCorticalAreaResize { moved })
    }
}

/// The layout of the new neurons, if their neurogenesis is sound
fn checked_layout<FIQ: FeagiIndexQuantization, NMK: RayonNeuronModel>(
    neurogenesis: &NeurogenesisStorageOrGenerator<FIQ, NMK>,
) -> Option<NeuronLayoutOf<FIQ, NMK>> {
    match neurogenesis {
        NeurogenesisStorageOrGenerator::Storage(storage) => {
            let layout = storage.get_neuron_layout().clone();
            storage.check_against_layout(&layout).ok().map(|()| layout)
        }
        NeurogenesisStorageOrGenerator::Generator(generator) => {
            let layout = generator.get_neuron_layout().clone();
            generator.check_against_layout(&layout).ok().map(|()| layout)
        }
    }
}

/// The properties the new neurons share
fn properties_of<FIQ: FeagiIndexQuantization, NMK: RayonNeuronModel>(neurogenesis: &NeurogenesisStorageOrGenerator<FIQ, NMK>) -> &NMK::CorticalDataProperties {
    match neurogenesis {
        NeurogenesisStorageOrGenerator::Storage(storage) => storage.get_model_cortical_properties(),
        NeurogenesisStorageOrGenerator::Generator(generator) => generator.get_model_cortical_properties(),
    }
}

/// The bytes an area of this many neurons takes in the visualization
fn visualization_bytes<FIQ: FeagiIndexQuantization>(neurons: usize) -> usize {
    RayonPhase3Visualization::<FIQ>::bytes_of_area(neurons, RayonVisualizedAreaKind::EveryNeuron)
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Checks everything, then takes the old neurons out and puts the new ones at the end
    fn resize_area(
        &mut self,
        area: Area<FIQ>,
        neurogenesis: Neurogenesis<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantVisualizationMoved<FIQ>, ConnectomeReshapeError<FIQ>> {
        //region Checks, which change nothing
        if self.is_attached(area, data)? {
            return Err(ConnectomeReshapeError::CorticalAreaStillConnected(area));
        }
        let kind = neurogenesis.kind();
        let details = self.area_details(&area)?;
        if matches!(details.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            return Err(ConnectomeReshapeError::ResizeMemoryArea(area));
        }
        if details.neuron_model != kind {
            return Err(ConnectomeReshapeError::ResizeOtherNeuronModel(area));
        }
        let old_neurons = number_neurons(details);
        let (new_neurons, neuron_bytes, model_bursts) = with_neurogenesis!(&neurogenesis, neurogenesis, NM => {
            let layout = checked_layout(neurogenesis).ok_or(ConnectomeReshapeError::ResizeInvalidNeurogenesis(area))?;
            let neurons = layout.get_number_neurons_to_allocate_for().quant_to_usize();
            (neurons, bytes_per_neuron::<FIQ, NM>(), NM::spike_train_bursts(properties_of(neurogenesis)))
        });
        let neurons_elsewhere = data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len() - old_neurons;
        let visualization_elsewhere = data.phase_3_visualization.number_bytes() - visualization_bytes::<FIQ>(old_neurons);
        if !fits::<FIQ::NeuronIndexCountQuant>(neurons_elsewhere, new_neurons)
            || !RayonPhase3Visualization::<FIQ>::can_hold(visualization_elsewhere + visualization_bytes::<FIQ>(new_neurons))
        {
            return Err(ConnectomeReshapeError::ResizeTooManyNeurons(area));
        }
        // As long as they were, or as the neuron model needs with its new properties
        let old_spike_bursts = data.firing.spike_train_bursts(&area);
        let spike_bursts = old_spike_bursts.max(model_bursts);
        // The old neurons are gone before the new ones are written, so only the new ones count. What an area takes by its number of neurons:
        let area_bytes = |neurons, bursts| {
            Estimate::of(0)
                .items(neurons, neuron_bytes)
                .bytes(visualization_bytes::<FIQ>(neurons))
                .bytes(RayonFiring::<FIQ>::bytes_of_groups(neurons))
                .items(neurons, bytes_per_spike_train(bursts))
        };
        data.estimate_held()
            .less(area_bytes(old_neurons, old_spike_bursts))
            .plus(area_bytes(new_neurons, spike_bursts))
            .check::<FIQ>(self.most_bytes())?;
        //endregion

        // Nothing below can fail unless the connectome is already corrupted. The area is out of the allocator while its neurons are replaced
        let details = self
            .cortical_areas
            .get_mut(area.quant_to_usize())
            .and_then(Option::take)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let (freed_start, freed_bytes) = self.cut_neurons(area, &details, data)?;
        let new_start = with_neurogenesis!(neurogenesis, neurogenesis, NM => self.place_resized::<NM>(area, kind, neurogenesis, details, data))?;
        // The new neurons have fired never, so the trains the area had come back silent
        if spike_bursts > 0 {
            data.firing.keep_spike_trains(area, new_neurons, spike_bursts);
        }
        // Nothing is on its way to the new neurons. What the area sent stays in the rings of the areas it sent to, and arrives as usual
        data.drop_delayed_inputs_of(area);

        Ok(ConnectomeReshapeResultantVisualizationMoved {
            freed_start: NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(freed_start),
            freed_bytes: NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(freed_bytes),
            new_start: Some(new_start),
            visualization_change_counter: data.phase_3_visualization.change_counter(),
        })
    }

    /// Writes the new neurons of an area at the end, in the slot the area has among the data of its neuron model, and puts the area back into
    /// the allocator. Gives where it starts in the visualization
    fn place_resized<NMK: RayonNeuronModel>(
        &mut self,
        area: Area<FIQ>,
        kind: NMKind,
        neurogenesis: NeurogenesisStorageOrGenerator<FIQ, NMK>,
        mut details: CorticalAreaDetails<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>, ConnectomeReshapeError<FIQ>> {
        let model_slot = details.neuron_model_cortical_level_data_index.ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let model = self.add_model_data::<NMK>(neurogenesis, kind, Some(model_slot), data)?;
        let placed = Self::place_neurons(area, kind, &model, None, data)?;
        let table = data.table_cortical.cortical_lookups.get_mut(area).ok_or(ConnectomeReshapeError::UnknownFailure)?;
        table.engine_neuron_start = placed.start;
        table.model_neuron_quant_start = model.neuron_start;
        table.model_cortical_quant_start = model.cortical_index;
        table.cortical_flags.set_property_is_psp_uniform(model.is_psp_uniform);
        table.cortical_flags.set_property_is_psp_using_neuron_potential(model.is_psp_using_neuron_potential);
        table.first_group = placed.first_group;
        table.visualization_start = Some(placed.visualization_start);
        table.neuron_layout_enum = model.neuron_layout_enum;
        details.occupied_phase_2_engine_neuron_slots = (placed.start, placed.end);
        details.occupied_model_neuron_slots = (
            model.neuron_start,
            NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(model.neuron_start.quant_to_usize() + model.neuron_count),
        );
        *self.cortical_areas.get_mut(area.quant_to_usize()).ok_or(ConnectomeReshapeError::UnknownFailure)? = Some(details);
        Ok(placed.visualization_start)
    }
}

//region Read Out

pub(super) fn most_bytes_per_read_out() -> usize {
    usize::try_from(MOST_BYTES_PER_READ_OUT).unwrap_or(usize::MAX)
}

/// Copies what areas and their neurons hold. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalAreaReadOut<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepCorticalAreaReadOut<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantCorticalAreaReadOut, ConnectomeReshapeError<FIQ>> {
        let mut areas = Vec::new();
        let mut bytes = 0;
        for area in step.areas {
            let details = self.area_details(&area)?;
            let cortical = details.neuron_model_cortical_level_data_index.ok_or(ConnectomeReshapeError::UnknownFailure)?;
            let (start, end) = details.occupied_model_neuron_slots;
            let read = with_neuron_model!(
                details.neuron_model,
                NM => {
                    bytes += bytes_of_read_out::<NM>(end.quant_to_usize() - start.quant_to_usize());
                    // At least one area, however large
                    if !areas.is_empty() && bytes > most_bytes_per_read_out() {
                        break;
                    }
                    read_area::<FIQ, NM>(cortical, start..end, data)?
                },
                _ => return Err(ConnectomeReshapeError::UnknownFailure)
            );
            areas.push(read);
        }
        Ok(ConnectomeReshapeResultantCorticalAreaReadOut { areas })
    }
}

/// What the read out of an area with this many neurons copies
fn bytes_of_read_out<NM: RayonNeuronModel>(neurons: usize) -> usize {
    size_of::<<NM as NeuronModel>::CorticalDataInternal>() + neurons * size_of::<<NM as NeuronModel>::NeuronDataInternal>()
}

fn read_area<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>(
    cortical: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
    neurons: Range<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>>,
    data: &mut RayonConnectome<FIQ>,
) -> Result<NMEnum<NMInternalDataTag>, ConnectomeReshapeError<FIQ>> {
    let collections = NM::collections_mut(data);
    let element = collections.cortical.get(cortical).ok_or(ConnectomeReshapeError::UnknownFailure)?;
    let neurons = collections.neurons.subslice(neurons).map_err(|_| ConnectomeReshapeError::UnknownFailure)?;
    let internal = NeuronModelInternalData::<NM> {
        cortical: element.internal.clone(),
        neurons: neurons.iter().map(|neuron| neuron.internal.clone()).collect(),
    };
    Ok(NM::wrap::<NMInternalDataTag>(internal).into())
}

/// Copies pages of what axon bundles and their synapses hold. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepAxonBundleReadOut<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepAxonBundleReadOut<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantAxonBundleReadOut<FIQ>, ConnectomeReshapeError<FIQ>> {
        let mut bundles = Vec::new();
        let mut first = step.first.quant_to_usize();
        // In bytes. The first bundle has all of it, so each step gets further
        let mut room = most_bytes_per_read_out();
        let mut next = 0;
        for bundle in step.bundles {
            self.bundle_details(&bundle)?;
            let table = data.table_axon_bundle.axon_bundle_lookups.get(bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            let total = table.number_synapses.quant_to_usize();
            let start = first.min(total);
            if !bundles.is_empty() && room == 0 {
                break;
            }
            let read = match table.synapse_model_quant_identifier {
                SMV2VDefinition::Multiplier(SMV2VMultiplierQuantDefinition::Float32(_)) => {
                    read_fitting::<FIQ, SMV2VMultiplierFloat32Definition>(table, start, room, data)?
                        .map(|(page, end, bytes)| (SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(page)), end, bytes))
                }
                SMV2VDefinition::Plastic(SMV2VPlasticQuantDefinition::Float32(_)) => {
                    read_fitting::<FIQ, SMV2VPlasticFloat32Definition>(table, start, room, data)?
                        .map(|(page, end, bytes)| (SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(page)), end, bytes))
                }
            };
            let Some((page, end, bytes)) = read else {
                break;
            };
            bundles.push(ReadOutPage { total: table.number_synapses, page });
            room = room.saturating_sub(bytes.saturating_add(size_of::<ReadOutPage<FIQ>>()));
            first = 0;
            if end < total {
                next = end;
                break;
            }
        }
        Ok(ConnectomeReshapeResultantAxonBundleReadOut {
            bundles,
            next: AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(next),
        })
    }
}

/// The synapses of a bundle from `start` on that fit in `room` bytes, where they end and their bytes. None if not one fits
#[allow(clippy::type_complexity)]
fn read_fitting<FIQ: FeagiIndexQuantization, SM: RayonSynapseModel>(
    table: &RayonTableAxonBundleElement<FIQ>,
    start: usize,
    room: usize,
    data: &RayonConnectome<FIQ>,
) -> Result<Option<(VoxelToVoxelInternalPage<SM>, usize, usize)>, ConnectomeReshapeError<FIQ>> {
    let total = table.number_synapses.quant_to_usize();
    let each = size_of::<<SM as SynapseV2VModelDefinition>::SynapseDataInternal>();
    // Synapses without data all fit
    let end = total.min(start.saturating_add(room.checked_div(each).unwrap_or(usize::MAX)));
    if end == start && start < total {
        return Ok(None);
    }
    Ok(Some((read_page::<FIQ, SM>(table, start..end, data)?, end, (end - start) * each)))
}

/// These synapses of a bundle, and what the bundle holds if they end it
fn read_page<FIQ: FeagiIndexQuantization, SM: RayonSynapseModel>(
    table: &RayonTableAxonBundleElement<FIQ>,
    synapses: Range<usize>,
    data: &RayonConnectome<FIQ>,
) -> Result<VoxelToVoxelInternalPage<SM>, ConnectomeReshapeError<FIQ>> {
    let end = synapses.end;
    let start = table.model_synapse_quant_start.quant_to_usize();
    let range = SynapseModelSynapseQuantIndex::quant_from_usize_unchecked(start + synapses.start)
        ..SynapseModelSynapseQuantIndex::quant_from_usize_unchecked(start + end);
    let synapses = SM::synapses(&data.synapse_model_data).subslice(range).map_err(|_| ConnectomeReshapeError::UnknownFailure)?;
    let axon_bundle = if end == table.number_synapses.quant_to_usize() {
        let bundles = SM::axon_bundles(&data.axon_bundle_model_data);
        let element = bundles.get(table.model_axon_bundle_quant_start).ok_or(ConnectomeReshapeError::UnknownFailure)?;
        Some(element.internal.clone())
    } else {
        None
    };
    Ok(VoxelToVoxelInternalPage {
        synapses: synapses.iter().map(|synapse| synapse.internal.clone()).collect(),
        axon_bundle,
    })
}

//endregion
