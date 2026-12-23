//! Loading a genome into a running server: what is loaded, the checks made while the old brain still runs, why a load fails, and
//! the thread that does the work. The genome manager decides when the old brain stops

use crate::data::genomes::designer::GenomeConnectomeEditError;
use crate::data::genomes::designer::{GenomeDesigner, LoadGenomeError};
use crate::data::genomes::file::GenomeFileLoadError;
use crate::data::genomes::storage::GenomeStorageLiteOrFull;
use core::sync::atomic::{AtomicU8, Ordering};
use feagi_basis::feagi_error;
use feagi_basis::observability::component;
use feagi_basis::parallelism::block_on_thread;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditError;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeError;
use feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};

/// Longest genome file that is loaded
// Bytes of a file, not a quantity of the brain: fixed
pub const MOST_GENOME_FILE_BYTES: u32 = 16 * 1024 * 1024;

/// Which genome to load
pub enum GenomeSource {
    /// The bytes of a genome file
    Bytes(Vec<u8>),
    /// The smallest genome that is part of the program
    Barebones,
    /// The essential genome that is part of the program
    Essential,
}

/// The genomes that are part of the program, as genome files
#[derive(Debug, Clone, Copy, Default)]
pub struct BuiltInGenomes {
    pub barebones: Option<&'static [u8]>,
    pub essential: Option<&'static [u8]>,
}

/// Why a genome was not loaded
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenomeLoadError {
    TransitionInProgress,
    NotAGenome,
    FileDamaged,
    UnsupportedVersion {
        found: u16,
        expected: u16,
    },
    WrongIndexSize {
        found: u8,
        expected: u8,
    },
    IsAGenomePlus,
    GenomeWithoutCorticalAreas,
    FileTooLarge,
    BuiltInGenomeMissing,
    /// The brain needs more memory than the engine may use. There is no brain now
    BrainTooLarge {
        limit_mb: u64,
    },
    /// The engine refused a part. There is no brain now
    BuildFailed {
        part: &'static str,
    },
    /// The engine doesn't answer. There is no brain
    EngineGone,
}

/// What the load of a genome gave. The counts are u32: they hold the area count of every index level, regions have no
/// quantization type, and the REST reply states them
#[derive(Debug, Clone, Default)]
pub struct GenomeLoaded {
    pub cortical_areas: u32,
    pub brain_regions: u32,
}

/// What the gate of the REST server sees of the genome
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateState {
    /// There is a brain, and it may be edited
    Running,
    /// A new genome is checked. The old brain can be read
    Checking,
    /// The old brain is replaced
    Replacing,
    /// A load failed after the old brain was stopped
    NoBrain,
}

/// One number the genome manager writes and the connections of the REST server read. The program that runs a server keeps
/// it in a `static`, one for each server
#[derive(Debug)]
pub struct GenomeGate(AtomicU8);

/// Closed until the genome manager has a brain
impl Default for GenomeGate {
    fn default() -> Self {
        Self::new()
    }
}

impl GenomeGate {
    /// Closed until the genome manager has a brain
    pub const fn new() -> Self {
        Self(AtomicU8::new(2))
    }

    pub fn look(&self) -> GateState {
        match self.0.load(Ordering::Acquire) {
            0 => GateState::Running,
            1 => GateState::Checking,
            2 => GateState::Replacing,
            _ => GateState::NoBrain,
        }
    }

    pub(crate) fn set(&self, state: GateState) {
        let number = match state {
            GateState::Running => 0,
            GateState::Checking => 1,
            GateState::Replacing => 2,
            GateState::NoBrain => 3,
        };
        self.0.store(number, Ordering::Release);
    }
}

/// A genome that passed the checks
struct Checked<FIQ: FeagiIndexQuantization> {
    genome: Option<GenomeStorageLiteOrFull<FIQ>>,
    loaded: GenomeLoaded,
}

/// What the loader tells the genome manager, in this order
// One value for each load, so its size does not matter, and nothing here is boxed
#[allow(clippy::large_enum_variant)]
pub(crate) enum LoaderMessage<FIQ: FeagiIndexQuantization> {
    /// The checks are done. Ends the loader if it is an error
    Checked(Result<(), GenomeLoadError>),
    /// The brain is built, or there is none. `None` if there was no genome to build
    Built(Result<Option<(GenomeDesigner<FIQ>, GenomeLoaded)>, GenomeLoadError>),
}

/// The genome manager's side of a loader thread
pub(crate) struct Loader<FIQ: FeagiIndexQuantization> {
    pub messages: Receiver<LoaderMessage<FIQ>>,
    /// Says that the old brain is gone, so the loader may build
    pub go: SyncSender<()>,
}

/// What a loader is started with
// One value for each load, so its size does not matter, and nothing here is boxed
#[allow(clippy::large_enum_variant)]
pub(crate) enum LoaderInput<FIQ: FeagiIndexQuantization> {
    Source(GenomeSource),
    /// A genome that is read already, as at the start
    Genome(GenomeStorageLiteOrFull<FIQ>),
    /// No genome: the brain is dropped and none is built
    Nothing,
}

/// Starts a thread that checks the genome, waits for the genome manager's go, and builds the brain in the engine. It is never
/// joined: a request sent as the engine goes away may never be answered
pub(crate) fn start_loader<FIQ: FeagiIndexQuantization>(
    input: LoaderInput<FIQ>,
    built_ins: BuiltInGenomes,
    connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
) -> std::io::Result<Loader<FIQ>> {
    // An engine that FEAGI starts with is empty, so one that can't be cleared can still take it
    let may_not_clear = matches!(input, LoaderInput::Genome(_));
    let (tell, messages) = channel();
    let (go, wait_for_go) = sync_channel(1);
    std::thread::Builder::new().name("feagi-genome-load".into()).spawn(move || {
        let checked = check(input, &built_ins);
        let _ = tell.send(LoaderMessage::Checked(checked.as_ref().map(|_| ()).map_err(|error| *error)));
        let Ok(Checked { genome, loaded }) = checked else { return };
        // Fails when the genome manager ends
        if wait_for_go.recv().is_err() {
            return;
        }
        let built = block_on_thread(build(genome, connectome, may_not_clear)).map(|designer| designer.map(|designer| (designer, loaded)));
        let _ = tell.send(LoaderMessage::Built(built));
    })?;
    Ok(Loader { messages, go })
}

fn check<FIQ: FeagiIndexQuantization>(input: LoaderInput<FIQ>, built_ins: &BuiltInGenomes) -> Result<Checked<FIQ>, GenomeLoadError> {
    let built_in = |genome: Option<&'static [u8]>| read_file(genome.ok_or(GenomeLoadError::BuiltInGenomeMissing)?);
    let genome = match input {
        LoaderInput::Nothing => {
            return Ok(Checked {
                genome: None,
                loaded: GenomeLoaded::default(),
            })
        }
        LoaderInput::Genome(genome) => genome,
        LoaderInput::Source(GenomeSource::Barebones) => built_in(built_ins.barebones)?,
        LoaderInput::Source(GenomeSource::Essential) => built_in(built_ins.essential)?,
        LoaderInput::Source(GenomeSource::Bytes(bytes)) => {
            if bytes.len() as u64 > u64::from(MOST_GENOME_FILE_BYTES) {
                return Err(GenomeLoadError::FileTooLarge);
            }
            read_file(&bytes)?
        }
    };
    if !genome.has_cortical_areas() {
        return Err(GenomeLoadError::GenomeWithoutCorticalAreas);
    }
    let (cortical_areas, brain_regions) = match &genome {
        GenomeStorageLiteOrFull::Lite(genome) => (genome.get_cortical_areas().len(), genome.get_inner_brain_regions().len() + 1),
        GenomeStorageLiteOrFull::Full(genome) => (genome.get_cortical_areas().len(), genome.get_inner_brain_regions().len() + 1),
    };
    let count = |number: usize| u32::try_from(number).map_err(|_| GenomeLoadError::FileTooLarge);
    let loaded = GenomeLoaded {
        cortical_areas: count(cortical_areas)?,
        brain_regions: count(brain_regions)?,
    };
    Ok(Checked {
        genome: Some(genome),
        loaded,
    })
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

async fn build<FIQ: FeagiIndexQuantization>(
    genome: Option<GenomeStorageLiteOrFull<FIQ>>,
    mut connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    may_not_clear: bool,
) -> Result<Option<GenomeDesigner<FIQ>>, GenomeLoadError> {
    match connectome.make_request(NeuralProcessingUnitRequest::Clear).await {
        Ok(NeuralProcessingUnitResultant::Cleared) => {}
        Ok(NeuralProcessingUnitResultant::CannotClear) if may_not_clear => {}
        Ok(NeuralProcessingUnitResultant::CannotClear) => {
            feagi_error!(
                component::GENOME,
                "This engine can't drop its connectome, so no other genome can be loaded"
            );
            return Err(GenomeLoadError::EngineGone);
        }
        _ => return Err(GenomeLoadError::EngineGone),
    }
    let Some(genome) = genome else { return Ok(None) };
    match GenomeDesigner::new_from_lite_or_full(genome, connectome.clone()).await {
        Ok(designer) => Ok(Some(designer)),
        Err(error) => {
            feagi_error!(component::GENOME, "The brain could not be built. {error}");
            // No half built brain is left
            let _ = connectome.make_request(NeuralProcessingUnitRequest::Clear).await;
            Err(match memory_limit_of(&error) {
                Some(most_bytes) => GenomeLoadError::BrainTooLarge {
                    limit_mb: most_bytes / (1024 * 1024),
                },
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
        LoadGenomeError::UnreachableRegion(_) => return None,
    };
    match edit {
        GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory {
            most_bytes,
            ..
        })) => Some(*most_bytes),
        _ => None,
    }
}

fn part_of<FIQ: FeagiIndexQuantization>(error: &LoadGenomeError<FIQ>) -> &'static str {
    match error {
        LoadGenomeError::UnreachableRegion(_) => "brain region",
        LoadGenomeError::CorticalArea { .. } => "cortical area",
        LoadGenomeError::Mapping { .. } => "connection",
        LoadGenomeError::MemoryInput(_) => "memory input",
        LoadGenomeError::LearnedMapping(_) => "learned connection",
        LoadGenomeError::Modulators(_) => "modulators",
    }
}
