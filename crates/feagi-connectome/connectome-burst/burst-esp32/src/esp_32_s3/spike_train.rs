//! What the neuron rules ask of a spike train. The train itself is in `connectome_basis`

use super::neuron_block::{lowest_bit, NeuronMask};
#[cfg(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa"))]
use super::vector_instructions as loops;
use connectome_basis::spike_train::SpikeTrain;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
#[cfg(not(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa")))]
use plain as loops;

/// How many fires exactly `spacing` bursts apart end here, looking back from the burst after the newest; stops at a gap or `at_most`.
/// `spacing` is at least 1.
pub fn fires_in_a_row<P: QuantizedDecimalTrait, C: QuantizedUnsignedIntegerTrait>(train: SpikeTrain<'_>, spacing: P, at_most: C) -> C {
    // A whole number of bursts, and no train reaches further than 32 bits count
    let spacing = spacing.quant_to_f32() as u32;
    let at_most = u32::try_from(at_most.quant_to_u64_unchecked()).unwrap_or(u32::MAX);
    debug_assert!(spacing >= 1, "fires are at least one burst apart");
    debug_assert!(
        u64::from(spacing) * u64::from(at_most) <= u64::from(train.bursts()),
        "a train is kept for as far back as anyone asked"
    );
    if spacing == 1 {
        // Fires in every burst: the ones at the start of the words, word after word
        let mut count = 0;
        for word in train.words() {
            if *word != u32::MAX {
                count += lowest_bit(!*word);
                break;
            }
            count += u32::BITS;
            if count >= at_most {
                break;
            }
        }
        return C::from_quantization_unchecked(count.min(at_most));
    }
    let mut fires = 0;
    while fires < at_most && train.fired_ago((fires + 1).saturating_mul(spacing) - 1) {
        fires += 1;
    }
    C::from_quantization_unchecked(fires)
}

/// The bits of a train of one word that has this many fires `spacing` bursts apart, the last of them in the newest burst but
/// `spacing - 1`. None if they don't fit
pub fn fires_in_a_word(spacing: usize, fires: usize) -> Option<u32> {
    let bursts = spacing.checked_mul(fires)?;
    (bursts <= u32::BITS as usize).then(|| (1..=fires).fold(0, |bits, fire| bits | 1 << (fire * spacing - 1)))
}

/// Adds a burst to the trains of a block that have a single word each
pub fn add_burst(trains: &mut [u32], fired: NeuronMask) {
    loops::add_burst(trains, fired);
}

/// Which of these neurons of a block have all of these fires in their train. The trains have a single word each
pub fn with_fires(trains: &[u32], neurons: NeuronMask, fires: u32) -> NeuronMask {
    loops::with_fires(trains, neurons, fires)
}

/// What every version of these loops has to give
pub mod plain {
    use super::NeuronMask;

    #[inline(always)]
    pub fn add_burst(trains: &mut [u32], fired: NeuronMask) {
        for (neuron, train) in trains.iter_mut().enumerate() {
            *train = *train << 1 | u32::from(fired.contains(neuron));
        }
    }

    #[inline(always)]
    pub fn with_fires(trains: &[u32], neurons: NeuronMask, fires: u32) -> NeuronMask {
        neurons.only(|neuron| trains[neuron] & fires == fires)
    }
}
