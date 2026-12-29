//! Makes the arrays of the engine from what the core describes areas and mappings with. Runs on a computer only

// Here and not in `lib.rs`, so that nothing else of the engine can reach a heap
extern crate alloc;

use self::alloc::collections::BTreeMap;
use self::alloc::vec;
use self::alloc::vec::Vec;
use super::connectome::*;
use super::memory_sizes::{S3MemorySizes, S3SizeError};
use super::neuron_block::{NeuronMask, NEURONS_PER_BLOCK};
use super::neuron_model_dynamics::{InverseOutgoingConnectionCount, NeuronS3Dynamics};
use super::synapse_dynamics::S3Row;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepEnum, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::connectome_basis::neuron_layout::voxel::{NeuronLayoutTagVoxel, NeuronLayoutVoxel};
use crate::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::{NMExclusivePowerQuantEnum, NMExclusivePowerQuantKind};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::{NMFeagiLegacyQuantEnum, NMFeagiLegacyQuantKind};
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::{VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator};
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineSynapseIndex;
use crate::basis::collections::quant_indexed::quant_indexed::{QuantIndexedSlice, QuantIndexedSliceMut};
use crate::basis::collections::spatial::writer::{SpatialIndexerWriterDecrementing, SpatialIndexerWriterIncrementing};
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::BurstIndex;

/// Why a brain can't run on this engine
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum S3FillingError {
    #[error("The ESP32-S3 engine doesn't run this neuron model yet")]
    UnsupportedNeuronModel,
    #[error("The ESP32-S3 engine doesn't run synapses that learn yet")]
    UnsupportedSynapseModel,
    #[error("The ESP32-S3 engine doesn't run delays of more than one burst yet")]
    UnsupportedDelay,
    #[error("The ESP32-S3 engine doesn't run memory areas yet")]
    UnsupportedMemory,
    #[error("The ESP32-S3 engine doesn't run learned mappings yet")]
    UnsupportedLearnedMapping,
    #[error("The ESP32-S3 engine doesn't run modulators yet")]
    UnsupportedModulators,
    #[error("The ESP32-S3 engine doesn't run a constant leak or one that tunes itself yet")]
    UnsupportedLeakRegulation,
    #[error("A brain for the ESP32-S3 can only be built up here, not changed")]
    UnsupportedEdit,
    #[error("The mapping names a cortical area that was refused")]
    RefusedCorticalArea,
    #[error("The filler was never told which number the cortical area before got")]
    UnansweredCorticalArea,
    #[error("The mapping names a cortical area that wasn't added")]
    UnknownCorticalArea,
    #[error("The connectivity rule was made for cortical areas of another size")]
    MismatchedCorticalAreaSize,
    #[error("The stored data doesn't fit what it is for")]
    InvalidStoredData,
    #[error("The brain is larger than can be counted")]
    TooLarge,
    #[error("There are {needed} {what}, and the index quantization counts to {most}")]
    ExceedsIndexQuantization { what: &'static str, needed: usize, most: usize },
}

impl From<S3SizeError> for S3FillingError {
    fn from(error: S3SizeError) -> Self {
        match error {
            S3SizeError::UnsupportedNeuronModel => Self::UnsupportedNeuronModel,
            S3SizeError::UnsupportedSettings => Self::UnsupportedLeakRegulation,
            S3SizeError::TooLarge => Self::TooLarge,
        }
    }
}

/// One neuron model's areas and the data of their neurons
struct ModelOnComputer<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> {
    areas: Vec<S3CorticalModelElement<FIQ, NM>>,
    internal: Vec<NM::NeuronDataInternal>,
    variance: Vec<NM::NeuronDataVariance>,
}

/// Takes a brain the way it is loaded into any other engine, step by step, then turns into what the engine runs. If it refused a step,
/// there is no brain
pub struct S3ConnectomeFiller<FIQ: FeagiIndexQuantization> {
    table_cortical: Vec<S3TableCorticalElement<FIQ>>,
    exclusive_power_float_32: ModelOnComputer<FIQ, NMExclusivePowerQuantFloat32>,
    feagi_legacy_32_bit: ModelOnComputer<FIQ, NMFeagiLegacyQuantStandard32Bit>,
    /// What the brain needs so far, so also where the data of the next area starts
    sizes: S3MemorySizes,
    /// Without the places that no neuron takes
    number_neurons: usize,
    /// How many synapses leave each neuron, by engine neuron
    synapses_out: Vec<usize>,
    table_axon_bundle: Vec<S3TableAxonBundleElement<FIQ>>,
    parts: Vec<S3SynapsesShape<FIQ>>,
    rows: Vec<S3Row<FIQ>>,
    list_starts: Vec<EngineSynapseIndex<FIQ::SynapseIndexCountQuant>>,
    list_destinations: Vec<CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>>,
    loading: Loading<FIQ>,
    first_refusal: Option<S3FillingError>,
}

/// Where an area that was handed over with [`S3ConnectomeFiller::take`] is in this engine. None if it was refused
type Place<FIQ> = Option<EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>>;

/// The areas by the number that whatever loads the brain knows them by
struct Loading<FIQ: FeagiIndexQuantization> {
    places: BTreeMap<usize, Place<FIQ>>,
    /// The last area, until its number is known
    unanswered: Option<Place<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> Default for ModelOnComputer<FIQ, NM> {
    fn default() -> Self {
        Self {
            areas: vec![],
            internal: vec![],
            variance: vec![],
        }
    }
}

impl<FIQ: FeagiIndexQuantization> Default for S3ConnectomeFiller<FIQ> {
    fn default() -> Self {
        Self {
            table_cortical: vec![],
            exclusive_power_float_32: Default::default(),
            feagi_legacy_32_bit: Default::default(),
            sizes: S3MemorySizes::default(),
            number_neurons: 0,
            synapses_out: vec![],
            table_axon_bundle: vec![],
            parts: vec![],
            rows: vec![],
            list_starts: vec![],
            list_destinations: vec![],
            loading: Loading {
                places: BTreeMap::new(),
                unanswered: None,
            },
            first_refusal: None,
        }
    }
}

impl<FIQ: FeagiIndexQuantization> S3ConnectomeFiller<FIQ> {
    fn add_cortical_area(
        &mut self,
        neurogenesis: &NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
    ) -> Result<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, S3FillingError> {
        match neurogenesis {
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(neurogenesis)) => {
                let kind = NMKind::ExclusivePower(NMExclusivePowerQuantKind::Float32(NMExclusivePowerQuantFloat32));
                self.add_area_of_model(neurogenesis, kind, |filler| &mut filler.exclusive_power_float_32)
            }
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(neurogenesis)) => {
                let kind = NMKind::FeagiLegacy(NMFeagiLegacyQuantKind::Standard32Bit(NMFeagiLegacyQuantStandard32Bit));
                self.add_area_of_model(neurogenesis, kind, |filler| &mut filler.feagi_legacy_32_bit)
            }
            _ => Err(S3FillingError::UnsupportedNeuronModel),
        }
    }

    fn add_area_of_model<NM: S3NeuronModel<FIQ>>(
        &mut self,
        neurogenesis: &NeurogenesisStorageOrGenerator<FIQ, NM>,
        kind: NMKind,
        model: fn(&mut Self) -> &mut ModelOnComputer<FIQ, NM>,
    ) -> Result<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, S3FillingError> {
        match neurogenesis {
            NeurogenesisStorageOrGenerator::Generator(generator) => self.add_area_from_method(generator, kind, model),
            NeurogenesisStorageOrGenerator::Storage(storage) => self.add_area_from_method(storage, kind, model),
        }
    }

    fn add_area_from_method<NM: S3NeuronModel<FIQ>>(
        &mut self,
        method: &impl NeurogenesisMethod<FIQ, NM>,
        neuron_model: NMKind,
        model: fn(&mut Self) -> &mut ModelOnComputer<FIQ, NM>,
    ) -> Result<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, S3FillingError> {
        let layout = method.get_neuron_layout().clone();
        method.check_against_layout(&layout).map_err(|_| S3FillingError::InvalidStoredData)?;
        let properties = method.copy_editable_cortical_properties();
        if !NM::is_supported(&properties.cortical_properties) {
            return Err(S3FillingError::UnsupportedLeakRegulation);
        }
        let number_neurons = layout.get_number_neurons_to_allocate_for();
        let neurons = number_neurons.quant_to_usize();
        let before = self.sizes;
        // Before the data of neurons is made that have no place
        index::<PotentialIndex<FIQ::NeuronIndexCountQuant>>(before.neurons as usize + neurons, "neurons")?;

        let local_indexes = || (0..neurons).map(CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked);
        let internal: Vec<_> = local_indexes().map(|neuron| method.spawn_neuron_data_at(&layout, &neuron).0).collect();
        let variance: Vec<_> = local_indexes()
            .map(|neuron| NM::generate_neuron_variance::<FIQ>(&neuron, &layout, &properties.cortical_variance))
            .collect();
        let (is_any_resting, has_own_values) = (internal.iter().any(NM::is_internal_needed), variance.iter().any(NM::is_variance_needed));
        let memory = NM::area_memory(&properties.cortical_properties, is_any_resting, has_own_values)?;

        // Everything that can fail comes before the first change
        let cortical_index = index(self.table_cortical.len(), "cortical areas")?;
        let splits_output = !properties.universal_properties.is_psp_uniform;
        let mut sizes = before;
        sizes.add_areas::<FIQ, NM>(1, u32::try_from(neurons).map_err(|_| S3FillingError::TooLarge)?, splits_output, &memory)?;
        // A layout has at least one neuron
        let words_per_neuron = (sizes.spike_train_words - before.spike_train_words) as usize / neurons;
        let area = S3TableCorticalElement {
            neuron_model,
            model_cortical_index: index(model(self).areas.len(), "cortical areas")?,
            number_neurons,
            first_engine_neuron: index(self.number_neurons, "neurons")?,
            first_potential: index(before.neurons as usize, "neurons")?,
            first_block: index(before.blocks as usize, "neurons")?,
            first_spike_train_word: index(before.spike_train_words as usize, "bursts to look back at")?,
            spike_train_words_per_neuron: index(words_per_neuron, "bursts to look back at")?,
            first_share: match splits_output {
                true => Some(index(before.neurons_with_shares as usize, "neurons")?),
                false => None,
            },
        };
        index::<SpikeTrainWordIndex<FIQ::SynapseIndexCountQuant>>(sizes.spike_train_words as usize, "bursts to look back at")?;
        let (model_before, model_sizes) = (NM::model_sizes(&before), NM::model_sizes(&sizes));
        let is_internal_needed = model_sizes.neurons_with_internal > model_before.neurons_with_internal;
        let is_variance_needed = model_sizes.neurons_with_variance > model_before.neurons_with_variance;

        let model = model(self);
        let first_internal = is_internal_needed.then(|| QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(model.internal.len()));
        let first_variance = is_variance_needed.then(|| QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(model.variance.len()));
        if is_internal_needed {
            model.internal.extend(internal);
        }
        if is_variance_needed {
            model.variance.extend(variance);
        }
        model.areas.push(S3CorticalModelElement {
            cortical_index,
            layout,
            area_values: NM::Dynamics::process_model_cortical_area_properties(&properties.cortical_properties),
            properties,
            first_internal,
            first_variance,
        });
        self.sizes = sizes;
        self.number_neurons += neurons;
        self.synapses_out.resize(self.number_neurons, 0);
        self.table_cortical.push(area);
        Ok(cortical_index)
    }

    fn add_mapping(
        &mut self,
        source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        destination: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        synaptogenesis: &VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SMV2VMultiplierFloat32Definition>,
    ) -> Result<(), S3FillingError> {
        let area = |index: EngineCorticalIndex<_>| self.table_cortical.get(index.quant_to_usize()).ok_or(S3FillingError::UnknownCorticalArea);
        let (source_area, destination_area) = (area(source)?, area(destination)?);
        let rule = synaptogenesis.connectivity_rule();
        if rule.source_layout().get_number_neurons_to_allocate_for() != source_area.number_neurons
            || rule.destination_layout().get_number_neurons_to_allocate_for() != destination_area.number_neurons
        {
            return Err(S3FillingError::MismatchedCorticalAreaSize);
        }

        let parts = split_into_parts(rule, source_area.neurons(), destination_area.neurons());
        // The most it can add of each kind, before the first change
        let (rows, synapses) = (
            parts.len() * (source_area.neurons() + 1),
            parts.iter().flatten().map(Vec::len).sum::<usize>(),
        );
        index::<EngineSynapseIndex<FIQ::SynapseIndexCountQuant>>(self.list_destinations.len() + synapses, "synapses")?;
        index::<SourceEntryIndex<FIQ::SynapseIndexCountQuant>>(self.list_starts.len().max(self.rows.len()) + rows, "synapses")?;
        index::<FIQ::AxonBundleIndexCountQuant>(self.table_axon_bundle.len(), "mappings")?;
        let mut sizes = self.sizes;
        sizes.add_mappings(1, u32::try_from(parts.len()).map_err(|_| S3FillingError::TooLarge)?)?;

        let first_engine_neuron = source_area.first_engine_neuron.quant_to_usize();
        let is_same_size = source_area.number_neurons == destination_area.number_neurons;
        let first_part = index(self.parts.len(), "mappings")?;
        for part in parts {
            for (neuron, destinations) in part.iter().enumerate() {
                self.synapses_out[first_engine_neuron + neuron] += destinations.len();
            }
            self.add_part(part, is_same_size);
        }
        self.table_axon_bundle.push(S3TableAxonBundleElement {
            source,
            destination,
            properties: synaptogenesis.axon_bundle_properties().clone(),
            first_part,
            parts_end: index(self.parts.len(), "mappings")?,
        });
        self.sizes = sizes;
        Ok(())
    }

    /// Stores the destinations of each source neuron in the smallest shape that can hold them
    fn add_part(&mut self, part: Vec<Vec<usize>>, is_same_size: bool) {
        let is_in_a_row = |list: &Vec<usize>| list.windows(2).all(|pair| pair[1] == pair[0] + 1);
        let shape = if is_same_size && part.iter().enumerate().all(|(neuron, list)| list[..] == [neuron]) {
            S3SynapsesShape::OneToOne
        } else if part.iter().all(is_in_a_row) {
            let first = self.rows.len();
            self.rows.extend(part.iter().map(|list| S3Row {
                first_destination: QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(list.first().copied().unwrap_or(0)),
                count: QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(list.len()),
            }));
            S3SynapsesShape::Rows(QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(first))
        } else {
            let first = self.list_starts.len();
            for list in &part {
                self.list_starts
                    .push(EngineSynapseIndex::quant_from_usize_unchecked(self.list_destinations.len()));
                self.list_destinations.extend(
                    list.iter()
                        .map(|destination| CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(*destination)),
                );
            }
            self.list_starts
                .push(EngineSynapseIndex::quant_from_usize_unchecked(self.list_destinations.len()));
            S3SynapsesShape::Lists(QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(first))
        };
        self.parts.push(shape);
    }

    /// The brain, ready to run, or why it was refused first. The memory is never given back
    pub fn finish(self) -> Result<S3Connectome<FIQ>, S3FillingError> {
        if let Some(refusal) = self.first_refusal {
            return Err(refusal);
        }
        let mut shares = vec![];
        let mut busy = vec![];
        for area in &self.table_cortical {
            if area.first_share.is_some() {
                let first = area.first_engine_neuron.quant_to_usize();
                let counts = self.synapses_out[first..first + area.neurons()].iter();
                shares.extend(counts.map(|count| {
                    InverseOutgoingConnectionCount::new_from_count::<FIQ>(QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(*count))
                }));
            }
            busy.extend(
                area.blocks_with_neurons()
                    .map(|(_, neurons)| NeuronMask::first(neurons.len().min(NEURONS_PER_BLOCK))),
            );
        }
        let number_blocks = busy.len();
        let connectome = S3Connectome {
            neurons: S3NeuronArrays {
                table_cortical: QuantIndexedSliceMut::new(self.table_cortical.leak()),
                potentials: aligned_zeros(self.sizes.neurons as usize),
                sums: aligned_zeros(self.sizes.neurons as usize),
                shares: shares.leak(),
                spike_trains: vec![0; self.sizes.spike_train_words as usize].leak(),
                fired: vec![NeuronMask::NONE; number_blocks].leak(),
                got_input: vec![NeuronMask::NONE; number_blocks].leak(),
                busy: busy.leak(),
            },
            models: S3NeuronModelCollections {
                exclusive_power_float_32: self.exclusive_power_float_32.finish(),
                feagi_legacy_32_bit: self.feagi_legacy_32_bit.finish(),
            },
            axon_bundles: S3AxonBundles {
                table_axon_bundle: QuantIndexedSlice::new(self.table_axon_bundle.leak()),
                parts: self.parts.leak(),
                rows: QuantIndexedSlice::new(self.rows.leak()),
                list_starts: QuantIndexedSlice::new(self.list_starts.leak()),
                list_destinations: QuantIndexedSlice::new(self.list_destinations.leak()),
            },
            burst_index: BurstIndex::default(),
            burst_index_started_over: false,
        };
        debug_assert_eq!(connectome.memory_sizes(), self.sizes, "counted otherwise than filled");
        Ok(connectome)
    }
}

impl<FIQ: FeagiIndexQuantization> S3ConnectomeFiller<FIQ> {
    /// Refuses what the engine can't run. A step that was refused put nothing into the brain, so the steps after it can still be tried,
    /// to find all reasons. An area whose number was never told is given up, and mappings that name it are refused
    pub fn take(&mut self, step: &ConnectomeEditEnum<FIQ>) -> Result<(), S3FillingError> {
        let taken = self.take_step(step);
        if let Err(refusal) = taken {
            self.first_refusal.get_or_insert(refusal);
        }
        taken
    }

    fn take_step(&mut self, step: &ConnectomeEditEnum<FIQ>) -> Result<(), S3FillingError> {
        match step {
            ConnectomeEditEnum::EditConnectomeStep(step) => self.take_reshape_step(step),
            // These change nothing. Every step is listed, so that a new one has to decide
            ConnectomeEditEnum::Nothing(_) | ConnectomeEditEnum::QueryMetrics(_) => Ok(()),
            ConnectomeEditEnum::CheckAxonBundleRemoval(_) | ConnectomeEditEnum::QueryLearnedSynapseCounts(_) => Ok(()),
            ConnectomeEditEnum::QueryLearnedMapping(_) | ConnectomeEditEnum::QueryMemoryArea(_) => Ok(()),
            ConnectomeEditEnum::QueryMemories(_) | ConnectomeEditEnum::QueryMemory(_) => Ok(()),
            ConnectomeEditEnum::QueryMemoryNeurons(_) | ConnectomeEditEnum::QueryMemoryLinks(_) => Ok(()),
            // How long a burst may take on the engine that is asked, which says nothing about the brain
            ConnectomeEditEnum::TimeBudget(_) => Ok(()),
            ConnectomeEditEnum::QueryFireRecord(_) | ConnectomeEditEnum::QueryNeuronState(_) => Ok(()),
            // Copies for a query, and changes nothing of the brain
            ConnectomeEditEnum::HoldFireRecords(_) => Ok(()),
            ConnectomeEditEnum::SetFireRecording(_) => Err(S3FillingError::UnsupportedEdit),
            ConnectomeEditEnum::CorticalAreaProperties(_) => Err(S3FillingError::UnsupportedEdit),
            ConnectomeEditEnum::LearningSwitch(_) | ConnectomeEditEnum::ResetWeights(_) | ConnectomeEditEnum::AreaReset(_) => {
                Err(S3FillingError::UnsupportedEdit)
            }
        }
    }

    /// What the steps taken so far need, also when others were refused: of those nothing is counted. Of a step with several mappings, those
    /// before the refused one are
    pub fn memory_sizes(&self) -> S3MemorySizes {
        self.sizes
    }

    /// Has to be told what the step gave before the next one, as mappings name areas by the numbers in there
    pub fn answered(&mut self, resultant: &ConnectomeEditResultantEnum<FIQ>) {
        if let ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) = resultant {
            if let Some(place) = self.loading.unanswered.take() {
                self.loading.places.insert(added.new_cortical_index.quant_to_usize(), place);
            }
        }
    }

    fn take_mapping(&mut self, add: &ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>) -> Result<(), S3FillingError> {
        let place = |area: EngineCorticalIndex<_>| match self.loading.places.get(&area.quant_to_usize()) {
            Some(place) => Ok(*place),
            None => Err(S3FillingError::UnknownCorticalArea),
        };
        let (source, destination) = (place(add.source_index)?, place(add.destination_index)?);
        // What is wrong with the mapping itself comes before that its area was refused, as it stays once the area is right
        let SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(synaptogenesis)) = &add.synaptogenesis else {
            return Err(S3FillingError::UnsupportedSynapseModel);
        };
        if add.delay != SynapticDelay::SHORTEST {
            return Err(S3FillingError::UnsupportedDelay);
        }
        synaptogenesis.check_against_rule().map_err(|_| S3FillingError::InvalidStoredData)?;
        let (Some(source), Some(destination)) = (source, destination) else {
            return Err(S3FillingError::RefusedCorticalArea);
        };
        self.add_mapping(source, destination, synaptogenesis)
    }

    fn take_reshape_step(&mut self, step: &ConnectomeReshapeStepEnum<FIQ>) -> Result<(), S3FillingError> {
        match step {
            ConnectomeReshapeStepEnum::CorticalAreaAdd(add) => {
                let added = match self.loading.unanswered {
                    None => self.add_cortical_area(&add.cortical_area_neurogenesis),
                    Some(_) => Err(S3FillingError::UnansweredCorticalArea),
                };
                self.loading.unanswered = Some(added.ok());
                added.map(|_| ())
            }
            ConnectomeReshapeStepEnum::VoxelToVoxelMappingEntryAdd(add) => self.take_mapping(add),
            // Those before a refused one stay, but the brain can't be finished any more
            ConnectomeReshapeStepEnum::VoxelToVoxelMappingEntriesAdd(add) => add.mappings.iter().try_for_each(|add| self.take_mapping(add)),
            ConnectomeReshapeStepEnum::MemoryInputAdd(_) | ConnectomeReshapeStepEnum::MemoryInputRemove(_) => Err(S3FillingError::UnsupportedMemory),
            ConnectomeReshapeStepEnum::MemoryReplayAdd(_)
            | ConnectomeReshapeStepEnum::MemoryTemporalDepthSet(_)
            | ConnectomeReshapeStepEnum::MemoriesForget(_) => Err(S3FillingError::UnsupportedMemory),
            // Without any it takes away what there was, and here there never are any
            ConnectomeReshapeStepEnum::ModulationReplace(replace) if replace.modulators.is_empty() => Ok(()),
            ConnectomeReshapeStepEnum::ModulationReplace(_) => Err(S3FillingError::UnsupportedModulators),
            ConnectomeReshapeStepEnum::LearnedMappingAdd(_)
            | ConnectomeReshapeStepEnum::LearnedMappingRemove(_)
            | ConnectomeReshapeStepEnum::LearnedMappingSettingsReplace(_)
            | ConnectomeReshapeStepEnum::LearnedLinksAdd(_) => Err(S3FillingError::UnsupportedLearnedMapping),
            // Only asks, and what fits is known once the brain is finished
            ConnectomeReshapeStepEnum::CheckRoom(_) => Ok(()),
            ConnectomeReshapeStepEnum::Clear(_)
            | ConnectomeReshapeStepEnum::CorticalAreaRemove(_)
            | ConnectomeReshapeStepEnum::CorticalAreaResize(_)
            | ConnectomeReshapeStepEnum::AxonBundleRemove(_)
            | ConnectomeReshapeStepEnum::AxonBundlePlasticityReplace(_)
            // Nothing here holds a brain that could be read out
            | ConnectomeReshapeStepEnum::CorticalAreaReadOut(_)
            | ConnectomeReshapeStepEnum::AxonBundleReadOut(_)
            | ConnectomeReshapeStepEnum::LearnedLinksReadOut(_) => Err(S3FillingError::UnsupportedEdit),
        }
    }
}

impl<FIQ: FeagiIndexQuantization, NM: S3NeuronModel<FIQ>> ModelOnComputer<FIQ, NM> {
    fn finish(self) -> S3NeuronModelCollection<FIQ, NM> {
        S3NeuronModelCollection {
            areas: QuantIndexedSliceMut::new(self.areas.leak()),
            internal: self.internal.leak(),
            variance: self.variance.leak(),
        }
    }
}

//region Smaller indexes

impl<Wide: FeagiIndexQuantization> S3Connectome<Wide> {
    /// The same brain with smaller indexes, or everything there is too much of for them
    pub fn narrowed<Narrow: FeagiIndexQuantization>(self) -> Result<S3Connectome<Narrow>, Vec<S3FillingError>> {
        let S3Connectome {
            neurons,
            models,
            axon_bundles,
            burst_index,
            burst_index_started_over,
        } = self;
        let areas = &neurons.table_cortical;
        // Every index points into one of these or right behind it, and nothing an area counts is more than there is in all
        let reasons: Vec<S3FillingError> = [
            too_many::<Narrow::CorticalAreaIndexCountQuant>(areas.len(), "cortical areas"),
            too_many::<Narrow::NeuronIndexCountQuant>(areas.iter().map(|area| area.neurons()).sum(), "neurons"),
            too_many::<Narrow::NeuronIndexCountQuant>(
                areas.iter().last().map_or(0, |area| area.potentials().end),
                "places for neurons, as each area starts at a whole group",
            ),
            too_many::<Narrow::NeuronIndexCountQuant>(neurons.busy.len(), "blocks of neurons"),
            too_many::<Narrow::NeuronIndexCountQuant>(neurons.shares.len(), "neurons that share their potential"),
            too_many::<Narrow::AxonBundleIndexCountQuant>(axon_bundles.table_axon_bundle.len(), "mappings"),
            too_many::<Narrow::SynapseIndexCountQuant>(neurons.spike_trains.len(), "words of spike trains"),
            too_many::<Narrow::SynapseIndexCountQuant>(axon_bundles.parts.len(), "parts of mappings"),
            too_many::<Narrow::SynapseIndexCountQuant>(axon_bundles.rows.len(), "rows of synapses"),
            too_many::<Narrow::SynapseIndexCountQuant>(axon_bundles.list_starts.len(), "starts of synapse lists"),
            too_many::<Narrow::SynapseIndexCountQuant>(axon_bundles.list_destinations.len(), "listed synapses"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !reasons.is_empty() {
            return Err(reasons);
        }

        let one = |error| vec![error];
        // Without `..`, so that a new field can't be forgotten
        let S3NeuronArrays {
            table_cortical,
            potentials,
            sums,
            shares,
            spike_trains,
            fired,
            got_input,
            busy,
        } = neurons;
        let S3NeuronModelCollections {
            exclusive_power_float_32,
            feagi_legacy_32_bit,
        } = models;
        let S3AxonBundles {
            table_axon_bundle,
            parts,
            rows,
            list_starts,
            list_destinations,
        } = axon_bundles;
        Ok(S3Connectome {
            neurons: S3NeuronArrays {
                table_cortical: QuantIndexedSliceMut::new(all(table_cortical.iter().map(narrow_area)).map_err(one)?),
                potentials,
                sums,
                shares,
                spike_trains,
                fired,
                got_input,
                busy,
            },
            models: S3NeuronModelCollections {
                exclusive_power_float_32: narrow_model(exclusive_power_float_32).map_err(one)?,
                feagi_legacy_32_bit: narrow_model(feagi_legacy_32_bit).map_err(one)?,
            },
            axon_bundles: S3AxonBundles {
                table_axon_bundle: QuantIndexedSlice::new(all(table_axon_bundle.iter().map(narrow_axon_bundle)).map_err(one)?),
                parts: all(parts.iter().map(narrow_shape)).map_err(one)?,
                rows: QuantIndexedSlice::new(all(rows.iter().map(narrow_row)).map_err(one)?),
                list_starts: QuantIndexedSlice::new(all(list_starts.iter().copied().map(narrow)).map_err(one)?),
                list_destinations: QuantIndexedSlice::new(all(list_destinations.iter().copied().map(narrow)).map_err(one)?),
            },
            burst_index,
            burst_index_started_over,
        })
    }
}

/// Every one of them, or the first error
fn all<T>(things: impl Iterator<Item = Result<T, S3FillingError>>) -> Result<&'static mut [T], S3FillingError> {
    Ok(things.collect::<Result<Vec<_>, _>>()?.leak())
}

fn too_many<I: QuantizedUnsignedIntegerTrait>(needed: usize, what: &'static str) -> Option<S3FillingError> {
    index::<I>(needed, what).err()
}

/// Checked again, although [`too_many`] looked at every total: an index that is cut would point somewhere else without a word
fn narrow<I: QuantizedUnsignedIntegerTrait, Smaller: QuantizedUnsignedIntegerTrait>(wide: I) -> Result<Smaller, S3FillingError> {
    index(wide.quant_to_usize(), "a single index")
}

fn narrow_area<Wide: FeagiIndexQuantization, Narrow: FeagiIndexQuantization>(
    area: &S3TableCorticalElement<Wide>,
) -> Result<S3TableCorticalElement<Narrow>, S3FillingError> {
    let S3TableCorticalElement {
        neuron_model,
        model_cortical_index,
        number_neurons,
        first_engine_neuron,
        first_potential,
        first_block,
        first_spike_train_word,
        spike_train_words_per_neuron,
        first_share,
    } = area;
    Ok(S3TableCorticalElement {
        neuron_model: *neuron_model,
        model_cortical_index: narrow(*model_cortical_index)?,
        number_neurons: narrow(*number_neurons)?,
        first_engine_neuron: narrow(*first_engine_neuron)?,
        first_potential: narrow(*first_potential)?,
        first_block: narrow(*first_block)?,
        first_spike_train_word: narrow(*first_spike_train_word)?,
        spike_train_words_per_neuron: narrow(*spike_train_words_per_neuron)?,
        first_share: first_share.map(narrow).transpose()?,
    })
}

fn narrow_model<Wide: FeagiIndexQuantization, Narrow: FeagiIndexQuantization, NM>(
    model: S3NeuronModelCollection<Wide, NM>,
) -> Result<S3NeuronModelCollection<Narrow, NM>, S3FillingError>
where
    NM: S3NeuronModel<Wide> + S3NeuronModel<Narrow> + NeuronModel<NeuronLayoutTag = NeuronLayoutTagVoxel>,
{
    let S3NeuronModelCollection { areas, internal, variance } = model;
    let areas = areas.iter().map(|area| {
        // The area values follow from the properties and are worked out again, as `load` does
        let S3CorticalModelElement {
            cortical_index,
            layout,
            properties,
            area_values: _,
            first_internal,
            first_variance,
        } = area;
        Ok(S3CorticalModelElement {
            cortical_index: narrow(*cortical_index)?,
            layout: narrow_layout(layout)?,
            area_values: <NM as S3NeuronModel<Narrow>>::Dynamics::process_model_cortical_area_properties(&properties.cortical_properties),
            properties: properties.clone(),
            first_internal: first_internal.map(narrow).transpose()?,
            first_variance: first_variance.map(narrow).transpose()?,
        })
    });
    Ok(S3NeuronModelCollection {
        areas: QuantIndexedSliceMut::new(all(areas)?),
        internal,
        variance,
    })
}

/// A layout doesn't tell in which order it counts, so this takes the order that leaves every neuron in its place. If both do (only one axis
/// is longer than 1), it takes the first, and the saved bytes can differ from those of a brain filled with the smaller indexes
fn narrow_layout<Wide: FeagiIndexQuantization, Narrow: FeagiIndexQuantization>(
    layout: &NeuronLayoutVoxel<Wide>,
) -> Result<NeuronLayoutVoxel<Narrow>, S3FillingError> {
    let size = layout.get_cortical_layout_context();
    let size = NeuronLayoutVoxel::<Narrow>::checked_dimensions(*size.as_slice()).map_err(|_| S3FillingError::InvalidStoredData)?;
    let is_the_same = |narrowed: &NeuronLayoutVoxel<Narrow>| {
        (0..layout.get_number_neurons_to_allocate_for().quant_to_usize()).all(|neuron| {
            let before = layout.get_neuron_layout_context_unchecked(&CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron));
            let after = narrowed.get_neuron_layout_context_unchecked(&CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron));
            before.as_slice().map(|place| place.quant_to_usize()) == after.as_slice().map(|place| place.quant_to_usize())
        })
    };
    let orders = [
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(size),
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterDecrementing>(size),
    ];
    orders.into_iter().find(is_the_same).ok_or(S3FillingError::InvalidStoredData)
}

fn narrow_axon_bundle<Wide: FeagiIndexQuantization, Narrow: FeagiIndexQuantization>(
    bundle: &S3TableAxonBundleElement<Wide>,
) -> Result<S3TableAxonBundleElement<Narrow>, S3FillingError> {
    let S3TableAxonBundleElement {
        source,
        destination,
        properties,
        first_part,
        parts_end,
    } = bundle;
    Ok(S3TableAxonBundleElement {
        source: narrow(*source)?,
        destination: narrow(*destination)?,
        properties: properties.clone(),
        first_part: narrow(*first_part)?,
        parts_end: narrow(*parts_end)?,
    })
}

fn narrow_shape<Wide: FeagiIndexQuantization, Narrow: FeagiIndexQuantization>(
    shape: &S3SynapsesShape<Wide>,
) -> Result<S3SynapsesShape<Narrow>, S3FillingError> {
    Ok(match shape {
        S3SynapsesShape::OneToOne => S3SynapsesShape::OneToOne,
        S3SynapsesShape::Rows(first) => S3SynapsesShape::Rows(narrow(*first)?),
        S3SynapsesShape::Lists(first) => S3SynapsesShape::Lists(narrow(*first)?),
    })
}

fn narrow_row<Wide: FeagiIndexQuantization, Narrow: FeagiIndexQuantization>(row: &S3Row<Wide>) -> Result<S3Row<Narrow>, S3FillingError> {
    let S3Row { first_destination, count } = row;
    Ok(S3Row {
        first_destination: narrow(*first_destination)?,
        count: narrow(*count)?,
    })
}

//endregion

/// `position` as an index, if its number type can count that far
fn index<I: QuantizedUnsignedIntegerTrait>(position: usize, what: &'static str) -> Result<I, S3FillingError> {
    if position > I::QUANT_MAX_USIZE {
        return Err(S3FillingError::ExceedsIndexQuantization {
            what,
            needed: position,
            most: I::QUANT_MAX_USIZE,
        });
    }
    Ok(I::quant_from_usize_unchecked(position))
}

/// Splits synapses into parts so that running one part after another, each from the first source neuron to the last, gives every
/// destination its inputs in the order the synapses came. For each part and source neuron, its destinations from the first to the last
fn split_into_parts<FIQ: FeagiIndexQuantization>(
    rule: &ConnectivityRuleMapperEnum<FIQ>,
    sources: usize,
    destinations: usize,
) -> Vec<Vec<Vec<usize>>> {
    // The part and source of the synapse before, at each destination
    let mut before = vec![(0, 0); destinations];
    let mut parts: Vec<Vec<Vec<usize>>> = vec![];
    rule.for_each_synapse(|synapse| {
        let source = synapse.source_neuron_index.quant_to_usize();
        let destination = synapse.destination_neuron_index.quant_to_usize();
        let (part, last_source) = &mut before[destination];
        if source < *last_source {
            *part += 1;
        }
        *last_source = source;
        if *part == parts.len() {
            parts.push(vec![vec![]; sources]);
        }
        parts[*part][source].push(destination);
    });
    // All synapses of a neuron pass on the same, so their order among each other decides nothing
    parts.iter_mut().flatten().for_each(|list| list.sort_unstable());
    parts
}

fn aligned_zeros(potentials: usize) -> &'static mut [Potential] {
    let memory = vec![Potential::QUANT_ZERO; potentials + NEURONS_PER_GROUP].leak();
    let start = memory.as_ptr().align_offset(POTENTIALS_ALIGNMENT);
    &mut memory[start..start + potentials]
}
