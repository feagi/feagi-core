use crate::parallel_burst_engines::rayon_engine::connectome::{RayonConnectome, RayonNeuronModel};
use crate::parallel_burst_engines::rayon_engine::memory_limit::bytes_per_spike_train;
use burst_basis::connectome_editing::{
    ConnectomeAllocator, ConnectomeEditCheckAxonBundleRemoval, ConnectomeEditCheckRemovals, ConnectomeEditResultantCheckAxonBundleRemoval, ConnectomeEditResultantCheckRemovals, ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditNothing,
    ConnectomeEditQueryLearnedMapping, ConnectomeEditQueryMetrics, ConnectomeEditResultantCorticalAreaProperties, ConnectomeEditResultantQueryLearnedMapping, ConnectomeEditResultantNothing,
    ConnectomeEditResultantQueryMetrics, ConnectomeEditResultantTimeBudget, ConnectomeEditStep, ConnectomeEditTimeBudget,
};
use connectome_basis::neuron_layout::{NeuronLayoutOf, NeuronLayoutParameters};
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{
    EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex,
};
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantEnum;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantEnum;
use connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VDefinition;
use connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, EngineSynapseIndex, SynapseModelAxonBundleQuantIndex};
use core::ops::Range;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::parallel_burst_engines::rayon_engine::leak_regulation;
use feagi_basis::quantization::quantizable::{DecimalQuantizationLevel, QuantizedDecimalTrait};

pub struct RayonConnectomeAllocator<FIQ: FeagiIndexQuantization> {
    phase_2_unit_free_slots: Vec<(
        EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
        EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
    )>,

    pub(super) cortical_areas: Vec<Option<CorticalAreaDetails<FIQ>>>,
    engine_cortical_area_indexes_free: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,

    /// Free neuron level ranges (start, end) per neuron model / quant
    neuron_model_free_slots: Vec<(
        NMKind,
        Vec<(
            NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>,
            NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>,
        )>,
    )>,
    /// Free cortical level slots per neuron model / quant
    cortical_model_free_slots: Vec<(NMKind, Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>)>,

    /// Indexed by engine axon bundle index
    pub(super) axon_bundles: Vec<Option<AxonBundleDetails<FIQ>>>,
    /// Axon bundle slots of removed ones, which a new one takes before it adds a slot
    axon_bundle_indexes_free: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
    /// The same in the axon bundle data of each synapse model: the multiplier, then the plastic one
    axon_bundle_model_free_multiplier: Vec<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>>,
    axon_bundle_model_free_plastic: Vec<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>>,
    /// Free neuron input slots per membrane potential quantization, in order and never touching
    pub(super) input_slots_free: Vec<(DecimalQuantizationLevel, Vec<Range<usize>>)>,
    /// The most bytes the arrays of the engine may hold. Adding an area, adding a mapping and resizing refuse before they would pass it
    most_bytes: u64,
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// An allocator of an engine that may hold `most_bytes` in its arrays
    pub(super) fn with_most_bytes(most_bytes: u64) -> Self {
        Self { most_bytes, ..Self::default() }
    }

    pub(super) fn most_bytes(&self) -> u64 {
        self.most_bytes
    }

    #[cfg(test)]
    pub(super) fn set_most_bytes(&mut self, most_bytes: u64) {
        self.most_bytes = most_bytes;
    }

    pub fn get_cortical_details_mut(
        &mut self,
        index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> Option<&mut CorticalAreaDetails<FIQ>> {
        let u = index.quant_to_usize();

        if let Some(maybe_area) = self.cortical_areas.get_mut(index.quant_to_usize()) {
            return maybe_area.as_mut();
        }
        None
    }
}

/// Slots that removing areas and axon bundles frees. Nothing here moves anything: the slots of areas, of their data in a neuron model
/// and of axon bundles stay where they are, and the next one added takes them
#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// The axon bundle slot the next axon bundle takes, if one is free
    pub(super) fn next_free_axon_bundle(&self) -> Option<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>> {
        self.axon_bundle_indexes_free.last().copied()
    }

    pub(super) fn take_free_axon_bundle(&mut self) -> Option<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>> {
        self.axon_bundle_indexes_free.pop()
    }

    pub(super) fn give_free_axon_bundle(&mut self, index: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>) {
        self.axon_bundle_indexes_free.push(index);
    }

    fn free_model_bundles(&mut self, definition: SMV2VDefinition) -> &mut Vec<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>> {
        match definition {
            SMV2VDefinition::Multiplier(_) => &mut self.axon_bundle_model_free_multiplier,
            SMV2VDefinition::Plastic(_) => &mut self.axon_bundle_model_free_plastic,
        }
    }

    pub(super) fn take_free_model_bundle(&mut self, definition: SMV2VDefinition) -> Option<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>> {
        self.free_model_bundles(definition).pop()
    }

    pub(super) fn give_free_model_bundle(&mut self, definition: SMV2VDefinition, index: SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>) {
        self.free_model_bundles(definition).push(index);
    }

    /// If a new area takes a slot of a removed one, and so adds nothing to the table of areas
    pub(super) fn has_free_area_slot(&self) -> bool {
        !self.engine_cortical_area_indexes_free.is_empty()
    }

    /// The same for its data in neuron model `kind`
    pub(super) fn has_free_model_area_slot(&self, kind: NMKind) -> bool {
        self.cortical_model_free_slots.iter().any(|(known, free)| *known == kind && !free.is_empty())
    }

    /// The same for its data in a synapse model
    pub(super) fn has_free_model_bundle_slot(&self, definition: SMV2VDefinition) -> bool {
        match definition {
            SMV2VDefinition::Multiplier(_) => !self.axon_bundle_model_free_multiplier.is_empty(),
            SMV2VDefinition::Plastic(_) => !self.axon_bundle_model_free_plastic.is_empty(),
        }
    }

    /// Frees the slot of an area, and its slot among the cortical level data of its neuron model
    pub(super) fn give_free_area(
        &mut self,
        index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        kind: NMKind,
        model_slot: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) {
        self.engine_cortical_area_indexes_free.push(index);
        match self.cortical_model_free_slots.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, free)) => free.push(model_slot),
            None => self.cortical_model_free_slots.push((kind, vec![model_slot])),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> Default for RayonConnectomeAllocator<FIQ> {
    fn default() -> Self {
        Self {
            phase_2_unit_free_slots: vec![],
            cortical_areas: Vec::default(),
            engine_cortical_area_indexes_free: vec![],
            neuron_model_free_slots: vec![],
            cortical_model_free_slots: vec![],
            axon_bundles: vec![],
            axon_bundle_indexes_free: vec![],
            axon_bundle_model_free_multiplier: vec![],
            axon_bundle_model_free_plastic: vec![],
            input_slots_free: vec![],
            most_bytes: crate::parallel_burst_engines::rayon_engine::DEFAULT_MOST_BYTES,
        }
    }
}

//region SubStructs

#[derive(Default)]
struct NeuronModelCorticalQuantFreeSlots<FIQ: FeagiIndexQuantization> {
    pub exclusive_death_float_16: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub exclusive_death_bfloat_16: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub exclusive_death_float_32: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub exclusive_death_float_64: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub exclusive_power_float_16: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub exclusive_power_bfloat_16: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub exclusive_power_float_32: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub exclusive_power_float_64: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub feagi_simple_32_bit: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub feagi_advanced_32_bit: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub feagi_legacy_32_bit: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    pub memory_fire_hashing_32_bit: Vec<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

pub(super) struct CorticalAreaDetails<FIQ: FeagiIndexQuantization> {
    pub cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub neuron_model: NMKind,
    pub neuron_model_cortical_level_data_index: Option<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
    /// Anything new that holds the place of a neuron or of a synapse, in the engine or in a neuron or synapse model, has to be moved in
    /// `area_removal.rs` when an area goes, or it points to the wrong neuron afterwards
    pub occupied_phase_2_engine_neuron_slots: (
        EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
        EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
    ),
    pub occupied_model_neuron_slots: (
        NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>,
        NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>,
    ),
    /// Every axon bundle with this area as its destination, in the order they were added
    pub incoming_axon_bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
    /// Every axon bundle with this area as its source, in the order they were added
    pub outgoing_axon_bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
    /// The input slots of all neurons of this area, within those of its membrane potential
    /// quantization. One for every synapse of the incoming axon bundles
    pub occupied_input_slots: Range<usize>,
    /// The delay of each learned mapping into this area, in order. Each takes one input slot of every neuron, ahead of those of the
    /// synapses: slot `k` of a neuron is that of entry `k`
    pub learned_incoming: Vec<SynapticDelay>,
    // TODO add other info like ranges of where data is stored
}

/// What is needed to find which neurons the synapses of an axon bundle connect. The mapper gives these
/// again whenever needed, instead of storing any counts
pub(super) struct AxonBundleDetails<FIQ: FeagiIndexQuantization> {
    pub mapper: ConnectivityRuleMapperEnum<FIQ>,
    /// The synapses are stored one after another from here, in the order of the mapper
    pub engine_synapse_start: EngineSynapseIndex<FIQ::SynapseIndexCountQuant>,
    pub delay: SynapticDelay,
}

//endregion

//region Inplace Handling

impl<FIQ: FeagiIndexQuantization> ConnectomeAllocator<FIQ, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {}

/// https://www.youtube.com/watch?v=_-01zszGLV8
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditNothing, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditNothing,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditNothing as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantNothing)
    }
}

/// Answers with what the engine has measured. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMetrics, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryMetrics,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryMetrics as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let mut metrics = data.measurements.metrics;
        metrics.learned_mappings_filled = data.learned_mappings.filled_total();
        Ok(ConnectomeEditResultantQueryMetrics(metrics))
    }
}

/// Answers what one learned mapping holds. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryLearnedMapping<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryLearnedMapping<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditQueryLearnedMapping<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantQueryLearnedMapping(data.learned_mappings.report_of(edit.source, edit.destination)))
    }
}

/// Answers if removing an area would be refused. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditCheckRemovals<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditCheckRemovals<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditCheckRemovals<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        #[cfg(feature = "allow-reshape-edits")]
        let refusal = self.removal_refusal(&edit.area, data);
        // Areas can only be added by reshaping, so without it there are none
        #[cfg(not(feature = "allow-reshape-edits"))]
        let refusal = {
            let _ = (&edit, &data);
            Some(burst_basis::connectome_editing::CorticalAreaRemovalRefusal::AreaMissing)
        };
        Ok(ConnectomeEditResultantCheckRemovals(refusal))
    }
}

/// Answers if removing an axon bundle would be refused. Changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditCheckAxonBundleRemoval<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditCheckAxonBundleRemoval<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditCheckAxonBundleRemoval<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        #[cfg(feature = "allow-reshape-edits")]
        let refusal = self.bundle_removal_refusal(&edit.bundle, data);
        // Axon bundles can only be added by reshaping, so without it there are none
        #[cfg(not(feature = "allow-reshape-edits"))]
        let refusal = {
            let _ = (&edit, &data);
            Some(burst_basis::connectome_editing::AxonBundleRemovalRefusal::Missing)
        };
        Ok(ConnectomeEditResultantCheckAxonBundleRemoval(refusal))
    }
}

/// Sets how long a burst may take
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditTimeBudget, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditTimeBudget,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditTimeBudget as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        data.measurements.set_time_budget(edit.0);
        Ok(ConnectomeEditResultantTimeBudget)
    }
}

/// Edit Cortical Area Cortical Level Properties
impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditCorticalAreaProperties<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditCorticalAreaProperties<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditCorticalAreaProperties<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let Some(details) = self.get_cortical_details_mut(&edit.engine_cortical_index) else {
            return Err(ConnectomeEditError::InvalidCorticalAreaIndex(edit.engine_cortical_index));
        };
        if details.neuron_model != edit.new_properties.kind() {
            return Err(ConnectomeEditError::MismatchedNeuronModel(edit.engine_cortical_index));
        }

        match edit.new_properties {
            NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::BFloat16(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float16(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float32(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float64(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::BFloat16(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float16(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float64(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(p)) => {
                // Checked first, so nothing changes if the leak settings of the area refuse the new leak coefficient
                let new_leak = p.cortical_properties.leak_coefficient.quant_to_f32();
                data.leak_regulation.check_new_leak(edit.engine_cortical_index.quant_to_usize(), new_leak).map_err(|_| {
                    ConnectomeEditError::GeneralEngineFailure("The leak coefficient does not fit the leak settings of the area", false)
                })?;
                self.set_cortical_properties(&edit.engine_cortical_index, p, data)
                    .map(|()| leak_regulation::after_property_edit(data, &self.cortical_areas))
            }
            NMEnum::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(p)) => self.set_cortical_properties(&edit.engine_cortical_index, p, data),
            NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(p)) => {
                let temporal_depth = p.cortical_properties.temporal_depth;
                self.set_cortical_properties(&edit.engine_cortical_index, p, data)
                    .map(|()| data.memory_areas.after_property_edit(&mut data.firing, edit.engine_cortical_index, temporal_depth))
            }
        }?;
        Ok(ConnectomeEditResultantCorticalAreaProperties {
            engine_cortical_index: edit.engine_cortical_index,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Overwrites the cortical level properties of an area, along with everything derived from them.
    /// The area must be of neuron model `NM`
    fn set_cortical_properties<NM: RayonNeuronModel>(
        &mut self,
        index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        new: NeuronModelEditableCorticalProperties<NM>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeEditError<FIQ>> {
        let missing = || ConnectomeEditError::GeneralEngineFailure("Data of an existing cortical area is missing!", true);
        let details = self.get_cortical_details_mut(index).ok_or_else(missing)?;
        let cortical_data_index = details.neuron_model_cortical_level_data_index.ok_or_else(missing)?;
        let (engine_start, engine_end) = details.occupied_phase_2_engine_neuron_slots;
        let (model_start, model_end) = details.occupied_model_neuron_slots;

        // Checked before the first change: spike trains as long as the neuron model now looks back. Shorter ones are
        // kept as they are until the genome is loaded again
        let spike_train_bursts = NM::spike_train_bursts(&new.cortical_properties);
        let kept_bursts = data.firing.spike_train_bursts(index);
        if spike_train_bursts > kept_bursts {
            let neurons = engine_end.quant_to_usize() - engine_start.quant_to_usize();
            let needed = data.estimate_held().items(neurons, bytes_per_spike_train(spike_train_bursts) - bytes_per_spike_train(kept_bursts));
            if !needed.fits(self.most_bytes()) {
                return Err(ConnectomeEditError::GeneralEngineFailure("Spike trains this long would go over the memory limit", false));
            }
        }

        let table = data.table_cortical.cortical_lookups.get_mut(*index).ok_or_else(missing)?;
        let layout = <NeuronLayoutOf<FIQ, NM> as NeuronLayoutParameters<FIQ>>::ref_from_enum(&table.neuron_layout_enum)
            .ok_or_else(missing)?
            .clone();

        // The psp flags are mirrored per neuron. The other flags are left as they were
        let universal = &new.universal_properties;
        table.cortical_flags.set_property_is_psp_uniform(universal.is_psp_uniform);
        table.cortical_flags.set_property_is_psp_using_neuron_potential(universal.is_psp_using_neuron_potential);
        let mut neuron_flags = data
            .phase_2_neuron_dynamics
            .neuron_flags
            .subslice_mut(engine_start..engine_end)
            .map_err(|_| missing())?;
        for flags in neuron_flags.iter_mut() {
            flags.set_property_is_psp_uniform(universal.is_psp_uniform);
            flags.set_property_is_psp_using_neuron_potential(universal.is_psp_using_neuron_potential);
        }

        let collections = NM::collections_mut(data);
        let element = collections.cortical.get_mut(cortical_data_index).ok_or_else(missing)?;

        // Touches every neuron, so only done if needed
        if element.variance != new.cortical_variance {
            let mut neurons = collections.neurons.subslice_mut(model_start..model_end).map_err(|_| missing())?;
            for (neuron, neuron_data) in neurons.iter_mut().enumerate() {
                let local_index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron);
                neuron_data.variance = NM::generate_neuron_variance::<FIQ>(&local_index, &layout, &new.cortical_variance);
            }
        }

        element.scratch = NM::generate_cortical_scratch::<FIQ>(&layout, &new.cortical_properties, &element.internal);
        element.cortical_level_psp = new.universal_properties.cortical_level_psp;
        element.properties = new.cortical_properties;
        element.variance = new.cortical_variance;
        if spike_train_bursts > kept_bursts {
            data.firing
                .keep_spike_trains(*index, engine_end.quant_to_usize() - engine_start.quant_to_usize(), spike_train_bursts);
        }
        Ok(())
    }
}

//endregion

//region ReShaping

#[cfg(feature = "allow-reshape-edits")]
mod reshaping {
    use super::CorticalAreaDetails;
    use super::RayonConnectomeAllocator;
    use crate::parallel_burst_engines::rayon_engine::firing::{NeuronGroupIndex, RayonFiring};
    use crate::parallel_burst_engines::rayon_engine::memory_limit::bytes_per_spike_train;
    use crate::parallel_burst_engines::rayon_engine::connectome::{
        RayonConnectome, RayonDataCorticalModelElement, RayonDataNeuronModelElement, RayonNeuronModel, RayonTableCorticalElement,
    };
    use crate::shared_structs::{CorticalAreaUbiquitousFlags, InverseOutgoingConnectionCount, NeuronInputSlots, PerNeuronUbiquitousFlags};
    use connectome_basis::leak_regulation::LeakRegulationIndex;
    use connectome_basis::modulation::{MemoryModulationIndex, NeuronModulationIndex};
    use burst_basis::connectome_reshaping::{
        ConnectomeReshapeError, ConnectomeReshapeResultantCorticalAreaAdd, ConnectomeReshapeStep, ConnectomeReshapeStepCorticalAreaAdd,
        ConnectomeReshapeStepHandler, ConnectomeReshapeStepLeakRegulationSet, ConnectomeReshapeStepModulationReplace, ConnectomeReshapingAllocator,
    };
    use connectome_basis::neuron_layout::{NeuronLayoutEnum, NeuronLayoutParameters};
    use connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
    use connectome_basis::neuron_models::model_basis::wrapped_indexing::{
        EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex,
    };
    use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_bfloat_16::NMExclusiveDeathQuantBFloat16;
    use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_16::NMExclusiveDeathQuantFloat16;
    use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_32::NMExclusiveDeathQuantFloat32;
    use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_64::NMExclusiveDeathQuantFloat64;
    use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantEnum;
    use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
    use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
    use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
    use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
    use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
    use connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
    use connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantEnum;
    use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
    use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
    use connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
    use connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantEnum;
    use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
    use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantEnum;
    use crate::parallel_burst_engines::rayon_engine::connectome::RayonVisualizedAreaKind;
    use connectome_basis::visualization::NeuronVisualizationVoxelByteIndex;
    use connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
    use connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
    use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
    use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

    impl<FIQ: FeagiIndexQuantization> ConnectomeReshapingAllocator<FIQ, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {}

    //region Add Cortical Area
    /// Add Cortical Area
    impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalAreaAdd<FIQ>, RayonConnectome<FIQ>>
        for RayonConnectomeAllocator<FIQ>
    {
        async fn handle_reshape(
            &mut self,
            step: ConnectomeReshapeStepCorticalAreaAdd<FIQ>,
            data: &mut RayonConnectome<FIQ>,
        ) -> Result<<ConnectomeReshapeStepCorticalAreaAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
            let kind = step.cortical_area_neurogenesis.kind();
            let model = match step.cortical_area_neurogenesis {
                NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float16(n)) => self.add_model_data::<NMExclusiveDeathQuantFloat16>(n, kind, None, data),
                NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::BFloat16(n)) => self.add_model_data::<NMExclusiveDeathQuantBFloat16>(n, kind, None, data),
                NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float32(n)) => self.add_model_data::<NMExclusiveDeathQuantFloat32>(n, kind, None, data),
                NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float64(n)) => self.add_model_data::<NMExclusiveDeathQuantFloat64>(n, kind, None, data),
                NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float16(n)) => self.add_model_data::<NMExclusivePowerQuantFloat16>(n, kind, None, data),
                NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::BFloat16(n)) => self.add_model_data::<NMExclusivePowerQuantBFloat16>(n, kind, None, data),
                NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(n)) => self.add_model_data::<NMExclusivePowerQuantFloat32>(n, kind, None, data),
                NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float64(n)) => self.add_model_data::<NMExclusivePowerQuantFloat64>(n, kind, None, data),
                NMEnum::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(n)) => {
                    self.add_model_data::<NMFeagiSimpleQuantStandard32Bit>(n, kind, None, data)
                }
                NMEnum::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(n)) => {
                    self.add_model_data::<NMFeagiAdvancedQuantStandard32Bit>(n, kind, None, data)
                }
                NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(n)) => {
                    self.add_model_data::<NMFeagiLegacyQuantStandard32Bit>(n, kind, None, data)
                }
                NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(n)) => {
                    self.add_model_data::<NMMemoryFireHashingQuantStandard32Bit>(n, kind, None, data)
                }
            }?;

            // Starting over with the first area of a genome makes its first burst the same one for what is left
            // to chance, however many ran before. The worker runs no bursts until all of the genome is loaded. The measurements share
            // that count, so they start over with it, and nothing else may set it back
            if self.cortical_areas.iter().all(Option::is_none) {
                data.measurements.start_over();
                // What happened before belongs to no neuron of it
                data.memory_areas = Default::default();
                data.learned_mappings = Default::default();
                data.delayed_inputs = Default::default();
                data.firing = Default::default();
            }

            // Engine neuron slots, reusing a free range if one fits
            let engine_slot = take_first_fit(&mut self.phase_2_unit_free_slots, model.neuron_count);
            let reused_cortical_index = self.engine_cortical_area_indexes_free.pop();
            let new_cortical_index =
                reused_cortical_index.unwrap_or_else(|| EngineCorticalIndex::quant_from_usize_unchecked(data.table_cortical.cortical_lookups.len()));

            let PlacedNeurons { start: engine_neuron_start, end: engine_neuron_end, first_group, visualization_start: visualization_start_index } =
                Self::place_neurons(new_cortical_index, kind, &model, engine_slot, data)?;
            if model.spike_train_bursts > 0 {
                data.firing
                    .keep_spike_trains(new_cortical_index, model.neuron_count, model.spike_train_bursts);
            }
            let visualization_kind = Self::visualization_kind(kind);
            let mut cortical_flags = CorticalAreaUbiquitousFlags::default();
            cortical_flags.set_property_is_psp_uniform(model.is_psp_uniform);
            cortical_flags.set_property_is_psp_using_neuron_potential(model.is_psp_using_neuron_potential);

            let table = RayonTableCorticalElement {
                neuron_layout_enum: model.neuron_layout_enum,
                engine_neuron_start,
                model_neuron_quant_start: model.neuron_start,
                model_cortical_quant_start: model.cortical_index,
                neuron_model_quant_identifier: kind,
                cortical_flags,
                leak_regulation: LeakRegulationIndex::NONE,
                neuron_modulation: NeuronModulationIndex::NONE,
                memory_modulation: MemoryModulationIndex::NONE,
                delayed_inputs: None,
                first_group,
                visualization_start: (visualization_kind == RayonVisualizedAreaKind::EveryNeuron).then_some(visualization_start_index),
            };
            let details = CorticalAreaDetails {
                cortical_index: new_cortical_index,
                neuron_model: kind,
                neuron_model_cortical_level_data_index: Some(model.cortical_index),
                occupied_phase_2_engine_neuron_slots: (engine_neuron_start, engine_neuron_end),
                occupied_model_neuron_slots: (
                    model.neuron_start,
                    NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(model.neuron_start.quant_to_usize() + model.neuron_count),
                ),
                incoming_axon_bundles: vec![],
                outgoing_axon_bundles: vec![],
                occupied_input_slots: 0..0,
                learned_incoming: vec![],
            };

            match reused_cortical_index {
                Some(index) => {
                    data.table_cortical
                        .cortical_lookups
                        .set(index, table)
                        .ok_or(ConnectomeReshapeError::UnknownFailure)?;
                    *self
                        .cortical_areas
                        .get_mut(index.quant_to_usize())
                        .ok_or(ConnectomeReshapeError::UnknownFailure)? = Some(details);
                }
                None => {
                    data.table_cortical
                        .cortical_lookups
                        .push(table)
                        .map_err(|_| ConnectomeReshapeError::ExceedsIndexQuantization)?;
                    self.cortical_areas.push(Some(details));
                }
            }

            if let NMKind::MemoryFireHashing(_) = kind {
                self.add_memory_area(
                    new_cortical_index,
                    model.cortical_index,
                    engine_neuron_start.quant_to_usize(),
                    model.neuron_start.quant_to_usize(),
                    model.neuron_count,
                    data,
                )?;
            }

            Ok(ConnectomeReshapeResultantCorticalAreaAdd {
                new_cortical_index,
                visualization_start_index,
                visualization_change_counter: data.phase_3_visualization.change_counter(),
            })
        }
    }


    impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
        /// Writes what every neuron of an area has in the engine arrays, at `engine_slot` if given and else at the end, and adds the area to
        /// the visualization. Gives the neurons of the area and where it starts in the visualization
        pub(in crate::parallel_burst_engines::rayon_engine) fn place_neurons(
            cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
            kind: NMKind,
            model: &AddedModelData<FIQ>,
            engine_slot: Option<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>,
            data: &mut RayonConnectome<FIQ>,
        ) -> Result<PlacedNeurons<FIQ>, ConnectomeReshapeError<FIQ>> {
        let engine_neuron_start = write_or_extend(
                &mut data.phase_2_neuron_dynamics.neuron_indexes_dynamics,
                engine_slot,
                core::iter::repeat_n(cortical_index, model.neuron_count),
            )?;
            let engine_neuron_end = EngineNeuronIndex::quant_from_usize_unchecked(engine_neuron_start.quant_to_usize() + model.neuron_count);

            // The psp properties are stored at both the cortical and neuron level
            let mut neuron_flags = PerNeuronUbiquitousFlags::default();
            neuron_flags.set_property_is_psp_uniform(model.is_psp_uniform);
            neuron_flags.set_property_is_psp_using_neuron_potential(model.is_psp_using_neuron_potential);
            let flags_start = write_or_extend(
                &mut data.phase_2_neuron_dynamics.neuron_flags,
                engine_slot,
                core::iter::repeat_n(neuron_flags, model.neuron_count),
            )?;
            // No mapping can enter a new area yet
            let inputs_start = write_or_extend(
                &mut data.phase_6_consolidator_dynamics.neuron_inputs,
                engine_slot,
                core::iter::repeat_n(NeuronInputSlots::NONE, model.neuron_count),
            )?;
            if flags_start != engine_neuron_start || inputs_start != engine_neuron_start {
                return Err(ConnectomeReshapeError::UnknownFailure);
            }

            let first_group = data
                .firing
                .add_area(cortical_index, engine_neuron_start..engine_neuron_end)
                .ok_or(ConnectomeReshapeError::ExceedsIndexQuantization)?;
            let visualization_start_index = data
                .phase_3_visualization
                .add_area(cortical_index, first_group, model.neuron_count, Self::visualization_kind(kind))
                .ok_or(ConnectomeReshapeError::ExceedsIndexQuantization)?;

            Ok(PlacedNeurons { start: engine_neuron_start, end: engine_neuron_end, first_group, visualization_start: visualization_start_index })
        }

        /// What the visualization shows of an area of this neuron model
        pub(in crate::parallel_burst_engines::rayon_engine) fn visualization_kind(kind: NMKind) -> RayonVisualizedAreaKind {
            match kind {
                NMKind::MemoryFireHashing(_) => RayonVisualizedAreaKind::AnyNeuron,
                _ => RayonVisualizedAreaKind::EveryNeuron,
            }
        }
    }

    /// Where the neurons of an area are in the engine and in the visualization
    pub(in crate::parallel_burst_engines::rayon_engine) struct PlacedNeurons<FIQ: FeagiIndexQuantization> {
        pub(in crate::parallel_burst_engines::rayon_engine) start: EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
        pub(in crate::parallel_burst_engines::rayon_engine) end: EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
        /// The first of its groups in the firing phase
        pub(in crate::parallel_burst_engines::rayon_engine) first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
        pub(in crate::parallel_burst_engines::rayon_engine) visualization_start: NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>,
    }

    /// Where the neuron model data of a newly added cortical area was placed
    pub(in crate::parallel_burst_engines::rayon_engine) struct AddedModelData<FIQ: FeagiIndexQuantization> {
        pub(in crate::parallel_burst_engines::rayon_engine) neuron_layout_enum: NeuronLayoutEnum<FIQ>,
        pub(in crate::parallel_burst_engines::rayon_engine) neuron_count: usize,
        pub(in crate::parallel_burst_engines::rayon_engine) neuron_start: NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>,
        pub(in crate::parallel_burst_engines::rayon_engine) cortical_index: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
        pub(in crate::parallel_burst_engines::rayon_engine) is_psp_uniform: bool,
        pub(in crate::parallel_burst_engines::rayon_engine) is_psp_using_neuron_potential: bool,
        /// How far back its neuron model looks at its own fires, 0 for not at all
        pub(in crate::parallel_burst_engines::rayon_engine) spike_train_bursts: usize,
    }

    impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
        /// `cortical_slot` is the slot among the cortical level data of the neuron model that an area already has, which a resize keeps.
        /// With one, the neurons go to the end and the memory limit is not asked, as the resize has asked it for the whole step
        pub(in crate::parallel_burst_engines::rayon_engine) fn add_model_data<NM: RayonNeuronModel>(
            &mut self,
            neurogenesis: NeurogenesisStorageOrGenerator<FIQ, NM>,
            kind: NMKind,
            cortical_slot: Option<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
            data: &mut RayonConnectome<FIQ>,
        ) -> Result<AddedModelData<FIQ>, ConnectomeReshapeError<FIQ>> {
            match neurogenesis {
                NeurogenesisStorageOrGenerator::Storage(storage) => self.add_model_data_from_method::<NM, _>(storage, kind, cortical_slot, data),
                NeurogenesisStorageOrGenerator::Generator(generator) => self.add_model_data_from_method::<NM, _>(generator, kind, cortical_slot, data),
            }
        }

        /// Writes the neuron and cortical level data of a new cortical area, reusing free slots of
        /// its neuron model if any fit
        fn add_model_data_from_method<NM: RayonNeuronModel, M: NeurogenesisMethod<FIQ, NM>>(
            &mut self,
            method: M,
            kind: NMKind,
            cortical_slot: Option<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>>,
            data: &mut RayonConnectome<FIQ>,
        ) -> Result<AddedModelData<FIQ>, ConnectomeReshapeError<FIQ>> {
            let layout = method.get_neuron_layout().clone();
            method.check_against_layout(&layout).map_err(|_| ConnectomeReshapeError::UnknownFailure)?; // TODO validation error variant
            let neuron_count = layout.get_number_neurons_to_allocate_for().quant_to_usize();
            // Before the first change. A slot of a removed area is reused, so it adds nothing to the tables
            if cortical_slot.is_none() {
                let visualization_kind = Self::visualization_kind(kind);
                let mut needed = data
                    .estimate_held()
                    .items(neuron_count, crate::parallel_burst_engines::rayon_engine::memory_limit::bytes_per_neuron::<FIQ, NM>())
                    .items(neuron_count, bytes_per_spike_train(NM::spike_train_bursts(method.get_model_cortical_properties())))
                    .bytes(RayonFiring::<FIQ>::bytes_of_groups(neuron_count))
                    .bytes(crate::parallel_burst_engines::rayon_engine::connectome::RayonPhase3Visualization::<FIQ>::bytes_of_area(neuron_count, visualization_kind));
                if !self.has_free_area_slot() {
                    needed = needed.bytes(crate::parallel_burst_engines::rayon_engine::memory_limit::bytes_of_cortical_table_element::<FIQ>());
                }
                if !self.has_free_model_area_slot(kind) {
                    needed = needed.bytes(core::mem::size_of::<RayonDataCorticalModelElement<NM>>());
                }
                needed.check::<FIQ>(self.most_bytes())?;
            }
            let cortical_variance = method.get_model_cortical_variance().clone();
            let universal_properties = method.get_universal_cortical_properties().clone();
            let collections = NM::collections_mut(data);

            // Neuron level data. Neuron data and potentials share quant indexes, so both use the same slot
            let neuron_slot = match cortical_slot {
                Some(_) => None,
                None => take_first_fit(free_list_for(&mut self.neuron_model_free_slots, kind), neuron_count),
            };
            let neuron_elements = (0..neuron_count).map(|neuron| {
                let local_index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron);
                let (internal, scratch) = method.spawn_neuron_data_at(&layout, &local_index);
                let variance = NM::generate_neuron_variance::<FIQ>(&local_index, &layout, &cortical_variance);
                RayonDataNeuronModelElement {
                    internal,
                    scratch,
                    variance,
                    inversed_outgoing_connection_count: InverseOutgoingConnectionCount::QUANT_ONE,
                }
            });
            let neuron_start = write_or_extend(collections.neurons, neuron_slot, neuron_elements)?;
            let potential_start = write_or_extend(
                collections.potentials,
                neuron_slot,
                core::iter::repeat_n(CorticalAreaNeuronPotential::QUANT_ZERO, neuron_count),
            )?;
            if potential_start != neuron_start {
                return Err(ConnectomeReshapeError::UnknownFailure);
            }

            // Cortical level data
            let spike_train_bursts = NM::spike_train_bursts(method.get_model_cortical_properties());
            let (properties, internal) = method.into_model_cortical_data();
            let scratch = NM::generate_cortical_scratch::<FIQ>(&layout, &properties, &internal);
            let element = RayonDataCorticalModelElement {
                properties,
                internal,
                scratch,
                variance: cortical_variance,
                cortical_level_psp: universal_properties.cortical_level_psp,
            };
            let reused_slot = match cortical_slot {
                Some(slot) => Some(slot),
                None => free_list_for(&mut self.cortical_model_free_slots, kind).pop(),
            };
            let cortical_index = match reused_slot {
                Some(index) => {
                    collections.cortical.set(index, element).ok_or(ConnectomeReshapeError::UnknownFailure)?;
                    index
                }
                None => collections
                    .cortical
                    .push(element)
                    .map_err(|_| ConnectomeReshapeError::ExceedsIndexQuantization)?,
            };

            Ok(AddedModelData {
                neuron_layout_enum: layout.into_enum(),
                neuron_count,
                neuron_start,
                cortical_index,
                is_psp_uniform: universal_properties.is_psp_uniform,
                is_psp_using_neuron_potential: universal_properties.is_psp_using_neuron_potential,
                spike_train_bursts,
            })
        }
    }

    /// The free list of the given neuron model / quant, created empty if missing
    fn free_list_for<T>(lists: &mut Vec<(NMKind, Vec<T>)>, kind: NMKind) -> &mut Vec<T> {
        let position = match lists.iter().position(|(k, _)| *k == kind) {
            Some(position) => position,
            None => {
                lists.push((kind, Vec::new()));
                lists.len() - 1
            }
        };
        &mut lists[position].1
    }

    /// Takes `count` slots from the first free range (start, end) large enough, returning its start
    fn take_first_fit<Q: QuantizedUnsignedIntegerTrait>(free: &mut Vec<(Q, Q)>, count: usize) -> Option<Q> {
        if count == 0 {
            return None;
        }
        let position = free
            .iter()
            .position(|(start, end)| end.quant_to_usize() - start.quant_to_usize() >= count)?;
        let (start, end) = free[position];
        let new_start = start.quant_to_usize() + count;
        if new_start == end.quant_to_usize() {
            free.swap_remove(position);
        } else {
            free[position].0 = Q::quant_from_usize_unchecked(new_start);
        }
        Some(start)
    }

    /// Writes `values` from `slot` onward if given, otherwise appends them. Returns where they start
    fn write_or_extend<FIQ: FeagiIndexQuantization, QI: QuantizedUnsignedIntegerTrait, D>(
        vector: &mut QuantIndexedVector<QI, D>,
        slot: Option<QI>,
        values: impl Iterator<Item = D>,
    ) -> Result<QI, ConnectomeReshapeError<FIQ>> {
        match slot {
            Some(start) => {
                for (offset, value) in values.enumerate() {
                    vector
                        .set(QI::quant_from_usize_unchecked(start.quant_to_usize() + offset), value)
                        .ok_or(ConnectomeReshapeError::UnknownFailure)?;
                }
                Ok(start)
            }
            None => vector
                .extend(values)
                .map(|range| range.start)
                .map_err(|_| ConnectomeReshapeError::ExceedsIndexQuantization),
        }
    }
    //endregion

    /// Replace Modulators. The plan, its checks and its changes are in `modulation`
    impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepModulationReplace<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
        async fn handle_reshape(
            &mut self,
            step: ConnectomeReshapeStepModulationReplace<FIQ>,
            data: &mut RayonConnectome<FIQ>,
        ) -> Result<<ConnectomeReshapeStepModulationReplace<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
            crate::parallel_burst_engines::rayon_engine::modulation::replace(&self.cortical_areas, &self.axon_bundles, step, data)
        }
    }

    /// Set the leak of an area. The settings, their checks and their changes are in `leak_regulation`
    impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepLeakRegulationSet<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
        async fn handle_reshape(
            &mut self,
            step: ConnectomeReshapeStepLeakRegulationSet<FIQ>,
            data: &mut RayonConnectome<FIQ>,
        ) -> Result<<ConnectomeReshapeStepLeakRegulationSet<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
            crate::parallel_burst_engines::rayon_engine::leak_regulation::set(&self.cortical_areas, step, data)
        }
    }

    // Adding mappings is in `mapping_allocator`
}

//endregion

//endregion
