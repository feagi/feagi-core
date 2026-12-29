//! The binary genome file: marker, schema, index size level, kind, checksum, then the saved form in `postcard`.
//! Mappers and pairs are rebuilt on load through [`GenomeBuilder`], so all data is checked.

use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::{StoredLearnedSources, DEFAULT_MOST_LEARNED_LINKS};
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMappingIdentifier;
use crate::feagi_genome::data::genomes::storage::StoredLearned;
use crate::feagi_genome::data::genomes::designer::memory_births;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::basis::feagi_id::feagi_id::FeagiID;
use crate::feagi_genome::data::genomes::designer::{check_owner_record, OwnedUnit, OwnerLabel, OwnerRecord, WrongOwnerRecord};
use crate::feagi_io_units::agent_uuid::AgentUuidBytes;
use crate::feagi_genome::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::{CSTNeurogenesisTag, CorticalSubType, CorticalTypedEnum};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{
    add_innate_connectivity_rules, ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum,
};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingEntryContainer;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
pub use crate::feagi_genome::basis::cortical_mapping::MappingEnd;
use crate::feagi_genome::data::containers::brain_region::BrainRegionContainer;
use crate::feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder, GenomeBuilderError};
use crate::feagi_genome::data::genomes::storage::sealed::{GenesisDensity, GenesisDensityGeneratorOnly};
use crate::feagi_genome::data::genomes::storage::{GenomeStorage, GenomeStorageFull, GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorSettingsError, ModulatorStrength, ModulatorTiming};
use crate::feagi_io_units::UnitArea;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutParameters};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{
    ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticPropertiesError, SMV2VPlasticQuantEnum};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisPropertiesTag;
use core::num::NonZeroU32;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

//region File Constants

/// The first bytes of every genome file, so that any program can tell it from a JSON file
pub const GENOME_FILE_MARKER: [u8; 8] = *b"FEAGIGEN";

/// The schema of the saved form. Released ones stay readable (0.1.2 releases 11): a change of the format takes a
/// new number and keeps the reader of the old ones
pub const GENOME_FILE_SCHEMA: u16 = 13;

/// Which form of a brain a genome file holds, told by its kind byte
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feagi_genome) enum GenomeFileKind {
    /// Generators only
    Genome,
    /// A genome with what was learned
    GenomePlus,
    /// A genome with the stored data of every area and connection
    Connectome,
}

impl GenomeFileKind {
    const fn byte(self) -> u8 {
        match self {
            Self::Genome => 0,
            Self::GenomePlus => 1,
            Self::Connectome => 2,
        }
    }

    const fn of_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Genome),
            1 => Some(Self::GenomePlus),
            2 => Some(Self::Connectome),
            _ => None,
        }
    }

    /// The error of a file of this kind where another one is expected
    const fn refusal(self) -> GenomeFileLoadError {
        match self {
            Self::Genome => GenomeFileLoadError::IsAGenome,
            Self::GenomePlus => GenomeFileLoadError::IsAGenomePlus,
            Self::Connectome => GenomeFileLoadError::IsAConnectome,
        }
    }
}

const MARKER_LENGTH: usize = GENOME_FILE_MARKER.len();
const SCHEMA_LENGTH: usize = core::mem::size_of::<u16>();
const CHECKSUM_LENGTH: usize = core::mem::size_of::<u32>();
const INDEX_SIZE_OFFSET: usize = MARKER_LENGTH + SCHEMA_LENGTH;
const KIND_OFFSET: usize = INDEX_SIZE_OFFSET + 1;
const CHECKSUM_OFFSET: usize = KIND_OFFSET + 1;

/// Length of the header, which is followed by the saved form
pub const GENOME_FILE_HEADER_LENGTH: usize = CHECKSUM_OFFSET + CHECKSUM_LENGTH;

//endregion

//region Errors

/// Names a mapping entry in an error
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MappingEntryLocation {
    pub source: CorticalIdentifier,
    pub destination: CorticalIdentifier,
    pub entry: MappingEntryID,
}

impl core::fmt::Display for MappingEntryLocation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "mapping entry {} from area {} to area {}", self.entry, self.source, self.destination)
    }
}

/// The part of a genome whose stored data does not fit its rule or layout
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoredDataPlace {
    Area(CorticalIdentifier),
    Entry(MappingEntryLocation),
    LearnedMapping { source: CorticalIdentifier, destination: CorticalIdentifier },
}

impl core::fmt::Display for StoredDataPlace {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Area(area) => write!(f, "cortical area {area}"),
            Self::Entry(entry) => entry.fmt(f),
            Self::LearnedMapping { source, destination } => write!(f, "learned mapping from area {source} to area {destination}"),
        }
    }
}

/// Why a genome could not be saved as a file
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum GenomeFileSaveError {
    #[error("This version of FEAGI can't save what a brain has learned. To save it without that, export it with `export_as_storage_genome_lite`.")]
    FullGenomeNotSupported,
    #[error("Brain region {0} cannot be reached from the root region, so it cannot be put in order, parents first")]
    UnreachableBrainRegion(BrainRegionID),
    #[error("{entry} uses cortical area {area}, which is not in the genome")]
    MissingCorticalArea { entry: MappingEntryLocation, area: CorticalIdentifier },
    #[error("{entry} uses connectivity rule {rule}, which is not in the genome")]
    MissingConnectivityRule { entry: MappingEntryLocation, rule: ConnectivityRuleIdentifier },
    #[error("{entry}: its {end} area is a linear area, which has no voxel layout to map from or to")]
    LinearArea { entry: MappingEntryLocation, end: MappingEnd },
    #[error("{entry}: the {end} layout of its mapper does not have the dimensions of its {end} area")]
    LayoutDoesNotMatchArea { entry: MappingEntryLocation, end: MappingEnd },
    #[error("{entry}: its rule {rule} cannot make a mapper for its layouts: {error}")]
    RuleCannotSpawnMapper { entry: MappingEntryLocation, rule: ConnectivityRuleIdentifier, error: ConnectivityRuleMapperInitError },
    #[error("{entry}: its rule {rule} does not connect the same pairs as its mapper, so a file could not reproduce it")]
    MapperNotReproducible { entry: MappingEntryLocation, rule: ConnectivityRuleIdentifier },
    #[error("{entry}: its synapses learn as memory connections do, which a voxel to voxel mapping in a genome file cannot hold")]
    AssociativeMappingNotSupported { entry: MappingEntryLocation },
    #[error("Modulator {modulator}: cortical area {area}, which it made to be its driver, is not in the genome")]
    ModulatorMissingDriver { modulator: ModulatorID, area: CorticalIdentifier },
    #[error("Cannot put {object} in order, as its ID cannot be encoded: {error}")]
    CannotEncodeKey { object: &'static str, error: postcard::Error },
    #[error("Cannot encode the genome: {0}")]
    Encode(postcard::Error),
}

/// Why a genome file could not be loaded
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum GenomeFileLoadError {
    #[error("The file is {length} bytes long, which is too short to hold the header of {GENOME_FILE_HEADER_LENGTH} bytes")]
    TooShort { length: usize },
    #[error("The file does not start with the genome file marker")]
    WrongMarker,
    #[error("The file is of schema {found}, but this core reads schema {expected}")]
    UnsupportedSchema { found: u16, expected: u16 },
    #[error("The file was made for index size level {found}, but this core reads level {expected}")]
    IndexSizeLevelMismatch { found: u8, expected: u8 },
    #[error("This file is a genome, which can't be used here. Choose another file")]
    IsAGenome,
    #[error("This file is a Genome+, which can't be used here. Choose another file")]
    IsAGenomePlus,
    #[error("This file is a connectome, which can't be used here. Choose another file")]
    IsAConnectome,
    #[error("The data saved for {0} doesn't fit the brain in this file. Choose another file")]
    StoredDataMismatch(StoredDataPlace),
    #[error("The file is a genome, but holds learned data, so it is damaged. Choose another file")]
    LearnedDataInGenome,
    #[error("The file is of unknown kind {0}")]
    UnknownKind(u8),
    #[error("The checksum of the file is {computed:#010x}, but it says {stored:#010x}, so the file is damaged")]
    ChecksumMismatch { stored: u32, computed: u32 },
    #[error("The file gives an agent cortical area {0}, which it doesn't have, so it is damaged. Choose another file")]
    OwnedAreaMissing(CorticalIdentifier),
    #[error("The file gives cortical area {0} to more than one agent, so it is damaged. Choose another file")]
    AreaOwnedTwice(CorticalIdentifier),
    #[error("The file lists the same agent or unit twice, so it is damaged. Choose another file")]
    OwnerListedTwice,
    #[error("The file gives an agent a unit without a cortical area, so it is damaged. Choose another file")]
    OwnedUnitWithoutAreas,
    #[error("The file gives an agent cortical area {0}, which is not what it says of it, so it is damaged. Choose another file")]
    OwnedAreaDiffers(CorticalIdentifier),
    #[error("The content of the file cannot be decoded: {0}")]
    Decode(postcard::Error),
    #[error("{0} bytes are left over after the end of the genome")]
    TrailingBytes(usize),
    #[error("Brain region {region}: {error}")]
    BrainRegion { region: BrainRegionID, error: GenomeBuilderError },
    #[error("Cortical area {area}: {error}")]
    CorticalArea { area: CorticalIdentifier, error: GenomeBuilderError },
    #[error("Connectivity rule {rule}: {error}")]
    ConnectivityRule { rule: ConnectivityRuleIdentifier, error: GenomeBuilderError },
    #[error("{entry}: cortical area {area} is not in the genome")]
    MappingMissingCorticalArea { entry: MappingEntryLocation, area: CorticalIdentifier },
    #[error("{entry}: connectivity rule {rule} is not in the genome")]
    MappingMissingConnectivityRule { entry: MappingEntryLocation, rule: ConnectivityRuleIdentifier },
    #[error("{entry}: its {end} area is a linear area, which has no voxel layout to map from or to")]
    MappingLinearArea { entry: MappingEntryLocation, end: MappingEnd },
    #[error("{entry}: the {end} layout does not have the dimensions of its {end} area")]
    MappingLayoutDoesNotMatchArea { entry: MappingEntryLocation, end: MappingEnd },
    #[error("{entry}: its rule {rule} cannot make a mapper for its layouts: {error}")]
    MappingRuleCannotSpawnMapper { entry: MappingEntryLocation, rule: ConnectivityRuleIdentifier, error: ConnectivityRuleMapperInitError },
    #[error("{entry}: {error}")]
    MappingEntry { entry: MappingEntryLocation, error: GenomeBuilderError },
    #[error("{entry}: its synapses learn as memory connections do, which a voxel to voxel mapping in a genome file cannot hold")]
    MappingAssociativeNotSupported { entry: MappingEntryLocation },
    #[error("{entry}: the settings of its learning synapses are not possible: {error}")]
    MappingPlasticSettings { entry: MappingEntryLocation, error: SMV2VPlasticPropertiesError },
    #[error("Memory input of area {source_area} in memory area {memory}: {error}")]
    MemoryInput { source_area: CorticalIdentifier, memory: CorticalIdentifier, error: GenomeBuilderError },
    #[error("Learned mapping from area {source_area} to area {destination}: {error}")]
    LearnedMapping { source_area: CorticalIdentifier, destination: CorticalIdentifier, error: GenomeBuilderError },
    #[error("Modulator {modulator}: {error}")]
    Modulator { modulator: ModulatorID, error: GenomeBuilderError },
    #[error("Modulator {modulator}: its settings are not possible: {error}")]
    ModulatorSettings { modulator: ModulatorID, error: ModulatorSettingsError },
}

//endregion

//region Saved Form

/// The root region as saved
#[derive(Serialize, Deserialize)]
struct SavedRootRegion {
    id: BrainRegionID,
    ancestor: BrainRegionAncestryID,
    metadata: GenomeObjectMetadata,
    ports: RegionPorts,
}

/// An inner region as saved
#[derive(Serialize, Deserialize)]
struct SavedInnerRegion {
    id: BrainRegionID,
    ancestor: BrainRegionAncestryID,
    metadata: GenomeObjectMetadata,
    positioning: GenomeObjectPositioning,
    parent: BrainRegionID,
    ports: RegionPorts,
}

/// A cortical area as saved
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "CorticalTypedEnum<CSTNeurogenesisTag<Density::NeurogenesisTag<FIQ>>>: Serialize",
    deserialize = "CorticalTypedEnum<CSTNeurogenesisTag<Density::NeurogenesisTag<FIQ>>>: Deserialize<'de>"
))]
struct SavedArea<FIQ: FeagiIndexQuantization, Density: GenesisDensity = GenesisDensityGeneratorOnly> {
    id: CorticalIdentifier,
    metadata: GenomeObjectMetadata,
    positioning: GenomeObjectPositioning,
    parent: BrainRegionID,
    neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<Density::NeurogenesisTag<FIQ>>>,
    unit_area: Option<UnitArea>,
    modulators: Vec<ModulatorID>,
    visible: bool,
    sub_group: Option<String>,
}

impl<FIQ: FeagiIndexQuantization, Density: GenesisDensity> SavedArea<FIQ, Density> {
    fn of(id: CorticalIdentifier, area: &CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>) -> Self {
        Self {
            id,
            metadata: area.metadata.clone(),
            positioning: area.positioning,
            parent: area.parent_region,
            neurogenesis: Density::copy_neurogenesis::<FIQ>(&area.neurogenesis),
            unit_area: area.unit_area,
            modulators: area.modulators.clone(),
            visible: area.visible,
            sub_group: area.sub_group.clone(),
        }
    }
}

/// A connectivity rule that is not built in, as saved
#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
struct SavedRule<FIQ: FeagiIndexQuantization> {
    id: ConnectivityRuleIdentifier,
    container: ConnectivityRuleMappingContainerEnum<FIQ>,
}

/// A voxel to voxel mapping entry as saved: rule and layouts, not the mapper.
/// Fields are stored by position, so changing them changes the genome file.
#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
struct SavedMappingEntry<FIQ: FeagiIndexQuantization, Density: GenesisDensity = GenesisDensityGeneratorOnly> {
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    entry: MappingEntryID,
    rule: ConnectivityRuleIdentifier,
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    /// Only the properties of the axon bundle. What belongs to a brain (whether learning is frozen) and what
    /// is worked out from the properties are not saved
    synapse: SMV2VData<SMVoxelToVoxelSynaptogenesisPropertiesTag>,
    delay: SynapticDelay,
    modulators: Vec<ModulatorID>,
    /// Nothing in a genome
    stored: Density::SavedSynapses,
}

impl<FIQ: FeagiIndexQuantization, Density: GenesisDensity> SavedMappingEntry<FIQ, Density> {
    fn location(&self) -> MappingEntryLocation {
        MappingEntryLocation { source: self.source, destination: self.destination, entry: self.entry }
    }
}

/// A memory input as saved, with its twin if it has one
#[derive(Serialize, Deserialize)]
struct SavedMemoryInput {
    source: CorticalIdentifier,
    memory: CorticalIdentifier,
    twin: Option<CorticalIdentifier>,
}

/// A learned mapping as saved. The fields are stored by position, so a change of the fields changes the genome file
#[derive(Serialize, Deserialize)]
struct SavedLearnedMapping {
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    properties: SMV2VPlasticDataAxonBundleProperties,
    delay: SynapticDelay,
    most_links: Option<NonZeroU32>,
    modulators: Vec<ModulatorID>,
}

/// A modulator as saved. The fields are stored by position, so a change of the fields changes the genome file. So does the order of the
/// kinds, so new ones go at the end
#[derive(Serialize, Deserialize)]
#[serde(bound(serialize = "SavedModulatorDriver<FIQ, Density>: Serialize", deserialize = "SavedModulatorDriver<FIQ, Density>: Deserialize<'de>"))]
struct SavedModulator<FIQ: FeagiIndexQuantization, Density: GenesisDensity = GenesisDensityGeneratorOnly> {
    id: ModulatorID,
    name: String,
    kind: ModulatorKind,
    strength_percent: f32,
    /// The charge of the driver at which a graded modulator has its full strength. None for one that isn't graded
    graded: Option<f32>,
    timing: ModulatorTiming,
    driver: SavedModulatorDriver<FIQ, Density>,
}

/// What a modulator watches, as saved
#[derive(Serialize, Deserialize)]
#[serde(bound(serialize = "SavedArea<FIQ, Density>: Serialize", deserialize = "SavedArea<FIQ, Density>: Deserialize<'de>"))]
#[allow(clippy::large_enum_variant)] // Most of them are the large one
enum SavedModulatorDriver<FIQ: FeagiIndexQuantization, Density: GenesisDensity = GenesisDensityGeneratorOnly> {
    /// Nothing, as the area it watched was deleted
    Nothing,
    /// An area of the genome that is there for something else too
    Area(CorticalIdentifier),
    /// The area it made for itself, which is saved only here, so neither can be without the other
    Own(SavedArea<FIQ, Density>),
}

impl<FIQ: FeagiIndexQuantization, Density: GenesisDensity> SavedModulator<FIQ, Density> {
    /// The settings, checked
    fn settings(&self) -> Result<ModulatorSettings, GenomeFileLoadError> {
        let strength = self.graded.map_or(ModulatorStrength::Fixed, |full_scale| ModulatorStrength::Graded { full_scale });
        ModulatorSettings::new(self.kind, self.strength_percent, strength, self.timing)
            .map_err(|error| GenomeFileLoadError::ModulatorSettings { modulator: self.id, error })
    }
}

/// What a genome file holds, sorted by the `postcard` bytes of IDs (inner regions parents first), so bytes are deterministic.
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "SavedArea<FIQ, Density>: Serialize, SavedMappingEntry<FIQ, Density>: Serialize, SavedModulator<FIQ, Density>: Serialize",
    deserialize = "SavedArea<FIQ, Density>: Deserialize<'de>, SavedMappingEntry<FIQ, Density>: Deserialize<'de>, SavedModulator<FIQ, Density>: Deserialize<'de>"
))]
struct GenomeStorageSaved<FIQ: FeagiIndexQuantization, Density: GenesisDensity = GenesisDensityGeneratorOnly> {
    target_frequency: TargetFrequency,
    root_region: SavedRootRegion,
    inner_regions: Vec<SavedInnerRegion>,
    areas: Vec<SavedArea<FIQ, Density>>,
    rules: Vec<SavedRule<FIQ>>,
    mappings: Vec<SavedMappingEntry<FIQ, Density>>,
    memory_inputs: Vec<SavedMemoryInput>,
    learned_mappings: Vec<SavedLearnedMapping>,
    modulators: Vec<SavedModulator<FIQ, Density>>,
}

/// Schema 12 is schema 11, [`GenomeStorageSaved`], with this behind it
#[derive(Default, Serialize, Deserialize)]
struct SavedOwnership {
    scope: Option<String>,
    /// Sorted by their UUIDs
    owners: Vec<SavedOwner>,
}

#[derive(Serialize, Deserialize)]
struct SavedOwner {
    uuid: AgentUuidBytes,
    label: OwnerLabel,
    units: Vec<OwnedUnit>,
}

impl SavedOwnership {
    fn of<FIQ: FeagiIndexQuantization, Density: GenesisDensity>(genome: &GenomeStorage<FIQ, Density>) -> Self {
        let mut owners: Vec<SavedOwner> = genome
            .unit_owners
            .iter()
            .map(|(uuid, record)| SavedOwner { uuid: *uuid, label: record.label.clone(), units: record.units.clone() })
            .collect();
        owners.sort_by_key(|owner| *owner.uuid.get_id_bytes());
        Self { scope: genome.owner_scope.clone(), owners }
    }

    /// Gives the genome its owners. Every record is checked as the ones set while it runs are
    fn put_into<FIQ: FeagiIndexQuantization, Density: GenesisDensity>(self, genome: &mut GenomeStorage<FIQ, Density>) -> Result<(), GenomeFileLoadError> {
        let mut owned = HashSet::new();
        for owner in self.owners {
            let record = OwnerRecord { label: owner.label, units: owner.units };
            check_owner_record(&record, |id| genome.cortical_areas.get(id).map(|area| area.unit_area), |id| owned.contains(id))
                .map_err(|wrong| match wrong {
                    WrongOwnerRecord::NoAreas => GenomeFileLoadError::OwnedUnitWithoutAreas,
                    WrongOwnerRecord::AreaMissing(id) => GenomeFileLoadError::OwnedAreaMissing(id),
                    WrongOwnerRecord::AreaOwnedTwice(id) => GenomeFileLoadError::AreaOwnedTwice(id),
                    WrongOwnerRecord::UnitListedTwice => GenomeFileLoadError::OwnerListedTwice,
                    WrongOwnerRecord::NotOfAUnit(id) | WrongOwnerRecord::OtherKind(id) | WrongOwnerRecord::OtherGroup(id) => {
                        GenomeFileLoadError::OwnedAreaDiffers(id)
                    }
                })?;
            owned.extend(record.units.iter().flat_map(|unit| unit.areas.iter().copied()));
            if genome.unit_owners.insert(owner.uuid, record).is_some() {
                return Err(GenomeFileLoadError::OwnerListedTwice);
            }
        }
        genome.owner_scope = self.scope;
        Ok(())
    }
}

/// Schema 13 is schema 12 with this behind it. Its fields are stored by position: add to it only while no release holds the schema
#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
struct SavedLearned<N: QuantizedUnsignedIntegerTrait> {
    /// The brain had data to play memories back, which is not saved
    replay_patterns_left_out: bool,
    /// In the order of the learned mappings, only those with links
    links: Vec<SavedLinks<N>>,
    /// Always empty. It keeps the place of the data to play memories back
    replay_patterns: Vec<SavedReplayPattern>,
}

/// The links of one learned mapping as saved
#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
struct SavedLinks<N: QuantizedUnsignedIntegerTrait> {
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    sources: StoredLearnedSources<N>,
}

/// None can be read yet, so a file with one is damaged
#[derive(Serialize, Deserialize)]
enum SavedReplayPattern {}

impl<N: QuantizedUnsignedIntegerTrait> Default for SavedLearned<N> {
    fn default() -> Self {
        Self { replay_patterns_left_out: false, links: Vec::new(), replay_patterns: Vec::new() }
    }
}

fn saved_learned_of<FIQ: FeagiIndexQuantization, Density: GenesisDensity>(genome: &GenomeStorage<FIQ, Density>) -> SavedLearned<FIQ::NeuronIndexCountQuant> {
    let Some(learned) = genome.learned() else {
        return SavedLearned::default();
    };
    SavedLearned {
        replay_patterns_left_out: learned.replay_patterns_left_out,
        links: learned
            .links
            .iter()
            .map(|(mapping, sources)| SavedLinks { source: mapping.source, destination: mapping.destination, sources: sources.clone() })
            .collect(),
        replay_patterns: Vec::new(),
    }
}

/// Gives the genome its links, after checking all that the engine would refuse, so that a damaged file is refused before
/// the running brain is gone
fn put_learned_into<FIQ: FeagiIndexQuantization, Density: GenesisDensity>(
    saved_learned: SavedLearned<FIQ::NeuronIndexCountQuant>,
    genome: &mut GenomeStorage<FIQ, Density>,
) -> Result<(), GenomeFileLoadError> {
    let neurons = |area: &CorticalIdentifier| {
        genome.cortical_areas.get(area).map(|area| match area.neurogenesis.get_layout_cortical_context::<FIQ>() {
            CorticalLayoutContextEnum::Linear(count) => count.quant_to_usize(),
            CorticalLayoutContextEnum::Voxel(dimensions) => {
                dimensions.as_slice().iter().fold(1_usize, |total, side| total.saturating_mul(side.quant_to_usize()))
            }
        })
    };
    let mut links = Vec::with_capacity(saved_learned.links.len());
    let mut listed = HashSet::new();
    for saved in saved_learned.links {
        let mapping = CorticalMappingLearnedMappingIdentifier { source: saved.source, destination: saved.destination };
        let damaged = || GenomeFileLoadError::StoredDataMismatch(StoredDataPlace::LearnedMapping { source: saved.source, destination: saved.destination });
        let learned = genome.learned_mappings.get(&mapping).ok_or_else(damaged)?;
        let (source_neurons, destination_neurons) = neurons(&mapping.source).zip(neurons(&mapping.destination)).ok_or_else(damaged)?;
        if !listed.insert(mapping) {
            return Err(damaged());
        }
        // As the engine limits a mapping
        let most_links = learned
            .most_links
            .map_or(DEFAULT_MOST_LEARNED_LINKS, |most| most.get())
            .min(u32::MAX - 1) as usize;
        let most_links = most_links.min(<FIQ::SynapseIndexCountQuant as QuantizedUnsignedIntegerTrait>::QUANT_MAX_USIZE);
        let StoredLearnedSources::Float32(sources) = &saved.sources;
        let count = sources.iter().fold(0_usize, |total, source| total.saturating_add(source.links.len()));
        if count > most_links {
            return Err(damaged());
        }
        let mut pairs = Vec::with_capacity(count);
        for source in sources {
            let slot = source.source.quant_to_usize();
            if slot >= source_neurons {
                return Err(damaged());
            }
            for link in &source.links {
                let destination = link.destination.quant_to_usize();
                if destination >= destination_neurons {
                    return Err(damaged());
                }
                // Learning never takes a weight below 0
                let SynapseLearning { weight, trace } = link.learning;
                if !weight.is_finite() || weight < 0.0 || !trace.is_finite() {
                    return Err(damaged());
                }
                pairs.push((slot, source.birth, destination, link.destination_birth));
            }
        }
        pairs.sort_unstable();
        if pairs.windows(2).any(|two| two[0] == two[1]) {
            return Err(damaged());
        }
        links.push((mapping, saved.sources));
    }
    genome.learned = Some(StoredLearned { links, replay_patterns_left_out: saved_learned.replay_patterns_left_out });
    Ok(())
}

/// Refuses links of memories that the file doesn't hold in their slots
fn check_learned_memories<FIQ: FeagiIndexQuantization>(genome: &GenomeStorageFull<FIQ>) -> Result<(), GenomeFileLoadError> {
    let Some(learned) = &genome.learned else {
        return Ok(());
    };
    // By slot, the birth number of the memory in it. Other areas have 0 everywhere. Read once for each area, as many mappings share one
    let mut births = HashMap::new();
    for (mapping, StoredLearnedSources::Float32(sources)) in &learned.links {
        for id in [mapping.source, mapping.destination] {
            births.entry(id).or_insert_with(|| genome.cortical_areas.get(&id).and_then(|area| memory_births::<FIQ>(&area.neurogenesis)));
        }
        let (source_births, destination_births) = (&births[&mapping.source], &births[&mapping.destination]);
        let is_held = |births: &Option<Vec<Option<u32>>>, slot: usize, birth: u32| match births {
            Some(births) => births.get(slot) == Some(&Some(birth)),
            None => birth == 0,
        };
        let all_held = sources.iter().all(|source| {
            is_held(source_births, source.source.quant_to_usize(), source.birth)
                && source.links.iter().all(|link| is_held(destination_births, link.destination.quant_to_usize(), link.destination_birth))
        });
        if !all_held {
            let place = StoredDataPlace::LearnedMapping { source: mapping.source, destination: mapping.destination };
            return Err(GenomeFileLoadError::StoredDataMismatch(place));
        }
    }
    Ok(())
}

//endregion

//region Saving

/// The bytes the ID encodes to, which sort the records of a list
fn sort_key<T: Serialize>(object: &'static str, id: &T) -> Result<Vec<u8>, GenomeFileSaveError> {
    postcard::to_allocvec(id).map_err(|error| GenomeFileSaveError::CannotEncodeKey { object, error })
}

/// A record with the bytes of its ID, which sort the list it is in
type KeyedRecord<'a, I, R> = (Vec<u8>, &'a I, R);

/// Sorts records by the key made of their ID
fn sorted_by_key<'a, I: Serialize + 'a, R>(
    object: &'static str,
    records: impl Iterator<Item = (&'a I, R)>,
) -> Result<Vec<KeyedRecord<'a, I, R>>, GenomeFileSaveError> {
    let mut keyed = Vec::new();
    for (id, record) in records {
        keyed.push((sort_key(object, id)?, id, record));
    }
    keyed.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(keyed)
}

/// If both mappers connect the same pairs, in the same order. Mappers of different kinds do not
fn mappers_connect_same_pairs<FIQ: FeagiIndexQuantization>(left: &ConnectivityRuleMapperEnum<FIQ>, right: &ConnectivityRuleMapperEnum<FIQ>) -> bool {
    fn same<FIQ: FeagiIndexQuantization, M: ConnectivityRuleMapper<FIQ>>(left: &M, right: &M) -> bool {
        let (mut left_pairs, mut right_pairs) = (left.iter(), right.iter());
        if left_pairs.len() != right_pairs.len() {
            return false;
        }
        loop {
            match (left_pairs.next(), right_pairs.next()) {
                (None, None) => return true,
                (Some(a), Some(b)) if a == b => {}
                _ => return false,
            }
        }
    }
    // Every kind is named, with no catch-all, so that a kind added later does not compile until it is here
    match left {
        ConnectivityRuleMapperEnum::KnownList(l) => matches!(right, ConnectivityRuleMapperEnum::KnownList(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::AllToAll(l) => matches!(right, ConnectivityRuleMapperEnum::AllToAll(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::AllToVoxel(l) => matches!(right, ConnectivityRuleMapperEnum::AllToVoxel(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::Pattern(l) => matches!(right, ConnectivityRuleMapperEnum::Pattern(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::SingleVoxelMap(l) => matches!(right, ConnectivityRuleMapperEnum::SingleVoxelMap(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::VoxelToAll(l) => matches!(right, ConnectivityRuleMapperEnum::VoxelToAll(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::Vector(l) => matches!(right, ConnectivityRuleMapperEnum::Vector(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::Projector(l) => matches!(right, ConnectivityRuleMapperEnum::Projector(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::TransposeXY(l) => matches!(right, ConnectivityRuleMapperEnum::TransposeXY(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::TransposeYZ(l) => matches!(right, ConnectivityRuleMapperEnum::TransposeYZ(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::TransposeXZ(l) => matches!(right, ConnectivityRuleMapperEnum::TransposeXZ(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::LastToFirst(l) => matches!(right, ConnectivityRuleMapperEnum::LastToFirst(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::FirstToLast(l) => matches!(right, ConnectivityRuleMapperEnum::FirstToLast(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::Sweeper(l) => matches!(right, ConnectivityRuleMapperEnum::Sweeper(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::Tile(l) => matches!(right, ConnectivityRuleMapperEnum::Tile(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::RotatorZ(l) => matches!(right, ConnectivityRuleMapperEnum::RotatorZ(r) if same::<FIQ, _>(l, r)),
        ConnectivityRuleMapperEnum::Randomizer(l) => matches!(right, ConnectivityRuleMapperEnum::Randomizer(r) if same::<FIQ, _>(l, r)),
    }
}

/// The voxel dimensions of an area, or `None` if it is a linear area
fn voxel_dimensions<FIQ: FeagiIndexQuantization>(
    context: &CorticalLayoutContextEnum<FIQ>,
) -> Option<&crate::basis::neurons::DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>> {
    match context {
        CorticalLayoutContextEnum::Voxel(dimensions) => Some(dimensions),
        CorticalLayoutContextEnum::Linear(_) => None,
    }
}

impl<FIQ: FeagiIndexQuantization, Density: GenesisDensity> GenomeStorageSaved<FIQ, Density> {
    /// Makes the saved form of a genome, checking that every mapping entry can be rebuilt from it
    fn from_storage(genome: &GenomeStorage<FIQ, Density>) -> Result<Self, GenomeFileSaveError> {
        // Taken apart, so that a new part of a region doesn't compile until it is saved or left out here
        let BrainRegionContainer {
            ancestor_id,
            metadata,
            hierarchy,
            ports,
        } = &genome.root_brain_region;
        let root_region = SavedRootRegion {
            id: hierarchy.root_id,
            ancestor: *ancestor_id,
            metadata: metadata.clone(),
            ports: ports.clone(),
        };

        let inner_regions = Self::ordered_inner_regions(genome)?;

        let mut areas = Vec::new();
        for (_, id, area) in sorted_by_key("a cortical area", genome.cortical_areas.iter())? {
            // The driver a modulator made for itself is saved with the modulator
            if !CSTProcessingModulatorDriver::owns_cortical_identifier(id) {
                areas.push(SavedArea::of(*id, area));
            }
        }

        let mut rules = Vec::new();
        for (_, id, container) in sorted_by_key("a connectivity rule", genome.connectivity_rules.iter())? {
            if container.can_be_stored_in_genome() {
                rules.push(SavedRule { id: *id, container: container.clone() });
            }
        }

        let mut mappings = Vec::new();
        for (_, identifier, container) in sorted_by_key("a cortical mapping", genome.mappings_voxel_to_voxel.iter())? {
            for (_, entry_id, entry) in sorted_by_key("a mapping entry", container.get_mappings().iter())? {
                mappings.push(Self::saved_mapping_entry(genome, identifier, *entry_id, entry)?);
            }
        }

        let mut memory_inputs = Vec::new();
        for (_, identifier, input) in sorted_by_key("a memory input", genome.memory_inputs.iter())? {
            memory_inputs.push(SavedMemoryInput { source: identifier.source, memory: identifier.memory, twin: input.twin });
        }

        let mut learned_mappings = Vec::new();
        for (_, identifier, learned) in sorted_by_key("a learned mapping", genome.learned_mappings.iter())? {
            learned_mappings.push(SavedLearnedMapping {
                source: identifier.source,
                destination: identifier.destination,
                properties: learned.properties.clone(),
                delay: learned.delay,
                most_links: learned.most_links,
                modulators: learned.modulators.clone(),
            });
        }

        let mut modulators = Vec::new();
        for (_, id, modulator) in sorted_by_key("a modulator", genome.modulators.iter())? {
            let driver = match (modulator.driver, modulator.get_own_driver()) {
                (None, _) => SavedModulatorDriver::Nothing,
                (Some(area), None) => SavedModulatorDriver::Area(area),
                (Some(_), Some(own)) => {
                    let area = genome.cortical_areas.get(&own).ok_or(GenomeFileSaveError::ModulatorMissingDriver { modulator: *id, area: own })?;
                    SavedModulatorDriver::Own(SavedArea::of(own, area))
                }
            };
            modulators.push(SavedModulator {
                id: *id,
                name: modulator.name.clone(),
                kind: modulator.settings.kind(),
                strength_percent: modulator.settings.magnitude_percent(),
                graded: match modulator.settings.strength() {
                    ModulatorStrength::Fixed => None,
                    ModulatorStrength::Graded { full_scale } => Some(full_scale),
                },
                timing: modulator.settings.timing(),
                driver,
            });
        }

        Ok(Self { target_frequency: genome.target_frequency, root_region, inner_regions, areas, rules, mappings, memory_inputs, learned_mappings, modulators })
    }

    /// The inner regions, parents first, and by their keys within the same depth
    fn ordered_inner_regions(genome: &GenomeStorage<FIQ, Density>) -> Result<Vec<SavedInnerRegion>, GenomeFileSaveError> {
        let by_key = sorted_by_key("a brain region", genome.inner_brain_regions.iter())?;
        let ordered = GenomeStorage::<FIQ, Density>::inner_regions_parents_first(genome.get_root_brain_region_id(), by_key).map_err(GenomeFileSaveError::UnreachableBrainRegion)?;
        Ok(ordered
            .into_iter()
            .map(|(_, id, region)| {
                let BrainRegionContainer {
                    ancestor_id,
                    metadata,
                    hierarchy,
                    ports,
                } = region;
                SavedInnerRegion {
                    id: *id,
                    ancestor: *ancestor_id,
                    metadata: metadata.clone(),
                    positioning: hierarchy.positioning,
                    parent: hierarchy.parent_region,
                    ports: ports.clone(),
                }
            })
            .collect())
    }

    /// The saved form of one mapping entry, after checking that its rule and its two layouts
    /// rebuild the same connected pairs as its mapper
    fn saved_mapping_entry(
        genome: &GenomeStorage<FIQ, Density>,
        identifier: &CorticalMappingVoxelToVoxelIdentifier,
        entry_id: MappingEntryID,
        container: &CorticalMappingEntryContainer<FIQ, Density::SynaptogenesisTag<FIQ>>,
    ) -> Result<SavedMappingEntry<FIQ, Density>, GenomeFileSaveError> {
        let (rule_id, synapse) = (container.connectivity_rule_id(), container.synapse_model_parameters());
        let entry = MappingEntryLocation { source: identifier.source, destination: identifier.destination, entry: entry_id };
        let properties = Density::properties::<FIQ>(synapse);
        if let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(plastic)) = &properties {
            if plastic.rule.is_associative {
                return Err(GenomeFileSaveError::AssociativeMappingNotSupported { entry });
            }
        }
        let mapper = Density::mapper::<FIQ>(synapse);

        let area_context = |area: &CorticalIdentifier| {
            genome
                .cortical_areas
                .get(area)
                .map(|container| container.neurogenesis.get_layout_cortical_context::<FIQ>())
                .ok_or(GenomeFileSaveError::MissingCorticalArea { entry, area: *area })
        };
        let rule = genome
            .connectivity_rules
            .get(&rule_id)
            .ok_or(GenomeFileSaveError::MissingConnectivityRule { entry, rule: rule_id })?;

        let (source_context, destination_context) = (area_context(&identifier.source)?, area_context(&identifier.destination)?);
        for (end, context, layout) in [
            (MappingEnd::Source, &source_context, mapper.source_layout()),
            (MappingEnd::Destination, &destination_context, mapper.destination_layout()),
        ] {
            let dimensions = voxel_dimensions(context).ok_or(GenomeFileSaveError::LinearArea { entry, end })?;
            if *dimensions != layout.get_cortical_layout_context() {
                return Err(GenomeFileSaveError::LayoutDoesNotMatchArea { entry, end });
            }
        }

        let rebuilt = rule
            .spawn_mapper(mapper.source_layout().clone(), mapper.destination_layout().clone())
            .map_err(|error| GenomeFileSaveError::RuleCannotSpawnMapper { entry, rule: rule_id, error })?;
        if !mappers_connect_same_pairs(&rebuilt, mapper) {
            return Err(GenomeFileSaveError::MapperNotReproducible { entry, rule: rule_id });
        }

        Ok(SavedMappingEntry {
            source: identifier.source,
            destination: identifier.destination,
            entry: entry_id,
            rule: rule_id,
            source_layout: mapper.source_layout().clone(),
            destination_layout: mapper.destination_layout().clone(),
            synapse: properties,
            delay: container.delay(),
            modulators: container.modulators().to_vec(),
            stored: Density::saved_synapses::<FIQ>(synapse),
        })
    }
}

//endregion

//region Loading

impl<FIQ: FeagiIndexQuantization, Density: GenesisDensity> GenomeStorageSaved<FIQ, Density> {
    /// Builds the genome through [`GenomeBuilder`], which checks every object. Nothing here trusts
    /// the file: the mappers are made again from the rules and the layouts
    fn into_storage(self) -> Result<GenomeStorage<FIQ, Density>, GenomeFileLoadError> {
        let root_id = self.root_region.id;
        // Given to the regions once the areas they name are there
        let mut region_ports = vec![(root_id, self.root_region.ports)];
        let mut builder = GenomeBuilder::<FIQ>::init_void(
            self.root_region.metadata,
            self.target_frequency,
            BrainRegionIDBuilder::Specific(root_id, self.root_region.ancestor),
        );

        // Parents come first in the file, so a parent that is missing or comes later is an error,
        // and so is a loop
        for region in self.inner_regions {
            region_ports.push((region.id, region.ports));
            builder
                .add_brain_region(
                    region.metadata,
                    region.positioning,
                    region.parent,
                    BrainRegionIDBuilder::Specific(region.id, region.ancestor),
                )
                .map_err(|error| GenomeFileLoadError::BrainRegion { region: region.id, error })?;
        }

        let mut area_contexts: HashMap<CorticalIdentifier, CorticalLayoutContextEnum<FIQ>> = HashMap::new();
        let mut area_lists: Vec<(CorticalIdentifier, Vec<ModulatorID>)> = Vec::new();
        for area in self.areas {
            if !Density::neurons_match_layout::<FIQ>(&area.neurogenesis) {
                return Err(GenomeFileLoadError::StoredDataMismatch(StoredDataPlace::Area(area.id)));
            }
            let context = area.neurogenesis.get_layout_cortical_context::<FIQ>();
            builder
                .add_area(
                    area.metadata,
                    area.positioning,
                    area.parent,
                    area.id,
                    area.neurogenesis.into_storage_or_generator::<FIQ>(),
                    area.unit_area,
                )
                .map_err(|error| GenomeFileLoadError::CorticalArea { area: area.id, error })?;
            builder.set_area_display(area.id, area.visible, area.sub_group).map_err(|error| GenomeFileLoadError::CorticalArea { area: area.id, error })?;
            area_contexts.insert(area.id, context);
            area_lists.push((area.id, area.modulators));
        }

        // After the areas they watch, and before the mappings, which can end at the driver a modulator made for itself
        for modulator in self.modulators {
            let (id, settings) = (modulator.id, modulator.settings()?);
            let refused = |error| GenomeFileLoadError::Modulator { modulator: id, error };
            match modulator.driver {
                SavedModulatorDriver::Nothing => builder.add_modulator(Some(id), modulator.name, settings, None).map_err(refused)?,
                SavedModulatorDriver::Area(area) => builder.add_modulator(Some(id), modulator.name, settings, Some(area)).map_err(refused)?,
                SavedModulatorDriver::Own(area) => {
                    if !Density::neurons_match_layout::<FIQ>(&area.neurogenesis) {
                        return Err(GenomeFileLoadError::StoredDataMismatch(StoredDataPlace::Area(area.id)));
                    }
                    area_contexts.insert(area.id, area.neurogenesis.get_layout_cortical_context::<FIQ>());
                    area_lists.push((area.id, area.modulators));
                    let neurogenesis = area.neurogenesis.into_storage_or_generator::<FIQ>();
                    builder
                        .add_modulator_with_own_driver(Some(id), modulator.name, settings, area.id, area.metadata, area.positioning, area.parent, neurogenesis)
                        .map_err(refused)?;
                    builder.set_area_display(area.id, area.visible, area.sub_group).map_err(|error| GenomeFileLoadError::CorticalArea { area: area.id, error })?;
                    id
                }
            };
        }
        for (area, modulators) in area_lists {
            builder.set_area_modulators(area, modulators).map_err(|error| GenomeFileLoadError::CorticalArea { area, error })?;
        }

        for (region, ports) in region_ports {
            builder
                .set_region_ports(region, ports)
                .map_err(|error| GenomeFileLoadError::BrainRegion { region, error })?;
        }

        // The rules the entries are spawned from, which the builder does not give back
        let mut rules: HashMap<ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<FIQ>> = HashMap::new();
        add_innate_connectivity_rules(|(id, container)| _ = rules.insert(id, container));
        for rule in self.rules {
            let copy = rule.container.clone();
            builder
                .add_connectivity_rule_with_container(rule.id, rule.container)
                .map_err(|error| GenomeFileLoadError::ConnectivityRule { rule: rule.id, error })?;
            rules.insert(rule.id, copy);
        }

        for mapping in self.mappings {
            let entry = mapping.location();
            let rule = rules
                .get(&mapping.rule)
                .ok_or(GenomeFileLoadError::MappingMissingConnectivityRule { entry, rule: mapping.rule })?;
            for (end, area, layout) in [
                (MappingEnd::Source, &mapping.source, &mapping.source_layout),
                (MappingEnd::Destination, &mapping.destination, &mapping.destination_layout),
            ] {
                let context = area_contexts
                    .get(area)
                    .ok_or(GenomeFileLoadError::MappingMissingCorticalArea { entry, area: *area })?;
                let dimensions = voxel_dimensions(context).ok_or(GenomeFileLoadError::MappingLinearArea { entry, end })?;
                if *dimensions != layout.get_cortical_layout_context() {
                    return Err(GenomeFileLoadError::MappingLayoutDoesNotMatchArea { entry, end });
                }
            }
            let mapper = rule
                .spawn_mapper(mapping.source_layout, mapping.destination_layout)
                .map_err(|error| GenomeFileLoadError::MappingRuleCannotSpawnMapper { entry, rule: mapping.rule, error })?;
            if let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(properties)) = &mapping.synapse {
                if properties.rule.is_associative {
                    return Err(GenomeFileLoadError::MappingAssociativeNotSupported { entry });
                }
            }
            let generator = mapping
                .synapse
                .into_generator_with_mapper(mapper)
                .map_err(|error| GenomeFileLoadError::MappingPlasticSettings { entry, error })?;
            let synaptogenesis = Density::load_synaptogenesis::<FIQ>(generator, mapping.stored)
                .map_err(|_| GenomeFileLoadError::StoredDataMismatch(StoredDataPlace::Entry(entry)))?;
            builder
                .add_cortical_mapping_entry_voxel_to_voxel(mapping.source, mapping.destination, mapping.rule, synaptogenesis, Some(mapping.entry), mapping.delay)
                .and_then(|_| builder.set_mapping_entry_modulators(mapping.source, mapping.destination, mapping.entry, mapping.modulators))
                .map_err(|error| GenomeFileLoadError::MappingEntry { entry, error })?;
        }

        // After the areas they name. The builder refuses every input the engine would
        for input in self.memory_inputs {
            builder
                .add_memory_input(input.source, input.memory, input.twin)
                .map_err(|error| GenomeFileLoadError::MemoryInput { source_area: input.source, memory: input.memory, error })?;
        }

        // After the memory inputs, as the order of the file
        for learned in self.learned_mappings {
            builder
                .add_learned_mapping(learned.source, learned.destination, learned.properties, learned.delay, learned.most_links)
                .and_then(|_| builder.set_learned_mapping_modulators(learned.source, learned.destination, learned.modulators))
                .map_err(|error| GenomeFileLoadError::LearnedMapping { source_area: learned.source, destination: learned.destination, error })?;
        }

        Ok(builder.export_as_storage_genome::<Density>())
    }
}

/// The brain without its header, and without owners, which only a file holds
impl<FIQ: FeagiIndexQuantization> Serialize for GenomeStorageLite<FIQ> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        GenomeStorageSaved::from_storage(self)
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}

impl<'de, FIQ: FeagiIndexQuantization> Deserialize<'de> for GenomeStorageLite<FIQ> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        GenomeStorageSaved::<FIQ, GenesisDensityGeneratorOnly>::deserialize(deserializer)?
            .into_storage()
            .map_err(serde::de::Error::custom)
    }
}

//endregion

//region File Bytes

impl<FIQ: FeagiIndexQuantization> GenomeStorageLiteOrFull<FIQ> {
    /// Genome file bytes: `FEAGIGEN`, schema (2 bytes LE), index size level, kind, CRC-32 (4 bytes LE), then `postcard`; deterministic.
    /// Fails for a full genome and for mapping entries that could not be rebuilt.
    pub fn to_file_bytes(&self) -> Result<Vec<u8>, GenomeFileSaveError> {
        match self {
            GenomeStorageLiteOrFull::Lite(genome) => file_bytes(GenomeFileKind::Genome, genome),
            GenomeStorageLiteOrFull::Full(_) => Err(GenomeFileSaveError::FullGenomeNotSupported),
        }
    }

    /// Reads bytes of [`Self::to_file_bytes`], checking header, checksum and contents through [`GenomeBuilder`]. Never panics.
    pub fn from_file_bytes(bytes: &[u8]) -> Result<Self, GenomeFileLoadError> {
        let (schema, content) = file_content::<FIQ>(bytes, GenomeFileKind::Genome)?;
        let mut genome: GenomeStorageLite<FIQ> = decode(schema, content)?;
        // A genome holds nothing that was learned
        if let Some(learned) = genome.learned.take() {
            if !learned.links.is_empty() || learned.replay_patterns_left_out {
                return Err(GenomeFileLoadError::LearnedDataInGenome);
            }
        }
        Ok(GenomeStorageLiteOrFull::Lite(genome))
    }

    /// Reads any of the three forms of a brain file, checked as [`Self::from_file_bytes`] checks a genome. Never panics
    pub fn from_any_file_bytes(bytes: &[u8]) -> Result<Self, GenomeFileLoadError> {
        match kind_of_file_start(bytes) {
            Some(kind @ (GenomeFileKind::GenomePlus | GenomeFileKind::Connectome)) => {
                Ok(GenomeStorageLiteOrFull::Full(GenomeStorageFull::from_learned_file_bytes(bytes, kind)?))
            }
            Some(GenomeFileKind::Genome) | None => Self::from_file_bytes(bytes),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeStorageFull<FIQ> {
    /// The bytes of a Genome+ or connectome file, laid out as [`GenomeStorageLiteOrFull::to_file_bytes`]
    pub(in crate::feagi_genome) fn to_learned_file_bytes(&self, kind: GenomeFileKind) -> Result<Vec<u8>, GenomeFileSaveError> {
        match kind {
            GenomeFileKind::Genome => Err(GenomeFileSaveError::FullGenomeNotSupported),
            GenomeFileKind::GenomePlus | GenomeFileKind::Connectome => file_bytes(kind, self),
        }
    }

    /// Reads a file of the `expected` learned form, refusing the other kinds by name. Never panics
    pub(in crate::feagi_genome) fn from_learned_file_bytes(bytes: &[u8], expected: GenomeFileKind) -> Result<Self, GenomeFileLoadError> {
        let (schema, content) = file_content::<FIQ>(bytes, expected)?;
        match expected {
            GenomeFileKind::Genome => Err(GenomeFileLoadError::IsAGenome),
            GenomeFileKind::GenomePlus | GenomeFileKind::Connectome => {
                let genome = decode(schema, content)?;
                check_learned_memories(&genome)?;
                Ok(genome)
            }
        }
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeStorageSaved<FIQ> {
    /// The saved form of a genome file and its schema. Its objects are not checked against each other
    fn read(bytes: &[u8]) -> Result<(u16, Self), GenomeFileLoadError> {
        let (schema, content) = file_content::<FIQ>(bytes, GenomeFileKind::Genome)?;
        Ok((schema, saved_form(schema, content)?.0))
    }
}

/// The header and the saved form of a genome
fn file_bytes<FIQ: FeagiIndexQuantization, Density: GenesisDensity>(
    kind: GenomeFileKind,
    genome: &GenomeStorage<FIQ, Density>,
) -> Result<Vec<u8>, GenomeFileSaveError>
where
    GenomeStorageSaved<FIQ, Density>: Serialize,
{
    let saved = (GenomeStorageSaved::from_storage(genome)?, SavedOwnership::of(genome), saved_learned_of(genome));
    let content = postcard::to_allocvec(&saved).map_err(GenomeFileSaveError::Encode)?;
    let mut bytes = Vec::with_capacity(GENOME_FILE_HEADER_LENGTH + content.len());
    bytes.extend_from_slice(&GENOME_FILE_MARKER);
    bytes.extend_from_slice(&GENOME_FILE_SCHEMA.to_le_bytes());
    bytes.push(FIQ::LEVEL as u8);
    bytes.push(kind.byte());
    bytes.extend_from_slice(&crc32fast::hash(&content).to_le_bytes());
    bytes.extend_from_slice(&content);
    Ok(bytes)
}

/// The kind of the genome file that starts with `start`, or `None` if it is not one
pub(in crate::feagi_genome) fn kind_of_file_start(start: &[u8]) -> Option<GenomeFileKind> {
    start.strip_prefix(&GENOME_FILE_MARKER)?;
    GenomeFileKind::of_byte(*start.get(KIND_OFFSET)?)
}

/// The schema and content of a file of the `expected` kind, after checking its header and checksum
fn file_content<FIQ: FeagiIndexQuantization>(bytes: &[u8], expected: GenomeFileKind) -> Result<(u16, &[u8]), GenomeFileLoadError> {
    if bytes.len() < GENOME_FILE_HEADER_LENGTH {
        return Err(GenomeFileLoadError::TooShort { length: bytes.len() });
    }
    if bytes[..MARKER_LENGTH] != GENOME_FILE_MARKER {
        return Err(GenomeFileLoadError::WrongMarker);
    }
    let found_schema = u16::from_le_bytes([bytes[MARKER_LENGTH], bytes[MARKER_LENGTH + 1]]);
    if !description::supported_genome_schemas().contains(&found_schema) {
        return Err(GenomeFileLoadError::UnsupportedSchema { found: found_schema, expected: GENOME_FILE_SCHEMA });
    }
    let expected_level = FIQ::LEVEL as u8;
    if bytes[INDEX_SIZE_OFFSET] != expected_level {
        return Err(GenomeFileLoadError::IndexSizeLevelMismatch { found: bytes[INDEX_SIZE_OFFSET], expected: expected_level });
    }
    let found = GenomeFileKind::of_byte(bytes[KIND_OFFSET]).ok_or(GenomeFileLoadError::UnknownKind(bytes[KIND_OFFSET]))?;
    if found != expected {
        return Err(found.refusal());
    }
    let stored = u32::from_le_bytes([
        bytes[CHECKSUM_OFFSET],
        bytes[CHECKSUM_OFFSET + 1],
        bytes[CHECKSUM_OFFSET + 2],
        bytes[CHECKSUM_OFFSET + 3],
    ]);
    let content = &bytes[GENOME_FILE_HEADER_LENGTH..];
    let computed = crc32fast::hash(content);
    if stored != computed {
        return Err(GenomeFileLoadError::ChecksumMismatch { stored, computed });
    }
    Ok((found_schema, content))
}

/// Decodes the saved form of a genome and builds it, checking every object
fn decode<FIQ: FeagiIndexQuantization, Density: GenesisDensity>(schema: u16, content: &[u8]) -> Result<GenomeStorage<FIQ, Density>, GenomeFileLoadError>
where
    GenomeStorageSaved<FIQ, Density>: serde::de::DeserializeOwned,
{
    let (saved, ownership, learned) = saved_form::<FIQ, Density>(schema, content)?;
    let mut genome = saved.into_storage()?;
    ownership.put_into(&mut genome)?;
    if let Some(learned) = learned {
        put_learned_into(learned, &mut genome)?;
    }
    Ok(genome)
}

/// The parts of a saved form. The last one only since schema 13
type SavedParts<FIQ, Density> = (
    GenomeStorageSaved<FIQ, Density>,
    SavedOwnership,
    Option<SavedLearned<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant>>,
);

/// The saved form as decoded, with nothing left over
fn saved_form<FIQ: FeagiIndexQuantization, Density: GenesisDensity>(
    schema: u16,
    content: &[u8],
) -> Result<SavedParts<FIQ, Density>, GenomeFileLoadError>
where
    GenomeStorageSaved<FIQ, Density>: serde::de::DeserializeOwned,
{
    let (saved, left_over) = postcard::take_from_bytes::<GenomeStorageSaved<FIQ, Density>>(content).map_err(GenomeFileLoadError::Decode)?;
    let (ownership, left_over) = match schema {
        schema_11::SCHEMA => (SavedOwnership::default(), left_over),
        _ => postcard::take_from_bytes(left_over).map_err(GenomeFileLoadError::Decode)?,
    };
    let (learned, left_over) = match schema {
        schema_11::SCHEMA | schema_12::SCHEMA => (None, left_over),
        _ => {
            let (learned, left_over) =
                postcard::take_from_bytes::<SavedLearned<FIQ::NeuronIndexCountQuant>>(left_over).map_err(GenomeFileLoadError::Decode)?;
            (Some(learned), left_over)
        }
    };
    if !left_over.is_empty() {
        return Err(GenomeFileLoadError::TrailingBytes(left_over.len()));
    }
    Ok((saved, ownership, learned))
}

//endregion

pub mod description;
mod schema_11;
mod schema_12;

#[cfg(test)]
pub(in crate::feagi_genome) mod tests;
