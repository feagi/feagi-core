use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyTrait;
use feagi_basis::neurons::CorticalAreaNeuronPotential;

pub mod wrapped {
    use feagi_basis::create_wrapped_quantized_decimal;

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
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataCorticalProperties<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataCorticalProperties<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        use ::feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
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
        })
    }
}

impl<NM: NMFeagiLegacyTrait> crate::neuron_models::model_basis::model_data::CorticalDataPropertiesSpecification<NM>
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
    ) -> ::core::result::Result<NMFeagiLegacyDataCorticalInternal<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMFeagiLegacyDataCorticalInternal::default())
    }
}

impl<NM: NMFeagiLegacyTrait> Default for NMFeagiLegacyDataCorticalInternal<NM> {
    fn default() -> Self {
        Self { _p: Default::default() }
    }
}

impl<NM: NMFeagiLegacyTrait> crate::neuron_models::model_basis::model_data::CorticalDataInternalSpecification<NM>
    for NMFeagiLegacyDataCorticalInternal<NM>
{
}

//endregion

//region Cortical Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMFeagiLegacyDataCorticalScratch<NM: NMFeagiLegacyTrait> {
    /// Whether a neuron leaks where its inputs are added up and not at the end of its own step. The engine sets this for an
    /// area whose leak can change from burst to burst, when the area is edited
    #[serde(skip)]
    pub leaks_with_inputs: bool,
    /// What the threshold of each neuron, its offset included, is multiplied with in this burst. The engine keeps this and the next two
    #[serde(skip)]
    pub threshold_factor: NM::MembranePotentialQuant,
    /// The lowest that product counts as: 0 if a modulator of the threshold is listed, else minus infinity
    #[serde(skip)]
    pub threshold_floor: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    /// The chance (0 to 1) in this burst of a neuron at its threshold to fire
    #[serde(skip)]
    pub excitability: NM::MembranePotentialQuant,
    /// Bursts from one fire of a run to the next, where the fire limit does something. The engine sets this whenever
    /// the properties of the area are set
    #[serde(skip)]
    pub fire_spacing: Option<wrapped::Period<NM::Period>>,
    #[serde(skip)]
    _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataCorticalScratch<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataCorticalScratch<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMFeagiLegacyDataCorticalScratch::default())
    }
}

impl<NM: NMFeagiLegacyTrait> Default for NMFeagiLegacyDataCorticalScratch<NM> {
    fn default() -> Self {
        use ::feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
        let one = CorticalAreaNeuronPotential::<NM::MembranePotentialQuant>::QUANT_ONE.deref();
        Self {
            leaks_with_inputs: false,
            threshold_factor: one,
            threshold_floor: CorticalAreaNeuronPotential::new(QuantizedDecimalTrait::from_quantization(f32::NEG_INFINITY)),
            excitability: one,
            fire_spacing: None,
            _p: Default::default(),
        }
    }
}

impl<NM: NMFeagiLegacyTrait> crate::neuron_models::model_basis::model_data::CorticalDataScratchSpecification<NM>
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
    ) -> ::core::result::Result<NMFeagiLegacyDataCorticalVariance<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        use ::feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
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
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataNeuronInternal<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        use ::feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
        Ok(NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: QuantizedDecimalTrait::try_to_quantization(self.refractory_countdown)?,
        })
    }
}

impl<NM: NMFeagiLegacyTrait> crate::neuron_models::model_basis::model_data::NeuronDataInternalSpecification<NM>
    for NMFeagiLegacyDataNeuronInternal<NM>
{
}

//endregion

//region Neuron Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMFeagiLegacyDataNeuronScratch<NM: NMFeagiLegacyTrait> {
    // Nothing yet. Its fires in a row are read from its spike train
    #[serde(skip)]
    _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMFeagiLegacyTrait> NMFeagiLegacyDataNeuronScratch<NM> {
    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMFeagiLegacyTrait>(
        &self,
    ) -> ::core::result::Result<NMFeagiLegacyDataNeuronScratch<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMFeagiLegacyDataNeuronScratch::default())
    }
}

impl<NM: NMFeagiLegacyTrait> Default for NMFeagiLegacyDataNeuronScratch<NM> {
    fn default() -> Self {
        Self { _p: Default::default() }
    }
}

impl<NM: NMFeagiLegacyTrait> crate::neuron_models::model_basis::model_data::NeuronDataScratchSpecification<NM>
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
    ) -> ::core::result::Result<NMFeagiLegacyDataNeuronVariance<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        use ::feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
        Ok(NMFeagiLegacyDataNeuronVariance {
            firing_threshold_offset: QuantizedDecimalTrait::try_to_quantization(self.firing_threshold_offset)?,
        })
    }
}

impl<NM: NMFeagiLegacyTrait> crate::neuron_models::model_basis::model_data::NeuronDataVarianceSpecification<NM>
    for NMFeagiLegacyDataNeuronVariance<NM>
{
}

//endregion
