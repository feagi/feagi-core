use burst_basis::connectome_editing::EngineConnectomeData;
use connectome_basis::neuron_model::model_data::{CorticalDataInternalSpecification, CorticalDataPropertiesSpecification, CorticalDataScratchSpecification, CorticalDataVarianceSpecification};
use connectome_basis::neuron_model::neuron_layout::single_stepped_dynamic::NeuronLayoutSingleSteppedDynamic;
use connectome_basis::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_model::NeuronModel;
use connectome_basis::neuron_model::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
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
            visualizer_arr: (),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> EngineConnectomeData<FIQ> for RayonData<FIQ> {}

// These single vectors are parallelized on to do a phase
//region Phases

// TODO Modulators?

/// Iterating over all cortical areas with cortical level dynamics
pub struct RayonPhase1CorticalDynamics<FIQ: FeagiIndexQuantization> {
    pub cortical_indexes_dynamics: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>
}

/// Iterating over all neurons with neuron level dynamics
pub struct RayonPhase2NeuronDynamics<FIQ: FeagiIndexQuantization> {
    pub neuron_indexes_dynamics: Vec<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>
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
    pub model_cortical_quant_start: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
    // cortical flags
    // neuron model identifier
    // engine alerts
    //
    // universal config (quant?)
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




//endregion









