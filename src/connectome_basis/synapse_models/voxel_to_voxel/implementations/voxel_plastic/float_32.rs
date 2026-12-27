use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow, SynapseLearning};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleInternal, SMV2VPlasticDataAxonBundleProperties,
    SMV2VPlasticDefinition, SMV2VPlasticQuantDefinition, SMV2VPlasticQuantEnum,
    SMV2VPlasticSynapseInternalGeneration,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMV2VDataTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;

#[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMV2VPlasticFloat32Definition;

impl SMV2VPlasticDefinition for SMV2VPlasticFloat32Definition {
    type Weight = f32;
}

impl SynapseV2VModelDefinition for SMV2VPlasticFloat32Definition {
    const IS_TRAINABLE: bool = true;

    type AxonBundleDataProperties = SMV2VPlasticDataAxonBundleProperties;
    type AxonBundleDataInternal = SMV2VPlasticDataAxonBundleInternal;
    type AxonBundleDataScratch = ();
    type AxonBundleDataVariance = ();
    type SynapseDataInternal = SynapseLearning<f32>;
    type SynapseDataScratch = ();
    type SynapseDataVariance = ();
    type SynapseInternalGeneration<FIQ: FeagiIndexQuantization> = SMV2VPlasticSynapseInternalGeneration;
    type SynapseScratchGeneration<FIQ: FeagiIndexQuantization> = ();
    type SynapseVarianceGeneration<FIQ: FeagiIndexQuantization> = ();

    type DefinitionQuantEnum = SMV2VPlasticQuantDefinition;

    const AS_DEFINITION_QUANT_ENUM: Self::DefinitionQuantEnum = SMV2VPlasticQuantDefinition::Float32(Self);

    type DataQuantEnum<P: SMV2VDataTag> = SMV2VPlasticQuantEnum<P>;

    fn wrap_data<P: SMV2VDataTag>(data: P::Of<Self>) -> SMV2VPlasticQuantEnum<P> {
        SMV2VPlasticQuantEnum::Float32(data)
    }

    /// Passes on what it gets unchanged, and learns nothing until its settings are changed
    fn default_voxel_to_voxel_synaptogenesis<FIQ: FeagiIndexQuantization>(
        connectivity_generator: ConnectivityRuleMapperEnum<FIQ>,
    ) -> VoxelToVoxelSynaptogenesisGenerator<FIQ, Self> {
        let properties = SMV2VPlasticDataAxonBundleProperties {
            start_weight: 1.0,
            is_inhibitory: false,
            mode: PlasticityMode::Off,
            rule: PlasticityRuleSettings {
                window: PlasticityWindow::SHORTEST,
                constant: 1,
                ltp_multiplier: 1,
                ltd_multiplier: 1,
                learning_rate: 1.0,
                trace_decay_bursts: 0,
                max_weight: None,
                one_sided_firing: OneSidedFiring::Weakens,
                is_associative: false,
            },
        };
        let parameters = plastic_generator_parameters(properties).expect("the default settings are valid");
        VoxelToVoxelSynaptogenesisGenerator::new(connectivity_generator, parameters)
    }
}
