use crate::synapse_models::implementations::voxel_to_voxel::voxel_multiplier::SMVoxelMultiplierTrait;
use crate::synapse_models::SynapseModelParameters;

pub mod wrapped {
    use feagi_basis::create_wrapped_quantized_decimal;

    create_wrapped_quantized_decimal!(
        /// For scaling what passes through a synapse
        pub V2VMultiplier
    );
}

//region Axon Bundle Properties

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMVoxelMultiplierDataAxonBundleProperties<SM: SMVoxelMultiplierTrait> {
    #[doc = " What everything passing through the axon bundle is multiplied by"]
    pub multiplier: wrapped::V2VMultiplier<SM::Multiplier>,
}

impl<SM: SMVoxelMultiplierTrait> SynapseModelParameters<SM> for SMVoxelMultiplierDataAxonBundleProperties<SM> {
    
}

impl<SM: SMVoxelMultiplierTrait> SMVoxelMultiplierDataAxonBundleProperties<SM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: SMVoxelMultiplierTrait>(
        &self,
    ) -> Result<SMVoxelMultiplierDataAxonBundleProperties<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        use ::feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
        Ok(SMVoxelMultiplierDataAxonBundleProperties {
            multiplier: QuantizedDecimalTrait::try_to_quantization(self.multiplier)?,
        })
    }
}




//endregion
