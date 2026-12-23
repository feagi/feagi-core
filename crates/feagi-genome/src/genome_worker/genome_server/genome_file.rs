//! Loading and saving whole genomes. Not a request category: a file is large, its answer can come late, and several of them can be
//! open at once. So each question carries the sender of its own answer

use crate::basis::brain_region::BrainRegionID;
use crate::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::genome_worker::genome_server::genome_load::{GenomeLoadError, GenomeLoaded, GenomeSource};
use feagi_basis::feagi_error;
use feagi_basis::observability::component;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// The end of the name of a genome file
pub const GENOME_FILE_EXTENSION: &str = "genome";
/// Where `save` puts a genome without a path, below the data folder
const DEFAULT_SAVE_FOLDER: [&str; 2] = ["cache", ".genome"];

/// What can be asked
pub enum GenomeFileRequest {
    /// Loads a genome in place of the running one
    Load {
        source: GenomeSource,
        /// What the sender calls the file
        file_name: Option<String>,
    },
    /// Lets a genome wait, to be added to the running brain as a block
    Queue { source: GenomeSource },
    /// The running genome as a genome file
    Give,
    /// One region of the running genome as a genome file
    GiveRegion { region: BrainRegionID },
    /// Writes the running genome to FEAGI's disk
    Save {
        /// Without one, a new file in the data folder
        file_path: Option<String>,
        /// Goes into the saved copy
        genome_title: Option<String>,
        genome_id: Option<String>,
    },
}

pub enum GenomeFileAnswer {
    Loaded(GenomeLoaded),
    NotLoaded(GenomeLoadError),
    File(Vec<u8>),
    Queued { amalgamation_id: String },
    Saved { file_path: String },
    Failed(GenomeFileError),
}

/// Why a question wasn't carried out. In all but `EngineGone` the brain is as it was
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenomeFileError {
    /// The engine or the genome manager doesn't answer any more
    EngineGone,
    /// A connection couldn't be written so that a load would rebuild it
    CannotSave,
    CannotWriteFile,
    FileNameNotAllowed,
    WouldOverwriteAnotherFile,
    NoDataFolder,
    /// A new genome file holds no genome ID
    GenomeIdNotSupported,
    /// A load failed, and there is no brain
    NoGenome,
    /// The brain is being replaced
    GenomeLoading,
    RegionIdMissing,
    UnknownRegion,
    /// A block waits already
    AmalgamationPending,
}

pub struct GenomeFileQuestion {
    pub request: GenomeFileRequest,
    reply: mpsc::SyncSender<GenomeFileAnswer>,
}

impl GenomeFileQuestion {
    pub(crate) fn into_parts(self) -> (GenomeFileRequest, GenomeFileReply) {
        (self.request, GenomeFileReply(self.reply))
    }
}

/// Where the answer of one question goes
pub(crate) struct GenomeFileReply(mpsc::SyncSender<GenomeFileAnswer>);

impl GenomeFileReply {
    pub(crate) fn send(self, answer: GenomeFileAnswer) {
        // Fails only if whoever asked is gone
        let _ = self.0.send(answer);
    }
}

/// Asks the genome manager about genome files. Each clone can be used from its own thread
#[derive(Clone)]
pub struct GenomeFileRequester(mpsc::Sender<GenomeFileQuestion>);

impl GenomeFileRequester {
    /// Asks and waits for the answer
    pub fn ask(&self, request: GenomeFileRequest) -> GenomeFileAnswer {
        let (reply, answer) = mpsc::sync_channel(1);
        if self.0.send(GenomeFileQuestion { request, reply }).is_err() {
            return GenomeFileAnswer::Failed(GenomeFileError::EngineGone);
        }
        answer.recv().unwrap_or(GenomeFileAnswer::Failed(GenomeFileError::EngineGone))
    }
}

/// Held by the genome manager
pub struct GenomeFileResponder {
    pub(crate) questions: mpsc::Receiver<GenomeFileQuestion>,
    /// Where `save` without a path writes to
    pub(crate) data_folder: Option<PathBuf>,
}

impl GenomeFileResponder {
    pub fn with_data_folder(mut self, data_folder: PathBuf) -> Self {
        self.data_folder = Some(data_folder);
        self
    }
}

pub fn create_genome_file_channel() -> (GenomeFileRequester, GenomeFileResponder) {
    let (questions, received) = mpsc::channel();
    (
        GenomeFileRequester(questions),
        GenomeFileResponder {
            questions: received,
            data_folder: None,
        },
    )
}

/// The bytes of a genome file
pub(crate) fn file_bytes<FIQ: FeagiIndexQuantization>(genome: GenomeStorageLite<FIQ>) -> Result<Vec<u8>, GenomeFileError> {
    GenomeStorageLiteOrFull::Lite(genome).to_file_bytes().map_err(|error| {
        feagi_error!(component::GENOME, "The genome can't be saved. {error}");
        GenomeFileError::CannotSave
    })
}

/// Where `save` writes, if the name is allowed
pub(crate) fn save_target(file_path: Option<&str>, data_folder: Option<&Path>) -> Result<PathBuf, GenomeFileError> {
    let path = match file_path {
        Some(path) => PathBuf::from(path),
        None => {
            let mut path = data_folder.ok_or(GenomeFileError::NoDataFolder)?.to_path_buf();
            path.extend(DEFAULT_SAVE_FOLDER);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            path.push(format!("saved_genome_{}.{GENOME_FILE_EXTENSION}", now.as_millis()));
            path
        }
    };
    if path.extension().is_none_or(|extension| extension != GENOME_FILE_EXTENSION) {
        return Err(GenomeFileError::FileNameNotAllowed);
    }
    Ok(path)
}

/// Writes `bytes` to a file beside `target`, then gives it that name, so that there is never half a file. Only a new genome file
/// is overwritten
pub(crate) fn write_genome_file(target: &Path, bytes: &[u8]) -> Result<(), GenomeFileError> {
    use std::io::{ErrorKind, Read, Write};
    let cannot_write = |error: std::io::Error| {
        feagi_error!(component::GENOME, "The genome file can't be written to {}. {error}", target.display());
        GenomeFileError::CannotWriteFile
    };

    match std::fs::File::open(target) {
        Ok(existing) => {
            if existing.metadata().map_err(cannot_write)?.is_dir() {
                return Err(GenomeFileError::WouldOverwriteAnotherFile);
            }
            let mut start = Vec::new();
            existing
                .take(crate::data::genomes::file::GENOME_FILE_MARKER.len() as u64)
                .read_to_end(&mut start)
                .map_err(cannot_write)?;
            if start != crate::data::genomes::file::GENOME_FILE_MARKER {
                return Err(GenomeFileError::WouldOverwriteAnotherFile);
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(cannot_write(error)),
    }

    let folder = target.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder).map_err(cannot_write)?;
    // Of its own for every write, as two saves can be open at once
    static WRITTEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let number = WRITTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = folder.join(format!(".genome-{}-{number}.part", std::process::id()));
    let written = std::fs::File::create_new(&temporary)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&temporary, target));
    written.map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        cannot_write(error)
    })
}
