//! The loops over the potentials of neurons in a row. Each number type uses the plain ones below, unless it has faster ones
//! that give the same: `vector_instructions` has them for `f32`

use super::neuron_block::NeuronMask;
use super::neuron_model_dynamics::InverseOutgoingConnectionCount;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedDecimalUnwrappedTrait;
use half::{bf16, f16};

/// A mask is for a block, so where one is given there are at most as many potentials as a block has
pub trait PotentialLoops: QuantizedDecimalUnwrappedTrait {
    /// Adds the same to each
    fn add_to_all(potentials: &mut [CorticalAreaNeuronPotential<Self>], value: CorticalAreaNeuronPotential<Self>) {
        plain::add_to_all(potentials, value);
    }

    /// Which of these neurons are at `lowest` or above, and not above `highest` if there is one
    fn within(
        potentials: &[CorticalAreaNeuronPotential<Self>],
        neurons: NeuronMask,
        lowest: CorticalAreaNeuronPotential<Self>,
        highest: Option<CorticalAreaNeuronPotential<Self>>,
    ) -> NeuronMask {
        plain::within(potentials, neurons, lowest, highest)
    }

    /// Sets those of these neurons to 0
    fn clear(potentials: &mut [CorticalAreaNeuronPotential<Self>], neurons: NeuronMask) {
        plain::clear(potentials, neurons);
    }

    /// Sets those of these neurons to the same
    fn set(potentials: &mut [CorticalAreaNeuronPotential<Self>], neurons: NeuronMask, value: CorticalAreaNeuronPotential<Self>) {
        plain::set(potentials, neurons, value);
    }

    /// Multiplies that of each of these neurons with its own share. There is a share for every potential
    fn take_shares(potentials: &mut [CorticalAreaNeuronPotential<Self>], neurons: NeuronMask, shares: &[InverseOutgoingConnectionCount<Self>]) {
        plain::take_shares(potentials, neurons, shares);
    }

    /// Sets that of each of these neurons to its own share of the same. There is a share for every potential
    fn set_to_shares(
        potentials: &mut [CorticalAreaNeuronPotential<Self>],
        neurons: NeuronMask,
        value: CorticalAreaNeuronPotential<Self>,
        shares: &[InverseOutgoingConnectionCount<Self>],
    ) {
        plain::set_to_shares(potentials, neurons, value, shares);
    }

    /// Multiplies those of these neurons. Gives which of them are not 0 after it
    fn scale(potentials: &mut [CorticalAreaNeuronPotential<Self>], neurons: NeuronMask, by: CorticalAreaNeuronPotential<Self>) -> NeuronMask {
        plain::scale(potentials, neurons, by)
    }

    /// Adds to each of these neurons what its inputs add up to, and sets the sum back to 0. A sum below 0 only counts if
    /// `takes_negative`. The sums of the other neurons must be 0
    fn add_inputs(
        potentials: &mut [CorticalAreaNeuronPotential<Self>],
        sums: &mut [CorticalAreaNeuronPotential<Self>],
        neurons: NeuronMask,
        takes_negative: bool,
    ) {
        plain::add_inputs(potentials, sums, neurons, takes_negative);
    }
}

impl PotentialLoops for f16 {}
impl PotentialLoops for bf16 {}
#[cfg(not(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa")))]
impl PotentialLoops for f32 {}

/// What every version of a loop has to give, bit for bit. Only which bits a NaN has and the sign of a 0 are left open
pub mod plain {
    use super::*;

    #[inline(always)]
    pub fn add_to_all<Q: QuantizedDecimalUnwrappedTrait>(potentials: &mut [CorticalAreaNeuronPotential<Q>], value: CorticalAreaNeuronPotential<Q>) {
        potentials.iter_mut().for_each(|potential| *potential += value);
    }

    #[inline(always)]
    pub fn within<Q: QuantizedDecimalUnwrappedTrait>(
        potentials: &[CorticalAreaNeuronPotential<Q>],
        neurons: NeuronMask,
        lowest: CorticalAreaNeuronPotential<Q>,
        highest: Option<CorticalAreaNeuronPotential<Q>>,
    ) -> NeuronMask {
        let high_enough = neurons.only(|neuron| potentials[neuron] >= lowest);
        match highest {
            Some(highest) => high_enough.only(|neuron| potentials[neuron] <= highest),
            None => high_enough,
        }
    }

    #[inline(always)]
    pub fn clear<Q: QuantizedDecimalUnwrappedTrait>(potentials: &mut [CorticalAreaNeuronPotential<Q>], neurons: NeuronMask) {
        neurons
            .neurons()
            .for_each(|neuron| potentials[neuron] = CorticalAreaNeuronPotential::QUANT_ZERO);
    }

    #[inline(always)]
    pub fn set<Q: QuantizedDecimalUnwrappedTrait>(
        potentials: &mut [CorticalAreaNeuronPotential<Q>],
        neurons: NeuronMask,
        value: CorticalAreaNeuronPotential<Q>,
    ) {
        neurons.neurons().for_each(|neuron| potentials[neuron] = value);
    }

    #[inline(always)]
    pub fn take_shares<Q: QuantizedDecimalUnwrappedTrait>(
        potentials: &mut [CorticalAreaNeuronPotential<Q>],
        neurons: NeuronMask,
        shares: &[InverseOutgoingConnectionCount<Q>],
    ) {
        for neuron in neurons.neurons() {
            potentials[neuron] *= CorticalAreaNeuronPotential::new(shares[neuron].dewrap());
        }
    }

    #[inline(always)]
    pub fn set_to_shares<Q: QuantizedDecimalUnwrappedTrait>(
        potentials: &mut [CorticalAreaNeuronPotential<Q>],
        neurons: NeuronMask,
        value: CorticalAreaNeuronPotential<Q>,
        shares: &[InverseOutgoingConnectionCount<Q>],
    ) {
        for neuron in neurons.neurons() {
            potentials[neuron] = value * CorticalAreaNeuronPotential::new(shares[neuron].dewrap());
        }
    }

    #[inline(always)]
    pub fn scale<Q: QuantizedDecimalUnwrappedTrait>(
        potentials: &mut [CorticalAreaNeuronPotential<Q>],
        neurons: NeuronMask,
        by: CorticalAreaNeuronPotential<Q>,
    ) -> NeuronMask {
        neurons.only(|neuron| {
            potentials[neuron] *= by;
            potentials[neuron] != CorticalAreaNeuronPotential::QUANT_ZERO
        })
    }

    #[inline(always)]
    pub fn add_inputs<Q: QuantizedDecimalUnwrappedTrait>(
        potentials: &mut [CorticalAreaNeuronPotential<Q>],
        sums: &mut [CorticalAreaNeuronPotential<Q>],
        neurons: NeuronMask,
        takes_negative: bool,
    ) {
        for neuron in neurons.neurons() {
            let sum = core::mem::replace(&mut sums[neuron], CorticalAreaNeuronPotential::QUANT_ZERO);
            if sum >= CorticalAreaNeuronPotential::QUANT_ZERO || takes_negative {
                potentials[neuron] += sum;
            }
        }
    }
}
