use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::parallel_burst_engines::rayon_engine::firing::{NeuronGroupIndex, RayonFiring, write_fired_words, NEURONS_PER_GROUP};
use crate::parallel_burst_engines::rayon_engine::delayed_inputs::{DelayedInputsIndex, RayonDelayedInputs};
use crate::synapse_cpu_parallel_dynamics::{CPUParallelSynapseDynamics, SynapseCPUParallelDynamics};
use crate::synapse_cpu_parallel_dynamics::plasticity::{
    AssociativePairs, AxonBundleLearningInputs, BurstSignal, LearningSynapseCPUParallelDynamics, PairRule, PlainPairs, Punished, Rewarded,
    TracesOnly,
};
use super::measurements::BurstMeasurements;
use crate::shared_structs::{CorticalAreaUbiquitousFlags, InverseOutgoingConnectionCount, NeuronInputSlotIndex, NeuronInputSlots, NeuronRandom, PerNeuronUbiquitousFlags, SeededRandom};
use burst_basis::connectome_editing::EngineConnectomeData;
use super::leak_regulation::RayonLeakRegulation;
use super::kept_charges::AreasWithCharges;
use super::modulation::{scale_output, RayonModulation};
use connectome_basis::leak_regulation::LeakRegulationIndex;
use connectome_basis::modulation::{FiringFactors, ModulatedStrength, ModulatorListIndex};
use connectome_basis::neuron_layout::{NeuronLayoutEnum, NeuronLayoutOf, NeuronLayoutParameters};
use connectome_basis::spike_train::SpikeTrain;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_bfloat_16::NMExclusiveDeathQuantBFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind;
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_16::NMExclusiveDeathQuantFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_32::NMExclusiveDeathQuantFloat32;
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_64::NMExclusiveDeathQuantFloat64;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantKind;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use connectome_basis::visualization::{
    BurstVisualizationData, NeuronVisualizationVoxelBitIndex, NeuronVisualizationVoxelByteIndex, VisualizationStructureChangeCounter, VoxelBitPacked,
    VISUALIZATION_VERSION,
};
use feagi_basis::collections::bit_packed_bool::par_data::BitBatchParDataVector;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};
use feagi_basis::quantization::quantizable::DecimalQuantizationLevel;
use feagi_basis::{BurstDelta, BurstIndex};
use crate::parallel_burst_engines::rayon_engine::memory::RayonMemoryAreas;
use crate::parallel_burst_engines::rayon_engine::learned_links::RayonLearnedMappings;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantKind;
use rayon::iter::{IndexedParallelIterator, ParallelIterator};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantDefinition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{BurstLearning, SMV2VPlasticQuantDefinition};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VDefinition;
use connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, EngineAxonBundleIndex, EngineSynapseIndex, SynapseModelAxonBundleQuantIndex, SynapseModelSynapseQuantIndex, SynapseV2VModelDefinition};
use half::{bf16, f16};
// TODO Macroize all this

pub struct RayonConnectome<FIQ: FeagiIndexQuantization> {
    /// Of the burst being run, and between bursts of the next one. What neurons leave to chance follows from how far it
    /// is from its start. Nothing but its own end and adding the first area to an empty engine may start it over, or
    /// other neurons would fire
    pub(super) burst_index: BurstIndex,
    /// If the burst index started over since the first area was added, so more bursts ran than it can tell
    pub(super) burst_index_started_over: bool,
    pub measurements: BurstMeasurements,
    pub phase_1_cortical_dynamics: RayonPhase1CorticalDynamics<FIQ>,
    pub phase_2_neuron_dynamics: RayonPhase2NeuronDynamics<FIQ>,
    pub phase_3_visualization: RayonPhase3Visualization<FIQ>,
    /// The modulators and their signals, written only by the phase of the modulators
    pub modulation: RayonModulation,
    /// The areas whose leak is not just a fixed share, and the state of their homeostats
    pub leak_regulation: RayonLeakRegulation,
    pub phase_4_axon_bundle_dynamics: RayonPhase4AxonBundleDynamics<FIQ>,
    pub phase_5_synapse_dynamics: RayonPhase5SynapseDynamics<FIQ>,
    pub phase_6_consolidator_dynamics: RayonPhase6Consolidator<FIQ>,
    pub memory_areas: RayonMemoryAreas<FIQ>,
    /// The links memory areas make while the brain runs, one record per learned mapping
    pub learned_mappings: RayonLearnedMappings<FIQ>,
    
    pub table_cortical: RayonTableCorticalCollection<FIQ>,
    pub table_axon_bundle: RayonTableAxonBundleCollection<FIQ>,
    
    pub cortical_model_data: RayonDataCorticalModelCollection<FIQ>,
    pub neuron_model_data: RayonDataNeuronModelCollection<FIQ>,
    pub neuron_potentials: RayonDataNeuronMembranePotentialsCollection<FIQ>,
    pub neuron_input_slots: RayonDataNeuronInputSlotsCollection<FIQ>,

    pub axon_bundle_model_data: RayonDataAxonBundleModelCollection<FIQ>,
    pub synapse_model_data: RayonDataSynapseModelCollection<FIQ>,

    pub(super) delayed_inputs: RayonDelayedInputs<FIQ>,
    pub(super) firing: RayonFiring<FIQ>,
    pub(super) areas_with_charges: AreasWithCharges<FIQ>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonConnectome<FIQ> {
    fn default() -> Self {
        Self {
            burst_index: BurstIndex::default(),
            burst_index_started_over: false,
            measurements: BurstMeasurements::default(),
            phase_1_cortical_dynamics: RayonPhase1CorticalDynamics { cortical_indexes_dynamics: QuantIndexedVector::default() },
            phase_2_neuron_dynamics: RayonPhase2NeuronDynamics { neuron_indexes_dynamics: QuantIndexedVector::default(), neuron_flags: QuantIndexedVector::default() },
            phase_3_visualization: RayonPhase3Visualization {
                areas: vec![],
                number_bytes: 0,
                change_counter: VisualizationStructureChangeCounter(0),
            },
            modulation: RayonModulation::default(),
            leak_regulation: RayonLeakRegulation::default(),
            phase_4_axon_bundle_dynamics: RayonPhase4AxonBundleDynamics { axon_bundle_indexes_dynamics: QuantIndexedVector::default() },
            phase_5_synapse_dynamics: RayonPhase5SynapseDynamics { synapses: QuantIndexedVector::default() },
            phase_6_consolidator_dynamics: RayonPhase6Consolidator { neuron_inputs: QuantIndexedVector::default() },
            memory_areas: Default::default(),
            learned_mappings: Default::default(),
            table_cortical: RayonTableCorticalCollection { cortical_lookups: QuantIndexedVector::default() },
            table_axon_bundle: RayonTableAxonBundleCollection { axon_bundle_lookups: QuantIndexedVector::default() },
            cortical_model_data: Default::default(),
            neuron_model_data: RayonDataNeuronModelCollection {
                exclusive_death_float_16: QuantIndexedVector::default(),
                exclusive_death_bfloat_16: QuantIndexedVector::default(),
                exclusive_death_float_32: QuantIndexedVector::default(),
                exclusive_death_float_64: QuantIndexedVector::default(),
                exclusive_power_float_16: QuantIndexedVector::default(),
                exclusive_power_bfloat_16: QuantIndexedVector::default(),
                exclusive_power_float_32: QuantIndexedVector::default(),
                exclusive_power_float_64: QuantIndexedVector::default(),
                feagi_simple_32_bit: QuantIndexedVector::default(),
                feagi_advanced_32_bit: QuantIndexedVector::default(),
                feagi_legacy_32_bit: QuantIndexedVector::default(),
                memory_fire_hashing_32_bit: QuantIndexedVector::default(),
            },
            neuron_potentials: RayonDataNeuronMembranePotentialsCollection {
                exclusive_death_float_16: QuantIndexedVector::default(),
                exclusive_death_bfloat_16: QuantIndexedVector::default(),
                exclusive_death_float_32: QuantIndexedVector::default(),
                exclusive_death_float_64: QuantIndexedVector::default(),
                exclusive_power_float_16: QuantIndexedVector::default(),
                exclusive_power_bfloat_16: QuantIndexedVector::default(),
                exclusive_power_float_32: QuantIndexedVector::default(),
                exclusive_power_float_64: QuantIndexedVector::default(),
                feagi_simple_32_bit: QuantIndexedVector::default(),
                feagi_advanced_32_bit: QuantIndexedVector::default(),
                feagi_legacy_32_bit: QuantIndexedVector::default(),
                memory_fire_hashing_32_bit: QuantIndexedVector::default(),
            },
            neuron_input_slots: RayonDataNeuronInputSlotsCollection::default(),
            axon_bundle_model_data: RayonDataAxonBundleModelCollection {
                voxel_multiplier_float_32: QuantIndexedVector::default(),
                voxel_plastic_float_32: QuantIndexedVector::default(),
            },
            synapse_model_data: RayonDataSynapseModelCollection {
                voxel_multiplier_float_32: QuantIndexedVector::default(),
                voxel_plastic_float_32: QuantIndexedVector::default(),
                voxel_plastic_float_32_destination_neurons: QuantIndexedVector::default(),
            },
            delayed_inputs: RayonDelayedInputs::default(),
            firing: RayonFiring::default(),
            areas_with_charges: Default::default(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> EngineConnectomeData<FIQ> for RayonConnectome<FIQ> {
    // TODO maybe phases belong here?
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {

    /// Counts the burst that started at `started` and moves on to the next one, once all of its phases ran
    pub(super) fn finish_burst(&mut self, started: std::time::Instant) {
        self.measurements.finish_burst(started);
        // Increment burst at the end after we send everything, because rollovers take a while to manage
        if self.burst_index.increment_with_rollover() {
            self.burst_index_started_over = true;
        }
    }

    /// How far the burst index is from its start. Goes round with it
    pub(super) fn burst_index_from_start(&self) -> u32 {
        *BurstDelta::from_burst_indexes(&self.burst_index, &BurstIndex::HALF_WAY).get_u32()
    }

    /// The bursts whose neurons have fired, the current one included, for the phases behind the firing phase. A spike
    /// train holds no fire from before it was kept, so nothing older than this is in any of them
    pub(super) fn bursts_fired(&self) -> u32 {
        if self.burst_index_started_over {
            u32::MAX
        } else {
            self.burst_index_from_start() + 1
        }
    }

    /// For checks: how many bursts back the firing phase keeps the spike trains of an area, 0 for none
    pub fn spike_train_bursts(&self, area: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> usize {
        self.firing.spike_train_bursts(area)
    }

    /// Keeps the charge the neurons of the areas chosen from outside fire with. Must run after the memory areas, which can still change it, and
    /// before the neurons
    pub(super) fn burst_phase_1b_kept_charges(&mut self) {
        self.areas_with_charges.charges.keep(&self.table_cortical, &self.neuron_potentials);
    }

    /// The memory areas look at what their sources fired in the burst before, and play back what their own neurons saw
    pub(super) fn burst_phase_1_cortical_dynamics(&mut self) {
        let RayonConnectome {
            phase_2_neuron_dynamics,
            table_cortical,
            cortical_model_data,
            neuron_model_data,
            neuron_potentials,
            memory_areas,
            modulation,
            firing,
            delayed_inputs,
            learned_mappings,
            burst_index,
            burst_index_started_over,
            ..
        } = self;
        // Before the first burst there is nothing to remember
        if *burst_index == BurstIndex::HALF_WAY && !*burst_index_started_over {
            return;
        }
        memory_areas.run_phase_1(
            &phase_2_neuron_dynamics.neuron_flags,
            &*firing,
            &*table_cortical,
            &*neuron_potentials,
            &*neuron_model_data,
            &*cortical_model_data,
            &*delayed_inputs,
            &*learned_mappings,
            modulation.levels(),
        );
    }

    /// Graded modulators follow the charge their drivers fire with. Must run after the memory areas, which can still change it, and before the
    /// neurons
    pub(super) fn burst_phase_1c_graded_drivers(&mut self) {
        self.modulation.keep_graded_charges(&self.table_cortical, &self.neuron_potentials);
    }

    /// Areas whose neurons need something worked out for all of them: what modulators make of their threshold and chance to fire. Must run
    /// before the neurons
    pub(super) fn burst_phase_1d_area_dynamics(&mut self) {
        // The data of an area is only written through `get_mut_par`, so the closure shares everything
        let this = &*self;
        let levels = this.modulation.levels();
        this.phase_1_cortical_dynamics.cortical_indexes_dynamics.rayon_iter().for_each(|area| {
            let area = this.table_cortical.cortical_lookups.get(*area).unwrap();
            with_neuron_model!(
                area.neuron_model_quant_identifier,
                NM => this.process_area::<NM>(area, levels.firing(area.modulation)),
                _ => panic!("Unsupported QuantKind")
            );
        });
    }

    /// [`Self::burst_phase_1d_area_dynamics`] for a single area. Must not run for the same one in parallel!
    fn process_area<NM>(&self, area: &RayonTableCorticalElement<FIQ>, firing_factors: FiringFactors)
    where
        NM: RayonNeuronModel,
        CPUParallelNeuronDynamics<FIQ, NM::QuantKind>: NeuronCPUParallelDynamics<FIQ, NM>,
    {
        let layout = NeuronLayoutOf::<FIQ, NM>::ref_from_enum(&area.neuron_layout_enum).expect("an area has a layout of its neuron model");
        // SAFETY: every area maps to its own model index
        let data = unsafe { NM::cortical_data(&self.cortical_model_data).get_mut_par(area.model_cortical_quant_start) };
        <CPUParallelNeuronDynamics<FIQ, NM::QuantKind> as NeuronCPUParallelDynamics<FIQ, NM>>::process_model_cortical_area_dynamics(
            layout,
            firing_factors,
            &data.properties,
            &mut data.internal,
            &mut data.scratch,
        );
    }

    /// `burst_random` is what everything left to chance in this burst starts from
    pub(super) fn burst_phase_2_neuron_dynamics(&mut self, current_burst: &BurstIndex, burst_random: SeededRandom) {

        let RayonConnectome {
            phase_2_neuron_dynamics,
            table_cortical,
            cortical_model_data,
            neuron_model_data,
            neuron_potentials,
            firing,
            ..
        } = self;

        // Per neuron data is only written through `get_mut_par`, so the closure shares everything
        let table_cortical = &*table_cortical;
        let cortical_model_data = &*cortical_model_data;
        let neuron_model_data = &*neuron_model_data;
        let neuron_potentials = &*neuron_potentials;
        let firing = &*firing;

        let neuron_flags = &phase_2_neuron_dynamics.neuron_flags;

        phase_2_neuron_dynamics.neuron_indexes_dynamics.rayon_iter().enumerate().for_each(|(neuron_index, cortical_index_of_neuron)| {
            let neuron_index = EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(neuron_index);
            let this_cortical_area_table = table_cortical.cortical_lookups.get(*cortical_index_of_neuron).unwrap();
            let neuron_layout_enum = &this_cortical_area_table.neuron_layout_enum;
            let neuron_local_index = this_cortical_area_table.engine_neuron_index_to_local_index(&neuron_index);
            let neuron_quant_index = this_cortical_area_table.engine_neuron_index_to_model_quant_index(&neuron_index);
            let neuron_quant_enum = this_cortical_area_table.neuron_model_quant_identifier;
            // What the neuron did up to the burst before, if its neuron model or anything else asked for it
            let spike_train = || firing.spike_train_or_empty(cortical_index_of_neuron, neuron_local_index.quant_to_usize());

            // SAFETY: every engine neuron maps to its own `neuron_quant_index` (the
            // allocator must guarantee this), so no two iterations write the same element
            let this_neuron_flags = unsafe { neuron_flags.get_mut_par(neuron_index) };

            // TODO neuron history. Each neuron should store the burst it last got input in (all of them
            //  being shifted back when the burst index rolls over), and be skipped in bursts it gets
            //  none. Until then every neuron runs every burst, so always with a delta of 0
            let mut burst_index_of_last_firing = *current_burst;

            match neuron_quant_enum {
                NMKind::ExclusivePower(NMExclusivePowerQuantKind::Float32(NMExclusivePowerQuantFloat32)) => {
                    let neuron_potential = unsafe { neuron_potentials.exclusive_power_float_32.get_mut_par(neuron_quant_index) };
                    let layout_data = neuron_layout_enum.as_voxel().unwrap(); // cortical_layouts.voxel.get(cortical_layout_index).unwrap();
                    let cortical_quant_data = cortical_model_data.exclusive_power_float_32.get(this_cortical_area_table.model_cortical_quant_start).unwrap();
                    let neuron_quant_data = unsafe { neuron_model_data.exclusive_power_float_32.get_mut_par(neuron_quant_index) };

                    let RayonDataNeuronModelElement {
                        internal: neuron_internal,
                        scratch: neuron_scratch,
                        variance: neuron_variance,
                        inversed_outgoing_connection_count,
                    } = neuron_quant_data;

                    <CPUParallelNeuronDynamics<FIQ, NMExclusivePowerQuantKind>
                    as NeuronCPUParallelDynamics<FIQ, NMExclusivePowerQuantFloat32>>
                    ::process_neuron_dynamics_for_psp
                        ( 
                            neuron_potential,
                            current_burst,
                            &mut burst_index_of_last_firing,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance,
                            &this_cortical_area_table.cortical_flags,
                            &cortical_quant_data.cortical_level_psp,
                            inversed_outgoing_connection_count,
                            this_neuron_flags,
                            <CPUParallelNeuronDynamics<FIQ, NMExclusivePowerQuantKind> as NeuronCPUParallelDynamics<FIQ, NMExclusivePowerQuantFloat32>>::own_spike_train(spike_train),
                            NeuronRandom::new(burst_random, neuron_index.quant_to_usize()),
                    );
                }
                NMKind::FeagiLegacy(NMFeagiLegacyQuantKind::Standard32Bit(_)) => {
                    let neuron_potential = unsafe { neuron_potentials.feagi_legacy_32_bit.get_mut_par(neuron_quant_index) };
                    let layout_data = neuron_layout_enum.as_voxel().unwrap();
                    let cortical_quant_data = cortical_model_data.feagi_legacy_32_bit.get(this_cortical_area_table.model_cortical_quant_start).unwrap();
                    let neuron_quant_data = unsafe { neuron_model_data.feagi_legacy_32_bit.get_mut_par(neuron_quant_index) };

                    let RayonDataNeuronModelElement {
                        internal: neuron_internal,
                        scratch: neuron_scratch,
                        variance: neuron_variance,
                        inversed_outgoing_connection_count,
                    } = neuron_quant_data;

                    <CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind>
                    as NeuronCPUParallelDynamics<FIQ, NMFeagiLegacyQuantStandard32Bit>>
                    ::process_neuron_dynamics_for_psp
                        (
                            neuron_potential,
                            current_burst,
                            &mut burst_index_of_last_firing,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance,
                            &this_cortical_area_table.cortical_flags,
                            &cortical_quant_data.cortical_level_psp,
                            inversed_outgoing_connection_count,
                            this_neuron_flags,
                            <CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind> as NeuronCPUParallelDynamics<FIQ, NMFeagiLegacyQuantStandard32Bit>>::own_spike_train(spike_train),
                            NeuronRandom::new(burst_random, neuron_index.quant_to_usize()),
                    );
                }
                NMKind::FeagiAdvanced(NMFeagiAdvancedQuantKind::Standard32Bit(_)) => {
                    let neuron_potential = unsafe { neuron_potentials.feagi_advanced_32_bit.get_mut_par(neuron_quant_index) };
                    let layout_data = neuron_layout_enum.as_voxel().unwrap();
                    let cortical_quant_data = cortical_model_data.feagi_advanced_32_bit.get(this_cortical_area_table.model_cortical_quant_start).unwrap();
                    let neuron_quant_data = unsafe { neuron_model_data.feagi_advanced_32_bit.get_mut_par(neuron_quant_index) };

                    let RayonDataNeuronModelElement {
                        internal: neuron_internal,
                        scratch: neuron_scratch,
                        variance: neuron_variance,
                        inversed_outgoing_connection_count,
                    } = neuron_quant_data;

                    <CPUParallelNeuronDynamics<FIQ, NMFeagiAdvancedQuantKind>
                    as NeuronCPUParallelDynamics<FIQ, NMFeagiAdvancedQuantStandard32Bit>>
                    ::process_neuron_dynamics_for_psp
                        (
                            neuron_potential,
                            current_burst,
                            &mut burst_index_of_last_firing,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance,
                            &this_cortical_area_table.cortical_flags,
                            &cortical_quant_data.cortical_level_psp,
                            inversed_outgoing_connection_count,
                            this_neuron_flags,
                            <CPUParallelNeuronDynamics<FIQ, NMFeagiAdvancedQuantKind> as NeuronCPUParallelDynamics<FIQ, NMFeagiAdvancedQuantStandard32Bit>>::own_spike_train(spike_train),
                            NeuronRandom::new(burst_random, neuron_index.quant_to_usize()),
                    );
                }
                NMKind::FeagiSimple(NMFeagiSimpleQuantKind::Standard32Bit(_)) => {
                    let neuron_potential = unsafe { neuron_potentials.feagi_simple_32_bit.get_mut_par(neuron_quant_index) };
                    let layout_data = neuron_layout_enum.as_voxel().unwrap();
                    let cortical_quant_data = cortical_model_data.feagi_simple_32_bit.get(this_cortical_area_table.model_cortical_quant_start).unwrap();
                    let neuron_quant_data = unsafe { neuron_model_data.feagi_simple_32_bit.get_mut_par(neuron_quant_index) };

                    let RayonDataNeuronModelElement {
                        internal: neuron_internal,
                        scratch: neuron_scratch,
                        variance: neuron_variance,
                        inversed_outgoing_connection_count,
                    } = neuron_quant_data;

                    <CPUParallelNeuronDynamics<FIQ, NMFeagiSimpleQuantKind>
                    as NeuronCPUParallelDynamics<FIQ, NMFeagiSimpleQuantStandard32Bit>>
                    ::process_neuron_dynamics_for_psp
                        (
                            neuron_potential,
                            current_burst,
                            &mut burst_index_of_last_firing,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance,
                            &this_cortical_area_table.cortical_flags,
                            &cortical_quant_data.cortical_level_psp,
                            inversed_outgoing_connection_count,
                            this_neuron_flags,
                            <CPUParallelNeuronDynamics<FIQ, NMFeagiSimpleQuantKind> as NeuronCPUParallelDynamics<FIQ, NMFeagiSimpleQuantStandard32Bit>>::own_spike_train(spike_train),
                            NeuronRandom::new(burst_random, neuron_index.quant_to_usize()),
                    );
                }
                NMKind::MemoryFireHashing(NMMemoryFireHashingQuantKind::Standard32Bit(_)) => {
                    let cortical_quant_data = cortical_model_data.memory_fire_hashing_32_bit.get(this_cortical_area_table.model_cortical_quant_start).unwrap();
                    // Slots from the high water mark on never held a neuron, so they have nothing to fire. A neuron's slot is cleared when
                    // it is made, so whatever input they collect meanwhile is not carried over. The mark never goes down while a slot above
                    // it is in use (it only rises when a neuron is made, and `rebuild` sets it from the slots after a load)
                    if neuron_local_index.quant_to_usize() >= cortical_quant_data.internal.counters.slots_high_water as usize {
                        return;
                    }
                    let neuron_potential = unsafe { neuron_potentials.memory_fire_hashing_32_bit.get_mut_par(neuron_quant_index) };
                    let layout_data = neuron_layout_enum.as_linear().unwrap();
                    let neuron_quant_data = unsafe { neuron_model_data.memory_fire_hashing_32_bit.get_mut_par(neuron_quant_index) };

                    let RayonDataNeuronModelElement {
                        internal: neuron_internal,
                        scratch: neuron_scratch,
                        variance: neuron_variance,
                        inversed_outgoing_connection_count,
                    } = neuron_quant_data;

                    <CPUParallelNeuronDynamics<FIQ, NMMemoryFireHashingQuantKind>
                    as NeuronCPUParallelDynamics<FIQ, NMMemoryFireHashingQuantStandard32Bit>>
                    ::process_neuron_dynamics_for_psp
                        (
                            neuron_potential,
                            current_burst,
                            &mut burst_index_of_last_firing,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance,
                            &this_cortical_area_table.cortical_flags,
                            &cortical_quant_data.cortical_level_psp,
                            inversed_outgoing_connection_count,
                            this_neuron_flags,
                            <CPUParallelNeuronDynamics<FIQ, NMMemoryFireHashingQuantKind> as NeuronCPUParallelDynamics<FIQ, NMMemoryFireHashingQuantStandard32Bit>>::own_spike_train(spike_train),
                            NeuronRandom::new(burst_random, neuron_index.quant_to_usize()),
                    );
                }
                // Each quantization is named, so that a new one has to be placed here before it compiles
                NMKind::ExclusivePower(
                    NMExclusivePowerQuantKind::Float16(_) | NMExclusivePowerQuantKind::BFloat16(_) | NMExclusivePowerQuantKind::Float64(_),
                )
                | NMKind::ExclusiveDeath(
                    NMExclusiveDeathQuantKind::Float16(_)
                    | NMExclusiveDeathQuantKind::BFloat16(_)
                    | NMExclusiveDeathQuantKind::Float32(_)
                    | NMExclusiveDeathQuantKind::Float64(_),
                ) => panic!("Unsupported QuantKind"),
            }
        });
    }

    /// The firing phase (`firing.rs`): what the neurons did, worked out once for everyone. Must run in every burst, right
    /// after the neuron dynamics. `visualization` is a slot to fill, if a visualization is due and one is free
    pub(super) fn burst_phase_3_firing(&mut self, visualization: Option<&mut BurstVisualizationData<FIQ>>) {
        let RayonConnectome { phase_3_visualization: layout, firing, phase_2_neuron_dynamics, table_cortical, .. } = self;
        let table_cortical = &*table_cortical;
        firing.record(&phase_2_neuron_dynamics.neuron_flags, |area| table_cortical.cortical_lookups.get(*area).unwrap().first_group);

        let Some(visualization) = visualization else { return };
        visualization.version = VISUALIZATION_VERSION;
        visualization.change_counter = layout.change_counter;
        let bits = &mut visualization.bit_data;
        if bits.store().len() != layout.number_bytes {
            *bits = BitBatchParDataVector::new_uniform(
                NeuronVisualizationVoxelBitIndex::quant_from_usize_unchecked(layout.number_bytes * VoxelBitPacked::BITS as usize),
                0,
            );
        }

        // Areas are in order and leave no gaps, so each takes its bytes off the front of what remains
        let fired = firing.fired().store().as_slice();
        let mut remaining = bits.store_mut().as_mut_slice();
        for area in &layout.areas {
            let (bytes, rest) = remaining.split_at_mut(area.number_bytes());
            remaining = rest;
            let groups = area.first_group.quant_to_usize()..area.first_group.quant_to_usize() + area.number_neurons.div_ceil(NEURONS_PER_GROUP);
            match area.kind {
                RayonVisualizedAreaKind::EveryNeuron => write_fired_words(bytes, &fired[groups]),
                // TODO from the activity of whole areas, once there is a phase for it (step 5 of the design)
                RayonVisualizedAreaKind::AnyNeuron => {
                    let is_any_firing = fired[groups].iter().any(|word| *word != 0);
                    bytes.copy_from_slice(&[VoxelBitPacked::from(is_any_firing), 0, 0, 0]);
                }
            }
        }
    }

    /// What fired in this burst in the areas that memory areas watch, as one number each. Must run after the neuron dynamics of the same burst,
    /// and before anything makes or removes a memory neuron
    pub(super) fn burst_phase_2c_memory_sources(&mut self) {
        self.memory_areas
            .run_phase_2c(&self.phase_2_neuron_dynamics.neuron_flags, &self.neuron_model_data);
    }

    /// Counts the burst for the leaks that regulate themselves. Must run before the consolidation, where those neurons leak
    pub(super) fn burst_phase_leak_count(&mut self) {
        self.leak_regulation.count_burst();
    }

    /// What the drivers of modulators did in this burst becomes the signals everything reads from the next one on. Must
    /// run after the synapses and the consolidation, which still read those of the burst before
    pub(super) fn burst_phase_modulators(&mut self) {
        if self.modulation.is_empty() {
            return;
        }
        self.modulation.step(&self.table_cortical, &self.firing);
    }

    /// Axon bundles with data of their own prepare this burst for their synapses, such as how those learn.
    /// Must run after the firing phase of the same burst
    pub(super) fn burst_phase_4_axon_bundle_dynamics(&mut self, current_burst: &BurstIndex) {
        // Per axon bundle data is only written through `get_mut_par`, so the closure shares everything
        let this = &*self;
        let bursts_recorded = this.bursts_fired();

        this.phase_4_axon_bundle_dynamics.axon_bundle_indexes_dynamics.rayon_iter().for_each(|axon_bundle| {
            let axon_bundle = this.table_axon_bundle.axon_bundle_lookups.get(*axon_bundle).unwrap();
            match axon_bundle.synapse_model_quant_identifier {
                SMV2VDefinition::Multiplier(SMV2VMultiplierQuantDefinition::Float32(_)) => {
                    this.process_axon_bundle::<SMV2VMultiplierFloat32Definition, CPUParallelSynapseDynamics<FIQ, SMV2VMultiplierQuantDefinition>>(
                        axon_bundle,
                        current_burst,
                    )
                }
                SMV2VDefinition::Plastic(SMV2VPlasticQuantDefinition::Float32(_)) => {
                    this.process_axon_bundle::<SMV2VPlasticFloat32Definition, CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>>(
                        axon_bundle,
                        current_burst,
                    );
                    let learning = AxonBundleLearningInputs {
                        modulation: this.modulation.levels().mapping(axon_bundle.modulation),
                        bursts_recorded,
                    };
                    this.prepare_learning::<SMV2VPlasticFloat32Definition, CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>>(
                        axon_bundle,
                        &learning,
                    )
                }
            }
        });
    }

    /// [`Self::burst_phase_4_axon_bundle_dynamics`] for a single axon bundle. Must not run for the same one
    /// in parallel!
    fn process_axon_bundle<SM, Dynamics>(&self, axon_bundle: &RayonTableAxonBundleElement<FIQ>, current_burst: &BurstIndex)
    where
        SM: RayonSynapseModel,
        Dynamics: SynapseCPUParallelDynamics<FIQ, SM>,
    {
        // SAFETY: every axon bundle maps to its own model index
        let data = unsafe { SM::axon_bundles(&self.axon_bundle_model_data).get_mut_par(axon_bundle.model_axon_bundle_quant_start) };
        Dynamics::process_model_axon_bundle_dynamics(current_burst, &data.properties, &mut data.internal, &mut data.scratch);
    }

    /// What an axon bundle that can learn settles for this burst. Must not run for the same one in parallel!
    fn prepare_learning<SM, Dynamics>(&self, axon_bundle: &RayonTableAxonBundleElement<FIQ>, learning: &AxonBundleLearningInputs)
    where
        SM: RayonLearningSynapseModel,
        Dynamics: LearningSynapseCPUParallelDynamics<FIQ, SM>,
    {
        // SAFETY: every axon bundle maps to its own model index
        let data = unsafe { SM::axon_bundles(&self.axon_bundle_model_data).get_mut_par(axon_bundle.model_axon_bundle_quant_start) };
        Dynamics::prepare_model_learning(learning, &data.properties, &data.internal, &mut data.scratch);
    }

    /// Every synapse writes what it passes on from its source neuron to its own input slot. Then the synapses
    /// of an axon bundle that can learn do so. Must run after the neuron dynamics of the same burst, which leave the outgoing
    /// potential of the neurons that fired, and after their axon bundles are prepared
    pub(super) fn burst_phase_5_synapse_dynamics(&mut self, current_burst: &BurstIndex) {
        // Per synapse data and slots are only written through `get_mut_par`, so the closure shares
        // everything
        let this = &*self;

        // Which models are at work is the same for all synapses of an axon bundle, so it is only looked up
        // once for them
        this.table_axon_bundle.axon_bundle_lookups.rayon_iter().for_each(|axon_bundle| {
            let source_area = this.table_cortical.cortical_lookups.get(axon_bundle.source_cortical_index).unwrap();
            let destination_area = this.table_cortical.cortical_lookups.get(axon_bundle.destination_cortical_index).unwrap();

            with_neuron_model!(
                source_area.neuron_model_quant_identifier,
                SourceNM => with_neuron_model!(
                    destination_area.neuron_model_quant_identifier,
                    DestinationNM => match axon_bundle.synapse_model_quant_identifier {
                        SMV2VDefinition::Multiplier(SMV2VMultiplierQuantDefinition::Float32(_)) => this.process_synapses::<
                            SMV2VMultiplierFloat32Definition,
                            CPUParallelSynapseDynamics<FIQ, SMV2VMultiplierQuantDefinition>,
                            SourceNM,
                            <DestinationNM as MembranePotentialQuantization>::MembranePotentialQuant,
                        >(axon_bundle, source_area, current_burst),
                        SMV2VDefinition::Plastic(SMV2VPlasticQuantDefinition::Float32(_)) => {
                            this.process_synapses::<
                                SMV2VPlasticFloat32Definition,
                                CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>,
                                SourceNM,
                                <DestinationNM as MembranePotentialQuantization>::MembranePotentialQuant,
                            >(axon_bundle, source_area, current_burst);
                            this.learn_synapses::<SMV2VPlasticFloat32Definition, CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>>(
                                axon_bundle,
                                source_area,
                                destination_area,
                            );
                        }
                    },
                    _ => panic!("Unsupported QuantKind")
                ),
                _ => panic!("Unsupported QuantKind")
            );
        });
    }

    /// [`Self::burst_phase_5_synapse_dynamics`] for all synapses of an axon bundle. Must not run for the same
    /// axon bundle in parallel!
    fn process_synapses<SM, Dynamics, SourceNM, DestinationQuant>(
        &self,
        axon_bundle: &RayonTableAxonBundleElement<FIQ>,
        source_area: &RayonTableCorticalElement<FIQ>,
        current_burst: &BurstIndex,
    ) where
        SM: RayonSynapseModel,
        Dynamics: SynapseCPUParallelDynamics<FIQ, SM>,
        SourceNM: RayonNeuronModel,
        DestinationQuant: RayonInputSlotQuant,
    {
        // From the burst before, the same for the whole axon bundle
        let transmission = self.modulation.transmission(axon_bundle.modulation);
        let start = axon_bundle.engine_synapse_start;
        let end = EngineSynapseIndex::new(start.deref() + axon_bundle.number_synapses.deref());
        let synapses = self.phase_5_synapse_dynamics.synapses.subslice(start..end).expect("an axon bundle only has synapses that are stored");
        synapses.rayon_iter().with_min_len(MIN_SYNAPSES_PER_TASK).enumerate().for_each(|(local_index, synapse)| {
            let synapse_index = EngineSynapseIndex::<FIQ::SynapseIndexCountQuant>::quant_from_usize_unchecked(start.quant_to_usize() + local_index);
            self.process_synapse::<SM, Dynamics, SourceNM, DestinationQuant>(
                &synapse_index,
                synapse,
                axon_bundle,
                source_area,
                transmission,
                current_burst,
            );
        });
    }

    /// [`Self::burst_phase_5_synapse_dynamics`] for a single synapse. Must not run for the same synapse
    /// in parallel! `transmission` is the gate and gain of its axon bundle
    fn process_synapse<SM, Dynamics, SourceNM, DestinationQuant>(
        &self,
        synapse_index: &EngineSynapseIndex<FIQ::SynapseIndexCountQuant>,
        synapse: &RayonSynapseElement<FIQ>,
        axon_bundle: &RayonTableAxonBundleElement<FIQ>,
        source_area: &RayonTableCorticalElement<FIQ>,
        transmission: ModulatedStrength,
        current_burst: &BurstIndex,
    ) where
        SM: RayonSynapseModel,
        Dynamics: SynapseCPUParallelDynamics<FIQ, SM>,
        SourceNM: RayonNeuronModel,
        DestinationQuant: RayonInputSlotQuant,
    {
        // SAFETY: the allocator gives every synapse an output slot no other synapse has, within the slots
        // of its destination's quantization
        let output = unsafe { DestinationQuant::input_slots(&self.neuron_input_slots).get_mut_par(synapse.output_slot) };
        // Still holds the output of the last burst
        *output = CorticalAreaNeuronPotential::QUANT_ZERO;

        // A closed gate sends nothing
        if !self.phase_2_neuron_dynamics.neuron_flags.get(synapse.source_neuron).unwrap().scratch_is_firing() || transmission.is_closed() {
            return;
        }

        let source_index = source_area.engine_neuron_index_to_model_quant_index(&synapse.source_neuron);
        let source_potential = SourceNM::potentials(&self.neuron_potentials).get(source_index).unwrap();
        let axon_bundle_data = SM::axon_bundles(&self.axon_bundle_model_data).get(axon_bundle.model_axon_bundle_quant_start).unwrap();
        // SAFETY: every engine synapse maps to its own model index
        let synapse_data = unsafe {
            SM::synapses(&self.synapse_model_data).get_mut_par(axon_bundle.engine_synapse_index_to_model_quant_index(synapse_index))
        };

        Dynamics::process_model_synapse_dynamics(
            source_potential,
            output,
            current_burst,
            &axon_bundle.engine_synapse_index_to_local_index(synapse_index),
            &axon_bundle_data.properties,
            &axon_bundle_data.internal,
            &axon_bundle_data.scratch,
            &mut synapse_data.internal,
            &mut synapse_data.scratch,
            &synapse_data.variance,
        );
        if let ModulatedStrength::Scaled(_) = transmission {
            scale_output(output, transmission);
        }
    }

    /// The second loop of [`Self::burst_phase_5_synapse_dynamics`], for an axon bundle that can learn: its synapses change no
    /// matter if their source neuron fired. Runs after all of them sent. Must not run for the same axon bundle in parallel!
    fn learn_synapses<SM, Dynamics>(
        &self,
        axon_bundle: &RayonTableAxonBundleElement<FIQ>,
        source_area: &RayonTableCorticalElement<FIQ>,
        destination_area: &RayonTableCorticalElement<FIQ>,
    ) where
        SM: RayonLearningSynapseModel,
        Dynamics: LearningSynapseCPUParallelDynamics<FIQ, SM>,
    {
        let data = SM::axon_bundles(&self.axon_bundle_model_data).get(axon_bundle.model_axon_bundle_quant_start).unwrap();
        match Dynamics::burst_learning(&data.properties, &data.scratch) {
            (learning, true) => {
                self.learn_synapses_of::<SM, Dynamics, AssociativePairs>(axon_bundle, source_area, destination_area, learning)
            }
            (learning, false) => self.learn_synapses_of::<SM, Dynamics, PlainPairs>(axon_bundle, source_area, destination_area, learning),
        }
    }

    fn learn_synapses_of<SM, Dynamics, P>(
        &self,
        axon_bundle: &RayonTableAxonBundleElement<FIQ>,
        source_area: &RayonTableCorticalElement<FIQ>,
        destination_area: &RayonTableCorticalElement<FIQ>,
        learning: BurstLearning,
    ) where
        SM: RayonLearningSynapseModel,
        Dynamics: LearningSynapseCPUParallelDynamics<FIQ, SM>,
        P: PairRule,
    {
        match learning {
            BurstLearning::Rests => {}
            BurstLearning::TracesOnly => self.learn_synapses_by::<SM, Dynamics, P, TracesOnly>(axon_bundle, source_area, destination_area),
            BurstLearning::Reward => self.learn_synapses_by::<SM, Dynamics, P, Rewarded>(axon_bundle, source_area, destination_area),
            BurstLearning::Punishment => self.learn_synapses_by::<SM, Dynamics, P, Punished>(axon_bundle, source_area, destination_area),
        }
    }

    fn learn_synapses_by<SM, Dynamics, P, S>(
        &self,
        axon_bundle: &RayonTableAxonBundleElement<FIQ>,
        source_area: &RayonTableCorticalElement<FIQ>,
        destination_area: &RayonTableCorticalElement<FIQ>,
    ) where
        SM: RayonLearningSynapseModel,
        Dynamics: LearningSynapseCPUParallelDynamics<FIQ, SM>,
        P: PairRule,
        S: BurstSignal,
    {
        let data = SM::axon_bundles(&self.axon_bundle_model_data).get(axon_bundle.model_axon_bundle_quant_start).unwrap();
        let destination_neurons = SM::destination_neurons(&self.synapse_model_data);
        let start = axon_bundle.engine_synapse_start;
        let end = EngineSynapseIndex::new(start.deref() + axon_bundle.number_synapses.deref());
        let synapses = self.phase_5_synapse_dynamics.synapses.subslice(start..end).expect("an axon bundle only has synapses that are stored");
        // A bundle without synapses may be of areas no spike trains are kept of
        if axon_bundle.number_synapses.quant_to_usize() == 0 {
            return;
        }
        let (source_words, source_width) = self.firing.area_spike_trains(&axon_bundle.source_cortical_index);
        let (destination_words, destination_width) = self.firing.area_spike_trains(&axon_bundle.destination_cortical_index);
        synapses.rayon_iter().with_min_len(MIN_SYNAPSES_PER_TASK).enumerate().for_each(|(local_index, synapse)| {
            let synapse_index = EngineSynapseIndex::<FIQ::SynapseIndexCountQuant>::quant_from_usize_unchecked(start.quant_to_usize() + local_index);
            let model_index = axon_bundle.engine_synapse_index_to_model_quant_index(&synapse_index);
            // SAFETY: every engine synapse maps to its own model index
            let synapse_data = unsafe { SM::synapses(&self.synapse_model_data).get_mut_par(model_index) };
            let destination_neuron = destination_neurons.get(model_index).unwrap();
            let source = source_area.engine_neuron_index_to_local_index(&synapse.source_neuron).quant_to_usize();
            let destination = destination_area.engine_neuron_index_to_local_index(destination_neuron).quant_to_usize();
            Dynamics::process_model_synapse_learning::<P, S>(
                SpikeTrain::new(&source_words[source * source_width..][..source_width]),
                SpikeTrain::new(&destination_words[destination * destination_width..][..destination_width]),
                &data.properties,
                &data.scratch,
                &mut synapse_data.internal,
            );
        });
    }

    /// Every neuron adds up the input slots its synapses wrote to, as the potential it starts the next
    /// burst with. Must run after all synapses, as it clears the outgoing potential they read
    pub(super) fn burst_phase_6_synapse_consolidation(&mut self) {
        // Per neuron data is only written through `get_mut_par`, so the closure shares everything
        let this = &*self;

        this.phase_6_consolidator_dynamics.neuron_inputs.rayon_iter().enumerate().for_each(|(neuron_index, inputs)| {
            let neuron_index = EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(neuron_index);
            let cortical_index = this.phase_2_neuron_dynamics.neuron_indexes_dynamics.get(neuron_index).unwrap();
            let area = this.table_cortical.cortical_lookups.get(*cortical_index).unwrap();

            with_neuron_model!(
                area.neuron_model_quant_identifier,
                NM => this.consolidate_neuron_inputs::<NM>(&neuron_index, inputs, area),
                _ => panic!("Unsupported QuantKind")
            );
        });

        self.delayed_inputs.move_rings_on();
    }

    /// [`Self::burst_phase_6_synapse_consolidation`] for a single neuron. Must not run for the same
    /// neuron in parallel!
    fn consolidate_neuron_inputs<NM>(&self, neuron_index: &EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, inputs: &NeuronInputSlots<FIQ>, area: &RayonTableCorticalElement<FIQ>)
    where
        NM: RayonNeuronModel,
        NM::MembranePotentialQuant: RayonInputSlotQuant,
        CPUParallelNeuronDynamics<FIQ, NM::QuantKind>: NeuronCPUParallelDynamics<FIQ, NM>,
    {
        if let Some(delayed_inputs) = area.delayed_inputs {
            let neuron = area.engine_neuron_index_to_local_index(neuron_index).quant_to_usize();
            let (input_sum, is_getting_input) =
                self.delayed_inputs.take_arriving::<NM::MembranePotentialQuant>(delayed_inputs, neuron, inputs, &self.neuron_input_slots);
            self.apply_neuron_input_sum::<NM>(neuron_index, area, input_sum, is_getting_input);
            return;
        }

        let start = inputs.start.quant_to_usize();
        let slots = NM::MembranePotentialQuant::input_slots(&self.neuron_input_slots);
        let mut is_getting_input = false;
        // The previous engine adds the inputs first, then the sum to the charge, and the order decides the last digit
        let mut input_sum = CorticalAreaNeuronPotential::QUANT_ZERO;
        for slot in start..start + inputs.count.quant_to_usize() {
            let input = *slots.get(NeuronInputSlotIndex::quant_from_usize_unchecked(slot)).unwrap();
            // Not checked on the sum, as inputs can cancel each other out
            is_getting_input |= input != CorticalAreaNeuronPotential::QUANT_ZERO;
            input_sum += input;
        }
        self.apply_neuron_input_sum::<NM>(neuron_index, area, input_sum, is_getting_input);
    }

    /// What follows the adding up of the inputs of a neuron: clears the charge of one that fired, leaks in
    /// an area with a regulated leak, decides if a negative sum counts, adds the sum to the charge, and says if the neuron got input.
    ///
    /// Must be called exactly once per neuron and burst, also for a neuron without any input (the sum
    /// is then zero and `is_getting_input` false). Rules that count bursts, like a leak that tunes
    /// itself, count one per call. Inputs that arrive in a later burst (delayed connections) take the
    /// place of the loop in [`Self::consolidate_neuron_inputs`] and call this, so a neuron is never in
    /// both. Must not run for the same neuron in parallel!
    fn apply_neuron_input_sum<NM>(
        &self,
        neuron_index: &EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
        area: &RayonTableCorticalElement<FIQ>,
        input_sum: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        is_getting_input: bool,
    ) where
        NM: RayonNeuronModel,
        CPUParallelNeuronDynamics<FIQ, NM::QuantKind>: NeuronCPUParallelDynamics<FIQ, NM>,
    {
        // SAFETY: every engine neuron has its own flags, and maps to its own model index
        let flags = unsafe { self.phase_2_neuron_dynamics.neuron_flags.get_mut_par(*neuron_index) };
        let potential = unsafe { NM::potentials(&self.neuron_potentials).get_mut_par(area.engine_neuron_index_to_model_quant_index(neuron_index)) };

        // Holds the outgoing potential of a neuron that fired, and the charge kept by one that didn't
        if flags.scratch_is_firing() {
            *potential = CorticalAreaNeuronPotential::QUANT_ZERO;
        }

        // Only ask the model if the sum is negative
        let takes_input = input_sum >= CorticalAreaNeuronPotential::QUANT_ZERO || {
            let cortical = NM::cortical_data(&self.cortical_model_data).get(area.model_cortical_quant_start).unwrap();
            <CPUParallelNeuronDynamics<FIQ, NM::QuantKind> as NeuronCPUParallelDynamics<FIQ, NM>>::is_lowered_by_negative_input(&cortical.properties)
        };
        if area.leak_regulation != LeakRegulationIndex::NONE {
            // Its homeostat takes in whether it fired, so it leaks here and not at the end of its own step
            let local_index = area.engine_neuron_index_to_local_index(neuron_index).quant_to_usize();
            let modulation = self.modulation.levels().leak(area.modulation);
            self.leak_regulation.leak(area.leak_regulation, local_index, flags.scratch_is_firing(), &modulation, potential);
        }
        if takes_input {
            *potential += input_sum;
        }
        flags.set_scratch_is_getting_incoming_fire(is_getting_input);
    }



}

// These single vectors are parallelized on to do a phase
//region Phases

/// Iterating over all cortical areas with cortical level dynamics, which are those that list a modulator of the threshold or of the chance to
/// fire. Memory areas have a loop of their own
pub struct RayonPhase1CorticalDynamics<FIQ: FeagiIndexQuantization> {
    pub cortical_indexes_dynamics: QuantIndexedVector<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>
}

/// Iterating over all neurons with neuron level dynamics
pub struct RayonPhase2NeuronDynamics<FIQ: FeagiIndexQuantization> {
    /// This vector has one element per neuron for the cortical index it is under
    pub neuron_indexes_dynamics: QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    /// Per neuron flags, indexed the same as `neuron_indexes_dynamics`. The psp properties mirror
    /// the cortical flags of the neuron's area for locality, and must be kept in sync with them
    pub neuron_flags: QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
}

// TODO summerizer / Bring back Spike Train?

/// Below this, splitting up the synapses of an axon bundle takes longer than processing them. With it, every
/// brain of the benchmark `synapse_shapes` is faster than with one loop over the synapses of all axon
/// bundles. Other numbers were not tried
pub(super) const MIN_SYNAPSES_PER_TASK: usize = 1024;

/// Every cortical area starts at a multiple of this many bytes, so that a GPU can read the
/// visualization as 32 bit words
const VISUALIZATION_AREA_ALIGNMENT_BYTES: usize = 4;

/// Where the neurons of each cortical area are in the visualization
pub struct RayonPhase3Visualization<FIQ: FeagiIndexQuantization> {
    /// In the order they are in the visualization, without gaps between them
    areas: Vec<RayonVisualizedArea<FIQ>>,
    /// Of the whole visualization
    number_bytes: usize,
    /// Goes up with every change to `areas`
    change_counter: VisualizationStructureChangeCounter,
}

/// A cortical area in the visualization. The neuron with local index `i` is bit `i % 8` (least
/// significant first) of byte `i / 8` from where the area starts
struct RayonVisualizedArea<FIQ: FeagiIndexQuantization> {
    area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Its first byte
    start: usize,
    first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
    number_neurons: usize,
    kind: RayonVisualizedAreaKind,
}

/// What the bits of a visualized area stand for
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RayonVisualizedAreaKind {
    /// One bit per neuron
    EveryNeuron,
    /// One bit for the whole area: set if any neuron fired
    AnyNeuron,
}

impl<FIQ: FeagiIndexQuantization> RayonVisualizedArea<FIQ> {
    /// Including the padding up to where the next area starts
    fn number_bytes(&self) -> usize {
        let bytes = match self.kind {
            RayonVisualizedAreaKind::EveryNeuron => self.number_neurons.div_ceil(VoxelBitPacked::BITS as usize),
            RayonVisualizedAreaKind::AnyNeuron => 1,
        };
        bytes.next_multiple_of(VISUALIZATION_AREA_ALIGNMENT_BYTES)
    }
}

impl<FIQ: FeagiIndexQuantization> RayonPhase3Visualization<FIQ> {
    /// Each area with what it shows and how many neurons it has, in their order
    #[cfg(test)]
    pub(super) fn areas_for_tests(&self) -> Vec<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, RayonVisualizedAreaKind, usize)> {
        self.areas.iter().map(|area| (area.area, area.kind, area.number_neurons)).collect()
    }

    /// The bytes of the whole visualization
    pub(super) fn number_bytes(&self) -> usize {
        self.number_bytes
    }

    /// The bytes an area of `number_neurons` neurons would take, padding included
    pub(super) fn bytes_of_area(number_neurons: usize, kind: RayonVisualizedAreaKind) -> usize {
        RayonVisualizedArea::<FIQ> {
            area: EngineCorticalIndex::quant_from_usize_unchecked(0),
            start: 0,
            first_group: NeuronGroupIndex::quant_from_usize_unchecked(0),
            number_neurons,
            kind,
        }
        .number_bytes()
    }

    /// If a visualization of `total_bytes` can be indexed
    pub(super) fn can_hold(total_bytes: usize) -> bool {
        total_bytes.checked_mul(VoxelBitPacked::BITS as usize).is_some_and(|bits| bits <= NeuronVisualizationVoxelBitIndex::<FIQ::NeuronIndexCountQuant>::QUANT_MAX_USIZE)
    }

    pub fn change_counter(&self) -> VisualizationStructureChangeCounter {
        self.change_counter
    }

    /// Adds a cortical area to the end of the visualization, giving the byte it starts at. None if its
    /// bits can't be indexed, in which case nothing changed
    #[cfg(feature = "allow-reshape-edits")]
    pub fn add_area(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
        number_neurons: usize,
        kind: RayonVisualizedAreaKind,
    ) -> Option<NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>> {
        let start = self.number_bytes;
        let area = RayonVisualizedArea { area, start, first_group, number_neurons, kind };
        let end = start + area.number_bytes();
        if end * VoxelBitPacked::BITS as usize > NeuronVisualizationVoxelBitIndex::<FIQ::NeuronIndexCountQuant>::QUANT_MAX_USIZE {
            return None;
        }
        self.areas.push(area);
        self.number_bytes = end;
        self.change_counter.0 = self.change_counter.0.wrapping_add(1);
        Some(NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(start))
    }
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> RayonPhase3Visualization<FIQ> {
    /// Takes the area with these neurons out of the visualization, and gives the byte it started at and how many bytes it took. The areas
    /// behind it start that many bytes earlier. None if there is no such area, in which case nothing changed
    pub fn remove_area(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        number_groups: usize,
    ) -> Option<(usize, usize)> {
        let place = self.areas.iter().position(|known| known.area == area)?;
        let removed = self.areas.remove(place);
        let (start, bytes) = (removed.start, removed.number_bytes());
        // The firing phase cuts out the groups with the neurons, so those behind it move up too
        for area in &mut self.areas[place..] {
            area.start -= bytes;
            area.first_group = NeuronGroupIndex::quant_from_usize_unchecked(area.first_group.quant_to_usize() - number_groups);
        }
        self.number_bytes -= bytes;
        self.change_counter.0 = self.change_counter.0.wrapping_add(1);
        Some((start, bytes))
    }
}

/// Iterating over all axon bundles that have axon bundle dynamics
pub struct RayonPhase4AxonBundleDynamics<FIQ: FeagiIndexQuantization> {
    pub axon_bundle_indexes_dynamics: QuantIndexedVector<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>
}

/// All synapses, those of an axon bundle next to each other. Iterated over by axon bundle, each synapse
/// reading its source neuron and writing to its own input slot
pub struct RayonPhase5SynapseDynamics<FIQ: FeagiIndexQuantization> {
    pub synapses: QuantIndexedVector<EngineSynapseIndex<FIQ::SynapseIndexCountQuant>, RayonSynapseElement<FIQ>>
}

/// Where a synapse reads from and writes to. Whatever is the same for all synapses of an axon bundle,
/// such as the neuron models of its source and destination areas, is looked up once for all of them
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayonSynapseElement<FIQ: FeagiIndexQuantization> {
    pub axon_bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    pub source_neuron: EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
    /// No other synapse writes here. Within the slots of the destination's membrane potential
    /// quantization
    pub output_slot: NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>,
}

/// Iterating over all neurons, each summing the slots its incoming synapses wrote to
// TODO multistage, if neurons with far more inputs than others become a bottleneck
pub struct RayonPhase6Consolidator<FIQ: FeagiIndexQuantization> {
    /// Indexed the same as `neuron_indexes_dynamics`, so neurons without any inputs are here too.
    /// Those still need their potential cleared after firing
    pub neuron_inputs: QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, NeuronInputSlots<FIQ>>
}

//endregion

// Effectively index lookups
//region Tables

/// With an engine cortical index, lookup where various cortical area / neuron properties are
pub struct RayonTableCorticalCollection<FIQ: FeagiIndexQuantization> {
    pub cortical_lookups: QuantIndexedVector<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, RayonTableCorticalElement<FIQ>>
}

impl<FIQ: FeagiIndexQuantization> RayonTableCorticalCollection<FIQ> {
    /// An area by an index that is kept in 32 bits, whatever the quantization of the connectome is. The area must exist
    pub(super) fn area(&self, index: EngineCorticalIndex<u32>) -> &RayonTableCorticalElement<FIQ> {
        &self.cortical_lookups[EngineCorticalIndex::quant_from_usize_unchecked(index.quant_to_usize())]
    }
}

/// Universal cortical properties, looked up by engine cortical index
pub struct RayonTableCorticalElement<FIQ: FeagiIndexQuantization> {
    pub neuron_layout_enum: NeuronLayoutEnum<FIQ>,
    pub engine_neuron_start: EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, // engine index minus this is the local index
    pub model_neuron_quant_start: NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, // local index plus this is the quant index
    pub model_cortical_quant_start: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub neuron_model_quant_identifier: NMKind,
    pub cortical_flags: CorticalAreaUbiquitousFlags,
    /// Set if the leak of the area is not just a fixed share. Its neurons then leak in phase 6, and not in phase 2
    pub leak_regulation: LeakRegulationIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Which list of modulators the area uses, for its neurons or as a memory area. `NONE` for no modulators
    pub modulation: ModulatorListIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// The first of its groups of neurons in the firing phase
    pub first_group: NeuronGroupIndex<FIQ::NeuronIndexCountQuant>,
    /// Where its first group goes in the visualization. None if the area shows as a single voxel
    pub visualization_start: Option<NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>>,
    /// Where the inputs on their way to the area are. None if they all arrive in the next burst
    pub delayed_inputs: Option<DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>>,
    // engine alerts
    //
    // universal config (quant?)
}

impl<FIQ: FeagiIndexQuantization> RayonTableCorticalElement<FIQ> {
    pub(super) fn number_neurons(&self) -> usize {
        let number = match &self.neuron_layout_enum {
            NeuronLayoutEnum::Linear(layout) => layout.get_number_neurons_to_allocate_for(),
            NeuronLayoutEnum::Voxel(layout) => layout.get_number_neurons_to_allocate_for(),
        };
        number.quant_to_usize()
    }

    fn engine_neuron_index_to_model_quant_index(&self, engine_index: &EngineNeuronIndex<FIQ::NeuronIndexCountQuant>) -> NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant> {
        let a = engine_index.deref() - self.engine_neuron_start.deref() + self.model_neuron_quant_start.deref();
        NeuronModelNeuronQuantIndex::new(a)
    }

    fn engine_neuron_index_to_local_index(&self, engine_index: &EngineNeuronIndex<FIQ::NeuronIndexCountQuant>) -> CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant> {
        let a = engine_index.deref() - self.engine_neuron_start.deref();
        CorticalAreaNeuronLocalIndex::new(a)
    }
}



// TODO Spike Trains reintoduce

/// With an engine axon bundle index, lookup where various axon bundle / synapse properties are
pub struct RayonTableAxonBundleCollection<FIQ: FeagiIndexQuantization> {
    pub axon_bundle_lookups: QuantIndexedVector<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, RayonTableAxonBundleElement<FIQ>>
}

/// Universal axon bundle properties, looked up by engine axon bundle index
pub struct RayonTableAxonBundleElement<FIQ: FeagiIndexQuantization> {
    /// Along with the engine neuron index of a source neuron, finds its potential
    pub source_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Finds the membrane potential quantization of the input slots
    pub destination_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub engine_synapse_start: EngineSynapseIndex<FIQ::SynapseIndexCountQuant>, // engine index minus this is the local index
    /// They follow each other from the start. No two axon bundles share any, which is what allows running
    /// several in parallel. Only set when the synapses are added, to the end of all others
    pub number_synapses: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
    pub model_synapse_quant_start: SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, // local index plus this is the quant index
    pub model_axon_bundle_quant_start: SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>,
    pub synapse_model_quant_identifier: SMV2VDefinition,
    /// Which list of modulators this mapping entry uses. `NONE` for no modulators
    pub modulation: ModulatorListIndex<FIQ::AxonBundleIndexCountQuant>,
    // axon bundle flags
}

impl<FIQ: FeagiIndexQuantization> RayonTableAxonBundleElement<FIQ> {
    fn engine_synapse_index_to_local_index(&self, engine_index: &EngineSynapseIndex<FIQ::SynapseIndexCountQuant>) -> AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant> {
        AxonBundleLocalSynapseIndex::new(engine_index.deref() - self.engine_synapse_start.deref())
    }

    fn engine_synapse_index_to_model_quant_index(&self, engine_index: &EngineSynapseIndex<FIQ::SynapseIndexCountQuant>) -> SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant> {
        SynapseModelSynapseQuantIndex::new(engine_index.deref() - self.engine_synapse_start.deref() + self.model_synapse_quant_start.deref())
    }
}

//endregion

//region Axon Bundles and Synapses

/// Holds Synapse Model Quantized Axon Bundle Level Data
pub struct RayonDataAxonBundleModelCollection<FIQ: FeagiIndexQuantization> {
    pub voxel_multiplier_float_32: QuantIndexedVector<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>, RayonDataAxonBundleModelElement<SMV2VMultiplierFloat32Definition>>,
    pub voxel_plastic_float_32: QuantIndexedVector<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>, RayonDataAxonBundleModelElement<SMV2VPlasticFloat32Definition>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RayonDataAxonBundleModelElement<SM: SynapseV2VModelDefinition> {
    pub properties: SM::AxonBundleDataProperties,
    pub internal: SM::AxonBundleDataInternal,
    pub scratch: SM::AxonBundleDataScratch,
    pub variance: SM::AxonBundleDataVariance,
}

/// Holds Synapse Model Quantized Synapse Level Data. Takes no memory for models without any
pub struct RayonDataSynapseModelCollection<FIQ: FeagiIndexQuantization> {
    pub voxel_multiplier_float_32: QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, RayonDataSynapseModelElement<SMV2VMultiplierFloat32Definition>>,
    pub voxel_plastic_float_32: QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, RayonDataSynapseModelElement<SMV2VPlasticFloat32Definition>>,
    /// The neuron each synapse ends at. Only learning needs it, so only trainable models have this
    pub voxel_plastic_float_32_destination_neurons: QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RayonDataSynapseModelElement<SM: SynapseV2VModelDefinition> {
    pub internal: SM::SynapseDataInternal,
    pub scratch: SM::SynapseDataScratch,
    pub variance: SM::SynapseDataVariance,
}

/// The slots synapses write their output to, for the destination neurons to then sum. Kept per
/// membrane potential quantization instead of per neuron model, as that is all that sets them apart
#[cfg_attr(test, derive(Clone))]
pub struct RayonDataNeuronInputSlotsCollection<FIQ: FeagiIndexQuantization> {
    pub float_16: QuantIndexedVector<NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, CorticalAreaNeuronPotential<f16>>,
    pub bfloat_16: QuantIndexedVector<NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, CorticalAreaNeuronPotential<bf16>>,
    pub float_32: QuantIndexedVector<NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, CorticalAreaNeuronPotential<f32>>,
    pub float_64: QuantIndexedVector<NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, CorticalAreaNeuronPotential<f64>>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonDataNeuronInputSlotsCollection<FIQ> {
    fn default() -> Self {
        Self {
            float_16: QuantIndexedVector::default(),
            bfloat_16: QuantIndexedVector::default(),
            float_32: QuantIndexedVector::default(),
            float_64: QuantIndexedVector::default(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonDataNeuronInputSlotsCollection<FIQ> {
    /// Number of slots of a membrane potential quantization, in use or not. None for those that no
    /// membrane potential can be of
    pub fn len_of(&self, level: DecimalQuantizationLevel) -> Option<usize> {
        match level {
            DecimalQuantizationLevel::F16 => Some(self.float_16.len()),
            DecimalQuantizationLevel::BF16 => Some(self.bfloat_16.len()),
            DecimalQuantizationLevel::F32 => Some(self.float_32.len()),
            DecimalQuantizationLevel::F64 => Some(self.float_64.len()),
            DecimalQuantizationLevel::StorageF8 => None,
        }
    }

    /// Adds slots to a membrane potential quantization. Does not check if they can be indexed!
    pub fn grow(&mut self, level: DecimalQuantizationLevel, additional: usize) {
        let additional = NeuronInputSlotIndex::quant_from_usize_unchecked(additional);
        match level {
            DecimalQuantizationLevel::F16 => self.float_16.append(additional, CorticalAreaNeuronPotential::QUANT_ZERO),
            DecimalQuantizationLevel::BF16 => self.bfloat_16.append(additional, CorticalAreaNeuronPotential::QUANT_ZERO),
            DecimalQuantizationLevel::F32 => self.float_32.append(additional, CorticalAreaNeuronPotential::QUANT_ZERO),
            DecimalQuantizationLevel::F64 => self.float_64.append(additional, CorticalAreaNeuronPotential::QUANT_ZERO),
            DecimalQuantizationLevel::StorageF8 => {}
        }
    }

    /// Copies slots of a membrane potential quantization from another collection. `slots` gives the index there,
    /// then the one in here
    pub fn copy_from(&mut self, level: DecimalQuantizationLevel, other: &Self, slots: impl Iterator<Item = (usize, usize)>) {
        fn copy<Q: Copy>(to: &mut [Q], from: &[Q], slots: impl Iterator<Item = (usize, usize)>) {
            slots.for_each(|(from_index, to_index)| to[to_index] = from[from_index]);
        }
        match level {
            DecimalQuantizationLevel::F16 => copy(self.float_16.store_mut(), other.float_16.store(), slots),
            DecimalQuantizationLevel::BF16 => copy(self.bfloat_16.store_mut(), other.bfloat_16.store(), slots),
            DecimalQuantizationLevel::F32 => copy(self.float_32.store_mut(), other.float_32.store(), slots),
            DecimalQuantizationLevel::F64 => copy(self.float_64.store_mut(), other.float_64.store(), slots),
            DecimalQuantizationLevel::StorageF8 => {}
        }
    }

    /// Sets all slots of all membrane potential quantizations to 0
    pub fn clear(&mut self) {
        self.float_16.store_mut().fill(CorticalAreaNeuronPotential::QUANT_ZERO);
        self.bfloat_16.store_mut().fill(CorticalAreaNeuronPotential::QUANT_ZERO);
        self.float_32.store_mut().fill(CorticalAreaNeuronPotential::QUANT_ZERO);
        self.float_64.store_mut().fill(CorticalAreaNeuronPotential::QUANT_ZERO);
    }
}

/// Mutable access to every collection holding data of synapse model `SM`
pub struct RayonSynapseModelCollectionsMut<'a, FIQ: FeagiIndexQuantization, SM: SynapseV2VModelDefinition> {
    pub axon_bundles: &'a mut QuantIndexedVector<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>, RayonDataAxonBundleModelElement<SM>>,
    pub synapses: &'a mut QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, RayonDataSynapseModelElement<SM>>,
    /// None for models that can't be trained
    pub destination_neurons: Option<&'a mut QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>>,
}

/// A synapse model and quantization the Rayon connectome has storage for
pub trait RayonSynapseModel: SynapseV2VModelDefinition {
    /// Identifies this synapse model and quantization
    const DEFINITION: SMV2VDefinition;

    fn collections_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>) -> RayonSynapseModelCollectionsMut<'_, FIQ, Self>;

    fn axon_bundles<FIQ: FeagiIndexQuantization>(
        data: &RayonDataAxonBundleModelCollection<FIQ>,
    ) -> &QuantIndexedVector<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>, RayonDataAxonBundleModelElement<Self>>;

    fn synapses<FIQ: FeagiIndexQuantization>(
        data: &RayonDataSynapseModelCollection<FIQ>,
    ) -> &QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, RayonDataSynapseModelElement<Self>>;

    /// How many bursts back an axon bundle of this model looks at what the neurons at its ends did. The engine
    /// keeps spike trains that long for both areas. 0 for models that don't look back
    fn spike_train_bursts(_properties: &Self::AxonBundleDataProperties) -> usize {
        0
    }
}

/// A synapse model that learns, so the engine stores the neuron each of its synapses ends at
pub trait RayonLearningSynapseModel: RayonSynapseModel {
    fn destination_neurons<FIQ: FeagiIndexQuantization>(
        data: &RayonDataSynapseModelCollection<FIQ>,
    ) -> &QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>;
}

impl RayonSynapseModel for SMV2VMultiplierFloat32Definition {
    const DEFINITION: SMV2VDefinition = SMV2VDefinition::Multiplier(Self::AS_DEFINITION_QUANT_ENUM);

    fn collections_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>) -> RayonSynapseModelCollectionsMut<'_, FIQ, Self> {
        RayonSynapseModelCollectionsMut {
            axon_bundles: &mut data.axon_bundle_model_data.voxel_multiplier_float_32,
            synapses: &mut data.synapse_model_data.voxel_multiplier_float_32,
            destination_neurons: None,
        }
    }

    fn axon_bundles<FIQ: FeagiIndexQuantization>(
        data: &RayonDataAxonBundleModelCollection<FIQ>,
    ) -> &QuantIndexedVector<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>, RayonDataAxonBundleModelElement<Self>> {
        &data.voxel_multiplier_float_32
    }

    fn synapses<FIQ: FeagiIndexQuantization>(
        data: &RayonDataSynapseModelCollection<FIQ>,
    ) -> &QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, RayonDataSynapseModelElement<Self>> {
        &data.voxel_multiplier_float_32
    }
}

impl RayonSynapseModel for SMV2VPlasticFloat32Definition {
    const DEFINITION: SMV2VDefinition = SMV2VDefinition::Plastic(Self::AS_DEFINITION_QUANT_ENUM);

    fn spike_train_bursts(properties: &Self::AxonBundleDataProperties) -> usize {
        usize::from(properties.rule.window.bursts())
    }

    fn collections_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>) -> RayonSynapseModelCollectionsMut<'_, FIQ, Self> {
        RayonSynapseModelCollectionsMut {
            axon_bundles: &mut data.axon_bundle_model_data.voxel_plastic_float_32,
            synapses: &mut data.synapse_model_data.voxel_plastic_float_32,
            destination_neurons: Some(&mut data.synapse_model_data.voxel_plastic_float_32_destination_neurons),
        }
    }

    fn axon_bundles<FIQ: FeagiIndexQuantization>(
        data: &RayonDataAxonBundleModelCollection<FIQ>,
    ) -> &QuantIndexedVector<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>, RayonDataAxonBundleModelElement<Self>> {
        &data.voxel_plastic_float_32
    }

    fn synapses<FIQ: FeagiIndexQuantization>(
        data: &RayonDataSynapseModelCollection<FIQ>,
    ) -> &QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, RayonDataSynapseModelElement<Self>> {
        &data.voxel_plastic_float_32
    }
}

impl RayonLearningSynapseModel for SMV2VPlasticFloat32Definition {
    fn destination_neurons<FIQ: FeagiIndexQuantization>(
        data: &RayonDataSynapseModelCollection<FIQ>,
    ) -> &QuantIndexedVector<SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>, EngineNeuronIndex<FIQ::NeuronIndexCountQuant>> {
        &data.voxel_plastic_float_32_destination_neurons
    }
}

/// A membrane potential quantization there are neuron input slots of
pub trait RayonInputSlotQuant: QuantizedDecimalUnwrappedTrait {
    fn input_slots<FIQ: FeagiIndexQuantization>(
        data: &RayonDataNeuronInputSlotsCollection<FIQ>,
    ) -> &QuantIndexedVector<NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, CorticalAreaNeuronPotential<Self>>;
}

macro_rules! impl_rayon_input_slot_quant {
    ($($quant:ty => $field:ident),* $(,)?) => {
        $(
            impl RayonInputSlotQuant for $quant {
                fn input_slots<FIQ: FeagiIndexQuantization>(
                    data: &RayonDataNeuronInputSlotsCollection<FIQ>,
                ) -> &QuantIndexedVector<NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, CorticalAreaNeuronPotential<Self>> {
                    &data.$field
                }
            }
        )*
    };
}

impl_rayon_input_slot_quant!(
    f16 => float_16,
    bf16 => bfloat_16,
    f32 => float_32,
    f64 => float_64,
);

//endregion

//region Cortical area

// TODO Cortical data processor that takes from an entire incoming mapping set

// TODO Cortical Flag

// TODO Cortical Config

/// Holds Neuron Model Quantized Cortical Level Data
pub struct RayonDataCorticalModelCollection<FIQ: FeagiIndexQuantization> {
    pub exclusive_death_float_16: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMExclusiveDeathQuantFloat16>>,
    pub exclusive_death_bfloat_16: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMExclusiveDeathQuantBFloat16>>,
    pub exclusive_death_float_32: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMExclusiveDeathQuantFloat32>>,
    pub exclusive_death_float_64: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMExclusiveDeathQuantFloat64>>,
    pub exclusive_power_float_16: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMExclusivePowerQuantFloat16>>,
    pub exclusive_power_bfloat_16: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMExclusivePowerQuantBFloat16>>,
    pub exclusive_power_float_32: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMExclusivePowerQuantFloat32>>,
    pub exclusive_power_float_64: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMExclusivePowerQuantFloat64>>,
    pub feagi_simple_32_bit: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMFeagiSimpleQuantStandard32Bit>>,
    pub feagi_advanced_32_bit: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMFeagiAdvancedQuantStandard32Bit>>,
    pub feagi_legacy_32_bit: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMFeagiLegacyQuantStandard32Bit>>,
    pub memory_fire_hashing_32_bit: QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NMMemoryFireHashingQuantStandard32Bit>>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonDataCorticalModelCollection<FIQ> { // TODO swap to empty init, sized init, etc
    fn default() -> Self {
        Self {
            exclusive_death_float_16: QuantIndexedVector::default(),
            exclusive_death_bfloat_16: QuantIndexedVector::default(),
            exclusive_death_float_32: QuantIndexedVector::default(),
            exclusive_death_float_64: QuantIndexedVector::default(),
            exclusive_power_float_16: QuantIndexedVector::default(),
            exclusive_power_bfloat_16: QuantIndexedVector::default(),
            exclusive_power_float_32: QuantIndexedVector::default(),
            exclusive_power_float_64: QuantIndexedVector::default(),
            feagi_simple_32_bit: QuantIndexedVector::default(),
            feagi_advanced_32_bit: QuantIndexedVector::default(),
            feagi_legacy_32_bit: QuantIndexedVector::default(),
            memory_fire_hashing_32_bit: QuantIndexedVector::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RayonDataCorticalModelElement<
    NM: NeuronModel,
> {
    pub properties: NM::CorticalDataProperties,
    pub internal: NM::CorticalDataInternal,
    pub scratch: NM::CorticalDataScratch,
    pub variance: NM::CorticalDataVariance,
    /// The psp to use on neuron fire if psp_using_neuron_potential is disabled
    pub cortical_level_psp: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
}


/// Holds Neuron Model Quantized Neuron Level Data
pub struct RayonDataNeuronModelCollection<FIQ: FeagiIndexQuantization> {
    pub exclusive_death_float_16: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMExclusiveDeathQuantFloat16>>,
    pub exclusive_death_bfloat_16: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMExclusiveDeathQuantBFloat16>>,
    pub exclusive_death_float_32: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMExclusiveDeathQuantFloat32>>,
    pub exclusive_death_float_64: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMExclusiveDeathQuantFloat64>>,
    pub exclusive_power_float_16: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMExclusivePowerQuantFloat16>>,
    pub exclusive_power_bfloat_16: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMExclusivePowerQuantBFloat16>>,
    pub exclusive_power_float_32: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMExclusivePowerQuantFloat32>>,
    pub exclusive_power_float_64: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMExclusivePowerQuantFloat64>>,
    pub feagi_simple_32_bit: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMFeagiSimpleQuantStandard32Bit>>,
    pub feagi_advanced_32_bit: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMFeagiAdvancedQuantStandard32Bit>>,
    pub feagi_legacy_32_bit: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMFeagiLegacyQuantStandard32Bit>>,
    pub memory_fire_hashing_32_bit: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NMMemoryFireHashingQuantStandard32Bit>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RayonDataNeuronModelElement<
    NM: NeuronModel,
> {
    pub internal: NM::NeuronDataInternal,
    pub scratch: NM::NeuronDataScratch,
    pub variance: NM::NeuronDataVariance,
    /// Divides the outgoing potential if psp uniformity is disabled. 1 if the neuron has no
    /// outgoing connections
    pub inversed_outgoing_connection_count: InverseOutgoingConnectionCount<NM::MembranePotentialQuant>,
}

pub struct RayonDataNeuronMembranePotentialsCollection<FIQ: FeagiIndexQuantization> {
    pub exclusive_death_float_16: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMExclusiveDeathQuantFloat16 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_death_bfloat_16: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMExclusiveDeathQuantBFloat16 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_death_float_32: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMExclusiveDeathQuantFloat32 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_death_float_64: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMExclusiveDeathQuantFloat64 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_power_float_16: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMExclusivePowerQuantFloat16 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_power_bfloat_16: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMExclusivePowerQuantBFloat16 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_power_float_32: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMExclusivePowerQuantFloat32 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_power_float_64: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMExclusivePowerQuantFloat64 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub feagi_simple_32_bit: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMFeagiSimpleQuantStandard32Bit as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub feagi_advanced_32_bit: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMFeagiAdvancedQuantStandard32Bit as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub feagi_legacy_32_bit: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMFeagiLegacyQuantStandard32Bit as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub memory_fire_hashing_32_bit: QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<<NMMemoryFireHashingQuantStandard32Bit as MembranePotentialQuantization>::MembranePotentialQuant>>,
}

/// Mutable access to every collection holding data of neuron model `NM`
pub struct RayonNeuronModelCollectionsMut<'a, FIQ: FeagiIndexQuantization, NM: NeuronModel> {
    pub cortical: &'a mut QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<NM>>,
    pub neurons: &'a mut QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, RayonDataNeuronModelElement<NM>>,
    pub potentials: &'a mut QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<NM::MembranePotentialQuant>>,
}

/// A neuron model and quantization the Rayon connectome has storage for
pub trait RayonNeuronModel: NeuronModel {
    fn collections_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>) -> RayonNeuronModelCollectionsMut<'_, FIQ, Self>;

    /// The potentials of every neuron of this model
    fn potentials<FIQ: FeagiIndexQuantization>(
        data: &RayonDataNeuronMembranePotentialsCollection<FIQ>,
    ) -> &QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<Self::MembranePotentialQuant>>;

    /// The cortical level data of every area of this model
    fn cortical_data<FIQ: FeagiIndexQuantization>(
        data: &RayonDataCorticalModelCollection<FIQ>,
    ) -> &QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<Self>>;

    /// How many bursts back a neuron of this model looks at what it did itself, for these properties. The engine keeps
    /// spike trains that long for its area and passes each neuron its own. 0 for models that don't look back
    fn spike_train_bursts(_cortical_properties: &Self::CorticalDataProperties) -> usize {
        0
    }

    /// The scratch of an area with these properties, with what the dynamics work out from them filled in
    fn settled_cortical_scratch<FIQ: FeagiIndexQuantization>(
        layout: &NeuronLayoutOf<FIQ, Self>,
        properties: &Self::CorticalDataProperties,
        internal: &Self::CorticalDataInternal,
    ) -> Self::CorticalDataScratch;
}

/// `[function]` after a model names what answers `spike_train_bursts` for it
macro_rules! impl_rayon_neuron_model {
    ($($nm:ty => $field:ident $([$spike_train_bursts:path])?),* $(,)?) => {
        $(
            impl RayonNeuronModel for $nm {
                fn collections_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>) -> RayonNeuronModelCollectionsMut<'_, FIQ, Self> {
                    RayonNeuronModelCollectionsMut {
                        cortical: &mut data.cortical_model_data.$field,
                        neurons: &mut data.neuron_model_data.$field,
                        potentials: &mut data.neuron_potentials.$field,
                    }
                }

                fn potentials<FIQ: FeagiIndexQuantization>(
                    data: &RayonDataNeuronMembranePotentialsCollection<FIQ>,
                ) -> &QuantIndexedVector<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronPotential<Self::MembranePotentialQuant>> {
                    &data.$field
                }

                fn cortical_data<FIQ: FeagiIndexQuantization>(
                    data: &RayonDataCorticalModelCollection<FIQ>,
                ) -> &QuantIndexedVector<NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, RayonDataCorticalModelElement<Self>> {
                    &data.$field
                }

                fn settled_cortical_scratch<FIQ: FeagiIndexQuantization>(
                    layout: &NeuronLayoutOf<FIQ, Self>,
                    properties: &Self::CorticalDataProperties,
                    internal: &Self::CorticalDataInternal,
                ) -> Self::CorticalDataScratch {
                    let mut scratch = <Self as NeuronModel>::generate_cortical_scratch::<FIQ>(layout, properties, internal);
                    <CPUParallelNeuronDynamics<FIQ, <Self as NeuronModel>::QuantKind> as NeuronCPUParallelDynamics<FIQ, Self>>::process_model_cortical_area_properties(
                        properties,
                        &mut scratch,
                    );
                    scratch
                }

                $(
                    fn spike_train_bursts(cortical_properties: &Self::CorticalDataProperties) -> usize {
                        $spike_train_bursts(cortical_properties)
                    }
                )?
            }
        )*
    };
}

/// Runs `$body` with `$NM` as the neuron model of an `NMKind`, or `$unsupported` if the connectome
/// has no storage for it
macro_rules! with_neuron_model {
    ($kind:expr, $NM:ident => $body:expr, _ => $unsupported:expr) => {
        match $kind {
            ::connectome_basis::neuron_models::neuron_models::NMKind::ExclusiveDeath(::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind::Float16(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_16::NMExclusiveDeathQuantFloat16;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::ExclusiveDeath(::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind::BFloat16(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_bfloat_16::NMExclusiveDeathQuantBFloat16;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::ExclusiveDeath(::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind::Float32(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_32::NMExclusiveDeathQuantFloat32;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::ExclusiveDeath(::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantKind::Float64(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_64::NMExclusiveDeathQuantFloat64;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::ExclusivePower(::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind::Float16(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::ExclusivePower(::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind::BFloat16(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::ExclusivePower(::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind::Float32(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::ExclusivePower(::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind::Float64(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::FeagiAdvanced(::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantKind::Standard32Bit(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::FeagiSimple(::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantKind::Standard32Bit(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::FeagiLegacy(::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind::Standard32Bit(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMKind::MemoryFireHashing(::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantKind::Standard32Bit(_)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
                $body
            }
        }
    };
}
pub(super) use with_neuron_model;

/// Runs `$body` with the neurogenesis inside `$neurogenesis` as `$inner` and its neuron model as `$NM`
#[cfg(feature = "allow-reshape-edits")]
macro_rules! with_neurogenesis {
    ($neurogenesis:expr, $inner:ident, $NM:ident => $body:expr) => {
        match $neurogenesis {
            ::connectome_basis::neuron_models::neuron_models::NMEnum::ExclusiveDeath(::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantEnum::Float16($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_16::NMExclusiveDeathQuantFloat16;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::ExclusiveDeath(::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantEnum::BFloat16($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_bfloat_16::NMExclusiveDeathQuantBFloat16;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::ExclusiveDeath(::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantEnum::Float32($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_32::NMExclusiveDeathQuantFloat32;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::ExclusiveDeath(::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantEnum::Float64($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_64::NMExclusiveDeathQuantFloat64;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::ExclusivePower(::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum::Float16($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::ExclusivePower(::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum::BFloat16($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::ExclusivePower(::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum::Float32($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::ExclusivePower(::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum::Float64($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::FeagiSimple(::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantEnum::Standard32Bit($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::FeagiAdvanced(::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantEnum::Standard32Bit($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::FeagiLegacy(::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum::Standard32Bit($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
                $body
            }
            ::connectome_basis::neuron_models::neuron_models::NMEnum::MemoryFireHashing(::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantEnum::Standard32Bit($inner)) => {
                type $NM = ::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
                $body
            }
        }
    };
}
#[cfg(feature = "allow-reshape-edits")]
pub(super) use with_neurogenesis;

/// Runs `$body` with `$SM` as the synapse model of an `SMV2VDefinition`
#[cfg(feature = "allow-reshape-edits")]
macro_rules! with_synapse_model {
    ($definition:expr, $SM:ident => $body:expr) => {
        match $definition {
            ::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VDefinition::Multiplier(::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantDefinition::Float32(_)) => {
                type $SM = ::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
                $body
            }
            ::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VDefinition::Plastic(::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantDefinition::Float32(_)) => {
                type $SM = ::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
                $body
            }
        }
    };
}
#[cfg(feature = "allow-reshape-edits")]
pub(super) use with_synapse_model;

/// Runs `$body` with the synaptogenesis inside an `SMV2VData` as `$inner` and its synapse model as `$SM`
#[cfg(feature = "allow-reshape-edits")]
macro_rules! with_synaptogenesis {
    ($mapping:expr, $inner:ident, $SM:ident => $body:expr) => {
        match $mapping {
            ::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData::Multiplier(::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum::Float32($inner)) => {
                #[allow(dead_code)]
                type $SM = ::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
                $body
            }
            ::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData::Plastic(::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum::Float32($inner)) => {
                #[allow(dead_code)]
                type $SM = ::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
                $body
            }
        }
    };
}
#[cfg(feature = "allow-reshape-edits")]
pub(super) use with_synaptogenesis;

impl_rayon_neuron_model!(
    NMExclusiveDeathQuantFloat16 => exclusive_death_float_16,
    NMExclusiveDeathQuantBFloat16 => exclusive_death_bfloat_16,
    NMExclusiveDeathQuantFloat32 => exclusive_death_float_32,
    NMExclusiveDeathQuantFloat64 => exclusive_death_float_64,
    NMExclusivePowerQuantFloat16 => exclusive_power_float_16,
    NMExclusivePowerQuantBFloat16 => exclusive_power_bfloat_16,
    NMExclusivePowerQuantFloat32 => exclusive_power_float_32,
    NMExclusivePowerQuantFloat64 => exclusive_power_float_64,
    NMFeagiSimpleQuantStandard32Bit => feagi_simple_32_bit,
    NMFeagiAdvancedQuantStandard32Bit => feagi_advanced_32_bit,
    NMFeagiLegacyQuantStandard32Bit => feagi_legacy_32_bit [crate::neuron_model_dynamics::feagi_legacy::spike_train_bursts],
    NMMemoryFireHashingQuantStandard32Bit => memory_fire_hashing_32_bit,
);



//endregion





