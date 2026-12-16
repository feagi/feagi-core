use burst_basis::connectome_editing::EngineConnectomeData;
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use connectome_basis::synapse_model::wrapped_indexing::{EngineAxonBundleIndex, EngineSynapseIndex, SynapseModelAxonBundleQuantIndex, SynapseModelSynapseQuantIndex};
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_bfloat_16::NMExclusiveDeathQuantBFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_16::NMExclusiveDeathQuantFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_32::NMExclusiveDeathQuantFloat32;
use connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_64::NMExclusiveDeathQuantFloat64;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
use connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use connectome_basis::neuron_models::neuron_models::{FlatNeuronModelQuantEnum, NMKind};
use feagi_basis::{create_wrapped_quantized_unsigned_integer, BurstDelta, BurstIndex};
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use rayon::iter::{IndexedParallelIterator, ParallelIterator};
use connectome_basis::neuron_layout::NeuronLayoutEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::shared_structs::{CorticalAreaUbiquitousFlags, PerNeuronUbiquitousFlags};
// TODO Macroize all this

pub struct RayonConnectome<FIQ: FeagiIndexQuantization> {
    pub phase_1_cortical_dynamics: RayonPhase1CorticalDynamics<FIQ>,
    pub phase_2_neuron_dynamics: RayonPhase2NeuronDynamics<FIQ>,
    // TODO restore modulators
    pub phase_4_axon_bundle_dynamics: RayonPhase4AxonBundleDynamics<FIQ>,
    pub phase_5_synapse_dynamics: RayonPhase5SynapseDynamics<FIQ>,
    pub phase_6_consolidator_dynamics: RayonPhase6Consolidator<FIQ>,
    
    pub table_cortical: RayonTableCorticalCollection<FIQ>,
    pub table_axon_bundle: RayonTableAxonBundleCollection<FIQ>,
    
    pub cortical_model_data: RayonDataCorticalModelCollection<FIQ>,
    pub neuron_model_data: RayonDataNeuronModelCollection<FIQ>,
    pub neuron_potentials: RayonDataNeuronMembranePotentialsCollection<FIQ>,

    pub visualizer_arr: ()
}

impl<FIQ: FeagiIndexQuantization> Default for RayonConnectome<FIQ> {
    fn default() -> Self {
        Self {
            phase_1_cortical_dynamics: RayonPhase1CorticalDynamics { cortical_indexes_dynamics: QuantIndexedVector::default() },
            phase_2_neuron_dynamics: RayonPhase2NeuronDynamics { neuron_indexes_dynamics: QuantIndexedVector::default(), neuron_flags: QuantIndexedVector::default() },
            phase_4_axon_bundle_dynamics: RayonPhase4AxonBundleDynamics { axon_bundle_indexes_dynamics: QuantIndexedVector::default() },
            phase_5_synapse_dynamics: RayonPhase5SynapseDynamics { synapse_indexes_dynamics: QuantIndexedVector::default() },
            phase_6_consolidator_dynamics: RayonPhase6Consolidator { consolidator: QuantIndexedVector::default() },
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
            },
            visualizer_arr: (),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> EngineConnectomeData<FIQ> for RayonConnectome<FIQ> {
    // TODO maybe phases belong here?
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {

    pub(super) fn burst_phase_1_cortical_dynamics(&mut self) {

    }

    pub(super) fn burst_phase_2_neuron_dynamics(&mut self, current_burst: &BurstIndex) {

        let RayonConnectome {
            phase_2_neuron_dynamics,
            table_cortical,
            cortical_model_data,
            neuron_model_data,
            neuron_potentials,
            ..
        } = self;

        // Per neuron data is only written through `get_mut_par`, so the closure shares everything
        let table_cortical = &*table_cortical;
        let cortical_model_data = &*cortical_model_data;
        let neuron_model_data = &*neuron_model_data;
        let neuron_potentials = &*neuron_potentials;

        let delta = BurstDelta::from_burst_indexes(current_burst, current_burst); // TODO

        phase_2_neuron_dynamics.neuron_indexes_dynamics.rayon_iter().enumerate().for_each(|(neuron_index, cortical_index_of_neuron)| {
            let neuron_index = EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(neuron_index);
            let this_cortical_area_table = table_cortical.cortical_lookups.get(*cortical_index_of_neuron).unwrap();
            let neuron_layout_enum = &this_cortical_area_table.neuron_layout_enum;
            let neuron_local_index = this_cortical_area_table.engine_neuron_index_to_local_index(&neuron_index);
            let neuron_quant_index = this_cortical_area_table.engine_neuron_index_to_model_quant_index(&neuron_index);
            let neuron_quant_enum = this_cortical_area_table.neuron_model_quant_identifier;

            // SAFETY: every engine neuron maps to its own `neuron_quant_index` (the
            // allocator must guarantee this), so no two iterations write the same element
            
            match neuron_quant_enum {
                NMKind::ExclusivePower(NMExclusivePowerQuantKind::Float32(NMExclusivePowerQuantFloat32)) => {
                    let neuron_potential = unsafe { neuron_potentials.exclusive_power_float_32.get_mut_par(neuron_quant_index) };
                    let layout_data = neuron_layout_enum.as_voxel().unwrap(); // cortical_layouts.voxel.get(cortical_layout_index).unwrap();
                    let cortical_quant_data = cortical_model_data.exclusive_power_float_32.get(this_cortical_area_table.model_cortical_quant_start).unwrap();
                    let neuron_quant_data = unsafe { neuron_model_data.exclusive_power_float_32.get_mut_par(neuron_quant_index) };

                    let RayonDataNeuronModelElement {
                        internal: neuron_internal,
                        scratch: neuron_scratch,
                        variance: neuron_variance
                    } = neuron_quant_data;

                    let is_firing = <CPUParallelNeuronDynamics<FIQ, NMExclusivePowerQuantKind> // TODO use the process_neuron_dynamics_for_psp, this one is an inner! 
                    as NeuronCPUParallelDynamics<FIQ, NMExclusivePowerQuantFloat32>>
                    ::process_model_neuron_dynamics
                        ( 
                            neuron_potential,
                            &delta,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance
                    );
                }
                NMKind::ExclusivePower(_) => {
                    panic!("Other Quants not supported yet!");
                }
                NMKind::FeagiLegacy(NMFeagiLegacyQuantKind::Standard32Bit(_)) => {
                    let neuron_potential = unsafe { neuron_potentials.feagi_legacy_32_bit.get_mut_par(neuron_quant_index) };
                    let layout_data = neuron_layout_enum.as_voxel().unwrap();
                    let cortical_quant_data = cortical_model_data.feagi_legacy_32_bit.get(this_cortical_area_table.model_cortical_quant_start).unwrap();
                    let neuron_quant_data = unsafe { neuron_model_data.feagi_legacy_32_bit.get_mut_par(neuron_quant_index) };

                    let RayonDataNeuronModelElement {
                        internal: neuron_internal,
                        scratch: neuron_scratch,
                        variance: neuron_variance
                    } = neuron_quant_data;

                    let is_firing = <CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind> // TODO use the process_neuron_dynamics_for_psp, this one is an inner!
                    as NeuronCPUParallelDynamics<FIQ, NMFeagiLegacyQuantStandard32Bit>>
                    ::process_model_neuron_dynamics
                        (
                            neuron_potential,
                            &delta,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance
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
                        variance: neuron_variance
                    } = neuron_quant_data;

                    let is_firing = <CPUParallelNeuronDynamics<FIQ, NMFeagiAdvancedQuantKind> // TODO use the process_neuron_dynamics_for_psp, this one is an inner!
                    as NeuronCPUParallelDynamics<FIQ, NMFeagiAdvancedQuantStandard32Bit>>
                    ::process_model_neuron_dynamics
                        (
                            neuron_potential,
                            &delta,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance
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
                        variance: neuron_variance
                    } = neuron_quant_data;

                    let is_firing = <CPUParallelNeuronDynamics<FIQ, NMFeagiSimpleQuantKind> // TODO use the process_neuron_dynamics_for_psp, this one is an inner!
                    as NeuronCPUParallelDynamics<FIQ, NMFeagiSimpleQuantStandard32Bit>>
                    ::process_model_neuron_dynamics
                        (
                            neuron_potential,
                            &delta,
                            layout_data,
                            &neuron_local_index,
                            &cortical_quant_data.properties,
                            &cortical_quant_data.internal,
                            &cortical_quant_data.scratch,
                            neuron_internal,
                            neuron_scratch,
                            neuron_variance
                    );
                }
                _ => {
                    panic!("Unsupported QuantKind");
                }
            }
        });
    }

    /*
    pub(super) fn burst_phase_3(&mut self) {

    }
     */

    pub(super) fn burst_phase_4_axon_bundle_dynamics(&mut self) {

    }

    pub(super) fn burst_phase_5_synapse_dynamics(&mut self) {

    }

    pub(super) fn burst_phase_6_synapse_consolidation(&mut self) {

    }



}

// These single vectors are parallelized on to do a phase
//region Phases

// TODO Modulators?

/// Iterating over all cortical areas with cortical level dynamics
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

// TODO neuron activity / visualizer / summerizer / Bring back Spike Train?

/// Iterating over all axon bundles that have axon bundle dynamics
pub struct RayonPhase4AxonBundleDynamics<FIQ: FeagiIndexQuantization> {
    pub axon_bundle_indexes_dynamics: QuantIndexedVector<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>
}

/// Iterating over all synapses that have synapse dynamics
pub struct RayonPhase5SynapseDynamics<FIQ: FeagiIndexQuantization> {
    pub synapse_indexes_dynamics: QuantIndexedVector<EngineSynapseIndex<FIQ::SynapseIndexCountQuant>, EngineSynapseIndex<FIQ::SynapseIndexCountQuant>>
}

/// Combining sensor output and multiple synapse outputs in a summing fashion to a 
pub struct RayonPhase6Consolidator<FIQ: FeagiIndexQuantization> {
    pub consolidator: QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, FIQ>
}

// TODO multistage consolidator again?


//endregion

// Effectively index lookups
//region Tables

/// With an engine cortical index, lookup where various cortical area / neuron properties are
pub struct RayonTableCorticalCollection<FIQ: FeagiIndexQuantization> {
    pub cortical_lookups: QuantIndexedVector<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, RayonTableCorticalElement<FIQ>>
}

/// Universal cortical properties, looked up by engine cortical index
pub struct RayonTableCorticalElement<FIQ: FeagiIndexQuantization> {
    pub neuron_layout_enum: NeuronLayoutEnum<FIQ>,
    pub engine_neuron_start: EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, // engine index minus this is the local index
    pub model_neuron_quant_start: NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, // local index plus this is the quant index
    pub model_cortical_quant_start: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub neuron_model_quant_identifier: NMKind,
    pub cortical_flags: CorticalAreaUbiquitousFlags
    // engine alerts
    //
    // universal config (quant?)
}

impl<FIQ: FeagiIndexQuantization> RayonTableCorticalElement<FIQ> {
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

pub struct RayonTableAxonBundleCollection<FIQ: FeagiIndexQuantization> {
    pub axon_bundle_lookups: QuantIndexedVector<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, RayonTableAxonBundleElement<FIQ>>
}

pub struct RayonTableAxonBundleElement<FIQ: FeagiIndexQuantization> {
    pub model_synapse_quant_start: SynapseModelSynapseQuantIndex<FIQ::SynapseIndexCountQuant>,
    pub model_axon_bundle_quant_start: SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>,
    // axon bundle flags
    // synapse model identifier
}

// Axon Bundle

// Synapse

// Combiner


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
}

#[derive(Debug, Clone, PartialEq)]
pub struct RayonDataNeuronModelElement<
    NM: NeuronModel,
> {
    pub internal: NM::NeuronDataInternal,
    pub scratch: NM::NeuronDataScratch,
    pub variance: NM::NeuronDataVariance,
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
}

macro_rules! impl_rayon_neuron_model {
    ($($nm:ty => $field:ident),* $(,)?) => {
        $(
            impl RayonNeuronModel for $nm {
                fn collections_mut<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>) -> RayonNeuronModelCollectionsMut<'_, FIQ, Self> {
                    RayonNeuronModelCollectionsMut {
                        cortical: &mut data.cortical_model_data.$field,
                        neurons: &mut data.neuron_model_data.$field,
                        potentials: &mut data.neuron_potentials.$field,
                    }
                }
            }
        )*
    };
}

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
    NMFeagiLegacyQuantStandard32Bit => feagi_legacy_32_bit,
);



//endregion





