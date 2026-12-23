use crate::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{MemoryCounters, MemoryNeuron, MemorySettings};
use crate::neuron_models::neuron_models::memory_fire_hashing::NMMemoryFireHashingTrait;
use core::num::NonZeroU16;
use feagi_basis::prelude::QuantizedElementBase;
use feagi_basis::neurons::CorticalAreaNeuronPotential;

pub mod wrapped {
    use feagi_basis::{create_wrapped_quantized_decimal, create_wrapped_quantized_unsigned_integer};

    create_wrapped_quantized_decimal!(
        /// For handling amounts of time
        pub Period
    );

    create_wrapped_quantized_unsigned_integer!(
        /// How long a memory lasts, and what that is measured against, in bursts
        pub Lifespan
    );
}

//region Cortical Properties

/// What the genome sets for a memory area. The first group is the life of its neurons (the converter fills it in, as the engine
/// has no defaults), the second is how a neuron that learned connections fires when they recall it
// TODO excitability is not a property yet. It needs a draw, and only matters once learned connections can recall a neuron. A recalled neuron always fires, if it is within its window
#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMMemoryFireHashingDataCorticalProperties<NM: NMMemoryFireHashingTrait> {
    #[doc = " How many bursts a pattern lasts. The window of the area is this long"]
    pub temporal_depth: NonZeroU16,

    #[doc = " The lifespan of a new neuron, in bursts. At least 1"]
    pub initial_lifespan: wrapped::Lifespan<NM::Lifespan>,

    #[doc = " What a neuron's lifespan grows by each time its pattern is seen again. It is taken over by the neuron when it is created"]
    pub lifespan_growth: wrapped::Lifespan<NM::Lifespan>,

    #[doc = " A short-term neuron with at least this lifespan becomes long-term. At least 1"]
    pub longterm_threshold: wrapped::Lifespan<NM::Lifespan>,

    #[doc = " The most neurons the area holds. None: as many as it has slots"]
    pub most_neurons: Option<NM::NeuronCount>,

    #[doc = " If a full area removes a neuron to make room for a new pattern. If not, the new pattern is not stored"]
    pub makes_room: bool,

    #[doc = " The potential a neuron fires with when its pattern is seen, added to any input it gets in that burst"]
    pub pattern_firing_potential: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " Recall: the charge at or above which a neuron fires"]
    pub recall_threshold: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " Recall: the charge above which a neuron no longer fires. 0 means no limit"]
    pub recall_threshold_limit: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " Recall: bursts a neuron rests after firing"]
    pub refractory_period: wrapped::Period<NM::Period>,

    #[doc = " Recall: how many times in a row a neuron may fire before it snoozes. 0 means no limit"]
    pub consecutive_fire_limit: NM::FireCount,

    #[doc = " Recall: bursts added to the rest after the fire limit was reached"]
    pub snooze_period: wrapped::Period<NM::Period>,
}

impl<NM: NMMemoryFireHashingTrait> NMMemoryFireHashingDataCorticalProperties<NM> {
    #[allow(clippy::too_many_arguments)] // one argument per property, as in the other models
    pub const fn new(
        temporal_depth: NonZeroU16,
        initial_lifespan: wrapped::Lifespan<NM::Lifespan>,
        lifespan_growth: wrapped::Lifespan<NM::Lifespan>,
        longterm_threshold: wrapped::Lifespan<NM::Lifespan>,
        most_neurons: Option<NM::NeuronCount>,
        makes_room: bool,
        pattern_firing_potential: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        recall_threshold: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        recall_threshold_limit: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        refractory_period: wrapped::Period<NM::Period>,
        consecutive_fire_limit: NM::FireCount,
        snooze_period: wrapped::Period<NM::Period>,
    ) -> Self {
        Self {
            temporal_depth,
            initial_lifespan,
            lifespan_growth,
            longterm_threshold,
            most_neurons,
            makes_room,
            pattern_firing_potential,
            recall_threshold,
            recall_threshold_limit,
            refractory_period,
            consecutive_fire_limit,
            snooze_period,
        }
    }

    /// What the lifecycle of the neurons (create, grow, long-term, expire, make room) reads, in the form the rules take it
    pub const fn lifecycle_settings(&self) -> MemorySettings<NM> {
        MemorySettings {
            initial_lifespan: self.initial_lifespan,
            lifespan_growth: self.lifespan_growth,
            longterm_threshold: self.longterm_threshold,
            most_neurons: self.most_neurons,
            makes_room: self.makes_room,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN, or a lifespan is too large"]
    pub fn requantize<To: NMMemoryFireHashingTrait>(
        &self,
    ) -> ::core::result::Result<NMMemoryFireHashingDataCorticalProperties<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError>
    {
        use ::feagi_basis::quantization::quantizable::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
        Ok(NMMemoryFireHashingDataCorticalProperties::new(
            self.temporal_depth,
            QuantizedUnsignedIntegerTrait::try_to_quantization(self.initial_lifespan)?,
            QuantizedUnsignedIntegerTrait::try_to_quantization(self.lifespan_growth)?,
            QuantizedUnsignedIntegerTrait::try_to_quantization(self.longterm_threshold)?,
            match self.most_neurons {
                Some(most) => Some(QuantizedUnsignedIntegerTrait::try_from_quantization(most)?),
                None => None,
            },
            self.makes_room,
            QuantizedDecimalTrait::try_to_quantization(self.pattern_firing_potential)?,
            QuantizedDecimalTrait::try_to_quantization(self.recall_threshold)?,
            QuantizedDecimalTrait::try_to_quantization(self.recall_threshold_limit)?,
            QuantizedDecimalTrait::try_to_quantization(self.refractory_period)?,
            QuantizedUnsignedIntegerTrait::try_from_quantization(self.consecutive_fire_limit)?,
            QuantizedDecimalTrait::try_to_quantization(self.snooze_period)?,
        ))
    }
}

impl<NM: NMMemoryFireHashingTrait> crate::neuron_models::model_basis::model_data::CorticalDataPropertiesSpecification<NM>
    for NMMemoryFireHashingDataCorticalProperties<NM>
{
}

//endregion

//region Cortical internal

/// What the engine keeps for a memory area between bursts, and saves with the brain
#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMMemoryFireHashingDataCorticalInternal<NM: NMMemoryFireHashingTrait> {
    /// Birth numbers, the area's own clock, and how many neurons it holds, with its totals
    pub counters: MemoryCounters,

    /// The learning switch of the area, saved with the brain. While it is on, the area creates, grows, ages and promotes nothing, and
    /// plasticity reads it for both ends of a mapping, so nothing entering or leaving the area learns. Known patterns still fire
    pub is_learning_frozen: bool,

    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMMemoryFireHashingTrait> NMMemoryFireHashingDataCorticalInternal<NM> {
    pub fn new(counters: MemoryCounters, is_learning_frozen: bool) -> Self {
        Self {
            counters,
            is_learning_frozen,
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMMemoryFireHashingTrait>(
        &self,
    ) -> ::core::result::Result<NMMemoryFireHashingDataCorticalInternal<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError>
    {
        Ok(NMMemoryFireHashingDataCorticalInternal::new(self.counters, self.is_learning_frozen))
    }
}

impl<NM: NMMemoryFireHashingTrait> Default for NMMemoryFireHashingDataCorticalInternal<NM> {
    fn default() -> Self {
        Self::new(MemoryCounters::default(), false)
    }
}

impl<NM: NMMemoryFireHashingTrait> crate::neuron_models::model_basis::model_data::CorticalDataInternalSpecification<NM>
    for NMMemoryFireHashingDataCorticalInternal<NM>
{
}

//endregion

//region Cortical Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMMemoryFireHashingDataCorticalScratch<NM: NMMemoryFireHashingTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMMemoryFireHashingTrait> NMMemoryFireHashingDataCorticalScratch<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMMemoryFireHashingTrait>(
        &self,
    ) -> ::core::result::Result<NMMemoryFireHashingDataCorticalScratch<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError>
    {
        Ok(NMMemoryFireHashingDataCorticalScratch::new())
    }
}

impl<NM: NMMemoryFireHashingTrait> crate::neuron_models::model_basis::model_data::CorticalDataScratchSpecification<NM>
    for NMMemoryFireHashingDataCorticalScratch<NM>
{
}

//endregion

//region Cortical Variance

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMMemoryFireHashingDataCorticalVariance<NM: NMMemoryFireHashingTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMMemoryFireHashingTrait> NMMemoryFireHashingDataCorticalVariance<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMMemoryFireHashingTrait>(
        &self,
    ) -> ::core::result::Result<NMMemoryFireHashingDataCorticalVariance<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError>
    {
        Ok(NMMemoryFireHashingDataCorticalVariance::new())
    }
}

//endregion

//region Neuron Internal

/// A memory neuron: what it remembers, and the state of its recall. 56 bytes with `f32`
#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
#[serde(bound = "")] // only the number types of `NM` are written
pub struct NMMemoryFireHashingDataNeuronInternal<NM: NMMemoryFireHashingTrait> {
    #[doc = " The pattern it stands for and its life. A slot without a neuron holds the default"]
    pub memory: MemoryNeuron<NM>,

    #[doc = " Recall: the charge it has collected, without leak. Its input of one burst is only in the processing buffer"]
    pub charge: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,

    #[doc = " Recall: how many more bursts the neuron rests for"]
    pub refractory_countdown: wrapped::Period<NM::Period>,

    #[doc = " Recall: how many times in a row it has fired"]
    pub consecutive_fires: NM::FireCount,
}

impl<NM: NMMemoryFireHashingTrait> NMMemoryFireHashingDataNeuronInternal<NM> {
    pub const fn new(
        memory: MemoryNeuron<NM>,
        charge: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        refractory_countdown: wrapped::Period<NM::Period>,
        consecutive_fires: NM::FireCount,
    ) -> Self {
        Self {
            memory,
            charge,
            refractory_countdown,
            consecutive_fires,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMMemoryFireHashingTrait>(
        &self,
    ) -> ::core::result::Result<NMMemoryFireHashingDataNeuronInternal<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        use ::feagi_basis::quantization::quantizable::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
        Ok(NMMemoryFireHashingDataNeuronInternal::new(
            self.memory.requantize()?,
            QuantizedDecimalTrait::try_to_quantization(self.charge)?,
            QuantizedDecimalTrait::try_to_quantization(self.refractory_countdown)?,
            QuantizedUnsignedIntegerTrait::try_from_quantization(self.consecutive_fires)?,
        ))
    }
}

impl<NM: NMMemoryFireHashingTrait> Default for NMMemoryFireHashingDataNeuronInternal<NM> {
    /// A slot without a neuron
    fn default() -> Self {
        Self::new(
            MemoryNeuron::default(),
            CorticalAreaNeuronPotential::QUANT_ZERO,
            wrapped::Period::QUANT_ZERO,
            NM::FireCount::QUANT_ZERO,
        )
    }
}

impl<NM: NMMemoryFireHashingTrait> crate::neuron_models::model_basis::model_data::NeuronDataInternalSpecification<NM>
    for NMMemoryFireHashingDataNeuronInternal<NM>
{
}

//endregion

//region Neuron Scratch

#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct NMMemoryFireHashingDataNeuronScratch<NM: NMMemoryFireHashingTrait> {
    #[serde(skip)]
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMMemoryFireHashingTrait> NMMemoryFireHashingDataNeuronScratch<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMMemoryFireHashingTrait>(
        &self,
    ) -> ::core::result::Result<NMMemoryFireHashingDataNeuronScratch<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMMemoryFireHashingDataNeuronScratch::new())
    }
}

impl<NM: NMMemoryFireHashingTrait> crate::neuron_models::model_basis::model_data::NeuronDataScratchSpecification<NM>
    for NMMemoryFireHashingDataNeuronScratch<NM>
{
}

//endregion

//region Neuron Variance

#[derive(Clone, PartialEq, Debug)]
pub struct NMMemoryFireHashingDataNeuronVariance<NM: NMMemoryFireHashingTrait> {
    #[doc = r" Public so that this struct may be written out with its fields named"]
    pub _p: ::core::marker::PhantomData<NM>,
}

impl<NM: NMMemoryFireHashingTrait> NMMemoryFireHashingDataNeuronVariance<NM> {
    pub const fn new() -> Self {
        Self {
            _p: ::core::marker::PhantomData,
        }
    }

    #[doc = r" Converts to the quantization of `To`. Returns an error if a decimal becomes"]
    #[doc = r" infinite or NaN"]
    pub fn requantize<To: NMMemoryFireHashingTrait>(
        &self,
    ) -> ::core::result::Result<NMMemoryFireHashingDataNeuronVariance<To>, ::feagi_basis::quantization::quantizable::DataValueQuantizationError> {
        Ok(NMMemoryFireHashingDataNeuronVariance::new())
    }
}

impl<NM: NMMemoryFireHashingTrait> crate::neuron_models::model_basis::model_data::NeuronDataVarianceSpecification<NM>
    for NMMemoryFireHashingDataNeuronVariance<NM>
{
}

//endregion
