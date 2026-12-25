//! What a brain needs in memory, counted from the settings of its areas and the parts of its mappings. Without a heap, and a filled brain
//! isn't needed, so whoever asks beforehand counts by the same rules as [`super::on_computer`]

use super::connectome::{S3NeuronModel, NEURONS_PER_GROUP};
use super::neuron_block::NEURONS_PER_BLOCK;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};

/// What a brain needs in memory, or what a program has room for, by kind. A kind that this engine doesn't know is refused
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3MemorySizes {
    pub cortical_areas: u32,
    pub exclusive_power_float_32: S3ModelMemorySizes,
    pub feagi_legacy_32_bit: S3ModelMemorySizes,
    /// Where each area takes a multiple of [`NEURONS_PER_GROUP`]
    pub neurons: u32,
    pub neurons_with_shares: u32,
    pub spike_train_words: u32,
    pub blocks: u32,
    pub axon_bundles: u32,
    pub axon_bundle_parts: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3ModelMemorySizes {
    pub cortical_areas: u32,
    pub neurons_with_internal: u32,
    pub neurons_with_variance: u32,
}

/// The connection lists, which the engine reads where they are saved
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3ListSizes {
    pub rows: u32,
    pub list_starts: u32,
    pub list_destinations: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum S3SizeError {
    /// For those who count from what a genome names, as the functions here are told the neuron model by its type
    #[error("The ESP32-S3 engine doesn't run this neuron model yet")]
    UnsupportedNeuronModel,
    #[error("The ESP32-S3 engine can't run these settings of a cortical area")]
    UnsupportedSettings,
    #[error("The brain is larger than can be counted")]
    TooLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("The brain has {needed} {what}, the program has room for {available}")]
pub struct S3TooLittleMemory {
    pub what: &'static str,
    pub needed: u32,
    pub available: u32,
}

impl S3MemorySizes {
    /// Areas that are alike. An error leaves the sizes as they were
    pub fn add_areas<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>>(
        &mut self,
        areas: u32,
        neurons_per_area: u32,
        splits_output: bool,
        each: &NM::AreaMemory,
    ) -> Result<(), S3SizeError> {
        let mut sizes = *self;
        let grouped = neurons_per_area.checked_next_multiple_of(NEURONS_PER_GROUP as u32);
        add(&mut sizes.cortical_areas, areas, 1)?;
        add(&mut sizes.neurons, areas, grouped.ok_or(S3SizeError::TooLarge)?)?;
        add(&mut sizes.blocks, areas, neurons_per_area.div_ceil(NEURONS_PER_BLOCK as u32))?;
        if splits_output {
            add(&mut sizes.neurons_with_shares, areas, neurons_per_area)?;
        }
        NM::add_area_memory(&mut sizes, areas, neurons_per_area, each)?;
        *self = sizes;
        Ok(())
    }

    /// Mappings that are split into as many parts each. An error leaves the sizes as they were
    pub fn add_mappings(&mut self, mappings: u32, parts: u32) -> Result<(), S3SizeError> {
        let mut sizes = *self;
        add(&mut sizes.axon_bundles, mappings, 1)?;
        add(&mut sizes.axon_bundle_parts, mappings, parts)?;
        *self = sizes;
        Ok(())
    }

    /// Every kind that a brain with these sizes needs more of than there is room for
    pub fn too_much_for(&self, room: &Self) -> impl Iterator<Item = S3TooLittleMemory> {
        let kinds = self.kinds().into_iter().zip(room.kinds());
        kinds
            .filter(|((_, needed), (_, available))| needed > available)
            .map(|((what, needed), (_, available))| S3TooLittleMemory { what, needed, available })
    }

    fn kinds(&self) -> [(&'static str, u32); 13] {
        let (power, legacy) = (&self.exclusive_power_float_32, &self.feagi_legacy_32_bit);
        [
            ("cortical areas", self.cortical_areas),
            ("cortical areas of the Power model", power.cortical_areas),
            ("neurons with a state of the Power model", power.neurons_with_internal),
            ("neurons with a variance of the Power model", power.neurons_with_variance),
            ("cortical areas of the FEAGI legacy model", legacy.cortical_areas),
            ("neurons that can rest", legacy.neurons_with_internal),
            ("neurons with a threshold of their own", legacy.neurons_with_variance),
            ("neurons", self.neurons),
            ("neurons that share their potential", self.neurons_with_shares),
            ("words of spike trains", self.spike_train_words),
            ("blocks of neurons", self.blocks),
            ("mappings", self.axon_bundles),
            ("parts of mappings", self.axon_bundle_parts),
        ]
    }
}

impl S3ListSizes {
    /// A part whose neurons each reach neighbours in a row
    pub fn add_rows(&mut self, source_neurons: u32) -> Result<(), S3SizeError> {
        add(&mut self.rows, source_neurons, 1)
    }

    /// A part in any other shape, but for one that connects each neuron to the one at its own place: that needs no list
    pub fn add_lists(&mut self, source_neurons: u32, synapses: u32) -> Result<(), S3SizeError> {
        let mut sizes = *self;
        // One start more, where the list of the last neuron ends
        add(&mut sizes.list_starts, 1, 1)?;
        add(&mut sizes.list_starts, source_neurons, 1)?;
        add(&mut sizes.list_destinations, synapses, 1)?;
        *self = sizes;
        Ok(())
    }
}

/// Adds `number` times `each`, if that can still be counted
pub(super) fn add(total: &mut u32, number: u32, each: u32) -> Result<(), S3SizeError> {
    let more = number.checked_mul(each);
    *total = more.and_then(|more| total.checked_add(more)).ok_or(S3SizeError::TooLarge)?;
    Ok(())
}
