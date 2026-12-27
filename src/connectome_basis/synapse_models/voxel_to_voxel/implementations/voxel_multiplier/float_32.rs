use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierDefinition, SMV2VMultiplierQuantDefinition, SMV2VMultiplierQuantEnum, V2VMultiplier};
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMV2VDataTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;

#[derive(Clone, Copy, PartialEq, Debug, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMV2VMultiplierFloat32Definition;

impl SMV2VMultiplierDefinition for SMV2VMultiplierFloat32Definition {
    type Multiplier = f32;
}

impl SynapseV2VModelDefinition for SMV2VMultiplierFloat32Definition {
    const IS_TRAINABLE: bool = false;

    type AxonBundleDataProperties = SMV2VMultiplierDataAxonBundleProperties<Self>;
    type AxonBundleDataInternal = ();
    type AxonBundleDataScratch = ();
    type AxonBundleDataVariance = ();
    type SynapseDataInternal = ();
    type SynapseDataScratch = ();
    type SynapseDataVariance = ();
    type SynapseInternalGeneration<FIQ: FeagiIndexQuantization> = ();
    type SynapseScratchGeneration<FIQ: FeagiIndexQuantization> = ();
    type SynapseVarianceGeneration<FIQ: FeagiIndexQuantization> = ();


    type DefinitionQuantEnum = SMV2VMultiplierQuantDefinition;

    const AS_DEFINITION_QUANT_ENUM: Self::DefinitionQuantEnum = SMV2VMultiplierQuantDefinition::Float32(Self);

    type DataQuantEnum<P: SMV2VDataTag> = SMV2VMultiplierQuantEnum<P>;

    fn wrap_data<P: SMV2VDataTag>(data: P::Of<Self>) -> SMV2VMultiplierQuantEnum<P> {
        SMV2VMultiplierQuantEnum::Float32(data)
    }

    /*
fn try_unwrap_data<P: SMV2VPayloadTag>(quant_enum: SMV2VMultiplierQuantEnum<P>) -> Result<P::Of<Self>, SynapseModelEnumConversionError<SMV2VMultiplierQuantDefinition>> {
match quant_enum {
    SMV2VMultiplierQuantEnum::Float32(v) => Ok(v),
}
}

*/

    fn default_voxel_to_voxel_synaptogenesis<FIQ: FeagiIndexQuantization>(
        connectivity_generator: ConnectivityRuleMapperEnum<FIQ>)
        -> VoxelToVoxelSynaptogenesisGenerator<FIQ, Self> {
        VoxelToVoxelSynaptogenesisGenerator::new(
            connectivity_generator,
            VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties {
                    multiplier: V2VMultiplier::QUANT_ONE,
                },
                axon_bundle_internal: (),
                axon_bundle_scratch: (),
                axon_bundle_variance: (),
            }
        )
    }
}