//! A brain as bytes, without a heap: first what has to be in memory, as `postcard` writes it, then the connection lists, which
//! the engine reads where they are (on the chip in flash). Signals in flight aren't saved: in a loaded brain there are none yet

use super::connectome::*;
use super::memory_sizes::{add, S3ListSizes, S3MemorySizes, S3ModelMemorySizes, S3SizeError, S3TooLittleMemory};
use super::neuron_block::{NeuronMask, NEURONS_PER_BLOCK};
use super::neuron_model_dynamics::{InverseOutgoingConnectionCount, NeuronS3Dynamics};
use super::synapse_dynamics::S3Row;
use connectome_basis::neuron_layout::{NeuronLayoutOf, NeuronLayoutParameters};
use connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::EngineSynapseIndex;
use feagi_basis::collections::quant_indexed::quant_indexed::{QuantIndexedSlice, QuantIndexedSliceMut};
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::{QuantizedUnsignedIntegerTrait, QuantizedUnsignedIntegerUnwrappedTrait};
use feagi_basis::BurstIndex;
use heapless::VecView;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Goes up when a program with the number before couldn't read what is saved, or would take a size in it for something else
pub const SAVED_VERSION: u8 = 3;

/// What a saved brain begins with. Erased flash and files of anything else don't have it. The version is behind it
const NAME: [u8; 7] = *b"FEAGIS3";
const MARK: [u8; 8] = {
    let [f, e, a, g, i, s, three] = NAME;
    [f, e, a, g, i, s, three, SAVED_VERSION]
};

/// Behind the mark is how many bytes the whole brain has, as the place it is kept in can be larger
const LENGTH_END: usize = MARK.len() + size_of::<u32>();

/// Then the CRC-32 of the length and of everything behind this
const CHECKSUM_END: usize = LENGTH_END + size_of::<u32>();

/// Every connection list begins at a multiple of this, counted from the first byte. Enough for every number type of an index, and
/// the same on every chip and computer
const LISTS_ALIGNMENT: usize = 8;

/// How much there is of everything, so that a brain that is too big is refused before anything of it is read
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct SavedSizes {
    /// Bytes in the index of an area, a neuron, an axon bundle and a synapse
    index_bytes: [u8; 4],
    in_memory: S3MemorySizes,
    lists: S3ListSizes,
}

/// A [`S3CorticalModelElement`] without what follows from the rest of it, as does the variance of its neurons
#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
pub(super) struct SavedModelElement<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> {
    pub(super) cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) layout: NeuronLayoutOf<FIQ, NM>,
    pub(super) universal_properties: NeuronModelUniversalCorticalProperties<NM>,
    pub(super) cortical_properties: NM::CorticalDataProperties,
    pub(super) cortical_variance: NM::CorticalDataVariance,
    pub(super) first_internal: Option<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>>,
    pub(super) first_variance: Option<NeuronModelNeuronQuantIndex<FIQ::NeuronIndexCountQuant>>,
}

impl<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> From<SavedModelElement<FIQ, NM>> for S3CorticalModelElement<FIQ, NM> {
    fn from(saved: SavedModelElement<FIQ, NM>) -> Self {
        Self {
            cortical_index: saved.cortical_index,
            layout: saved.layout,
            area_values: NM::Dynamics::process_model_cortical_area_properties(&saved.cortical_properties),
            properties: NeuronModelEditableCorticalProperties {
                universal_properties: saved.universal_properties,
                cortical_properties: saved.cortical_properties,
                cortical_variance: saved.cortical_variance,
            },
            first_internal: saved.first_internal,
            first_variance: saved.first_variance,
        }
    }
}

//region Saving

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum S3SavingError {
    #[error("The saved brain needs more than the {0} bytes it was given")]
    DoesntFit(usize),
}

/// Bytes that are filled from the first to the last
struct Output<'a> {
    bytes: &'a mut [u8],
    used: usize,
}

impl Output<'_> {
    fn doesnt_fit(&self) -> S3SavingError {
        S3SavingError::DoesntFit(self.bytes.len())
    }

    fn value(&mut self, value: &impl Serialize) -> Result<(), S3SavingError> {
        // Nothing the brain is made of can fail to be written for another reason
        let written = postcard::to_slice(value, &mut self.bytes[self.used..]).map(|written| written.len());
        self.used += written.map_err(|_| self.doesnt_fit())?;
        Ok(())
    }

    fn values<'v, V: Serialize + 'v>(&mut self, values: impl IntoIterator<Item = &'v V>) -> Result<(), S3SavingError> {
        values.into_iter().try_for_each(|value| self.value(value))
    }

    fn raw(&mut self, bytes: &[u8]) -> Result<(), S3SavingError> {
        let error = self.doesnt_fit();
        let place = self.bytes[self.used..].get_mut(..bytes.len()).ok_or(error)?;
        place.copy_from_slice(bytes);
        self.used += bytes.len();
        Ok(())
    }

    /// Numbers of a fixed size, as the chip holds them in memory
    fn list<I: QuantizedUnsignedIntegerTrait>(&mut self, indexes: impl Iterator<Item = I>) -> Result<(), S3SavingError> {
        while !self.used.is_multiple_of(LISTS_ALIGNMENT) {
            self.raw(&[0])?;
        }
        for index in indexes {
            self.raw(&index.quant_to_u64_unchecked().to_le_bytes()[..size_of::<I>()])?;
        }
        Ok(())
    }

    fn model<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>>(&mut self, model: &S3NeuronModelCollection<FIQ, NM>) -> Result<(), S3SavingError> {
        for area in model.areas.iter() {
            self.value(&SavedModelElement::<FIQ, NM> {
                cortical_index: area.cortical_index,
                layout: area.layout.clone(),
                universal_properties: area.properties.universal_properties,
                cortical_properties: area.properties.cortical_properties.clone(),
                cortical_variance: area.properties.cortical_variance.clone(),
                first_internal: area.first_internal,
                first_variance: area.first_variance,
            })?;
        }
        self.values(model.internal.iter())
    }
}

/// What a saved size can't count is too much for every chip
fn size(length: usize) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
}

impl<FIQ: FeagiIndexQuantization> S3Connectome<FIQ> {
    pub fn memory_sizes(&self) -> S3MemorySizes {
        S3MemorySizes {
            cortical_areas: size(self.neurons.table_cortical.len()),
            exclusive_power_float_32: self.models.exclusive_power_float_32.memory_sizes(),
            feagi_legacy_32_bit: self.models.feagi_legacy_32_bit.memory_sizes(),
            neurons: size(self.neurons.potentials.len()),
            neurons_with_shares: size(self.neurons.shares.len()),
            spike_train_words: size(self.neurons.spike_trains.len()),
            blocks: size(self.neurons.busy.len()),
            axon_bundles: size(self.axon_bundles.table_axon_bundle.len()),
            axon_bundle_parts: size(self.axon_bundles.parts.len()),
        }
    }

    pub fn list_sizes(&self) -> S3ListSizes {
        S3ListSizes {
            rows: size(self.axon_bundles.rows.len()),
            list_starts: size(self.axon_bundles.list_starts.len()),
            list_destinations: size(self.axon_bundles.list_destinations.len()),
        }
    }

    /// Writes the brain as it is between two bursts, and gives how many bytes that took. Loaded again, its neurons have the charge and
    /// the rest they had. One that got enough input to fire waits for its next, and fires in a row are counted from the start
    pub fn save(&self, bytes: &mut [u8]) -> Result<usize, S3SavingError> {
        let (neurons, models, axon_bundles) = (&self.neurons, &self.models, &self.axon_bundles);
        let mut output = Output { bytes, used: 0 };
        output.raw(&MARK)?;
        output.raw(&[0; CHECKSUM_END - MARK.len()])?;
        output.value(&SavedSizes {
            index_bytes: index_bytes::<FIQ>(),
            in_memory: self.memory_sizes(),
            lists: self.list_sizes(),
        })?;
        output.value(&(self.burst_index, self.burst_index_started_over))?;
        output.values(neurons.table_cortical.iter())?;
        output.model(&models.exclusive_power_float_32)?;
        output.model(&models.feagi_legacy_32_bit)?;
        output.values(neurons.potentials.iter())?;
        output.values(neurons.shares.iter())?;
        output.values(axon_bundles.table_axon_bundle.iter())?;
        output.values(axon_bundles.parts)?;

        let rows = axon_bundles.rows.iter();
        output.list(rows.flat_map(|row| [row.first_destination.deref(), row.count.deref()]))?;
        output.list(axon_bundles.list_starts.iter().copied())?;
        output.list(axon_bundles.list_destinations.iter().copied())?;

        let length = u32::try_from(output.used).map_err(|_| output.doesnt_fit())?;
        output.bytes[MARK.len()..LENGTH_END].copy_from_slice(&length.to_le_bytes());
        let checksum = checksum(&output.bytes[..output.used]);
        output.bytes[LENGTH_END..CHECKSUM_END].copy_from_slice(&checksum.to_le_bytes());
        Ok(output.used)
    }
}

impl<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> S3NeuronModelCollection<FIQ, NM> {
    fn memory_sizes(&self) -> S3ModelMemorySizes {
        S3ModelMemorySizes {
            cortical_areas: size(self.areas.len()),
            neurons_with_internal: size(self.internal.len()),
            neurons_with_variance: size(self.variance.len()),
        }
    }
}

/// Bytes that a number, or an index of so many bytes, takes at most in a saved brain, where the small ones take fewer
const fn varying(bytes: usize) -> u32 {
    if bytes == 1 {
        1
    } else {
        (bytes as u32 * u8::BITS).div_ceil(7)
    }
}

/// Bytes in a saved brain of what shows which kind something is, or that it is there
const TAG: u32 = 1;

impl S3MemorySizes {
    /// How many bytes a brain with these sizes and connection lists takes at most once it is saved. As numbers in it have varying lengths,
    /// only saving it tells how many it really takes
    pub fn saved_bytes_at_most<FIQ: FeagiIndexQuantization>(&self, lists: &S3ListSizes) -> Result<u32, S3SizeError> {
        let [area, neuron, _, synapse] = index_bytes::<FIQ>().map(|bytes| varying(bytes as usize));
        let [number, potential] = [varying(size_of::<u32>()), size_of::<Potential>() as u32];
        let model_area = area + (TAG + 4 * neuron) + (potential + 2) + 2 * (TAG + neuron);
        let (power, legacy) = (&self.exclusive_power_float_32, &self.feagi_legacy_32_bit);
        let ([_, neuron_in_list, _, synapse_in_list], most_padding) = (index_bytes::<FIQ>().map(u32::from), LISTS_ALIGNMENT as u32 - 1);

        // The sizes, and the index of the next burst with whether it started over
        let mut bytes = CHECKSUM_END as u32 + 4 + 16 * number + (number + TAG);
        for (items, bytes_of_one) in [
            (self.cortical_areas, 2 * TAG + area + 4 * neuron + 2 * synapse + (TAG + neuron)),
            (
                power.cortical_areas,
                model_area + <NMExclusivePowerQuantFloat32 as S3NeuronModel<FIQ>>::SAVED_SETTINGS_BYTES,
            ),
            (
                power.neurons_with_internal,
                <NMExclusivePowerQuantFloat32 as S3NeuronModel<FIQ>>::SAVED_INTERNAL_BYTES,
            ),
            (
                legacy.cortical_areas,
                model_area + <NMFeagiLegacyQuantStandard32Bit as S3NeuronModel<FIQ>>::SAVED_SETTINGS_BYTES,
            ),
            (
                legacy.neurons_with_internal,
                <NMFeagiLegacyQuantStandard32Bit as S3NeuronModel<FIQ>>::SAVED_INTERNAL_BYTES,
            ),
            (self.neurons, potential),
            (self.neurons_with_shares, potential),
            (self.axon_bundles, 2 * area + potential + 2 * synapse),
            (self.axon_bundle_parts, TAG + synapse),
            (3, most_padding),
            (lists.rows, 2 * neuron_in_list),
            (lists.list_starts, synapse_in_list),
            (lists.list_destinations, neuron_in_list),
        ] {
            add(&mut bytes, items, bytes_of_one)?;
        }
        Ok(bytes)
    }
}

/// Of a whole brain
fn checksum(brain: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&brain[MARK.len()..LENGTH_END]);
    hasher.update(&brain[CHECKSUM_END..]);
    hasher.finalize()
}

fn index_bytes<FIQ: FeagiIndexQuantization>() -> [u8; 4] {
    [
        size_of::<FIQ::CorticalAreaIndexCountQuant>() as u8,
        size_of::<FIQ::NeuronIndexCountQuant>() as u8,
        size_of::<FIQ::AxonBundleIndexCountQuant>() as u8,
        size_of::<FIQ::SynapseIndexCountQuant>() as u8,
    ]
}

//endregion

//region Loading

/// What a program sets aside for a brain when it is built, one array per type. What is in it is overwritten
pub struct S3ConnectomeMemory<FIQ: FeagiIndexQuantization> {
    pub table_cortical: &'static mut VecView<S3TableCorticalElement<FIQ>>,
    pub exclusive_power_float_32: S3NeuronModelMemory<FIQ, NMExclusivePowerQuantFloat32>,
    pub feagi_legacy_32_bit: S3NeuronModelMemory<FIQ, NMFeagiLegacyQuantStandard32Bit>,
    /// The potentials and the sums, so 2 for each neuron, where each area takes a multiple of [`NEURONS_PER_GROUP`]. Has to begin at a
    /// multiple of [`POTENTIALS_ALIGNMENT`] bytes
    pub potentials: &'static mut [Potential],
    pub shares: &'static mut VecView<InverseOutgoingConnectionCount<PotentialQuant>>,
    pub spike_trains: &'static mut VecView<u32>,
    /// 3 for each block of neurons
    pub masks: &'static mut VecView<NeuronMask>,
    pub table_axon_bundle: &'static mut VecView<S3TableAxonBundleElement<FIQ>>,
    pub parts: &'static mut VecView<S3SynapsesShape<FIQ>>,
}

pub struct S3NeuronModelMemory<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> {
    pub areas: &'static mut VecView<S3CorticalModelElement<FIQ, NM>>,
    pub internal: &'static mut VecView<NM::NeuronDataInternal>,
    pub variance: &'static mut VecView<NM::NeuronDataVariance>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum S3LoadingError {
    #[error("This isn't a brain for the ESP32-S3 engine")]
    NotASavedBrain,
    #[error("The brain was saved in version {saved}, this program reads version {here}")]
    AnotherVersion { saved: u8, here: u8 },
    #[error("The brain was saved with indexes of {saved:?} bytes, this program has {here:?}")]
    AnotherIndexQuantization { saved: [u8; 4], here: [u8; 4] },
    #[error(transparent)]
    DoesntFit(#[from] S3TooLittleMemory),
    #[error("The saved brain is damaged or ends too early")]
    Damaged,
    #[error("The saved brain must start at a multiple of {LISTS_ALIGNMENT} bytes in memory")]
    NotAligned,
    #[error(transparent)]
    CantRun(#[from] S3ConnectomeError),
}

/// Bytes that are read from the first to the last
struct Input {
    saved: &'static [u8],
    rest: &'static [u8],
}

impl Input {
    fn value<V: DeserializeOwned>(&mut self) -> Result<V, S3LoadingError> {
        let (value, rest) = postcard::take_from_bytes(self.rest).map_err(|_| S3LoadingError::Damaged)?;
        self.rest = rest;
        Ok(value)
    }

    /// Reads `number` values, each as an `S` that becomes a `V`, into memory that has room for them
    fn values_from<S: DeserializeOwned, V: From<S>>(
        &mut self,
        number: u32,
        memory: &'static mut VecView<V>,
    ) -> Result<&'static mut [V], S3LoadingError> {
        memory.clear();
        for _ in 0..number {
            let value: S = self.value()?;
            memory.push(value.into()).map_err(|_| S3LoadingError::Damaged)?;
        }
        Ok(memory.as_mut_slice())
    }

    fn values<V: DeserializeOwned>(&mut self, number: u32, memory: &'static mut VecView<V>) -> Result<&'static mut [V], S3LoadingError> {
        self.values_from::<V, V>(number, memory)
    }

    fn model<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>>(
        &mut self,
        sizes: S3ModelMemorySizes,
        memory: S3NeuronModelMemory<FIQ, NM>,
    ) -> Result<S3NeuronModelCollection<FIQ, NM>, S3LoadingError> {
        let areas = self.values_from::<SavedModelElement<FIQ, NM>, _>(sizes.cortical_areas, memory.areas)?;
        memory.variance.clear();
        for area in areas.iter().filter(|area| area.first_variance.is_some()) {
            for neuron in 0..area.layout.get_number_neurons_to_allocate_for().quant_to_usize() {
                let neuron = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron);
                let variance = NM::generate_neuron_variance::<FIQ>(&neuron, &area.layout, &area.properties.cortical_variance);
                memory.variance.push(variance).map_err(|_| S3LoadingError::Damaged)?;
            }
        }
        Ok(S3NeuronModelCollection {
            areas: QuantIndexedSliceMut::new(areas),
            internal: self.values(sizes.neurons_with_internal, memory.internal)?,
            variance: memory.variance.as_mut_slice(),
        })
    }

    /// `number` values that stay where they are
    fn list<V: InPlace>(&mut self, number: u32) -> Result<&'static [V], S3LoadingError> {
        const { assert!(cfg!(target_endian = "little") && align_of::<V>() <= LISTS_ALIGNMENT) };
        let first = (self.saved.len() - self.rest.len()).next_multiple_of(LISTS_ALIGNMENT);
        let number = number as usize;
        let bytes = number.checked_mul(size_of::<V>()).ok_or(S3LoadingError::Damaged)?;
        let from_first = self.saved.get(first..).ok_or(S3LoadingError::Damaged)?;
        let (list, rest) = from_first.split_at_checked(bytes).ok_or(S3LoadingError::Damaged)?;
        self.rest = rest;
        // SAFETY: any bytes are a `V`, as `InPlace` promises. There are as many bytes as `number` of them take, they never change, and
        // `load` checked that they begin at a multiple of LISTS_ALIGNMENT
        Ok(unsafe { core::slice::from_raw_parts(list.as_ptr().cast::<V>(), number) })
    }
}

/// Memory with as many of the same value. Has room for them, as the sizes of the brain were compared with it
fn filled<V: Clone>(memory: &'static mut VecView<V>, number: usize, value: V) -> &'static mut [V] {
    memory.clear();
    while memory.len() < number && memory.push(value.clone()).is_ok() {}
    memory.as_mut_slice()
}

/// # Safety
/// It is read where it is in a saved brain, so any bytes must be a value of it, and none of them may be left unused
unsafe trait InPlace {}

// SAFETY: they are `repr(transparent)` over their number type. The trait of that is sealed, so it is one of u8 to u64
unsafe impl<Q: QuantizedUnsignedIntegerUnwrappedTrait> InPlace for EngineSynapseIndex<Q> {}
unsafe impl<Q: QuantizedUnsignedIntegerUnwrappedTrait> InPlace for CorticalAreaNeuronLocalIndex<Q> {}
// SAFETY: it is `repr(C)` with two numbers of the same such type, so there is nothing between them
unsafe impl<FIQ: FeagiIndexQuantization> InPlace for S3Row<FIQ> {}

impl<FIQ: FeagiIndexQuantization> S3Connectome<FIQ> {
    /// Reads a saved brain into memory. Every burst reads its connection lists from `saved`, so nothing may write there any more.
    /// An error doesn't give the memory back, so a chip has to restart before it can load another brain
    pub fn load(saved: &'static [u8], memory: S3ConnectomeMemory<FIQ>) -> Result<Self, S3LoadingError> {
        match saved.strip_prefix(&NAME) {
            Some([SAVED_VERSION, ..]) => {}
            Some([version, ..]) => {
                return Err(S3LoadingError::AnotherVersion {
                    saved: *version,
                    here: SAVED_VERSION,
                });
            }
            _ => return Err(S3LoadingError::NotASavedBrain),
        }
        if !saved.as_ptr().addr().is_multiple_of(LISTS_ALIGNMENT) {
            return Err(S3LoadingError::NotAligned);
        }
        let number = |from: usize| {
            let number = saved.get(from..).and_then(|rest| rest.first_chunk());
            number.map(|number| u32::from_le_bytes(*number)).ok_or(S3LoadingError::Damaged)
        };
        let (length, saved_checksum) = (number(MARK.len())?, number(LENGTH_END)?);
        let saved = saved.get(..length as usize).ok_or(S3LoadingError::Damaged)?;
        let rest = saved.get(CHECKSUM_END..).ok_or(S3LoadingError::Damaged)?;
        if checksum(saved) != saved_checksum {
            return Err(S3LoadingError::Damaged);
        }
        let mut input = Input { saved, rest };
        let saved_sizes: SavedSizes = input.value()?;
        let here = index_bytes::<FIQ>();
        if saved_sizes.index_bytes != here {
            return Err(S3LoadingError::AnotherIndexQuantization {
                saved: saved_sizes.index_bytes,
                here,
            });
        }
        let sizes = saved_sizes.in_memory;
        if let Some(too_little) = sizes.too_much_for(&memory.sizes()).next() {
            return Err(too_little.into());
        }

        let (burst_index, burst_index_started_over): (BurstIndex, bool) = input.value()?;
        if burst_index.get_u32() < BurstIndex::HALF_WAY.get_u32() {
            // The core never counts from below it, and bursts are counted from there
            return Err(S3LoadingError::Damaged);
        }
        let table_cortical = input.values(sizes.cortical_areas, memory.table_cortical)?;
        let models = S3NeuronModelCollections {
            exclusive_power_float_32: input.model(sizes.exclusive_power_float_32, memory.exclusive_power_float_32)?,
            feagi_legacy_32_bit: input.model(sizes.feagi_legacy_32_bit, memory.feagi_legacy_32_bit)?,
        };
        let (potentials, rest_of_potentials) = memory.potentials.split_at_mut(sizes.neurons as usize);
        let sums = &mut rest_of_potentials[..sizes.neurons as usize];
        for potential in potentials.iter_mut() {
            *potential = input.value()?;
        }
        sums.fill(Potential::QUANT_ZERO);
        let shares = input.values(sizes.neurons_with_shares, memory.shares)?;
        let spike_trains = filled(memory.spike_trains, sizes.spike_train_words as usize, 0);
        let blocks = sizes.blocks as usize;
        let (fired, other_masks) = filled(memory.masks, 3 * blocks, NeuronMask::NONE).split_at_mut(blocks);
        let (got_input, busy) = other_masks.split_at_mut(blocks);
        // Any neuron can change in the first burst
        for area in table_cortical.iter() {
            for (block, first_neuron) in (0..area.neurons()).step_by(NEURONS_PER_BLOCK).enumerate() {
                let block = area.first_block.quant_to_usize().saturating_add(block);
                *busy.get_mut(block).ok_or(S3LoadingError::Damaged)? = NeuronMask::first(area.neurons() - first_neuron);
            }
        }
        let neurons = S3NeuronArrays {
            table_cortical: QuantIndexedSliceMut::new(table_cortical),
            potentials,
            sums,
            shares,
            spike_trains,
            fired,
            got_input,
            busy,
        };
        let table_axon_bundle = input.values(sizes.axon_bundles, memory.table_axon_bundle)?;
        let parts = input.values(sizes.axon_bundle_parts, memory.parts)?;
        let axon_bundles = S3AxonBundles {
            table_axon_bundle: QuantIndexedSlice::new(table_axon_bundle),
            parts,
            rows: QuantIndexedSlice::new(input.list(saved_sizes.lists.rows)?),
            list_starts: QuantIndexedSlice::new(input.list(saved_sizes.lists.list_starts)?),
            list_destinations: QuantIndexedSlice::new(input.list(saved_sizes.lists.list_destinations)?),
        };
        if !input.rest.is_empty() {
            return Err(S3LoadingError::Damaged);
        }
        Ok(Self {
            neurons,
            models,
            axon_bundles,
            burst_index,
            burst_index_started_over,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> S3ConnectomeMemory<FIQ> {
    /// What it has room for
    pub fn sizes(&self) -> S3MemorySizes {
        S3MemorySizes {
            cortical_areas: size(self.table_cortical.capacity()),
            exclusive_power_float_32: self.exclusive_power_float_32.sizes(),
            feagi_legacy_32_bit: self.feagi_legacy_32_bit.sizes(),
            neurons: size(self.potentials.len() / 2),
            neurons_with_shares: size(self.shares.capacity()),
            spike_train_words: size(self.spike_trains.capacity()),
            blocks: size(self.masks.capacity() / 3),
            axon_bundles: size(self.table_axon_bundle.capacity()),
            axon_bundle_parts: size(self.parts.capacity()),
        }
    }
}

impl<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> S3NeuronModelMemory<FIQ, NM> {
    fn sizes(&self) -> S3ModelMemorySizes {
        S3ModelMemorySizes {
            cortical_areas: size(self.areas.capacity()),
            neurons_with_internal: size(self.internal.capacity()),
            neurons_with_variance: size(self.variance.capacity()),
        }
    }
}

//endregion
