use super::{add_signals, BlockSpikeTrains, NeuronBlock, NeuronS3Dynamics, S3NeuronDynamics};
use crate::burst_esp32::esp_32_s3::connectome::{S3CorticalModelElement, S3NeuronModel, S3NeuronModelCollection, S3NeuronModelCollections};
use crate::burst_esp32::esp_32_s3::memory_plan::{S3ItemLayout, S3Layouts, S3MemoryItem, S3MemoryNeed};
use crate::burst_esp32::esp_32_s3::memory_sizes::{add, S3MemorySizes, S3ModelMemorySizes, S3SizeError};
use crate::burst_esp32::esp_32_s3::neuron_block::NeuronMask;
use crate::burst_esp32::esp_32_s3::potential_loops::PotentialLoops;
use crate::burst_esp32::esp_32_s3::spike_train::{fires_in_a_row, fires_in_a_word, with_fires};
use crate::burst_basis::neuron_io::NeuronSignal;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyTrait};
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow, MembranePotentialQuantization};
use crate::connectome_basis::spike_train::BURSTS_PER_WORD;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};

type Potential<NM> = CorticalAreaNeuronPotential<<NM as MembranePotentialQuantization>::MembranePotentialQuant>;

/// What the settings of an area come down to for its neurons. Modulators, the constant and the self-tuning leak, and
/// neurons that are forced to fire or held back are not supported yet, so they must be refused before they get here
pub struct LegacyAreaValues<NM: NMFeagiLegacyTrait> {
    fire_limit: Option<FireLimit<NM>>,
    chance: ChanceToFire<NM>,
    kept_charge: KeptCharge<NM>,
}

/// Neurons that fired as often in a row as they may are held for a burst. Their trains then have a gap, so the count starts again
struct FireLimit<NM: NMFeagiLegacyTrait> {
    reached: FiresInARow<NM>,
    one_short: FiresInARow<NM>,
}

/// This many fires in a row or more, `spacing` bursts apart
struct FiresInARow<NM: NMFeagiLegacyTrait> {
    spacing: Period<NM::Period>,
    fires: NM::FireCount,
    /// The same as bits of a train, if they fit a single word
    in_a_word: Option<u32>,
}

/// If a neuron within its firing window fires
enum ChanceToFire<NM: NMFeagiLegacyTrait> {
    Always,
    Never,
    Of(Potential<NM>),
}

/// What a neuron that doesn't fire keeps of its charge
enum KeptCharge<NM: NMFeagiLegacyTrait> {
    All,
    Nothing,
    Share(Potential<NM>),
}

impl<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyTrait> NeuronS3Dynamics<FIQ, NM> for S3NeuronDynamics<FIQ, NMFeagiLegacyQuantKind>
where
    NM::MembranePotentialQuant: PotentialLoops,
{
    type AreaValues = LegacyAreaValues<NM>;

    fn process_model_cortical_area_properties(cortical_properties: &NM::CorticalDataProperties) -> LegacyAreaValues<NM> {
        LegacyAreaValues {
            fire_limit: fire_spacing::<NM>(cortical_properties)
                .map(|spacing| FireLimit::new(spacing, cortical_properties.consecutive_fire_count_max)),
            chance: ChanceToFire::new(cortical_properties.excitability),
            kept_charge: KeptCharge::new(cortical_properties),
        }
    }

    /// The same rules as `burst-cpu`, one step after another for the whole block. What an area's settings decide is asked
    /// once per block and never per neuron
    fn process_model_block_dynamics(
        block: &mut NeuronBlock<'_, NM>,
        got_input: NeuronMask,
        cortical_properties: &NM::CorticalDataProperties,
        area_values: &LegacyAreaValues<NM>,
    ) -> NeuronMask {
        let resting = rest_for_a_burst(block);
        let mut firing = NeuronMask::NONE;
        if !got_input.is_empty() {
            // All input of a resting neuron is lost, with any charge it was loaded with
            PotentialLoops::clear(block.potentials, resting & got_input);

            let could_fire = within_firing_window(block, got_input & !resting, cortical_properties);
            let limit = area_values.fire_limit.as_ref();
            let held = limit.map_or(NeuronMask::NONE, |limit| limit.reached.of(block.spike_trains, could_fire));
            firing = area_values.chance.take(block, could_fire & !held);
            // Their potentials stay as the outgoing ones, and are cleared once the synapses read them
            if let Some(internal) = &mut block.internal {
                let rest = cortical_properties.refractory_period;
                firing.neurons().for_each(|neuron| internal[neuron].refractory_countdown = rest);
                let snooze = cortical_properties.snooze_period;
                let last_of_run = limit.map_or(NeuronMask::NONE, |limit| limit.one_short.of(block.spike_trains, firing));
                last_of_run.neurons().for_each(|neuron| internal[neuron].refractory_countdown += snooze);
            }
        }
        let awake = (got_input | *block.busy) & !resting & !firing;
        // One that rested may have been loaded with a charge, which it keeps until the first burst after its rest
        *block.busy = resting | firing | area_values.kept_charge.keep(block.potentials, awake);
        firing
    }

    /// Neurons that accumulate charge leave out sums below 0
    fn process_model_block_inputs(
        potentials: &mut [Potential<NM>],
        sums: &mut [Potential<NM>],
        got_input: NeuronMask,
        cortical_properties: &NM::CorticalDataProperties,
    ) {
        PotentialLoops::add_inputs(potentials, sums, got_input, !cortical_properties.is_accumulating_charge);
    }

    /// Neurons that accumulate charge leave out what their signals add up to if it is below 0. Without a signal below 0 they are added
    /// one by one, as in `burst-cpu`: another order can change the last digit
    fn process_model_outside_signals(
        potentials: &mut [Potential<NM>],
        sums: &mut [Potential<NM>],
        signals: &[NeuronSignal<FIQ>],
        cortical_properties: &NM::CorticalDataProperties,
    ) {
        if !cortical_properties.is_accumulating_charge || signals.iter().all(|signal| signal.potential >= 0.0) {
            return add_signals(potentials, signals);
        }
        add_signals(sums, signals);
        for signal in signals {
            let neuron = signal.neuron.quant_to_usize();
            let sum = core::mem::replace(&mut sums[neuron], Potential::<NM>::QUANT_ZERO);
            // Not for a sum that isn't a number either
            if sum >= Potential::<NM>::QUANT_ZERO {
                potentials[neuron] += sum;
            }
        }
    }
}

/// How many bursts back a neuron looks at its own fires: as many as its fire limit needs. 0 where the limit does nothing
pub fn spike_train_bursts<NM: NMFeagiLegacyTrait>(cortical_properties: &NMFeagiLegacyDataCorticalProperties<NM>) -> usize {
    let most_fires = cortical_properties.consecutive_fire_count_max.quant_to_usize();
    fire_spacing::<NM>(cortical_properties).map_or(0, |spacing| (spacing.quant_to_f32() as usize).saturating_mul(most_fires))
}

/// Counts the rest of each resting neuron down by a burst. Gives which were resting
fn rest_for_a_burst<NM: NMFeagiLegacyTrait>(block: &mut NeuronBlock<'_, NM>) -> NeuronMask {
    let Some(internal) = &mut block.internal else {
        return NeuronMask::NONE;
    };
    block.busy.only(|neuron| {
        let countdown = &mut internal[neuron].refractory_countdown;
        let is_resting = *countdown > Period::QUANT_ZERO;
        if is_resting {
            *countdown -= Period::QUANT_ONE;
        }
        is_resting
    })
}

/// Which of these neurons are at or above their threshold, and not above the limit if there is one
fn within_firing_window<NM: NMFeagiLegacyTrait>(
    block: &NeuronBlock<'_, NM>,
    neurons: NeuronMask,
    cortical_properties: &NMFeagiLegacyDataCorticalProperties<NM>,
) -> NeuronMask
where
    NM::MembranePotentialQuant: PotentialLoops,
{
    let limit = cortical_properties.firing_threshold_limit;
    let highest = (limit != CorticalAreaNeuronPotential::QUANT_ZERO).then_some(limit);
    let threshold = cortical_properties.firing_threshold;
    let Some(variance) = block.variance else {
        return PotentialLoops::within(block.potentials, neurons, threshold, highest);
    };
    let above_threshold = neurons.only(|neuron| block.potentials[neuron] >= threshold + variance[neuron].firing_threshold_offset);
    match highest {
        Some(highest) => above_threshold.only(|neuron| block.potentials[neuron] <= highest),
        None => above_threshold,
    }
}

impl<NM: NMFeagiLegacyTrait> FireLimit<NM> {
    /// `most_fires` is at least 1
    fn new(spacing: Period<NM::Period>, most_fires: NM::FireCount) -> Self {
        let (bursts, most) = (spacing.quant_to_f32() as usize, most_fires.quant_to_usize());
        let is_a_word = fires_in_a_word(bursts, most).is_some();
        let fires_in_a_row = |fires: NM::FireCount| FiresInARow {
            spacing,
            fires,
            in_a_word: is_a_word.then(|| fires_in_a_word(bursts, fires.quant_to_usize())).flatten(),
        };
        Self {
            reached: fires_in_a_row(most_fires),
            one_short: fires_in_a_row(most_fires - NM::FireCount::QUANT_ONE),
        }
    }
}

impl<NM: NMFeagiLegacyTrait> FiresInARow<NM> {
    /// Which of these neurons have them
    fn of(&self, spike_trains: BlockSpikeTrains<'_>, neurons: NeuronMask) -> NeuronMask {
        match (self.in_a_word, spike_trains.single_words()) {
            (Some(fires), Some(trains)) => with_fires(trains, neurons, fires),
            _ => neurons.only(|neuron| fires_in_a_row(spike_trains.of_neuron(neuron), self.spacing, self.fires) >= self.fires),
        }
    }
}

impl<NM: NMFeagiLegacyTrait> ChanceToFire<NM> {
    /// With the same cut offs as `burst-cpu`
    fn new(excitability: Potential<NM>) -> Self {
        let chance = excitability.quant_to_f32();
        if chance >= 0.999 {
            Self::Always
        } else if chance > 0.0 {
            Self::Of(excitability)
        } else {
            Self::Never
        }
    }

    /// Which of these neurons fire
    fn take(&self, block: &NeuronBlock<'_, NM>, neurons: NeuronMask) -> NeuronMask {
        match self {
            Self::Always => neurons,
            Self::Never => NeuronMask::NONE,
            Self::Of(chance) => {
                let chance = chance.quant_to_f32();
                neurons.only(|neuron| block.random.of_neuron(neuron).happens(chance))
            }
        }
    }
}

impl<NM: NMFeagiLegacyTrait> KeptCharge<NM> {
    fn new(cortical_properties: &NMFeagiLegacyDataCorticalProperties<NM>) -> Self {
        let share = CorticalAreaNeuronPotential::QUANT_ONE - cortical_properties.leak_coefficient;
        if !cortical_properties.is_accumulating_charge {
            Self::Nothing
        } else if share == CorticalAreaNeuronPotential::QUANT_ONE {
            Self::All
        } else {
            Self::Share(share)
        }
    }

    /// Gives which of these neurons will lose charge again without input
    fn keep(&self, potentials: &mut [Potential<NM>], neurons: NeuronMask) -> NeuronMask
    where
        NM::MembranePotentialQuant: PotentialLoops,
    {
        match self {
            Self::All => NeuronMask::NONE,
            Self::Nothing => {
                PotentialLoops::clear(potentials, neurons);
                NeuronMask::NONE
            }
            Self::Share(share) => PotentialLoops::scale(potentials, neurons, *share),
        }
    }
}

/// Bursts from one fire of a run to the next: exactly one rest and one burst. None where the limit does nothing: with no
/// limit, and with a rest of at least a burst but no pause after the last fire, as the run is over once that rest ends
fn fire_spacing<NM: NMFeagiLegacyTrait>(cortical_properties: &NMFeagiLegacyDataCorticalProperties<NM>) -> Option<Period<NM::Period>> {
    if cortical_properties.consecutive_fire_count_max.is_zero() {
        return None;
    }
    let rest = cortical_properties.refractory_period;
    let rest_bursts = bursts_resting(rest);
    let pause_bursts = bursts_resting(rest + cortical_properties.snooze_period).saturating_sub(rest_bursts);
    if rest_bursts > 0 && pause_bursts == 0 {
        return None;
    }
    Some(Period::new(
        QuantizedDecimalTrait::from_quantization(rest_bursts.saturating_add(1) as f32),
    ))
}

/// How many bursts a countdown that starts at `period` rests for: it counts down by one in each until it is 0 or less
fn bursts_resting<P: QuantizedDecimalTrait>(period: P) -> usize {
    let period = period.quant_to_f32();
    // Drops what is behind the point, and gives 0 for less than 0. Rounding up is not in `core`
    let whole_bursts = period as usize;
    if period > whole_bursts as f32 {
        whole_bursts.saturating_add(1)
    } else {
        whole_bursts
    }
}

const AREA: S3ItemLayout = S3ItemLayout::new(208, 4);
const REST_OR_THRESHOLD: S3ItemLayout = S3ItemLayout::new(4, 4);

const _: () = {
    AREA.check_on_chip::<S3CorticalModelElement<FeagiIndexQuantizationLow, NMFeagiLegacyQuantStandard32Bit>>();
    REST_OR_THRESHOLD.check_on_chip::<<NMFeagiLegacyQuantStandard32Bit as NeuronModel>::NeuronDataInternal>();
    REST_OR_THRESHOLD.check_on_chip::<<NMFeagiLegacyQuantStandard32Bit as NeuronModel>::NeuronDataVariance>();
};

impl<FIQ: FeagiIndexQuantization> S3NeuronModel<FIQ> for NMFeagiLegacyQuantStandard32Bit {
    type Dynamics = S3NeuronDynamics<FIQ, Self::QuantKind>;

    fn collection_mut(models: &mut S3NeuronModelCollections<FIQ>) -> &mut S3NeuronModelCollection<FIQ, Self> {
        &mut models.feagi_legacy_32_bit
    }

    /// Not a constant leak or one that tunes itself. `burst-cpu` also has a rule of its own for a share that isn't finite
    fn is_supported(properties: &Self::CorticalDataProperties) -> bool {
        properties.constant_leak == CorticalAreaNeuronPotential::QUANT_ZERO
            && properties.homeostat.is_none()
            && properties.leak_coefficient.quant_to_f32().is_finite()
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
        variance.firing_threshold_offset != CorticalAreaNeuronPotential::QUANT_ZERO
    }

    fn spike_train_bursts(properties: &Self::CorticalDataProperties) -> usize {
        spike_train_bursts::<Self>(properties)
    }

    type AreaMemory = LegacyAreaMemory;

    fn area_memory(properties: &Self::CorticalDataProperties, is_any_resting: bool, has_own_values: bool) -> Result<LegacyAreaMemory, S3SizeError> {
        if !<Self as S3NeuronModel<FIQ>>::is_supported(properties) {
            return Err(S3SizeError::UnsupportedSettings);
        }
        let words = spike_train_bursts::<Self>(properties).div_ceil(BURSTS_PER_WORD as usize);
        Ok(LegacyAreaMemory {
            spike_train_words_per_neuron: u32::try_from(words).map_err(|_| S3SizeError::TooLarge)?,
            has_rests: is_any_resting || <Self as S3NeuronModel<FIQ>>::changes_internal(properties),
            has_own_thresholds: has_own_values,
        })
    }

    fn add_area_memory(sizes: &mut S3MemorySizes, areas: u32, neurons_per_area: u32, each: &LegacyAreaMemory) -> Result<(), S3SizeError> {
        let model = &mut sizes.feagi_legacy_32_bit;
        add(&mut model.cortical_areas, areas, 1)?;
        if each.has_rests {
            add(&mut model.neurons_with_internal, areas, neurons_per_area)?;
        }
        if each.has_own_thresholds {
            add(&mut model.neurons_with_variance, areas, neurons_per_area)?;
        }
        let words_per_area = neurons_per_area.checked_mul(each.spike_train_words_per_neuron);
        add(&mut sizes.spike_train_words, areas, words_per_area.ok_or(S3SizeError::TooLarge)?)
    }

    fn model_sizes(sizes: &S3MemorySizes) -> S3ModelMemorySizes {
        sizes.feagi_legacy_32_bit
    }

    const AREAS: S3MemoryItem = S3MemoryItem::LegacyAreas;
    const INTERNAL: Option<S3MemoryItem> = Some(S3MemoryItem::LegacyRests);
    const VARIANCE: Option<S3MemoryItem> = Some(S3MemoryItem::LegacyThresholds);

    fn needs(sizes: &S3MemorySizes, layouts: S3Layouts) -> impl Iterator<Item = S3MemoryNeed> {
        let model = &sizes.feagi_legacy_32_bit;
        let (areas, rests, thresholds) = (model.cortical_areas, model.neurons_with_internal, model.neurons_with_variance);
        [
            S3MemoryNeed::new(S3MemoryItem::LegacyAreas, areas, layouts.of::<S3CorticalModelElement<FIQ, Self>>(AREA)),
            S3MemoryNeed::new(
                S3MemoryItem::LegacyRests,
                rests,
                layouts.of::<Self::NeuronDataInternal>(REST_OR_THRESHOLD),
            ),
            S3MemoryNeed::new(
                S3MemoryItem::LegacyThresholds,
                thresholds,
                layouts.of::<Self::NeuronDataVariance>(REST_OR_THRESHOLD),
            ),
        ]
        .into_iter()
    }

    /// 14 decimals, how often a neuron fires in a row, if it accumulates charge, and that its leak doesn't tune itself
    const SAVED_SETTINGS_BYTES: u32 = 14 * 4 + 5 + 1 + 1;
    const SAVED_INTERNAL_BYTES: u32 = 4;
}

/// What the neurons of an area need besides their charge
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyAreaMemory {
    pub spike_train_words_per_neuron: u32,
    pub has_rests: bool,
    pub has_own_thresholds: bool,
}
