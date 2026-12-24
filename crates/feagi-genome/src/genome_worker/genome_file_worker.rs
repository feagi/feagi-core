//! The worker for genome files.
//!
//! Why there are two workers, and not only the genome manager. A save takes long: on the largest genome of the reference set
//! (opt-level 1) converting it to file bytes takes 25 ms, growing with the brain, and then comes writing and syncing to disk,
//! which a slow disk stalls for seconds. The genome manager answers every other request, one after the other, so a save in it
//! would hold up all of them for that long. It only copies the genome (0.3 ms and 4.8 MB there), between two edits, and this
//! worker does the rest on a thread of its own

use crate::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::genome_worker::genome_server::brain_access::BrainAccess;
use crate::genome_worker::genome_server::genome_copy::{GenomeCopyQuestion, GenomeCopyRequester};
use crate::genome_worker::genome_server::requests::categories::genome_file::{
    CreateSaveFeagiRequestMessage, CreateSaveFeagiRequestMessageResponse, GenomeFileError, GenomeFileRequestCategory, GenomeFileRequests,
    GenomeFileResponses, ReadDownloadFeagiRequestMessageResponse, ReadFileNameFeagiRequestMessageResponse,
};
use core::future::{poll_fn, Future};
use core::marker::PhantomData;
use core::pin::pin;
use core::task::Poll;
use feagi_basis::feagi_error;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::observability::component;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use feagi_basis::parallelism::feagi_signal::implementations::std_signal::FeagiSignalNotifierStd;
use feagi_basis::parallelism::feagi_signal::signal_traits::FeagiSignalNotifier;
use feagi_basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use feagi_basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::path::{Path, PathBuf};

type Channels = FeagiRequestResponseChannelsAllocBackend;
type FileResponder = FeagiCategoryResponder<GenomeFileRequestCategory, Channels>;

/// The end of the name of a genome file
const GENOME_FILE_EXTENSION: &str = "genome";
/// Where `save` puts a genome without a path, below the data folder
const DEFAULT_SAVE_FOLDER: [&str; 2] = ["cache", ".genome"];
/// File requests and commands waiting for this worker
const REQUEST_QUEUE_CAPACITY: usize = 8;
const COMMAND_QUEUE_CAPACITY: usize = 1;

/// Starts the worker that answers the genome file category
pub struct GenomeFileWorkerBuilder<FIQ: FeagiIndexQuantization> {
    /// Where `save` without a path writes to, below `cache/.genome`. Without one, a path has to be named
    pub data_folder: Option<PathBuf>,
    /// Told true while a genome file is being written
    saving_signal: Option<FeagiSignalNotifierStd<bool>>,
    _quantization: PhantomData<fn() -> FIQ>,
}

impl<FIQ: FeagiIndexQuantization> GenomeFileWorkerBuilder<FIQ> {
    pub fn new(data_folder: Option<PathBuf>) -> Self {
        Self { data_folder, saving_signal: None, _quantization: PhantomData }
    }

    /// Also tells when a genome file is being written
    pub fn with_saving_signal(mut self, saving_signal: FeagiSignalNotifierStd<bool>) -> Self {
        self.saving_signal = Some(saving_signal);
        self
    }
}

impl<FIQ: FeagiIndexQuantization> FeagiWorkerBuilder<FeagiStdThreadSpawner> for GenomeFileWorkerBuilder<FIQ> {
    type ChannelBackend = Channels;
    /// The responder from `spawn_related_channel_pairs`, and the requester of copies of the genome manager's genome
    type BuildInputs = (FileResponder, GenomeCopyRequester<FIQ>);
    type BuildOutputs = ();
    type RequiredChannelPairs = (FeagiCategoryRequester<GenomeFileRequestCategory, Channels>, FileResponder);
    type WorkerCommandHandler = GenomeFileCommandHandler;
    type WorkerStartError = FeagiWorkerSpawnError;

    fn build_worker(
        self,
        spawner: &FeagiStdThreadSpawner,
        inputs: Self::BuildInputs,
    ) -> Result<(FeagiWorker<FeagiStdThreadSpawner, Channels, (), ()>, Self::BuildOutputs), WorkerStartError<Self::WorkerStartError>> {
        let (responder, genome) = inputs;
        let data_folder = self.data_folder;
        let saving_signal = self.saving_signal;
        let (requester, commands) = Channels::create_channels(COMMAND_QUEUE_CAPACITY);
        let handle = spawner
            .spawn_worker(move || run_genome_file_worker::<FIQ>(commands, responder, genome, data_folder, saving_signal))
            .map_err(WorkerStartError::WorkerError)?;
        Ok((FeagiWorker::new(requester, handle), ()))
    }

    fn spawn_related_channel_pairs(&self) -> Self::RequiredChannelPairs {
        GenomeFileRequestCategory::spawn_alloc_requester_responser_pair(REQUEST_QUEUE_CAPACITY)
    }
}

/// Answers commands sent to the file worker. Only `Stop` is used, which needs no cleanup
pub struct GenomeFileCommandHandler;

impl FeagiWorkerCommandProcessor for GenomeFileCommandHandler {
    type CustomRequest = ();
    type CustomResponse = ();

    async fn on_custom(&mut self, _request: ()) {}
}

/// What the worker keeps between requests
struct GenomeFiles<FIQ: FeagiIndexQuantization> {
    genome: GenomeCopyRequester<FIQ>,
    data_folder: Option<PathBuf>,
    saving_signal: Option<FeagiSignalNotifierStd<bool>>,
    /// Of the last save
    file_name: String,
}

async fn run_genome_file_worker<FIQ: FeagiIndexQuantization>(
    commands: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    responder: FileResponder,
    genome: GenomeCopyRequester<FIQ>,
    data_folder: Option<PathBuf>,
    saving_signal: Option<FeagiSignalNotifierStd<bool>>,
) {
    let mut commands = pin!(FeagiWorkerCommandRouter::new(GenomeFileCommandHandler, commands).run_until_stopped());
    let mut files = GenomeFiles::<FIQ> { genome, data_folder, saving_signal, file_name: String::new() };
    let mut requests = pin!(async {
        while responder.async_process_next(async |request: GenomeFileRequests| files.answer(request).await).await.is_ok() {}
        // Only `Stop`, or the end of the command channel, ends the worker. A worker that ends because nobody can send requests
        // any more can miss a `Stop` published while its command responder is dropped, and the sender then waits forever
        // (the TODO at the top of `feagi_worker.rs`)
        core::future::pending::<()>().await;
    });
    // The worker waits for a command or a request, whichever comes first, and the channel that has one wakes it
    poll_fn(|context| {
        if commands.as_mut().poll(context).is_ready() || requests.as_mut().poll(context).is_ready() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

impl<FIQ: FeagiIndexQuantization> GenomeFiles<FIQ> {
    async fn answer(&mut self, request: GenomeFileRequests) -> GenomeFileResponses {
        match request {
            GenomeFileRequests::ReadDownload(_) => GenomeFileResponses::ReadDownload(
                self.running_genome().await.and_then(file_bytes).map(|bytes| ReadDownloadFeagiRequestMessageResponse { bytes }),
            ),
            GenomeFileRequests::ReadFileName(_) => {
                GenomeFileResponses::ReadFileName(Ok(ReadFileNameFeagiRequestMessageResponse { genome_file_name: self.file_name.clone() }))
            }
            GenomeFileRequests::CreateSave(request) => GenomeFileResponses::CreateSave(self.save(request).await),
            GenomeFileRequests::Nothing => GenomeFileResponses::Nothing,
        }
    }

    /// The genome as the genome manager has it now
    async fn running_genome(&mut self) -> Result<GenomeStorageLite<FIQ>, GenomeFileError> {
        self.genome
            .make_request_in_place(|_: &mut GenomeCopyQuestion| {}, |copy| core::mem::replace(&mut copy.genome, Err(BrainAccess::Replacing)))
            .await
            .map_err(|_| GenomeFileError::EngineGone)?
            .map_err(|state| match state {
                BrainAccess::NoBrain => GenomeFileError::NoGenome,
                BrainAccess::Running | BrainAccess::Checking | BrainAccess::Replacing => GenomeFileError::GenomeLoading,
            })
    }

    fn tell_saving(&self, is_saving: bool) {
        if let Some(signal) = &self.saving_signal {
            signal.notify(is_saving);
        }
    }

    async fn save(&mut self, request: CreateSaveFeagiRequestMessage) -> Result<CreateSaveFeagiRequestMessageResponse, GenomeFileError> {
        let target = save_target(request.file_path.as_deref(), self.data_folder.as_deref())?;
        let mut genome = self.running_genome().await?;
        if let Some(title) = request.genome_title {
            genome.set_title(title);
        }
        self.tell_saving(true);
        let written = file_bytes(genome).and_then(|bytes| write_genome_file(&target, &bytes));
        self.tell_saving(false);
        written?;
        self.file_name = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(CreateSaveFeagiRequestMessageResponse { message: "Genome saved".to_string(), file_path: target.display().to_string() })
    }
}

/// The bytes of a genome file
fn file_bytes<FIQ: FeagiIndexQuantization>(genome: GenomeStorageLite<FIQ>) -> Result<Vec<u8>, GenomeFileError> {
    GenomeStorageLiteOrFull::Lite(genome).to_file_bytes().map_err(|error| {
        feagi_error!(component::GENOME, "The genome can't be saved. {error}");
        GenomeFileError::CannotSave
    })
}

/// Where `save` writes, if the name is allowed
fn save_target(file_path: Option<&str>, data_folder: Option<&Path>) -> Result<PathBuf, GenomeFileError> {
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
fn write_genome_file(target: &Path, bytes: &[u8]) -> Result<(), GenomeFileError> {
    use std::io::{ErrorKind, Read, Write};
    let cannot_write = |error: std::io::Error| {
        feagi_error!(component::GENOME, "The genome file can't be written to {}. {error}", target.display());
        GenomeFileError::CannotWriteFile
    };

    // Looked at before it is opened: opening a pipe or a device can wait forever, and this worker with it
    match std::fs::metadata(target) {
        Ok(existing) if !existing.is_file() => return Err(GenomeFileError::WouldOverwriteAnotherFile),
        Ok(_) => {
            let mut start = Vec::new();
            std::fs::File::open(target)
                .map_err(cannot_write)?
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
    // One worker writes, one file at a time, so the process keeps the name apart from those of others
    let temporary = folder.join(format!(".genome-{}.part", std::process::id()));
    let _ = std::fs::remove_file(&temporary);
    let written = std::fs::File::create_new(&temporary)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&temporary, target));
    written.map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        cannot_write(error)
    })
}
