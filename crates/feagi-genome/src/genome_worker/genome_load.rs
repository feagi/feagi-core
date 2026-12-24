//! Loading a genome into a running server: what is loaded, the checks made while the old brain still runs, the build of the
//! new brain, and what the genome file worker and the genome manager tell each other meanwhile.
//!
//! The file worker does everything that takes long. The manager keeps answering, and only swaps the brains: the file worker asks it
//! to start, then to replace the brain, waits for the manager's signal that the old one is gone, builds, and hands the new one over

use crate::data::genomes::designer::{GenomeConnectomeEditError, GenomeDesigner, LoadGenomeError};
use crate::data::genomes::file::{GenomeFileLoadError, GENOME_FILE_MARKER};
use crate::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::genome_worker::genome_server::requests::categories::genome_file::{GenomeLoadError, GenomePart};
use feagi_basis::feagi_error;
use feagi_basis::observability::component;
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use feagi_basis::parallelism::feagi_channel::request_response_channel::FeagiRequestResponseChannelBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditError;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepClear};
use feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};

/// Longest genome file that is loaded
// Bytes of a file, not a quantity of the brain: fixed
pub const MAX_GENOME_FILE_BYTES: usize = 16 * 1024 * 1024;

/// The genomes that are part of the program, as genome files
#[derive(Debug, Clone, Copy, Default)]
pub struct BuiltInGenomes {
    pub barebones: Option<&'static [u8]>,
    pub essential: Option<&'static [u8]>,
}

/// A genome of the old FEAGI, converted
pub struct ConvertedGenome {
    /// The bytes of a genome file
    pub file: Vec<u8>,
    pub summary: ConversionSummary,
}

/// What was converted of a genome of the old FEAGI and what was left out, in numbers
// Counts of what an old genome file holds, which no index level of this brain bounds: fixed, in the types of the
// converter's report
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConversionSummary {
    pub areas_converted: u32,
    pub areas_total: u32,
    pub connections_converted: u32,
    pub connections_total: u32,
    /// Each reason something was left out for, with how often
    pub left_out: std::collections::BTreeMap<String, u64>,
    /// The old FEAGI would have replaced the rules of the file with its own
    pub core_rules_replaced: bool,
}

/// Converts a genome of the old FEAGI. The program that runs the server gives it, as the converter builds on this crate
pub type GenomeConverter = fn(&[u8]) -> Result<ConvertedGenome, GenomeLoadError>;

/// Refuses every old genome, for a server built without a converter
pub fn no_genome_converter(_bytes: &[u8]) -> Result<ConvertedGenome, GenomeLoadError> {
    Err(GenomeLoadError::OldGenomesNotSupported)
}

//region Between the file worker and the genome manager

/// What the file worker asks of the genome manager during a load, in this order
#[allow(clippy::large_enum_variant)]
pub enum LoadStep<FIQ: FeagiIndexQuantization> {
    Nothing,
    /// A genome is checked. No edit of the brain may get lost, so none is taken
    Start,
    /// The checks refused it. The old brain stays
    Refused,
    /// The genome is good. The manager stops and drops the old brain, and then signals
    Replace,
    /// The new brain, or none as the build failed
    Built(Option<GenomeDesigner<FIQ>>),
}

impl<FIQ: FeagiIndexQuantization> Recyclable for LoadStep<FIQ> {
    fn new_for_recycler() -> Self {
        Self::Nothing
    }
}

/// Whether the manager could do the step
pub struct LoadStepDone(pub Result<(), GenomeLoadError>);

impl Recyclable for LoadStepDone {
    fn new_for_recycler() -> Self {
        Self(Ok(()))
    }
}

/// Held by the genome file worker
pub type LoadStepRequester<FIQ> = FeagiRequesterAlloc<LoadStep<FIQ>, LoadStepDone>;

/// Held by the genome manager
pub type LoadStepResponder<FIQ> = FeagiResponderAlloc<LoadStep<FIQ>, LoadStepDone>;

pub fn create_load_step_channels<FIQ: FeagiIndexQuantization>() -> (LoadStepRequester<FIQ>, LoadStepResponder<FIQ>) {
    // One load at a time, one step at a time
    FeagiRequestResponseChannelsAllocBackend::create_channels(1)
}

//endregion

//region Checks

/// Which genome to load
pub(crate) enum GenomeSource {
    /// The bytes of a genome file, or of a genome of the old FEAGI
    Upload(Vec<u8>),
    Barebones,
    Essential,
}

/// A genome that passed the checks
pub(crate) struct Checked<FIQ: FeagiIndexQuantization> {
    pub genome: GenomeStorageLiteOrFull<FIQ>,
    pub cortical_areas: u32,
    pub brain_regions: u32,
    /// For a genome of the old FEAGI
    pub conversion: Option<ConversionSummary>,
}

/// Everything that can be told before the old brain is touched
pub(crate) fn check<FIQ: FeagiIndexQuantization>(
    source: GenomeSource,
    built_ins: &BuiltInGenomes,
    convert: GenomeConverter,
) -> Result<Checked<FIQ>, GenomeLoadError> {
    let built_in = |genome: Option<&'static [u8]>| read_file::<FIQ>(genome.ok_or(GenomeLoadError::BuiltInGenomeMissing)?);
    let mut conversion = None;
    let genome = match source {
        GenomeSource::Barebones => built_in(built_ins.barebones)?,
        GenomeSource::Essential => built_in(built_ins.essential)?,
        GenomeSource::Upload(bytes) if bytes.starts_with(&GENOME_FILE_MARKER) => {
            if bytes.len() > MAX_GENOME_FILE_BYTES {
                return Err(GenomeLoadError::FileTooLarge);
            }
            read_file(&bytes)?
        }
        GenomeSource::Upload(bytes) => {
            let converted = convert(&bytes)?;
            conversion = Some(converted.summary);
            read_file(&converted.file)?
        }
    };
    if !genome.has_cortical_areas() {
        return Err(GenomeLoadError::GenomeWithoutCorticalAreas);
    }
    let (cortical_areas, brain_regions) = match &genome {
        GenomeStorageLiteOrFull::Lite(genome) => (genome.get_cortical_areas().len(), genome.get_inner_brain_regions().len() + 1),
        GenomeStorageLiteOrFull::Full(genome) => (genome.get_cortical_areas().len(), genome.get_inner_brain_regions().len() + 1),
    };
    // u32 holds the area count of every index level, and regions have no quantization type
    let count = |number: usize| u32::try_from(number).map_err(|_| GenomeLoadError::FileTooLarge);
    Ok(Checked { genome, cortical_areas: count(cortical_areas)?, brain_regions: count(brain_regions)?, conversion })
}

fn read_file<FIQ: FeagiIndexQuantization>(bytes: &[u8]) -> Result<GenomeStorageLiteOrFull<FIQ>, GenomeLoadError> {
    GenomeStorageLiteOrFull::from_file_bytes(bytes).map_err(|error| {
        feagi_error!(component::GENOME, "The genome file can't be loaded. {error}");
        match error {
            GenomeFileLoadError::WrongMarker => GenomeLoadError::NotAGenome,
            GenomeFileLoadError::UnsupportedSchema { found, expected } => GenomeLoadError::UnsupportedVersion { found, expected },
            GenomeFileLoadError::IndexSizeLevelMismatch { found, expected } => GenomeLoadError::WrongIndexSize { found, expected },
            GenomeFileLoadError::FullGenomeNotSupported => GenomeLoadError::IsAGenomePlus,
            _ => GenomeLoadError::FileDamaged,
        }
    })
}

//endregion

//region Build

/// Drops whatever the engine holds. False if it doesn't answer or refuses
async fn clear<FIQ: FeagiIndexQuantization>(connectome: &mut ConnectomeRequester<FIQ, SingleEngineIndexing>) -> bool {
    let request = NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, ConnectomeReshapeStepClear.into());
    matches!(connectome.make_request(request).await, Ok(NeuralProcessingUnitResultant::ConnectomeEdit(_, Ok(_))))
}

/// Builds the brain in the engine, which the old one must be gone from
pub(crate) async fn build<FIQ: FeagiIndexQuantization>(
    genome: GenomeStorageLiteOrFull<FIQ>,
    mut connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
) -> Result<GenomeDesigner<FIQ>, GenomeLoadError> {
    if !clear(&mut connectome).await {
        feagi_error!(component::GENOME, "The engine did not drop its connectome, so no other genome can be loaded");
        return Err(GenomeLoadError::EngineGone);
    }
    match GenomeDesigner::new_from_lite_or_full(genome, connectome.clone()).await {
        Ok(designer) => Ok(designer),
        Err(error) => {
            feagi_error!(component::GENOME, "The brain could not be built. {error}");
            // No half built brain is left
            let _ = clear(&mut connectome).await;
            Err(match memory_limit_of(&error) {
                Some(most_bytes) => GenomeLoadError::BrainTooLarge { limit_mb: most_bytes / (1024 * 1024) },
                None => GenomeLoadError::BuildFailed { part: part_of(&error) },
            })
        }
    }
}

/// The engine's memory limit, if that is what refused the build
fn memory_limit_of<FIQ: FeagiIndexQuantization>(error: &LoadGenomeError<FIQ>) -> Option<u64> {
    let edit = match error {
        LoadGenomeError::CorticalArea { error, .. } | LoadGenomeError::Mapping { error, .. } => error,
        LoadGenomeError::MemoryInput(error) | LoadGenomeError::LearnedMapping(error) | LoadGenomeError::Modulators(error) => error,
        _ => return None,
    };
    match edit {
        GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory {
            most_bytes,
            ..
        })) => Some(*most_bytes),
        _ => None,
    }
}

fn part_of<FIQ: FeagiIndexQuantization>(error: &LoadGenomeError<FIQ>) -> GenomePart {
    match error {
        LoadGenomeError::UnreachableRegion(_) => GenomePart::BrainRegion,
        LoadGenomeError::CorticalArea { .. } => GenomePart::CorticalArea,
        LoadGenomeError::Mapping { .. } => GenomePart::Connection,
        LoadGenomeError::MemoryInput(_) => GenomePart::MemoryInput,
        LoadGenomeError::LearnedMapping(_) => GenomePart::LearnedConnection,
        LoadGenomeError::Modulators(_) => GenomePart::Modulators,
        _ => GenomePart::Brain,
    }
}

//endregion
