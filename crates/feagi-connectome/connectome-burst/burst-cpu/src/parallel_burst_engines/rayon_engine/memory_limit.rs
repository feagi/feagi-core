//! The most bytes the arrays of the engine may hold. The estimate is the length of every array times the size of what it stores, so it
//! walks no neurons. It leaves out what memory areas fill while running, which is not limited

use crate::parallel_burst_engines::rayon_engine::connectome::{
    RayonConnectome, RayonDataNeuronModelElement, RayonDataSynapseModelElement, RayonNeuronModel, RayonSynapseElement, RayonSynapseModel,
    RayonTableAxonBundleElement, RayonTableCorticalElement,
};
use crate::shared_structs::{NeuronInputSlots, PerNeuronUbiquitousFlags};
#[cfg(feature = "allow-reshape-edits")]
use burst_basis::connectome_reshaping::ConnectomeReshapeError;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::spike_train::BURSTS_PER_WORD as WORD_BURSTS;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::quantization::quantizable::DecimalQuantizationLevel;
use half::{bf16, f16};

const BURSTS_PER_WORD: usize = WORD_BURSTS as usize;

/// A sum of bytes in checked 64 bit numbers. Once it overflows, it stays so
#[derive(Clone, Copy, Debug)]
pub(super) struct Estimate(Option<u64>);

impl Estimate {
    pub(super) fn of(bytes: u64) -> Self {
        Self(Some(bytes))
    }

    /// `count` things of `each` bytes
    pub(super) fn items(self, count: usize, each: usize) -> Self {
        let bytes = u64::try_from(count).ok().and_then(|count| count.checked_mul(u64::try_from(each).ok()?));
        Self(self.0.and_then(|sum| sum.checked_add(bytes?)))
    }

    pub(super) fn plus(self, other: Self) -> Self {
        Self(self.0.and_then(|sum| sum.checked_add(other.0?)))
    }

    pub(super) fn bytes(self, bytes: usize) -> Self {
        self.items(1, bytes)
    }

    /// `u64::MAX` after an overflow
    pub(super) fn needed(&self) -> u64 {
        self.0.unwrap_or(u64::MAX)
    }

    /// If the sum is at most `most`. Never after an overflow
    pub(super) fn fits(&self, most: u64) -> bool {
        self.0.is_some_and(|needed| needed <= most)
    }

    /// Refuses a sum over `most`, and every sum that overflowed
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn check<FIQ: FeagiIndexQuantization>(self, most: u64) -> Result<(), ConnectomeReshapeError<FIQ>> {
        if self.fits(most) {
            return Ok(());
        }
        Err(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: self.needed(), most_bytes: most })
    }
}

fn vector<QI: QuantizedUnsignedIntegerTrait, D>(sum: Estimate, vector: &QuantIndexedVector<QI, D>) -> Estimate {
    sum.items(vector.len(), core::mem::size_of::<D>())
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// What the arrays hold now
    pub(super) fn estimate_held(&self) -> Estimate {
        let mut sum = Estimate::of(0).bytes(self.phase_3_visualization.number_bytes());
        sum = vector(sum, &self.phase_1_cortical_dynamics.cortical_indexes_dynamics);
        sum = vector(sum, &self.phase_2_neuron_dynamics.neuron_indexes_dynamics);
        sum = vector(sum, &self.phase_2_neuron_dynamics.neuron_flags);
        sum = vector(sum, &self.phase_4_axon_bundle_dynamics.axon_bundle_indexes_dynamics);
        sum = vector(sum, &self.phase_5_synapse_dynamics.synapses);
        sum = vector(sum, &self.phase_6_consolidator_dynamics.neuron_inputs);
        sum = vector(sum, &self.table_cortical.cortical_lookups);
        sum = vector(sum, &self.table_axon_bundle.axon_bundle_lookups);
        let cortical = &self.cortical_model_data;
        sum = vector(sum, &cortical.exclusive_death_float_16);
        sum = vector(sum, &cortical.exclusive_death_bfloat_16);
        sum = vector(sum, &cortical.exclusive_death_float_32);
        sum = vector(sum, &cortical.exclusive_death_float_64);
        sum = vector(sum, &cortical.exclusive_power_float_16);
        sum = vector(sum, &cortical.exclusive_power_bfloat_16);
        sum = vector(sum, &cortical.exclusive_power_float_32);
        sum = vector(sum, &cortical.exclusive_power_float_64);
        sum = vector(sum, &cortical.feagi_simple_32_bit);
        sum = vector(sum, &cortical.feagi_advanced_32_bit);
        sum = vector(sum, &cortical.feagi_legacy_32_bit);
        sum = vector(sum, &cortical.feagi_legacy_memory_32_bit);
        let neurons = &self.neuron_model_data;
        sum = vector(sum, &neurons.exclusive_death_float_16);
        sum = vector(sum, &neurons.exclusive_death_bfloat_16);
        sum = vector(sum, &neurons.exclusive_death_float_32);
        sum = vector(sum, &neurons.exclusive_death_float_64);
        sum = vector(sum, &neurons.exclusive_power_float_16);
        sum = vector(sum, &neurons.exclusive_power_bfloat_16);
        sum = vector(sum, &neurons.exclusive_power_float_32);
        sum = vector(sum, &neurons.exclusive_power_float_64);
        sum = vector(sum, &neurons.feagi_simple_32_bit);
        sum = vector(sum, &neurons.feagi_advanced_32_bit);
        sum = vector(sum, &neurons.feagi_legacy_32_bit);
        sum = vector(sum, &neurons.feagi_legacy_memory_32_bit);
        let potentials = &self.neuron_potentials;
        sum = vector(sum, &potentials.exclusive_death_float_16);
        sum = vector(sum, &potentials.exclusive_death_bfloat_16);
        sum = vector(sum, &potentials.exclusive_death_float_32);
        sum = vector(sum, &potentials.exclusive_death_float_64);
        sum = vector(sum, &potentials.exclusive_power_float_16);
        sum = vector(sum, &potentials.exclusive_power_bfloat_16);
        sum = vector(sum, &potentials.exclusive_power_float_32);
        sum = vector(sum, &potentials.exclusive_power_float_64);
        sum = vector(sum, &potentials.feagi_simple_32_bit);
        sum = vector(sum, &potentials.feagi_advanced_32_bit);
        sum = vector(sum, &potentials.feagi_legacy_32_bit);
        sum = vector(sum, &potentials.feagi_legacy_memory_32_bit);
        let slots = &self.neuron_input_slots;
        sum = vector(sum, &slots.float_16);
        sum = vector(sum, &slots.bfloat_16);
        sum = vector(sum, &slots.float_32);
        sum = vector(sum, &slots.float_64);
        let bundles = &self.axon_bundle_model_data;
        sum = vector(sum, &bundles.voxel_multiplier_float_32);
        sum = vector(sum, &bundles.voxel_plastic_float_32);
        let synapses = &self.synapse_model_data;
        sum = vector(sum, &synapses.voxel_multiplier_float_32);
        sum = vector(sum, &synapses.voxel_plastic_float_32);
        sum = vector(sum, &synapses.voxel_plastic_float_32_destination_neurons);
        sum.bytes(self.delayed_inputs.bytes_held()).bytes(self.leak_regulation.held_bytes())
            .bytes(self.firing.bytes_held())
            .bytes(self.learned_mappings.bytes_held())
            .bytes(self.areas_with_charges.charges.bytes_held())
    }
}

/// What every neuron of an area of neuron model `NM` takes in the arrays of the engine, without its spike trains and visualization
pub(super) fn bytes_per_neuron<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>() -> usize {
    core::mem::size_of::<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>()
        + core::mem::size_of::<PerNeuronUbiquitousFlags>()
        + core::mem::size_of::<NeuronInputSlots<FIQ>>()
        + core::mem::size_of::<RayonDataNeuronModelElement<NM>>()
        + core::mem::size_of::<CorticalAreaNeuronPotential<NM::MembranePotentialQuant>>()
}

/// What every synapse of synapse model `SM` takes, without its input slot
pub(super) fn bytes_per_synapse<FIQ: FeagiIndexQuantization, SM: RayonSynapseModel>() -> usize {
    let destination = if SM::IS_TRAINABLE { core::mem::size_of::<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>() } else { 0 };
    core::mem::size_of::<RayonSynapseElement<FIQ>>() + core::mem::size_of::<RayonDataSynapseModelElement<SM>>() + destination
}

/// What an input slot takes for a membrane potential quantization
pub(super) fn bytes_per_input_slot(level: DecimalQuantizationLevel) -> usize {
    match level {
        DecimalQuantizationLevel::F16 => core::mem::size_of::<CorticalAreaNeuronPotential<f16>>(),
        DecimalQuantizationLevel::BF16 => core::mem::size_of::<CorticalAreaNeuronPotential<bf16>>(),
        DecimalQuantizationLevel::F32 => core::mem::size_of::<CorticalAreaNeuronPotential<f32>>(),
        DecimalQuantizationLevel::F64 => core::mem::size_of::<CorticalAreaNeuronPotential<f64>>(),
        DecimalQuantizationLevel::StorageF8 => 0,
    }
}

/// What a spike train reaching back `bursts` bursts takes for one neuron: whole words
pub(super) fn bytes_per_spike_train(bursts: usize) -> usize {
    bursts.div_ceil(BURSTS_PER_WORD) * core::mem::size_of::<u32>()
}

pub(super) fn bytes_of_cortical_table_element<FIQ: FeagiIndexQuantization>() -> usize {
    // And its count of neurons that fired (`firing.rs`)
    core::mem::size_of::<RayonTableCorticalElement<FIQ>>() + core::mem::size_of::<FIQ::NeuronIndexCountQuant>()
}

pub(super) fn bytes_of_bundle_table_element<FIQ: FeagiIndexQuantization>() -> usize {
    core::mem::size_of::<RayonTableAxonBundleElement<FIQ>>()
}

#[cfg(all(test, feature = "allow-reshape-edits"))]
mod tests {
    use super::*;
    use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
    use connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

    type Error = ConnectomeReshapeError<FeagiIndexQuantizationLegacy>;

    #[test]
    fn a_plain_legacy_neuron_takes_no_more_than_it_did() {
        assert_eq!(bytes_per_neuron::<FeagiIndexQuantizationLegacy, NMFeagiLegacyQuantStandard32Bit>(), 29);
    }

    #[test]
    fn a_sum_that_overflows_is_refused_with_the_largest_number() {
        let sum = Estimate::of(u64::MAX - 1).items(2, 1);
        assert_eq!(sum.needed(), u64::MAX);
        // Even a limit of the largest number does not take it
        assert!(matches!(sum.check::<FeagiIndexQuantizationLegacy>(u64::MAX), Err(Error::WouldExceedMemory { needed_bytes: u64::MAX, most_bytes: u64::MAX })));
        assert!(matches!(Estimate::of(0).items(usize::MAX, usize::MAX).check::<FeagiIndexQuantizationLegacy>(10), Err(Error::WouldExceedMemory { needed_bytes: u64::MAX, .. })));
        // Once over, a smaller addition does not bring it back
        assert_eq!(sum.bytes(0).needed(), u64::MAX);
    }

    #[test]
    fn a_sum_is_taken_up_to_the_limit_and_refused_one_byte_past_it() {
        let sum = Estimate::of(10).items(3, 5);
        assert!(sum.check::<FeagiIndexQuantizationLegacy>(25).is_ok());
        assert!(matches!(sum.check::<FeagiIndexQuantizationLegacy>(24), Err(Error::WouldExceedMemory { needed_bytes: 25, most_bytes: 24 })));
    }
}
