use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakNeuronState,
};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyTrait;
use crate::basis::neurons::CorticalAreaNeuronPotential;

pub mod wrapped {
    use crate::basis::create_wrapped_quantized_decimal;

    create_wrapped_quantized_decimal!(
        /// For handling amounts of time
        pub Period
    );
}

//region Cortical Properties

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMFeagiLegacyDataCorticalProperties<NM: NMFeagiLegacyTrait> {
    #[doc = " How long till a neuron of the cortical area can fire again"]
    pub refractory_period: wrapped::Period<NM::Period>,

    #[doc = " At what threshold do we fire"]
    pub firing_threshold: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " Amount of leak"]
    pub leak_coefficient: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " How variable a leak is"]
    pub leak_variability: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " Current post-synaptic"]
    pub postsynaptic_current: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " max postsynaptic current"]
    pub postsynaptic_current_max: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " neuron degeneration TODO shouldnt this be in memory?"]
    pub degeneration: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " Membrane potential above which a neuron can no longer fire. 0 means no limit"]
    pub firing_threshold_limit: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " Chance (0 to 1) of a neuron above its threshold firing"]
    pub excitability: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " How many times in a row a neuron can fire before it must snooze. 0 means no limit"]
    pub consecutive_fire_count_max: NM::FireCount,

    #[doc = " How long a neuron snoozes after reaching the consecutive fire limit"]
    pub snooze_period: wrapped::Period<NM::Period>,

    #[doc = " If a neuron keeps its membrane potential between bursts"]
    pub is_accumulating_charge: bool,

    #[doc = " Charge lost per burst by every neuron, besides the leak share. 0 or more"]
    pub constant_leak: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " How the leak tunes itself. None: it stays as set"]
    #[serde(bound = "")]
    pub homeostat: Option<LeakHomeostatSettings<NM>>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataCorticalProperties<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataCorticalProperties<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
        Ok(NMFeagiLegacyDataCorticalProperties {
            refractory_period: QuantizedDecimalTrait::try_to_quantization(self.refractory_period)?,
            firing_threshold: QuantizedDecimalTrait::try_to_quantization(self.firing_threshold)?,
            leak_coefficient: QuantizedDecimalTrait::try_to_quantization(self.leak_coefficient)?,
            leak_variability: QuantizedDecimalTrait::try_to_quantization(self.leak_variability)?,
            postsynaptic_current: QuantizedDecimalTrait::try_to_quantization(self.postsynaptic_current)?,
            postsynaptic_current_max: QuantizedDecimalTrait::try_to_quantization(self.postsynaptic_current_max)?,
            degeneration: QuantizedDecimalTrait::try_to_quantization(self.degeneration)?,
            firing_threshold_limit: QuantizedDecimalTrait::try_to_quantization(self.firing_threshold_limit)?,
            excitability: QuantizedDecimalTrait::try_to_quantization(self.excitability)?,
            consecutive_fire_count_max: QuantizedUnsignedIntegerTrait::try_from_quantization(self.consecutive_fire_count_max)?,
            snooze_period: QuantizedDecimalTrait::try_to_quantization(self.snooze_period)?,
            is_accumulating_charge: self.is_accumulating_charge,
            constant_leak: QuantizedDecimalTrait::try_to_quantization(self.constant_leak)?,
            homeostat: self.homeostat.as_ref().map(LeakHomeostatSettings::try_to_quantization).transpose()?,
        })
    }
}

impl<NM: NMFeagiLegacyTrait> crate::connectome_basis::neuron_models::model_basis::model_data::CorticalDataPropertiesSpecification<NM>
    for NMFeagiLegacyDataCorticalProperties<NM>
{
}

//endregion

//region Cortical internal

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMFeagiLegacyDataCorticalInternal<NM: NMFeagiLegacyTrait> {
    #[serde(skip)]
    _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataCorticalInternal<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataCorticalInternal<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMFeagiLegacyDataCorticalInternal::default())
    }
}

impl<NM: NMFeagiLegacyTrait> Default for NMFeagiLegacyDataCorticalInternal<NM> {
    fn default() -> Self {
        Self { _p: Default::default() }
    }
}

impl<NM: NMFeagiLegacyTrait> crate::connectome_basis::neuron_models::model_basis::model_data::CorticalDataInternalSpecification<NM>
    for NMFeagiLegacyDataCorticalInternal<NM>
{
}

//endregion

//region Cortical Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMFeagiLegacyDataCorticalScratch<NM: NMFeagiLegacyTrait> {
    #[serde(skip)]
    _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataCorticalScratch<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataCorticalScratch<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMFeagiLegacyDataCorticalScratch::default())
    }
}

impl<NM: NMFeagiLegacyTrait> Default for NMFeagiLegacyDataCorticalScratch<NM> {
    fn default() -> Self {
        Self {
            _p: Default::default(),
        }
    }
}

impl<NM: NMFeagiLegacyTrait> crate::connectome_basis::neuron_models::model_basis::model_data::CorticalDataScratchSpecification<NM>
    for NMFeagiLegacyDataCorticalScratch<NM>
{
}

//endregion

//region Cortical Variance

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMFeagiLegacyDataCorticalVariance<NM: NMFeagiLegacyTrait> {
    #[doc = " How much fire threshold increases in a cortical area on the X direction"]
    pub firing_threshold_increment_x: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " How much fire threshold increases in a cortical area on the Y direction"]
    pub firing_threshold_increment_y: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " How much fire threshold increases in a cortical area on the Z direction"]
    pub firing_threshold_increment_z: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataCorticalVariance<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataCorticalVariance<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
        Ok(NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: QuantizedDecimalTrait::try_to_quantization(self.firing_threshold_increment_x)?,
            firing_threshold_increment_y: QuantizedDecimalTrait::try_to_quantization(self.firing_threshold_increment_y)?,
            firing_threshold_increment_z: QuantizedDecimalTrait::try_to_quantization(self.firing_threshold_increment_z)?,
        })
    }
}

//endregion

//region Neuron Internal

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMFeagiLegacyDataNeuronInternal<NM: NMFeagiLegacyTrait> {
    #[doc = " How many more bursts the neuron is refractory for"]
    pub refractory_countdown: wrapped::Period<NM::Period>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataNeuronInternal<NM> {
    /// A neuron with this many bursts left to rest, and nothing else behind it
    pub fn new(refractory_countdown: wrapped::Period<NM::Period>) -> Self {
        Self { refractory_countdown }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataNeuronInternal<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
        Ok(NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: QuantizedDecimalTrait::try_to_quantization(self.refractory_countdown)?,
        })
    }
}

impl<NM: NMFeagiLegacyTrait> crate::connectome_basis::neuron_models::model_basis::model_data::NeuronDataInternalSpecification<NM>
    for NMFeagiLegacyDataNeuronInternal<NM>
{
}

//endregion

//region Neuron Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMFeagiLegacyDataNeuronScratch<NM: NMFeagiLegacyTrait> {
    // Its fires in a row are read from its spike train
    #[serde(skip)]
    _p: ::core::marker::PhantomData<NM>,
    /// What the homeostat of the area keeps of the neuron. Not saved
    #[serde(skip, default = "LeakNeuronState::default")]
    pub leak_state: LeakNeuronState<NM>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataNeuronScratch<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataNeuronScratch<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMFeagiLegacyDataNeuronScratch::default())
    }
}

impl<NM: NMFeagiLegacyTrait> Default for NMFeagiLegacyDataNeuronScratch<NM> {
    fn default() -> Self {
        Self { _p: Default::default(), leak_state: Default::default() }
    }
}

impl<NM: NMFeagiLegacyTrait> crate::connectome_basis::neuron_models::model_basis::model_data::NeuronDataScratchSpecification<NM>
    for NMFeagiLegacyDataNeuronScratch<NM>
{
}

//endregion

//region Neuron Variance

#[derive(Clone, PartialEq, Debug)]
pub struct NMFeagiLegacyDataNeuronVariance<NM: NMFeagiLegacyTrait> {
    #[doc = " Added to the firing threshold of the cortical area, for this neuron"]
    pub firing_threshold_offset: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataNeuronVariance<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataNeuronVariance<To>, crate::basis::quantization::quantizable::DataValueQuantizationError> {
        use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
        Ok(NMFeagiLegacyDataNeuronVariance {
            firing_threshold_offset: QuantizedDecimalTrait::try_to_quantization(self.firing_threshold_offset)?,
        })
    }
}

impl<NM: NMFeagiLegacyTrait> crate::connectome_basis::neuron_models::model_basis::model_data::NeuronDataVarianceSpecification<NM>
    for NMFeagiLegacyDataNeuronVariance<NM>
{
}

//endregion
