//! Resizing a cortical area: new neurons at the end of the arrays, and new synapses for every axon bundle that enters or leaves it. It is
//! made of the functions that remove and add. The area keeps its index and every axon bundle keeps its index and its place in the lists of
//! both its areas, as the order of inputs decides the last digit of a sum

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::{
    with_neuron_model, RayonConnectome, RayonNeuronModel, RayonPhase3Visualization, RayonSynapseModel, RayonVisualizedAreaKind,
};
use crate::parallel_burst_engines::rayon_engine::firing::RayonFiring;
use crate::parallel_burst_engines::rayon_engine::mapping_allocator::{bytes_of_new_rings, Endpoint, fits, give_back, number_neurons, take_first_fit_or_end, needs_dynamics};
use crate::parallel_burst_engines::rayon_engine::memory_limit::{
    bytes_per_input_slot, bytes_per_neuron, bytes_per_spike_train, bytes_per_synapse, Estimate,
};
use burst_basis::connectome_editing::CorticalAreaRemovalRefusal;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantCorticalAreaResize, ConnectomeReshapeResultantVisualizationMoved, ConnectomeReshapeStep,
    ConnectomeReshapeStepCorticalAreaResize, ConnectomeReshapeStepHandler,
};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_layout::{NeuronLayoutOf, NeuronLayoutParameters};
use connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelNeuronQuantIndex};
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
use connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::{SMV2VData, SMV2VDefinition};
use connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, SynapseModelAxonBundleQuantIndex, SynapseV2VModelDefinition};
use connectome_basis::visualization::NeuronVisualizationVoxelByteIndex;
use core::ops::Range;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::quantization::quantizable::DecimalQuantizationLevel;

type Bundle<FIQ> = EngineAxonBundleIndex<<FIQ as FeagiIndexQuantization>::AxonBundleIndexCountQuant>;
type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Mapping<FIQ> = SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>;
type ResizeMappings<FIQ> = Vec<(Bundle<FIQ>, Mapping<FIQ>, SynapticDelay)>;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalAreaResize<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepCorticalAreaResize<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepCorticalAreaResize<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let ConnectomeReshapeStepCorticalAreaResize { area, cortical_area_neurogenesis, mappings } = step;
        let kind = cortical_area_neurogenesis.kind();
        let moved = match cortical_area_neurogenesis {
            NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float16(n)) => self.resize::<NMExclusiveDeathQuantFloat16>(area, kind, n, mappings, data),
            NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::BFloat16(n)) => self.resize::<NMExclusiveDeathQuantBFloat16>(area, kind, n, mappings, data),
            NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float32(n)) => self.resize::<NMExclusiveDeathQuantFloat32>(area, kind, n, mappings, data),
            NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::Float64(n)) => self.resize::<NMExclusiveDeathQuantFloat64>(area, kind, n, mappings, data),
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float16(n)) => self.resize::<NMExclusivePowerQuantFloat16>(area, kind, n, mappings, data),
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::BFloat16(n)) => self.resize::<NMExclusivePowerQuantBFloat16>(area, kind, n, mappings, data),
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(n)) => self.resize::<NMExclusivePowerQuantFloat32>(area, kind, n, mappings, data),
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float64(n)) => self.resize::<NMExclusivePowerQuantFloat64>(area, kind, n, mappings, data),
            NMEnum::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(n)) => self.resize::<NMFeagiSimpleQuantStandard32Bit>(area, kind, n, mappings, data),
            NMEnum::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(n)) => self.resize::<NMFeagiAdvancedQuantStandard32Bit>(area, kind, n, mappings, data),
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(n)) => self.resize::<NMFeagiLegacyQuantStandard32Bit>(area, kind, n, mappings, data),
            NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(n)) => {
                self.resize::<NMMemoryFireHashingQuantStandard32Bit>(area, kind, n, mappings, data)
            }
        }?;
        Ok(ConnectomeReshapeResultantCorticalAreaResize(moved))
    }
}

//region Looking into what the step carries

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

fn rule_of<FIQ: FeagiIndexQuantization>(mapping: &Mapping<FIQ>) -> &ConnectivityRuleMapperEnum<FIQ> {
    match mapping {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(synaptogenesis)) => synaptogenesis.connectivity_rule(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(synaptogenesis)) => synaptogenesis.connectivity_rule(),
    }
}

fn is_sound<FIQ: FeagiIndexQuantization>(mapping: &Mapping<FIQ>) -> bool {
    match mapping {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(synaptogenesis)) => synaptogenesis.check_against_rule().is_ok(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(synaptogenesis)) => synaptogenesis.check_against_rule().is_ok(),
    }
}

fn definition_of<FIQ: FeagiIndexQuantization>(mapping: &Mapping<FIQ>) -> SMV2VDefinition {
    match mapping {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(_)) => <SMV2VMultiplierFloat32Definition as RayonSynapseModel>::DEFINITION,
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(_)) => <SMV2VPlasticFloat32Definition as RayonSynapseModel>::DEFINITION,
    }
}

/// How many bursts back the mapping reads what its neurons did. 0 if it reads none
fn spike_train_bursts_of<FIQ: FeagiIndexQuantization>(mapping: &Mapping<FIQ>) -> usize {
    match mapping {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(synaptogenesis)) => {
            <SMV2VMultiplierFloat32Definition as RayonSynapseModel>::spike_train_bursts(synaptogenesis.axon_bundle_properties())
        }
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(synaptogenesis)) => {
            <SMV2VPlasticFloat32Definition as RayonSynapseModel>::spike_train_bursts(synaptogenesis.axon_bundle_properties())
        }
    }
}

/// What each synapse of the mapping takes, apart from its input slot, and what its axon bundle takes in the list of dynamics
fn bytes_of<FIQ: FeagiIndexQuantization>(mapping: &Mapping<FIQ>) -> (usize, bool, usize) {
    match mapping {
        SMV2VData::Multiplier(_) => (
            bytes_per_synapse::<FIQ, SMV2VMultiplierFloat32Definition>(),
            needs_dynamics::<SMV2VMultiplierFloat32Definition>(),
            core::mem::size_of::<crate::parallel_burst_engines::rayon_engine::connectome::RayonDataAxonBundleModelElement<SMV2VMultiplierFloat32Definition>>(),
        ),
        SMV2VData::Plastic(_) => (
            bytes_per_synapse::<FIQ, SMV2VPlasticFloat32Definition>(),
            needs_dynamics::<SMV2VPlasticFloat32Definition>(),
            core::mem::size_of::<crate::parallel_burst_engines::rayon_engine::connectome::RayonDataAxonBundleModelElement<SMV2VPlasticFloat32Definition>>(),
        ),
    }
}

/// If two layouts have the same dimensions
fn same_dimensions<FIQ: FeagiIndexQuantization>(first: &NeuronLayoutVoxel<FIQ>, second: &NeuronLayoutVoxel<FIQ>) -> bool {
    let (first, second) = (first.get_cortical_layout_context(), second.get_cortical_layout_context());
    first.as_slice().iter().map(|size| size.quant_to_usize()).eq(second.as_slice().iter().map(|size| size.quant_to_usize()))
}

//endregion

/// The free input slots of one quantization, as they will be once the step has laid out the areas before
struct SlotsAhead {
    level: DecimalQuantizationLevel,
    free: Vec<Range<usize>>,
    length: usize,
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Checks everything, and then resizes. Nothing is changed before the last check
    fn resize<NMK: RayonNeuronModel>(
        &mut self,
        area: Area<FIQ>,
        kind: NMKind,
        neurogenesis: NeurogenesisStorageOrGenerator<FIQ, NMK>,
        mappings: ResizeMappings<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantVisualizationMoved<FIQ>, ConnectomeReshapeError<FIQ>> {
        //region Checks, which change nothing
        if let Some(refusal) = self.removal_refusal(&area, data) {
            return Err(match refusal {
                CorticalAreaRemovalRefusal::AreaMissing => ConnectomeReshapeError::ResizeAreaMissing(area),
                CorticalAreaRemovalRefusal::AreaIsTwin => ConnectomeReshapeError::ResizeAreaFeedsMemory(area),
                CorticalAreaRemovalRefusal::AreaDrivesModulator => ConnectomeReshapeError::ResizeAreaDrivesModulator(area),
                CorticalAreaRemovalRefusal::AreaHasModulatorList => ConnectomeReshapeError::ResizeAreaHasModulatorList(area),
                CorticalAreaRemovalRefusal::BundleHasMappingList => ConnectomeReshapeError::ResizeBundleHasMappingList(area),
            });
        }
        let details = self.area_details(&area)?;
        if details.neuron_model != kind {
            return Err(ConnectomeReshapeError::ResizeOtherNeuronModel(area));
        }
        if matches!(kind, NMKind::MemoryFireHashing(_)) || data.memory_areas.is_source(area) {
            return Err(ConnectomeReshapeError::ResizeAreaFeedsMemory(area));
        }

        // An axon bundle that connects the area to itself is in both lists, and counts once
        let mut bundles = details.incoming_axon_bundles.clone();
        for bundle in &details.outgoing_axon_bundles {
            if !bundles.contains(bundle) {
                bundles.push(*bundle);
            }
        }
        for (place, (bundle, _, _)) in mappings.iter().enumerate() {
            if !bundles.contains(bundle) {
                return Err(ConnectomeReshapeError::ResizeBundleNotOfArea(*bundle));
            }
            if mappings[..place].iter().any(|(named, _, _)| named == bundle) {
                return Err(ConnectomeReshapeError::ResizeBundleNamedTwice(*bundle));
            }
        }
        if let Some(missing) = bundles.iter().find(|bundle| !mappings.iter().any(|(named, _, _)| named == *bundle)) {
            return Err(ConnectomeReshapeError::ResizeBundleMissing(*missing));
        }

        let layout = checked_layout(&neurogenesis).ok_or(ConnectomeReshapeError::ResizeInvalidNeurogenesis(area))?;
        let new_neurons = layout.get_number_neurons_to_allocate_for().quant_to_usize();
        let new_layout = layout.clone().into_enum();
        let old_neurons = number_neurons(details);
        let neurons_elsewhere = data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len() - old_neurons;
        if !fits::<FIQ::NeuronIndexCountQuant>(neurons_elsewhere, new_neurons) {
            return Err(ConnectomeReshapeError::ResizeTooManyNeurons(area));
        }

        // Each mapping must have the layouts of the two areas, the resized one at its new size
        let mut new_pairs: Vec<(Bundle<FIQ>, usize)> = Vec::with_capacity(mappings.len());
        let mut old_synapses = 0usize;
        let mut new_synapses = 0usize;
        for (bundle, mapping, _) in &mappings {
            if !is_sound(mapping) {
                return Err(ConnectomeReshapeError::InvalidSynaptogenesis);
            }
            let table = data.table_axon_bundle.axon_bundle_lookups.get(*bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            let layout_of = |index: Area<FIQ>| -> Option<&NeuronLayoutVoxel<FIQ>> {
                if index == area {
                    new_layout.as_voxel()
                } else {
                    data.table_cortical.cortical_lookups.get(index)?.neuron_layout_enum.as_voxel()
                }
            };
            let rule = rule_of(mapping);
            let fits_layouts = match (layout_of(table.source_cortical_index), layout_of(table.destination_cortical_index)) {
                (Some(source), Some(destination)) => same_dimensions(rule.source_layout(), source) && same_dimensions(rule.destination_layout(), destination),
                _ => false,
            };
            if !fits_layouts {
                return Err(ConnectomeReshapeError::ResizeMapperLayoutDiffers(*bundle));
            }
            let pairs = rule.number_of_neuron_pairs().quant_to_usize();
            new_synapses = new_synapses.checked_add(pairs).ok_or(ConnectomeReshapeError::TooManySynapses)?;
            old_synapses += table.number_synapses.quant_to_usize();
            new_pairs.push((*bundle, pairs));
        }
        let synapses_elsewhere = data.phase_5_synapse_dynamics.synapses.len() - old_synapses;
        if !fits::<FIQ::SynapseIndexCountQuant>(synapses_elsewhere, new_synapses) {
            return Err(ConnectomeReshapeError::TooManySynapses);
        }
        // The visualization loses the area and gets it again at its end
        let old_visualization = RayonPhase3Visualization::<FIQ>::bytes_of_area(old_neurons, RayonVisualizedAreaKind::EveryNeuron);
        let new_visualization = RayonPhase3Visualization::<FIQ>::bytes_of_area(new_neurons, RayonVisualizedAreaKind::EveryNeuron);
        if !RayonPhase3Visualization::<FIQ>::can_hold(data.phase_3_visualization.number_bytes() - old_visualization + new_visualization) {
            return Err(ConnectomeReshapeError::ResizeTooManyNeurons(area));
        }

        // Which areas are laid out again, in the order they are: the area itself, then every other area its axon bundles lead to
        let mut affected = vec![area];
        for bundle in &details.outgoing_axon_bundles {
            let destination = data
                .table_axon_bundle
                .axon_bundle_lookups
                .get(*bundle)
                .ok_or(ConnectomeReshapeError::UnknownFailure)?
                .destination_cortical_index;
            if !affected.contains(&destination) {
                affected.push(destination);
            }
        }

        // The input slots each would take, found as the step will find them: all that is known are the sums of what enters each
        let mut ahead: Vec<SlotsAhead> = Vec::new();
        let mut slot_bytes = Estimate::of(0);
        for destination in &affected {
            let destination_details = self.area_details(destination)?;
            let level = with_neuron_model!(
                destination_details.neuron_model,
                NM => <NM as MembranePotentialQuantization>::MEMBRANE_POTENTIAL_QUANT_LEVEL,
                _ => return Err(ConnectomeReshapeError::UnknownFailure)
            );
            // The learned mappings into an area keep their slots, one for every neuron it will have
            let destination_neurons = if *destination == area { new_neurons } else { number_neurons(destination_details) };
            let mut needed = destination_details.learned_incoming.len().saturating_mul(destination_neurons);
            let mut longest = destination_details.learned_incoming.iter().copied().fold(SynapticDelay::SHORTEST, SynapticDelay::max);
            for bundle in &destination_details.incoming_axon_bundles {
                needed += match new_pairs.iter().find(|(named, _)| named == bundle) {
                    Some((_, pairs)) => *pairs,
                    None => self.bundle_details(bundle)?.mapper.number_of_neuron_pairs().quant_to_usize(),
                };
                // The delay it has once the step is done
                longest = longest.max(match mappings.iter().find(|(named, _, _)| named == bundle) {
                    Some((_, _, delay)) => *delay,
                    None => self.bundle_details(bundle)?.delay,
                });
            }
            let position = match ahead.iter().position(|known| known.level == level) {
                Some(position) => position,
                None => {
                    let free = self.input_slots_free.iter().find(|(known, _)| *known == level).map(|(_, free)| free.clone()).unwrap_or_default();
                    let length = data.neuron_input_slots.len_of(level).ok_or(ConnectomeReshapeError::UnknownFailure)?;
                    ahead.push(SlotsAhead { level, free, length });
                    ahead.len() - 1
                }
            };
            let state = &mut ahead[position];
            give_back(&mut state.free, destination_details.occupied_input_slots.clone());
            let slots = take_first_fit_or_end(&mut state.free, needed, state.length);
            let additional = slots.end.saturating_sub(state.length);
            if !fits::<FIQ::SynapseIndexCountQuant>(state.length, additional) {
                return Err(ConnectomeReshapeError::TooManySynapses);
            }
            state.length += additional;
            slot_bytes = slot_bytes.items(additional, bytes_per_input_slot(level));

            // The rings of the area are laid out again with the longest delay into it, and only get longer. The old ones are still there
            let old_ring = data.delayed_inputs.ring_length_of(data.table_cortical.cortical_lookups.get(*destination).and_then(|table| table.delayed_inputs));
            let ring = if longest > SynapticDelay::SHORTEST { usize::from(longest.bursts()) } else { 0 }.max(old_ring);
            if ring > 1 && !fits::<FIQ::SynapseIndexCountQuant>(destination_neurons.saturating_mul(ring), 0) {
                return Err(ConnectomeReshapeError::ExceedsIndexQuantization);
            }
            slot_bytes = slot_bytes.bytes(bytes_of_new_rings(level, destination_neurons, slots.len(), longest, old_ring));
        }

        // The limit: what is there, and everything the step adds. The old neurons and synapses are still there while the new are written
        // The new properties may have the neuron model look further back
        let model_bursts = NMK::spike_train_bursts(match &neurogenesis {
            NeurogenesisStorageOrGenerator::Storage(storage) => storage.get_model_cortical_properties(),
            NeurogenesisStorageOrGenerator::Generator(generator) => generator.get_model_cortical_properties(),
        });
        let spike_bursts = data.firing.spike_train_bursts(&area).max(model_bursts);
        let mut needed = data
            .estimate_held()
            .items(new_neurons, bytes_per_neuron::<FIQ, NMK>())
            .bytes(new_visualization)
            .bytes(RayonFiring::<FIQ>::bytes_of_groups(new_neurons));
        // Spike trains: the area gets its own again, silent and as long as it had, or its neuron model or a mapping needs. The areas at the other ends of the
        // mappings get longer ones if a mapping needs more than they have. The old trains of the area are still held meanwhile
        let mut trains: Vec<(Area<FIQ>, usize, usize)> = vec![(area, new_neurons, spike_bursts)];
        for ((bundle, mapping, _), (_, pairs)) in mappings.iter().zip(&new_pairs) {
            let (per_synapse, has_dynamics, model_bundle_bytes) = bytes_of(mapping);
            needed = needed.items(*pairs, per_synapse);
            if has_dynamics {
                needed = needed.bytes(core::mem::size_of::<Bundle<FIQ>>());
            }
            let table = data.table_axon_bundle.axon_bundle_lookups.get(*bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            if definition_of(mapping) != table.synapse_model_quant_identifier && !self.has_free_model_bundle_slot(definition_of(mapping)) {
                needed = needed.bytes(model_bundle_bytes);
            }
            let bursts = spike_train_bursts_of(mapping);
            if bursts > 0 {
                for end in [table.source_cortical_index, table.destination_cortical_index] {
                    match trains.iter_mut().find(|(known, _, _)| *known == end) {
                        Some((_, _, longest)) => *longest = (*longest).max(bursts),
                        None => trains.push((end, number_neurons(self.area_details(&end)?), bursts)),
                    }
                }
            }
        }
        for (end, neurons, bursts) in &trains {
            // The resized area starts without trains, the others keep what they have
            let kept = if *end == area { 0 } else { data.firing.spike_train_bursts(end) };
            if *bursts > kept {
                needed = needed.items(*neurons, bytes_per_spike_train(*bursts) - bytes_per_spike_train(kept));
            }
        }
        needed.plus(slot_bytes).check::<FIQ>(self.most_bytes())?;
        //endregion

        //region Changes. From here on only a damaged connectome fails
        let mut details = self
            .cortical_areas
            .get_mut(area.quant_to_usize())
            .and_then(Option::take)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let model_slot = details.neuron_model_cortical_level_data_index.ok_or(ConnectomeReshapeError::UnknownFailure)?;
        // Learned links end at neurons by place, which the new neurons don't have
        self.empty_learned_mappings_into(area, new_neurons, data);

        // The synapses of every axon bundle of the area are cut out in one pass. The axon bundles keep their slots, unless the synapse
        // model changes, and their place in the lists of their areas
        let cuts = self.cut_synapses(&bundles, data)?;
        let mut cut_places: Vec<usize> = cuts.iter().map(|cut| cut.bundle.quant_to_usize()).collect();
        cut_places.sort_unstable();
        data.phase_4_axon_bundle_dynamics
            .axon_bundle_indexes_dynamics
            .store_mut()
            .retain(|listed| cut_places.binary_search(&listed.quant_to_usize()).is_err());
        let mut model_slots: Vec<Option<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>>> = Vec::with_capacity(mappings.len());
        for (bundle, mapping, _) in &mappings {
            let cut = cuts.iter().find(|cut| cut.bundle == *bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            if cut.definition == definition_of(mapping) {
                model_slots.push(Some(cut.model_bundle));
            } else {
                self.give_free_model_bundle(cut.definition, cut.model_bundle);
                model_slots.push(None);
            }
        }

        let (freed_start, freed_bytes) = self.cut_neurons(area, &details, data)?;

        // New neurons, at the end, in the slot of the area among the data of its neuron model
        let model = self.add_model_data::<NMK>(neurogenesis, kind, Some(model_slot), data)?;
        let placed = Self::place_neurons(area, kind, &model, None, data)?;
        let (engine_start, engine_end, new_start) = (placed.start, placed.end, placed.visualization_start);
        let table = data.table_cortical.cortical_lookups.get_mut(area).ok_or(ConnectomeReshapeError::UnknownFailure)?;
        table.engine_neuron_start = engine_start;
        table.model_neuron_quant_start = model.neuron_start;
        table.model_cortical_quant_start = model.cortical_index;
        table.cortical_flags.set_property_is_psp_uniform(model.is_psp_uniform);
        table.cortical_flags.set_property_is_psp_using_neuron_potential(model.is_psp_using_neuron_potential);
        table.first_group = placed.first_group;
        table.visualization_start = Some(new_start);
        // The new neurons have fired never, so the trains the area had come back silent
        if spike_bursts > 0 {
            data.firing.keep_spike_trains(area, new_neurons, spike_bursts);
        }
        details.occupied_phase_2_engine_neuron_slots = (engine_start, engine_end);
        details.occupied_model_neuron_slots = (
            model.neuron_start,
            NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(model.neuron_start.quant_to_usize() + model.neuron_count),
        );
        table.neuron_layout_enum = model.neuron_layout_enum;
        *self.cortical_areas.get_mut(area.quant_to_usize()).ok_or(ConnectomeReshapeError::UnknownFailure)? = Some(details);

        // New synapses, at the end, in the slots of the axon bundles
        for ((bundle, mapping, delay), model_slot) in mappings.into_iter().zip(model_slots) {
            let table = data.table_axon_bundle.axon_bundle_lookups.get(bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            let (source, destination) = (table.source_cortical_index, table.destination_cortical_index);
            let source_start = self.area_details(&source)?.occupied_phase_2_engine_neuron_slots.0.quant_to_usize();
            let destination_start = self.area_details(&destination)?.occupied_phase_2_engine_neuron_slots.0.quant_to_usize();
            // The ends of a mapping that reads back keep trains as long as it reads
            let bursts = spike_train_bursts_of(&mapping);
            if bursts > 0 {
                for end in [source, destination] {
                    let neurons = number_neurons(self.area_details(&end)?);
                    data.firing.keep_spike_trains(end, neurons, bursts);
                }
            }
            match mapping {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(synaptogenesis)) => {
                    self.write_mapping(Some(bundle), Endpoint { index: source, neuron_start: source_start }, Endpoint { index: destination, neuron_start: destination_start }, model_slot, synaptogenesis, delay, data)?;
                }
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(synaptogenesis)) => {
                    self.write_mapping(Some(bundle), Endpoint { index: source, neuron_start: source_start }, Endpoint { index: destination, neuron_start: destination_start }, model_slot, synaptogenesis, delay, data)?;
                }
            }
        }

        // The leak settings stay, the homeostat starts over
        crate::parallel_burst_engines::rayon_engine::leak_regulation::restart_area(data, &self.cortical_areas, area.quant_to_usize());

        // Nothing is on its way to the new neurons: the rings of the area start over, with a place for each. What the area sent before
        // stays in the rings of the areas it sent to, whose neurons are the same, and arrives as usual
        if let Some(index) = data.table_cortical.cortical_lookups.get(area).and_then(|table| table.delayed_inputs) {
            data.delayed_inputs.restart_area(index, <NMK as MembranePotentialQuantization>::MEMBRANE_POTENTIAL_QUANT_LEVEL, new_neurons);
        }

        // Input slots of the area and of those its axon bundles lead to, and the outgoing counts of those that lead to it
        for destination in &affected {
            let plan = self.plan_input_slots(destination, None, data)?;
            self.lay_out_input_slots(destination, plan, data)?;
        }
        let mut sources = vec![area];
        for bundle in &self.area_details(&area)?.incoming_axon_bundles {
            let table = data.table_axon_bundle.axon_bundle_lookups.get(*bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            if !sources.contains(&table.source_cortical_index) {
                sources.push(table.source_cortical_index);
            }
        }
        for source in &sources {
            self.recount_outgoing_connections(source, data)?;
        }
        //endregion

        Ok(ConnectomeReshapeResultantVisualizationMoved {
            freed_start: NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(freed_start),
            freed_bytes: NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(freed_bytes),
            new_start: Some(new_start),
            visualization_change_counter: data.phase_3_visualization.change_counter(),
        })
    }
}
