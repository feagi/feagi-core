//! A brain as the engine holds it: tables by index and one array per kind of value, as in `burst-cpu`. The arrays are handed
//! over filled and never grow. What an area doesn't need, such as rests in one whose neurons don't rest, has no place in them

use super::neuron_block::{NeuronMask, NEURONS_PER_BLOCK};
use super::neuron_model_dynamics::{feagi_legacy, InverseOutgoingConnectionCount, NeuronS3Dynamics, S3NeuronDynamics};
use super::synapse_dynamics::S3Row;
use connectome_basis::neuron_layout::{NeuronLayoutOf, NeuronLayoutParameters};
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{
    EngineCorticalIndex, EngineNeuronIndex, NeuronModelCorticalQuantIndex, NeuronModelNeuronQuantIndex,
};
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use connectome_basis::spike_train::BURSTS_PER_WORD;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierDataAxonBundleProperties;
use connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, EngineSynapseIndex};
use core::ops::Range;
use feagi_basis::collections::quant_indexed::quant_indexed::{QuantIndexedSlice, QuantIndexedSliceMut};
use feagi_basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait, QuantizedUnsignedIntegerUnwrappedTrait};
use feagi_basis::{create_wrapped_quantized_unsigned_integer, BurstIndex};

/// The number type of all potentials of this engine: that of both neuron models it runs
pub type PotentialQuant = <NMFeagiLegacyQuantStandard32Bit as MembranePotentialQuantization>::MembranePotentialQuant;
pub type Potential = CorticalAreaNeuronPotential<PotentialQuant>;

/// How the potentials and sums have to start in memory, and where in them an area can: the vector unit takes 4 at once
pub const POTENTIALS_ALIGNMENT: usize = 16;
pub const NEURONS_PER_GROUP: usize = POTENTIALS_ALIGNMENT / size_of::<Potential>();

create_wrapped_quantized_unsigned_integer!(
    /// Where a neuron is in the potentials and sums. Not its [`EngineNeuronIndex`], as areas start at whole groups here
    pub PotentialIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Where a block of neurons is in the masks
    pub BlockIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Where a neuron is among those that share their potential among their synapses
    pub ShareIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Where a word of a spike train is
    pub SpikeTrainWordIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Where a source neuron is in the rows, or in the starts of the lists
    pub SourceEntryIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Where a part of an axon bundle is
    pub PartIndex
);

//region Areas

#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound = "")]
pub struct S3TableCorticalElement<FIQ: FeagiIndexQuantization> {
    pub(super) neuron_model: NMKind,
    pub(super) model_cortical_index: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) number_neurons: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>,
    /// Decides what its neurons leave to chance
    pub(super) first_engine_neuron: EngineNeuronIndex<FIQ::NeuronIndexCountQuant>,
    pub(super) first_potential: PotentialIndex<FIQ::NeuronIndexCountQuant>,
    pub(super) first_block: BlockIndex<FIQ::NeuronIndexCountQuant>,
    pub(super) first_spike_train_word: SpikeTrainWordIndex<FIQ::SynapseIndexCountQuant>,
    /// 0 if nobody looks back at what its neurons fired
    pub(super) spike_train_words_per_neuron: SpikeTrainWordIndex<FIQ::SynapseIndexCountQuant>,
    /// None if its neurons don't share their potential among their synapses
    pub(super) first_share: Option<ShareIndex<FIQ::NeuronIndexCountQuant>>,
}

impl<FIQ: FeagiIndexQuantization> S3TableCorticalElement<FIQ> {
    pub(super) fn neurons(&self) -> usize {
        self.number_neurons.quant_to_usize()
    }

    pub(super) fn potentials(&self) -> Range<usize> {
        let first = self.first_potential.quant_to_usize();
        first..first + self.neurons()
    }

    pub(super) fn blocks(&self) -> Range<usize> {
        let first = self.first_block.quant_to_usize();
        first..first + self.neurons().div_ceil(NEURONS_PER_BLOCK)
    }

    pub(super) fn spike_train_words(&self) -> Range<usize> {
        let first = self.first_spike_train_word.quant_to_usize();
        first..first + self.neurons() * self.spike_train_words_per_neuron.quant_to_usize()
    }

    /// Its blocks, each with the neurons it has, counted within the area
    pub(super) fn blocks_with_neurons(&self) -> impl Iterator<Item = (usize, Range<usize>)> + use<FIQ> {
        let neurons = self.neurons();
        self.blocks().enumerate().map(move |(number, block)| {
            let first = number * NEURONS_PER_BLOCK;
            (block, first..neurons.min(first + NEURONS_PER_BLOCK))
        })
    }
}

/// Where the data of an area is that it may have no place for
pub(super) fn place<I: QuantizedUnsignedIntegerTrait>(first: Option<I>, neurons: usize) -> Option<Range<usize>> {
    first.map(|first| first.quant_to_usize()..first.quant_to_usize() + neurons)
}

/// The neuron models the engine runs
pub trait S3NeuronModel<FIQ: FeagiIndexQuantization>: NeuronModel<MembranePotentialQuant = PotentialQuant> {
    type Dynamics: NeuronS3Dynamics<FIQ, Self>;

    fn collection_mut(models: &mut S3NeuronModelCollections<FIQ>) -> &mut S3NeuronModelCollection<FIQ, Self>;

    /// If the engine runs everything that these properties ask for
    fn is_supported(properties: &Self::CorticalDataProperties) -> bool;

    /// If neurons with these properties change their internal data, so need a place for it
    fn changes_internal(properties: &Self::CorticalDataProperties) -> bool;

    /// If a neuron with this does something else than one without a place for it
    fn is_internal_needed(internal: &Self::NeuronDataInternal) -> bool;

    /// The same for its variance
    fn is_variance_needed(variance: &Self::NeuronDataVariance) -> bool;

    /// How many bursts back its neurons look at their own fires
    fn spike_train_bursts(properties: &Self::CorticalDataProperties) -> usize;
}

pub type AreaValuesOf<FIQ, NM> = <<NM as S3NeuronModel<FIQ>>::Dynamics as NeuronS3Dynamics<FIQ, NM>>::AreaValues;

/// What only the neuron model of an area knows about it
pub struct S3CorticalModelElement<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> {
    pub(super) cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) layout: NeuronLayoutOf<FIQ, NM>,
    pub(super) properties: NeuronModelEditableCorticalProperties<NM>,
    /// Follow from the properties
    pub(super) area_values: AreaValuesOf<FIQ, NM>,
    /// Each None if no neuron of the area needs it
    pub(super) first_internal: Option<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>>,
    pub(super) first_variance: Option<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>>,
}

/// The areas of one neuron model, and the data of their neurons
pub struct S3NeuronModelCollection<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> {
    pub(super) areas: QuantIndexedSliceMut<'static, NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>, S3CorticalModelElement<FIQ, NM>>,
    pub(super) internal: &'static mut [NM::NeuronDataInternal],
    pub(super) variance: &'static mut [NM::NeuronDataVariance],
}

pub struct S3NeuronModelCollections<FIQ: FeagiIndexQuantization> {
    pub(super) exclusive_power_float_32: S3NeuronModelCollection<FIQ, NMExclusivePowerQuantFloat32>,
    pub(super) feagi_legacy_32_bit: S3NeuronModelCollection<FIQ, NMFeagiLegacyQuantStandard32Bit>,
}

impl<FIQ: FeagiIndexQuantization> S3NeuronModel<FIQ> for NMExclusivePowerQuantFloat32 {
    type Dynamics = S3NeuronDynamics<FIQ, Self::QuantKind>;

    fn collection_mut(models: &mut S3NeuronModelCollections<FIQ>) -> &mut S3NeuronModelCollection<FIQ, Self> {
        &mut models.exclusive_power_float_32
    }

    fn is_supported(_properties: &Self::CorticalDataProperties) -> bool {
        true
    }

    fn changes_internal(_properties: &Self::CorticalDataProperties) -> bool {
        false
    }

    fn is_internal_needed(_internal: &Self::NeuronDataInternal) -> bool {
        false
    }

    fn is_variance_needed(_variance: &Self::NeuronDataVariance) -> bool {
        false
    }

    fn spike_train_bursts(_properties: &Self::CorticalDataProperties) -> usize {
        0
    }
}

impl<FIQ: FeagiIndexQuantization> S3NeuronModel<FIQ> for NMFeagiLegacyQuantStandard32Bit {
    type Dynamics = S3NeuronDynamics<FIQ, Self::QuantKind>;

    fn collection_mut(models: &mut S3NeuronModelCollections<FIQ>) -> &mut S3NeuronModelCollection<FIQ, Self> {
        &mut models.feagi_legacy_32_bit
    }

    /// Not a constant leak or one that tunes itself. `burst-cpu` also has a rule of its own for a share that isn't finite
    fn is_supported(properties: &Self::CorticalDataProperties) -> bool {
        properties.constant_leak == Potential::QUANT_ZERO && properties.homeostat.is_none() && properties.leak_coefficient.quant_to_f32().is_finite()
    }

    /// If a neuron can rest after it fired
    fn changes_internal(properties: &Self::CorticalDataProperties) -> bool {
        // A pause below 0 could shorten the rest, so any other than 0 counts
        properties.refractory_period != Period::QUANT_ZERO || properties.snooze_period != Period::QUANT_ZERO
    }

    fn is_internal_needed(internal: &Self::NeuronDataInternal) -> bool {
        internal.refractory_countdown > Period::QUANT_ZERO
    }

    fn is_variance_needed(variance: &Self::NeuronDataVariance) -> bool {
        variance.firing_threshold_offset != Potential::QUANT_ZERO
    }

    fn spike_train_bursts(properties: &Self::CorticalDataProperties) -> usize {
        feagi_legacy::spike_train_bursts::<Self>(properties)
    }
}

/// What the neurons of all models have
pub struct S3NeuronArrays<FIQ: FeagiIndexQuantization> {
    pub(super) table_cortical: QuantIndexedSliceMut<'static, EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, S3TableCorticalElement<FIQ>>,
    pub(super) potentials: &'static mut [Potential],
    /// What the inputs of each neuron add up to within a burst. 0 between bursts
    pub(super) sums: &'static mut [Potential],
    pub(super) shares: &'static mut [InverseOutgoingConnectionCount<PotentialQuant>],
    pub(super) spike_trains: &'static mut [u32],
    /// In the last burst
    pub(super) fired: &'static mut [NeuronMask],
    /// Since the last time the neurons ran
    pub(super) got_input: &'static mut [NeuronMask],
    /// Must have all neurons at the start
    pub(super) busy: &'static mut [NeuronMask],
}

//endregion

//region Axon bundles

#[derive(Clone, Copy, Debug, PartialEq, Eq, ::serde::Serialize, ::serde::Deserialize)]
#[serde(bound = "")]
pub enum S3SynapsesShape<FIQ: FeagiIndexQuantization> {
    /// Each neuron reaches the one at its own place. Both areas have as many neurons
    OneToOne,
    /// One [`S3Row`] per source neuron, from here on
    Rows(SourceEntryIndex<FIQ::SynapseIndexCountQuant>),
    /// The destinations of a source neuron begin at its entry in the list starts and end where those of the next begin, so there
    /// is one entry more than source neurons
    Lists(SourceEntryIndex<FIQ::SynapseIndexCountQuant>),
}

/// The synapses of a mapping, in parts that run one after another. In each the source neurons go upwards. The parts are made
/// so that every destination gets its inputs in the order of the connectivity rule, as that decides the last digit of a sum
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound = "")]
pub struct S3TableAxonBundleElement<FIQ: FeagiIndexQuantization> {
    pub(super) source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) destination: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) properties: SMV2VMultiplierDataAxonBundleProperties<SMV2VMultiplierFloat32Definition>,
    pub(super) first_part: PartIndex<FIQ::SynapseIndexCountQuant>,
    /// Behind the last one
    pub(super) parts_end: PartIndex<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> S3TableAxonBundleElement<FIQ> {
    pub(super) fn parts(&self) -> Range<usize> {
        self.first_part.quant_to_usize()..self.parts_end.quant_to_usize()
    }
}

/// Nothing here changes while the brain runs, so all of it can stay in flash
pub struct S3AxonBundles<FIQ: FeagiIndexQuantization> {
    pub(super) table_axon_bundle: QuantIndexedSlice<'static, EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, S3TableAxonBundleElement<FIQ>>,
    pub(super) parts: &'static [S3SynapsesShape<FIQ>],
    pub(super) rows: QuantIndexedSlice<'static, SourceEntryIndex<FIQ::SynapseIndexCountQuant>, S3Row<FIQ>>,
    pub(super) list_starts:
        QuantIndexedSlice<'static, SourceEntryIndex<FIQ::SynapseIndexCountQuant>, EngineSynapseIndex<FIQ::SynapseIndexCountQuant>>,
    pub(super) list_destinations:
        QuantIndexedSlice<'static, EngineSynapseIndex<FIQ::SynapseIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>>,
}

//endregion

pub struct S3Connectome<FIQ: FeagiIndexQuantization> {
    pub(super) neurons: S3NeuronArrays<FIQ>,
    pub(super) models: S3NeuronModelCollections<FIQ>,
    pub(super) axon_bundles: S3AxonBundles<FIQ>,
    /// Of the next burst. Decides what is left to chance in it
    pub(super) burst_index: BurstIndex,
    /// If the burst index was ever at its end
    pub(super) burst_index_started_over: bool,
}

/// Why a brain can't be run as it was handed over
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum S3ConnectomeError {
    #[error("The potentials and the sums must start at a multiple of {POTENTIALS_ALIGNMENT} bytes")]
    NotAligned,
    #[error("Cortical area {0} doesn't fit the arrays it was given, or isn't in the table of its neuron model")]
    AreaOutOfBounds(usize),
    #[error("This engine can't run the settings of cortical area {0}")]
    UnsupportedSettings(usize),
    #[error("The table of a neuron model has a cortical area that doesn't exist")]
    ModelAreaWithoutArea,
    #[error("Axon bundle {0} names an area, a part or a neuron that doesn't exist")]
    AxonBundleOutOfBounds(usize),
}

/// Goes through places in memory in their order, so that no two overlap
#[derive(Default)]
struct TakenPlaces {
    /// Behind the last one
    end: usize,
}

impl TakenPlaces {
    /// If the place starts behind the ones before, and ends within the `length` there is
    fn take(&mut self, first: usize, count: usize, length: usize) -> bool {
        let is_free = first >= self.end;
        let end = first.checked_add(count).filter(|end| is_free && *end <= length);
        self.end = end.unwrap_or(self.end);
        end.is_some()
    }

    /// The same for data that an area may have no place for
    fn take_if_any<I: QuantizedUnsignedIntegerTrait>(&mut self, first: Option<I>, count: usize, length: usize) -> bool {
        first.is_none_or(|first| self.take(first.quant_to_usize(), count, length))
    }
}

#[derive(Default)]
struct TakenByModel {
    internal: TakenPlaces,
    variance: TakenPlaces,
}

#[derive(Default)]
struct TakenByAreas {
    potentials: TakenPlaces,
    blocks: TakenPlaces,
    spike_train_words: TakenPlaces,
    shares: TakenPlaces,
    exclusive_power_float_32: TakenByModel,
    feagi_legacy_32_bit: TakenByModel,
}

impl<FIQ: FeagiIndexQuantization> S3Connectome<FIQ> {
    /// Goes through everything once, so that no burst can meet an index that isn't there, or change what belongs to another area
    pub fn check(&self) -> Result<(), S3ConnectomeError> {
        const {
            let largest = size_of::<usize>();
            assert!(size_of::<FIQ::CorticalAreaIndexCountQuant>() <= largest && size_of::<FIQ::NeuronIndexCountQuant>() <= largest);
            assert!(size_of::<FIQ::AxonBundleIndexCountQuant>() <= largest && size_of::<FIQ::SynapseIndexCountQuant>() <= largest);
        }
        let is_aligned = |potentials: &[Potential]| potentials.as_ptr().addr().is_multiple_of(POTENTIALS_ALIGNMENT);
        if !is_aligned(self.neurons.potentials) || !is_aligned(self.neurons.sums) {
            return Err(S3ConnectomeError::NotAligned);
        }
        let (power, legacy) = (&self.models.exclusive_power_float_32, &self.models.feagi_legacy_32_bit);
        let mut taken = TakenByAreas::default();
        for (index, area) in self.neurons.table_cortical.iter().enumerate() {
            let is_in_its_model = match area.neuron_model {
                NMKind::ExclusivePower(NMExclusivePowerQuantKind::Float32(_)) => power.has(index, area, &mut taken.exclusive_power_float_32),
                NMKind::FeagiLegacy(NMFeagiLegacyQuantKind::Standard32Bit(_)) => legacy.has(index, area, &mut taken.feagi_legacy_32_bit),
                _ => false,
            };
            if !is_in_its_model || !self.neurons.has(area, &mut taken) {
                return Err(S3ConnectomeError::AreaOutOfBounds(index));
            }
            let is_supported = match area.neuron_model {
                NMKind::ExclusivePower(_) => power.is_supported(area),
                _ => legacy.is_supported(area),
            };
            if !is_supported {
                return Err(S3ConnectomeError::UnsupportedSettings(index));
            }
        }
        // Each area has its own entry in the table of its model, so with as many entries there is none without an area
        if power.areas.len() + legacy.areas.len() != self.neurons.table_cortical.len() {
            return Err(S3ConnectomeError::ModelAreaWithoutArea);
        }
        for (index, bundle) in self.axon_bundles.table_axon_bundle.iter().enumerate() {
            let areas = &self.neurons.table_cortical;
            let is_there = match (areas.get(bundle.source), areas.get(bundle.destination)) {
                (Some(source), Some(destination)) => self.axon_bundles.has(bundle, source.neurons(), destination.neurons()),
                _ => false,
            };
            if !is_there {
                return Err(S3ConnectomeError::AxonBundleOutOfBounds(index));
            }
        }
        Ok(())
    }
}

impl<FIQ: FeagiIndexQuantization> S3NeuronArrays<FIQ> {
    fn has(&self, area: &S3TableCorticalElement<FIQ>, taken: &mut TakenByAreas) -> bool {
        let neurons = area.neurons();
        let first_potential = area.first_potential.quant_to_usize();
        // If that is more than can be counted, it is more than fits any memory
        let words = neurons.saturating_mul(area.spike_train_words_per_neuron.quant_to_usize());
        let blocks = self.fired.len().min(self.got_input.len()).min(self.busy.len());
        let has_places = first_potential.is_multiple_of(NEURONS_PER_GROUP)
            && taken
                .potentials
                .take(first_potential, neurons, self.potentials.len().min(self.sums.len()))
            && taken
                .blocks
                .take(area.first_block.quant_to_usize(), neurons.div_ceil(NEURONS_PER_BLOCK), blocks)
            && taken
                .spike_train_words
                .take(area.first_spike_train_word.quant_to_usize(), words, self.spike_trains.len())
            && taken.shares.take_if_any(area.first_share, neurons, self.shares.len());
        // No block may have marks for neurons that the area doesn't have
        has_places
            && area.blocks_with_neurons().all(|(block, neurons)| {
                let marks = self.fired[block] | self.got_input[block] | self.busy[block];
                (marks & !NeuronMask::first(neurons.len())).is_empty()
            })
    }
}

impl<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> S3NeuronModelCollection<FIQ, NM> {
    /// If the engine runs an area of this table with the settings it has
    fn is_supported(&self, area: &S3TableCorticalElement<FIQ>) -> bool {
        let element = self.areas.get(area.model_cortical_index);
        element.is_some_and(|element| NM::is_supported(&element.properties.cortical_properties))
    }

    /// If the area is in this table, and everything its rules will ask for is there
    fn has(&self, cortical_index: usize, area: &S3TableCorticalElement<FIQ>, taken: &mut TakenByModel) -> bool {
        let Some(element) = self.areas.get(area.model_cortical_index) else {
            return false;
        };
        let universal_properties = &element.properties.universal_properties;
        let cortical_properties = &element.properties.cortical_properties;
        let neurons = area.neurons();
        let bursts = NM::spike_train_bursts(cortical_properties);
        element.cortical_index.quant_to_usize() == cortical_index
            && element.layout.get_number_neurons_to_allocate_for() == area.number_neurons
            && taken.internal.take_if_any(element.first_internal, neurons, self.internal.len())
            && taken.variance.take_if_any(element.first_variance, neurons, self.variance.len())
            && (element.first_internal.is_some() || !NM::changes_internal(cortical_properties))
            && (area.first_share.is_some() || universal_properties.is_psp_uniform)
            && bursts.div_ceil(BURSTS_PER_WORD as usize) <= area.spike_train_words_per_neuron.quant_to_usize()
    }
}

impl<FIQ: FeagiIndexQuantization> S3AxonBundles<FIQ> {
    fn has(&self, bundle: &S3TableAxonBundleElement<FIQ>, sources: usize, destinations: usize) -> bool {
        let Some(parts) = self.parts.get(bundle.parts()) else { return false };
        parts.iter().all(|part| match part {
            S3SynapsesShape::OneToOne => sources == destinations,
            S3SynapsesShape::Rows(first) => {
                let is_within = |row: &S3Row<FIQ>| {
                    let end = row.first_destination.quant_to_usize().checked_add(row.count.quant_to_usize());
                    end.is_some_and(|end| end <= destinations)
                };
                entries(self.rows.store(), *first, sources).is_some_and(|rows| rows.iter().all(is_within))
            }
            S3SynapsesShape::Lists(first) => entries(self.list_starts.store(), *first, sources + 1).is_some_and(|starts| {
                let list = starts[0].quant_to_usize()..starts[sources].quant_to_usize();
                let list = self.list_destinations.store().get(list);
                starts.is_sorted() && list.is_some_and(|list| list.iter().all(|destination| destination.quant_to_usize() < destinations))
            }),
        })
    }
}

/// `number` entries from `first` on, if there are as many
fn entries<I, E>(all: &[E], first: SourceEntryIndex<I>, number: usize) -> Option<&[E]>
where
    I: QuantizedUnsignedIntegerUnwrappedTrait,
{
    all.get(first.quant_to_usize()..)?.get(..number)
}
