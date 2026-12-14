use burst_basis::connectome_editing::EngineConnectomeData;
use connectome_basis::neuron_model::model_data::{CorticalDataInternalSpecification, CorticalDataPropertiesSpecification, CorticalDataScratchSpecification, CorticalDataVarianceSpecification};
use connectome_basis::neuron_model::neuron_layout::single_stepped_dynamic::NeuronLayoutSingleSteppedDynamic;
use connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_model::NeuronModel;
use connectome_basis::neuron_model::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use connectome_basis::synapse_model::wrapped_indexing::{EngineAxonBundleIndex, EngineSynapseIndex, SynapseModelAxonBundleQuantIndex, SynapseModelSynapseQuantIndex};
use connectome_models::neuron_models::models::exclusive_death::quantizations::quant_bfloat_16::NMExclusiveDeathQuantBFloat16;
use connectome_models::neuron_models::models::exclusive_death::quantizations::quant_float_16::NMExclusiveDeathQuantFloat16;
use connectome_models::neuron_models::models::exclusive_death::quantizations::quant_float_32::NMExclusiveDeathQuantFloat32;
use connectome_models::neuron_models::models::exclusive_death::quantizations::quant_float_64::NMExclusiveDeathQuantFloat64;
use connectome_models::neuron_models::models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
use connectome_models::neuron_models::models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
use connectome_models::neuron_models::models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use connectome_models::neuron_models::models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
use connectome_models::neuron_models::models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
use connectome_models::neuron_models::models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use connectome_models::neuron_models::models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use connectome_models::neuron_models::models::FlatNeuronModelQuantEnum;
use feagi_basis::{create_wrapped_quantized_unsigned_integer, BurstDelta, BurstIndex};
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::shared_structs::CorticalAreaUbiquitousFlags;
// TODO Macroize all this

pub struct RayonData<FIQ: FeagiIndexQuantization> {
    pub phase_1_cortical_dynamics: RayonPhase1CorticalDynamics<FIQ>,
    pub phase_2_neuron_dynamics: RayonPhase2NeuronDynamics<FIQ>,
    // TODO restore modulators
    pub phase_4_axon_bundle_dynamics: RayonPhase4AxonBundleDynamics<FIQ>,
    pub phase_5_synapse_dynamics: RayonPhase5SynapseDynamics<FIQ>,
    pub phase_6_consolidator_dynamics: RayonPhase6Consolidator<FIQ>,
    
    pub table_cortical: RayonTableCorticalCollection<FIQ>,
    pub table_axon_bundle: RayonTableAxonBundleCollection<FIQ>,
    
    pub cortical_layouts: RayonDataCorticalLayoutCollection<FIQ>,
    pub cortical_model_data: RayonDataCorticalModelCollection,
    pub neuron_model_data: RayonDataNeuronModelCollection,
    pub neuron_potentials: RayonDataNeuronMembranePotentialsCollection,

    pub visualizer_arr: ()
}

impl<FIQ: FeagiIndexQuantization> Default for RayonData<FIQ> {
    fn default() -> Self {
        Self {
            phase_1_cortical_dynamics: RayonPhase1CorticalDynamics { cortical_indexes_dynamics: vec![] },
            phase_2_neuron_dynamics: RayonPhase2NeuronDynamics { neuron_indexes_dynamics: vec![] },
            phase_4_axon_bundle_dynamics: RayonPhase4AxonBundleDynamics { axon_bundle_indexes_dynamics: vec![] },
            phase_5_synapse_dynamics: RayonPhase5SynapseDynamics { synapse_indexes_dynamics: vec![] },
            phase_6_consolidator_dynamics: RayonPhase6Consolidator { consolidator: vec![] },
            table_cortical: RayonTableCorticalCollection { cortical_lookups: vec![] },
            table_axon_bundle: RayonTableAxonBundleCollection { axon_bundle_lookups: vec![] },
            cortical_layouts: RayonDataCorticalLayoutCollection { single_step_dynamic: vec![], voxel: vec![] },
            cortical_model_data: Default::default(),
            neuron_model_data: RayonDataNeuronModelCollection {
                exclusive_death_float_16: vec![],
                exclusive_death_bfloat_16: vec![],
                exclusive_death_float_32: vec![],
                exclusive_death_float_64: vec![],
                exclusive_power_float_16: vec![],
                exclusive_power_bfloat_16: vec![],
                exclusive_power_float_32: vec![],
                exclusive_power_float_64: vec![],
                feagi_simple_32_bit: vec![],
                feagi_advanced_32_bit: vec![],
            },
            neuron_potentials: RayonDataNeuronMembranePotentialsCollection {
                exclusive_death_float_16: vec![],
                exclusive_death_bfloat_16: vec![],
                exclusive_death_float_32: vec![],
                exclusive_death_float_64: vec![],
                exclusive_power_float_16: vec![],
                exclusive_power_bfloat_16: vec![],
                exclusive_power_float_32: vec![],
                exclusive_power_float_64: vec![],
                feagi_simple_32_bit: vec![],
                feagi_advanced_32_bit: vec![],
            },
            visualizer_arr: (),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> EngineConnectomeData<FIQ> for RayonData<FIQ> {
    // TODO maybe phases belong here?
}

impl<FIQ: FeagiIndexQuantization> RayonData<FIQ> {

    pub(super) fn burst_phase_1_cortical_dynamics(&mut self) {

    }

    pub(super) fn burst_phase_2_neuron_dynamics(&mut self, current_burst: &BurstIndex) {

        let RayonData {
            phase_2_neuron_dynamics,
            table_cortical,
            cortical_layouts,
            cortical_model_data,
            neuron_model_data,
            neuron_potentials,
            ..
        } = self;


        for (neuron_index, cortical_index_of_neuron) in phase_2_neuron_dynamics.neuron_indexes_dynamics.iter().enumerate() {
            let neuron_index = EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(neuron_index);
            let neurons_cortical_table = table_cortical.cortical_lookups.get(cortical_index_of_neuron.quant_to_usize()).unwrap();
            let cortical_layout_index = neurons_cortical_table.layout_cortical_index;
            let neuron_local_index = neurons_cortical_table.engine_neuron_index_to_local_index(&neuron_index);
            let neuron_quant_index = neurons_cortical_table.engine_neuron_index_to_model_quant_index(&neuron_index);
            let neuron_quant_enum = neurons_cortical_table.neuron_model_quant_identifier;

            match neuron_quant_enum {
                FlatNeuronModelQuantEnum::ExclusivePowerQuantFloat32 => {

                    let neuron_potential = neuron_potentials.exclusive_power_float_32.get_mut(neuron_quant_index.quant_to_usize()).unwrap();
                    let layout_data = cortical_layouts.voxel.get(cortical_layout_index.quant_to_usize()).unwrap();
                    let cortical_quant_data = cortical_model_data.exclusive_power_float_32.get(neuron_quant_index.quant_to_usize()).unwrap();
                    let neuron_quant_data = neuron_model_data.exclusive_power_float_32.get_mut(neuron_quant_index.quant_to_usize()).unwrap();
                    
                    let RayonDataNeuronModelElement {
                        internal: neuron_internal,
                        scratch: neuron_scratch,
                        variance: neuron_variance
                    } = neuron_quant_data;
                    
                    let delta = BurstDelta::from_burst_indexes(current_burst, current_burst); // TODO

                    let is_firing = <CPUParallelNeuronDynamics<FIQ, NMExclusivePowerQuantKind>
                    as NeuronCPUParallelDynamics<FIQ, NMExclusivePowerQuantFloat32>>::process_model_neuron_dynamics( // TODO use the process_neuron_dynamics_for_psp, this one is an inner!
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
            }
        }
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
    pub cortical_indexes_dynamics: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>
}

/// Iterating over all neurons with neuron level dynamics
pub struct RayonPhase2NeuronDynamics<FIQ: FeagiIndexQuantization> {
    /// This vector has one element per neuron for the cortical index it is under
    pub neuron_indexes_dynamics: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>
}

// TODO neuron activity / visualizer / summerizer / Bring back Spike Train?

/// Iterating over all axon bundles that have axon bundle dynamics
pub struct RayonPhase4AxonBundleDynamics<FIQ: FeagiIndexQuantization> {
    pub axon_bundle_indexes_dynamics: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>
}

/// Iterating over all synapses that have synapse dynamics
pub struct RayonPhase5SynapseDynamics<FIQ: FeagiIndexQuantization> {
    pub synapse_indexes_dynamics: Vec<EngineSynapseIndex<FIQ::SynapseIndexCountQuant>>
}

/// Combining sensor output and multiple synapse outputs in a summing fashion to a 
pub struct RayonPhase6Consolidator<FIQ: FeagiIndexQuantization> {
    pub consolidator: Vec<FIQ>
}

// TODO multistage consolidator again?


//endregion

// Effectively index lookups
//region Tables

/// With an engine cortical index, lookup where various cortical area / neuron properties are
pub struct RayonTableCorticalCollection<FIQ: FeagiIndexQuantization> {
    pub cortical_lookups: Vec<RayonTableCorticalElement<FIQ>>
}

pub struct RayonTableCorticalElement<FIQ: FeagiIndexQuantization> {
    pub model_neuron_quant_start: NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>, // engine index minus this is quant index
    pub local_neuron_start: CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, // engine index minus this is the local index
    pub model_cortical_quant_start: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub layout_cortical_index: LayoutCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub neuron_model_quant_identifier: FlatNeuronModelQuantEnum,
    pub cortical_flags: CorticalAreaUbiquitousFlags
    // engine alerts
    //
    // universal config (quant?)
}

impl<FIQ: FeagiIndexQuantization> RayonTableCorticalElement<FIQ> {
    fn engine_neuron_index_to_model_quant_index(&self, engine_index: &EngineNeuronIndex<FIQ::NeuronIndexCountQuant>) -> NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant> {
        let a = engine_index.deref() - self.model_neuron_quant_start.deref();
        NeuronModelNeuronQuantIndex::new(a)
    }

    fn engine_neuron_index_to_local_index(&self, engine_index: &EngineNeuronIndex<FIQ::NeuronIndexCountQuant>) -> CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant> {
        let a = engine_index.deref() - self.local_neuron_start.deref();
        CorticalAreaNeuronLocalIndex::new(a)
    }
}



// TODO Spike Trains reintoduce

pub struct RayonTableAxonBundleCollection<FIQ: FeagiIndexQuantization> {
    pub axon_bundle_lookups: Vec<RayonTableAxonBundleElement<FIQ>>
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


/// Holds cortical Neuron Layout Data (dimensions, length, etc)
pub struct RayonDataCorticalLayoutCollection<FIQ: FeagiIndexQuantization> {
    pub single_step_dynamic: Vec<NeuronLayoutSingleSteppedDynamic<FIQ>>,
    pub voxel: Vec<NeuronLayoutVoxel<FIQ>>
}

impl<FIQ: FeagiIndexQuantization> Default for RayonDataCorticalLayoutCollection<FIQ> {
    fn default() -> Self {
        todo!()
    }
}


/// Holds Neuron Model Quantized Cortical Level Data
pub struct RayonDataCorticalModelCollection {
    pub exclusive_death_float_16: Vec<RayonDataCorticalModelElement<NMExclusiveDeathQuantFloat16>>,
    pub exclusive_death_bfloat_16: Vec<RayonDataCorticalModelElement<NMExclusiveDeathQuantBFloat16>>,
    pub exclusive_death_float_32: Vec<RayonDataCorticalModelElement<NMExclusiveDeathQuantFloat32>>,
    pub exclusive_death_float_64: Vec<RayonDataCorticalModelElement<NMExclusiveDeathQuantFloat64>>,
    pub exclusive_power_float_16: Vec<RayonDataCorticalModelElement<NMExclusivePowerQuantFloat16>>,
    pub exclusive_power_bfloat_16: Vec<RayonDataCorticalModelElement<NMExclusivePowerQuantBFloat16>>,
    pub exclusive_power_float_32: Vec<RayonDataCorticalModelElement<NMExclusivePowerQuantFloat32>>,
    pub exclusive_power_float_64: Vec<RayonDataCorticalModelElement<NMExclusivePowerQuantFloat64>>,
    pub feagi_simple_32_bit: Vec<RayonDataCorticalModelElement<NMFeagiSimpleQuantStandard32Bit>>,
    pub feagi_advanced_32_bit: Vec<RayonDataCorticalModelElement<NMFeagiAdvancedQuantStandard32Bit>>,
}

impl Default for RayonDataCorticalModelCollection { // TODO swap to empty init, sized init, etc
    fn default() -> Self {
        todo!()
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
}


/// Holds Neuron Model Quantized Neuron Level Data
pub struct RayonDataNeuronModelCollection {
    pub exclusive_death_float_16: Vec<RayonDataNeuronModelElement<NMExclusiveDeathQuantFloat16>>,
    pub exclusive_death_bfloat_16: Vec<RayonDataNeuronModelElement<NMExclusiveDeathQuantBFloat16>>,
    pub exclusive_death_float_32: Vec<RayonDataNeuronModelElement<NMExclusiveDeathQuantFloat32>>,
    pub exclusive_death_float_64: Vec<RayonDataNeuronModelElement<NMExclusiveDeathQuantFloat64>>,
    pub exclusive_power_float_16: Vec<RayonDataNeuronModelElement<NMExclusivePowerQuantFloat16>>,
    pub exclusive_power_bfloat_16: Vec<RayonDataNeuronModelElement<NMExclusivePowerQuantBFloat16>>,
    pub exclusive_power_float_32: Vec<RayonDataNeuronModelElement<NMExclusivePowerQuantFloat32>>,
    pub exclusive_power_float_64: Vec<RayonDataNeuronModelElement<NMExclusivePowerQuantFloat64>>,
    pub feagi_simple_32_bit: Vec<RayonDataNeuronModelElement<NMFeagiSimpleQuantStandard32Bit>>,
    pub feagi_advanced_32_bit: Vec<RayonDataNeuronModelElement<NMFeagiAdvancedQuantStandard32Bit>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RayonDataNeuronModelElement<
    NM: NeuronModel,
> {
    pub internal: NM::NeuronDataInternal,
    pub scratch: NM::NeuronDataScratch,
    pub variance: NM::NeuronDataVariance,
}

pub struct RayonDataNeuronMembranePotentialsCollection {
    pub exclusive_death_float_16: Vec<CorticalAreaNeuronPotential<<NMExclusiveDeathQuantFloat16 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_death_bfloat_16: Vec<CorticalAreaNeuronPotential<<NMExclusiveDeathQuantBFloat16 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_death_float_32: Vec<CorticalAreaNeuronPotential<<NMExclusiveDeathQuantFloat32 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_death_float_64: Vec<CorticalAreaNeuronPotential<<NMExclusiveDeathQuantFloat64 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_power_float_16: Vec<CorticalAreaNeuronPotential<<NMExclusivePowerQuantFloat16 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_power_bfloat_16: Vec<CorticalAreaNeuronPotential<<NMExclusivePowerQuantBFloat16 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_power_float_32: Vec<CorticalAreaNeuronPotential<<NMExclusivePowerQuantFloat32 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub exclusive_power_float_64: Vec<CorticalAreaNeuronPotential<<NMExclusivePowerQuantFloat64 as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub feagi_simple_32_bit: Vec<CorticalAreaNeuronPotential<<NMFeagiSimpleQuantStandard32Bit as MembranePotentialQuantization>::MembranePotentialQuant>>,
    pub feagi_advanced_32_bit: Vec<CorticalAreaNeuronPotential<<NMFeagiAdvancedQuantStandard32Bit as MembranePotentialQuantization>::MembranePotentialQuant>>,
}



//endregion


create_wrapped_quantized_unsigned_integer!(
        /// Represents the index of a cortical area layout
        pub LayoutCorticalIndex
    );






