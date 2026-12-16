use crate::synapse_models::synapse_models::voxel_multiplier::SMVoxelMultiplierTrait;

pub mod wrapped {
    use feagi_basis::create_wrapped_quantized_decimal;

    create_wrapped_quantized_decimal!(
        /// For scaling what passes through a synapse
        pub Multiplier
    );
}

//region Axon Bundle Properties

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMVoxelMultiplierDataAxonBundleProperties<SM: SMVoxelMultiplierTrait> {
    #[doc = " What everything passing through the axon bundle is multiplied by"]
    pub multiplier: wrapped::Multiplier<SM::Multiplier>,
}

impl<SM: SMVoxelMultiplierTrait> SMVoxelMultiplierDataAxonBundleProperties<SM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: SMVoxelMultiplierTrait>(
        &self,
    ) -> ::core::result::Result<SMVoxelMultiplierDataAxonBundleProperties<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        use ::feagi_basis::quantization::quantizable::QuantizedDecimalTrait;

        Ok(SMVoxelMultiplierDataAxonBundleProperties {
            multiplier: QuantizedDecimalTrait::try_to_quantization(self.multiplier)?,
        })
    }
}

impl<SM: SMVoxelMultiplierTrait> crate::synapse_models::model_data::AxonBundleDataPropertiesSpecification<SM>
    for SMVoxelMultiplierDataAxonBundleProperties<SM>
{
}

//endregion

//region Axon Bundle Internal

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMVoxelMultiplierDataAxonBundleInternal<SM: SMVoxelMultiplierTrait> {
    #[serde(skip)]
    _p: ::core::marker::PhantomData<SM>,
}

impl<SM: SMVoxelMultiplierTrait> SMVoxelMultiplierDataAxonBundleInternal<SM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: SMVoxelMultiplierTrait>(
        &self,
    ) -> ::core::result::Result<SMVoxelMultiplierDataAxonBundleInternal<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(Default::default())
    }
}

impl<SM: SMVoxelMultiplierTrait> Default for SMVoxelMultiplierDataAxonBundleInternal<SM> {
    fn default() -> Self {
        Self {
            _p: core::marker::PhantomData,
        }
    }
}

impl<SM: SMVoxelMultiplierTrait> crate::synapse_models::model_data::AxonBundleDataInternalSpecification<SM>
    for SMVoxelMultiplierDataAxonBundleInternal<SM>
{
}

//endregion

//region Axon Bundle Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMVoxelMultiplierDataAxonBundleScratch<SM: SMVoxelMultiplierTrait> {
    #[serde(skip)]
    _p: ::core::marker::PhantomData<SM>,
}

impl<SM: SMVoxelMultiplierTrait> SMVoxelMultiplierDataAxonBundleScratch<SM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: SMVoxelMultiplierTrait>(
        &self,
    ) -> ::core::result::Result<SMVoxelMultiplierDataAxonBundleScratch<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(Default::default())
    }
}

impl<SM: SMVoxelMultiplierTrait> Default for SMVoxelMultiplierDataAxonBundleScratch<SM> {
    fn default() -> Self {
        Self {
            _p: core::marker::PhantomData,
        }
    }
}

impl<SM: SMVoxelMultiplierTrait> crate::synapse_models::model_data::AxonBundleDataScratchSpecification<SM>
    for SMVoxelMultiplierDataAxonBundleScratch<SM>
{
}

//endregion

//region Synapse Internal

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMVoxelMultiplierDataSynapseInternal<SM: SMVoxelMultiplierTrait> {
    #[serde(skip)]
    _p: ::core::marker::PhantomData<SM>,
}

impl<SM: SMVoxelMultiplierTrait> SMVoxelMultiplierDataSynapseInternal<SM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: SMVoxelMultiplierTrait>(
        &self,
    ) -> ::core::result::Result<SMVoxelMultiplierDataSynapseInternal<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(Default::default())
    }
}

impl<SM: SMVoxelMultiplierTrait> Default for SMVoxelMultiplierDataSynapseInternal<SM> {
    fn default() -> Self {
        Self {
            _p: core::marker::PhantomData,
        }
    }
}

impl<SM: SMVoxelMultiplierTrait> crate::synapse_models::model_data::SynapseDataInternalSpecification<SM>
    for SMVoxelMultiplierDataSynapseInternal<SM>
{
}

//endregion

//region Synapse Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMVoxelMultiplierDataSynapseScratch<SM: SMVoxelMultiplierTrait> {
    #[serde(skip)]
    _p: ::core::marker::PhantomData<SM>,
}

impl<SM: SMVoxelMultiplierTrait> SMVoxelMultiplierDataSynapseScratch<SM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: SMVoxelMultiplierTrait>(
        &self,
    ) -> ::core::result::Result<SMVoxelMultiplierDataSynapseScratch<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(Default::default())
    }
}

impl<SM: SMVoxelMultiplierTrait> Default for SMVoxelMultiplierDataSynapseScratch<SM> {
    fn default() -> Self {
        Self {
            _p: core::marker::PhantomData,
        }
    }
}

impl<SM: SMVoxelMultiplierTrait> crate::synapse_models::model_data::SynapseDataScratchSpecification<SM>
    for SMVoxelMultiplierDataSynapseScratch<SM>
{
}

//endregion
