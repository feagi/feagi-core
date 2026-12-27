use crate::connectome_basis::neuron_models::neuron_models::exclusive_death::NMExclusiveDeathTrait;

//region Cortical Properties

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMExclusiveDeathDataCorticalProperties<NM: NMExclusiveDeathTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMExclusiveDeathTrait> NMExclusiveDeathDataCorticalProperties<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMExclusiveDeathTrait>(
        &self,
    ) -> ::core::result::Result<NMExclusiveDeathDataCorticalProperties<To>, crate::basis::quantization::quantizable::DataValueQuantizationError>
    {
        Ok(NMExclusiveDeathDataCorticalProperties::new())
    }
}

impl<NM: NMExclusiveDeathTrait> crate::connectome_basis::neuron_models::model_basis::model_data::CorticalDataPropertiesSpecification<NM>
    for NMExclusiveDeathDataCorticalProperties<NM>
{
}

//endregion

//region Cortical internal

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMExclusiveDeathDataCorticalInternal<NM: NMExclusiveDeathTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMExclusiveDeathTrait> NMExclusiveDeathDataCorticalInternal<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMExclusiveDeathTrait>(
        &self,
    ) -> ::core::result::Result<NMExclusiveDeathDataCorticalInternal<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMExclusiveDeathDataCorticalInternal::new())
    }
}

impl<NM: NMExclusiveDeathTrait> crate::connectome_basis::neuron_models::model_basis::model_data::CorticalDataInternalSpecification<NM>
    for NMExclusiveDeathDataCorticalInternal<NM>
{
}

//endregion

//region Cortical Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMExclusiveDeathDataCorticalScratch<NM: NMExclusiveDeathTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMExclusiveDeathTrait> NMExclusiveDeathDataCorticalScratch<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMExclusiveDeathTrait>(
        &self,
    ) -> ::core::result::Result<NMExclusiveDeathDataCorticalScratch<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMExclusiveDeathDataCorticalScratch::new())
    }
}

impl<NM: NMExclusiveDeathTrait> crate::connectome_basis::neuron_models::model_basis::model_data::CorticalDataScratchSpecification<NM>
    for NMExclusiveDeathDataCorticalScratch<NM>
{
}

//endregion

//region Cortical Variance

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMExclusiveDeathDataCorticalVariance<NM: NMExclusiveDeathTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMExclusiveDeathTrait> NMExclusiveDeathDataCorticalVariance<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMExclusiveDeathTrait>(
        &self,
    ) -> ::core::result::Result<NMExclusiveDeathDataCorticalVariance<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMExclusiveDeathDataCorticalVariance::new())
    }
}

//endregion

//region Neuron Internal

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMExclusiveDeathDataNeuronInternal<NM: NMExclusiveDeathTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMExclusiveDeathTrait> NMExclusiveDeathDataNeuronInternal<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMExclusiveDeathTrait>(
        &self,
    ) -> ::core::result::Result<NMExclusiveDeathDataNeuronInternal<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMExclusiveDeathDataNeuronInternal::new())
    }
}

impl<NM: NMExclusiveDeathTrait> crate::connectome_basis::neuron_models::model_basis::model_data::NeuronDataInternalSpecification<NM>
    for NMExclusiveDeathDataNeuronInternal<NM>
{
}

//endregion

//region Neuron Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMExclusiveDeathDataNeuronScratch<NM: NMExclusiveDeathTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMExclusiveDeathTrait> NMExclusiveDeathDataNeuronScratch<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMExclusiveDeathTrait>(
        &self,
    ) -> ::core::result::Result<NMExclusiveDeathDataNeuronScratch<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMExclusiveDeathDataNeuronScratch::new())
    }
}

impl<NM: NMExclusiveDeathTrait> crate::connectome_basis::neuron_models::model_basis::model_data::NeuronDataScratchSpecification<NM>
    for NMExclusiveDeathDataNeuronScratch<NM>
{
}

//endregion

//region Neuron Variance

#[derive(Clone, PartialEq, Debug)]
pub struct NMExclusiveDeathDataNeuronVariance<NM: NMExclusiveDeathTrait> {
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMExclusiveDeathTrait> NMExclusiveDeathDataNeuronVariance<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMExclusiveDeathTrait>(
        &self,
    ) -> ::core::result::Result<NMExclusiveDeathDataNeuronVariance<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMExclusiveDeathDataNeuronVariance::new())
    }
}

impl<NM: NMExclusiveDeathTrait> crate::connectome_basis::neuron_models::model_basis::model_data::NeuronDataVarianceSpecification<NM>
    for NMExclusiveDeathDataNeuronVariance<NM>
{
}

//endregion
