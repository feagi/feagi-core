//! The worker for genome files.
//!
//! Why there are two workers, and not only the genome manager. A save takes long: on the largest genome of the reference set
//! (opt-level 1) converting it to file bytes takes 25 ms, growing with the brain, and then comes writing and syncing to disk,
//! which a slow disk stalls for seconds. The genome manager answers every other request, one after the other, so a save in it
//! would hold up all of them for that long. It only copies the brain, between two edits, and this worker does the rest on a
//! thread of its own. A genome is copied at once (0.3 ms and 4.8 MB there). A Genome+ or connectome copy is read out of the
//! connectome, which takes some bursts, and other requests to the manager wait that long.
//!
//! An upload may carry something other than a genome file. What a server takes is set at compile time by the type it gives
//! the worker for `UploadCalls`, as `NeuronProcessorSingleEngineWorkerBuilder` is given its `Engine`

use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::AmalgamationPendingSummary;
use crate::feagi_genome::data::containers::brain_region::BrainRegionContainerUniversal;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::data::genomes::file::{kind_of_file_start, GenomeFileKind, GenomeFileSaveError, GENOME_FILE_HEADER_LENGTH};
use crate::feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::genome_worker::genome_load::{build, check, check_runnable, clear, BuiltInGenomes, GenomeSource, LoadStep, LoadStepRequester};
use crate::feagi_genome::genome_worker::genome_server::genome_copy::{GenomeCopyQuestion, GenomeCopyRequester};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{
    LeftOut, CreateResetFeagiRequestMessageError, CreateResetFeagiRequestMessageResponse,
    CreateSaveFeagiRequestMessage, CreateSaveFeagiRequestMessageResponse, ReadDownloadSharedFeagiRequestMessageResponse, CreateUploadBarebonesFeagiRequestMessageResponse,
    CreateUploadEssentialFeagiRequestMessageResponse,
    GenomeFileError, GenomeLoadError, GenomeFileRequestCategory, GenomeFileRequests,
    GenomeFileResponses, ReadDownloadFeagiRequestMessageResponse, ReadDownloadRegionFeagiRequestMessageResponse, ReadDownloadGenomePlusFeagiRequestMessageResponse, ReadDownloadConnectomeFeagiRequestMessageResponse, ReadFileNameFeagiRequestMessageResponse,
};
use core::cell::Cell;
use core::convert::Infallible;
use core::future::{poll_fn, Future};
use core::pin::pin;
use core::task::Poll;
use core::marker::PhantomData;
use crate::basis::feagi_error;
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::observability::component;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use crate::basis::parallelism::feagi_signal::implementations::std_signal::{FeagiSignalListenerStd, FeagiSignalNotifierStd};
use crate::basis::parallelism::feagi_signal::signal_traits::{FeagiSignalListener, FeagiSignalNotifier};
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use crate::basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use crate::feagi_connectome::connectome_burst::worker_commands::ConnectomeRequester;
use std::path::{Path, PathBuf};

type Channels = FeagiRequestResponseChannelsAllocBackend;
type FileResponder = FeagiCategoryResponder<GenomeFileRequestCategory, Channels>;
type UploadResponder<Uploads> = FeagiCategoryResponder<<Uploads as UploadCalls>::Category, Channels>;

/// The end of the name of a genome file
const GENOME_FILE_EXTENSION: &str = "genome";
/// Where `save` puts a genome without a path, below the data folder
const DEFAULT_SAVE_FOLDER: [&str; 2] = ["cache", ".genome"];
/// File requests and commands waiting for this worker
const REQUEST_QUEUE_CAPACITY: usize = 8;
const COMMAND_QUEUE_CAPACITY: usize = 1;

/// What loading a genome needs: the steps the genome manager takes for it, and the engine to build in
pub struct GenomeLoading<FIQ: FeagiIndexQuantization> {
    pub steps: LoadStepRequester<FIQ>,
    /// The manager signals that the old brain is gone
    pub old_brain_gone: FeagiSignalListenerStd<()>,
    /// Whether there is a brain, as the genome manager says it
    pub brain_access: FeagiSignalListenerStd<BrainAccess>,
    pub connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    pub built_in_genomes: BuiltInGenomes,
}

/// The calls that upload a brain, which the server names: their category, and how what they carry becomes a genome file
pub trait UploadCalls: 'static {
    type Category: FeagiRequestCategory;
    /// Which call it was, for the reply
    type Call;
    /// What the reply tells about the making of the genome file
    type Report;
    /// Why no genome file could be made
    type Refusal;

    /// Which call that adds a block it was, for the reply
    type AddCall;

    /// None for the empty request
    fn take(request: <Self::Category as FeagiRequestCategory>::RequestEnum) -> Option<Sent<Self::Call, Self::AddCall>>;

    /// The bytes of a genome file, of what was uploaded
    fn to_genome_file(bytes: Vec<u8>) -> Result<(Vec<u8>, Self::Report), Self::Refusal>;

    fn reply(call: Self::Call, result: Result<(Loaded, Self::Report), NotLoaded<Self::Refusal>>)
        -> <Self::Category as FeagiRequestCategory>::ResponseEnum;

    /// The reply to a call that adds a block, with the ID under which the block waits and, for an upload, its report
    fn reply_added(call: Self::AddCall, result: Result<(String, Option<Self::Report>), NotLoaded<Self::Refusal>>)
        -> <Self::Category as FeagiRequestCategory>::ResponseEnum;
}

/// What a call of the upload category asks for
pub enum Sent<Call, AddCall> {
    /// Load this in place of the running brain
    Load(Call, Upload),
    /// Let this wait, to be added to the running brain as a block
    Add(AddCall, GenomeSource),
}

/// What an upload carries
pub struct Upload {
    pub bytes: Vec<u8>,
    /// What the sender calls the file
    pub file_name: Option<String>,
    /// Where the brain is loaded. None leaves its agents as they are
    pub scope: Option<String>,
}

/// What a brain that was loaded holds
pub struct Loaded {
    pub cortical_area_count: u32,
    pub brain_region_count: u32,
    /// Agents dropped for having been registered in another scope
    pub agents_forgotten: u32,
    /// What the brain had that the file does not hold
    pub left_out: LeftOut,
}

/// Why an upload left no new brain
pub enum NotLoaded<Refusal> {
    /// No genome file could be made of it
    Upload(Refusal),
    Load(GenomeLoadError),
}

/// Starts the worker that answers the genome file category and the upload calls
pub struct GenomeFileWorkerBuilder<FIQ: FeagiIndexQuantization, Uploads: UploadCalls> {
    /// Where `save` without a path writes to, below `cache/.genome`. Without one, a path has to be named
    pub data_folder: Option<PathBuf>,
    /// Told true while a genome file is being written
    saving_signal: Option<FeagiSignalNotifierStd<bool>>,
    _types: PhantomData<fn() -> (FIQ, Uploads)>,
}

impl<FIQ: FeagiIndexQuantization, Uploads: UploadCalls> GenomeFileWorkerBuilder<FIQ, Uploads> {
    pub fn new(data_folder: Option<PathBuf>) -> Self {
        Self { data_folder, saving_signal: None, _types: PhantomData }
    }

    /// Also tells when a genome file is being written
    pub fn with_saving_signal(mut self, saving_signal: FeagiSignalNotifierStd<bool>) -> Self {
        self.saving_signal = Some(saving_signal);
        self
    }
}

impl<FIQ: FeagiIndexQuantization, Uploads: UploadCalls> FeagiWorkerBuilder<FeagiStdThreadSpawner> for GenomeFileWorkerBuilder<FIQ, Uploads>
where
    <Uploads::Category as FeagiRequestCategory>::RequestEnum: Send + Sync + 'static,
    <Uploads::Category as FeagiRequestCategory>::ResponseEnum: Send + Sync + 'static,
{
    type ChannelBackend = Channels;
    /// The responders from `spawn_related_channel_pairs`, and the requester of copies of the genome manager's genome
    type BuildInputs = (FileResponder, UploadResponder<Uploads>, GenomeCopyRequester<FIQ>, GenomeLoading<FIQ>);
    type BuildOutputs = ();
    type RequiredChannelPairs = (
        (FeagiCategoryRequester<GenomeFileRequestCategory, Channels>, FileResponder),
        (FeagiCategoryRequester<Uploads::Category, Channels>, UploadResponder<Uploads>),
    );
    type WorkerCommandHandler = GenomeFileCommandHandler;
    type WorkerStartError = FeagiWorkerSpawnError;

    fn build_worker(
        self,
        spawner: &FeagiStdThreadSpawner,
        inputs: Self::BuildInputs,
    ) -> Result<(FeagiWorker<FeagiStdThreadSpawner, Channels, (), ()>, Self::BuildOutputs), WorkerStartError<Self::WorkerStartError>> {
        let (responder, uploads, genome, loading) = inputs;
        let data_folder = self.data_folder;
        let saving_signal = self.saving_signal;
        let (requester, commands) = Channels::create_channels(COMMAND_QUEUE_CAPACITY);
        let handle = spawner
            .spawn_worker(move || run_genome_file_worker::<FIQ, Uploads>(commands, responder, uploads, genome, loading, data_folder, saving_signal))
            .map_err(WorkerStartError::WorkerError)?;
        Ok((FeagiWorker::new(requester, handle), ()))
    }

    fn spawn_related_channel_pairs(&self) -> Self::RequiredChannelPairs {
        (
            GenomeFileRequestCategory::spawn_alloc_requester_responser_pair(REQUEST_QUEUE_CAPACITY),
            <Uploads::Category as FeagiRequestCategory>::spawn_alloc_requester_responser_pair(REQUEST_QUEUE_CAPACITY),
        )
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
    loading: GenomeLoading<FIQ>,
    data_folder: Option<PathBuf>,
    saving_signal: Option<FeagiSignalNotifierStd<bool>>,
    /// Of the last upload or save, none before one
    file_name: Option<String>,
    /// What the genome manager said last
    access: BrainAccess,
}

async fn run_genome_file_worker<FIQ: FeagiIndexQuantization, Uploads: UploadCalls>(
    commands: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    responder: FileResponder,
    uploads: UploadResponder<Uploads>,
    genome: GenomeCopyRequester<FIQ>,
    loading: GenomeLoading<FIQ>,
    data_folder: Option<PathBuf>,
    saving_signal: Option<FeagiSignalNotifierStd<bool>>,
) {
    let mut commands = pin!(FeagiWorkerCommandRouter::new(GenomeFileCommandHandler, commands).run_until_stopped());
    // One request at a time, from either category: whichever takes one takes the files with it, and puts them back when it has
    // answered. Only that one is polled meanwhile, so the other doesn't take a request, and `Stop` waits for a running load
    let files = Cell::new(Some(GenomeFiles::<FIQ> { genome, loading, data_folder, saving_signal, file_name: None, access: BrainAccess::Replacing }));
    let at_work = Cell::new(None::<Category>);
    // Only `Stop`, or the end of the command channel, ends the worker. A worker that ends because nobody can send requests
    // any more can miss a `Stop` published while its command responder is dropped, and the sender then waits forever
    // (the TODO at the top of `feagi_worker.rs`)
    let mut file_requests = pin!(async {
        while responder
            .async_process_next(async |request: GenomeFileRequests| {
                let Some(mut taken) = files.take() else {
                    return Recyclable::new_for_recycler();
                };
                at_work.set(Some(Category::Files));
                let response = taken.answer(request).await;
                files.set(Some(taken));
                at_work.set(None);
                response
            })
            .await
            .is_ok()
        {
            // So that the other category and the commands get their turn
            yield_once().await;
        }
        core::future::pending::<()>().await;
    });
    let mut upload_requests = pin!(async {
        while uploads
            .async_process_next(async |request| {
                let Some(mut taken) = files.take() else {
                    return Recyclable::new_for_recycler();
                };
                at_work.set(Some(Category::Uploads));
                let response = taken.upload::<Uploads>(request).await;
                files.set(Some(taken));
                at_work.set(None);
                response
            })
            .await
            .is_ok()
        {
            yield_once().await;
        }
        core::future::pending::<()>().await;
    });
    // The worker waits for a command or a request, whichever comes first, and the channel that has one wakes it
    poll_fn(|context| {
        // Each at most once: one that takes its next request in the same round, after yielding, would leave the others out
        // for as long as its requests keep coming
        if !matches!(at_work.get(), Some(Category::Uploads)) {
            _ = file_requests.as_mut().poll(context);
        }
        if !matches!(at_work.get(), Some(Category::Files)) {
            _ = upload_requests.as_mut().poll(context);
        }
        if at_work.get().is_none() && commands.as_mut().poll(context).is_ready() {
            return Poll::Ready(());
        }
        Poll::Pending
    })
    .await;
}

/// The two categories the worker answers
#[derive(Clone, Copy)]
enum Category {
    Files,
    Uploads,
}

/// Lets the others be polled once before going on
async fn yield_once() {
    let mut yielded = false;
    poll_fn(|context| {
        if core::mem::replace(&mut yielded, true) {
            Poll::Ready(())
        } else {
            context.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}

impl<FIQ: FeagiIndexQuantization> GenomeFiles<FIQ> {
    /// None without a brain
    fn brain_file_name(&mut self) -> Option<String> {
        // A closed signal means the genome manager is gone. What it said last stays
        if let Ok(Some(access)) = self.loading.brain_access.try_take() {
            self.access = access;
        }
        match self.access {
            BrainAccess::NoBrain => None,
            BrainAccess::Running | BrainAccess::Checking | BrainAccess::Replacing => self.file_name.clone(),
        }
    }

    /// One region of the running genome as a genome file
    async fn region_file(&mut self, region: Option<String>) -> Result<Vec<u8>, GenomeFileError> {
        let region = region.filter(|region| !region.is_empty()).ok_or(GenomeFileError::RegionIdMissing)?;
        let region = BrainRegionID::try_from_uuid_str(&region).map_err(|_| GenomeFileError::UnknownRegion)?;
        let genome = self.running_genome().await?;
        file_bytes(genome.into_region(&region).map_err(|_| GenomeFileError::UnknownRegion)?)
    }

    async fn answer(&mut self, request: GenomeFileRequests) -> GenomeFileResponses {
        match request {
            GenomeFileRequests::ReadDownload(_) => GenomeFileResponses::ReadDownload(
                self.running_genome().await.and_then(file_bytes).map(|bytes| ReadDownloadFeagiRequestMessageResponse { bytes }),
            ),
            GenomeFileRequests::ReadDownloadShared(_) => GenomeFileResponses::ReadDownloadShared(
                self.running_genome()
                    .await
                    .and_then(|genome| file_bytes(genome.without_owners()))
                    .map(|bytes| ReadDownloadSharedFeagiRequestMessageResponse { bytes }),
            ),
            GenomeFileRequests::ReadDownloadRegion(request) => GenomeFileResponses::ReadDownloadRegion(
                self.region_file(request.region_id).await.map(|bytes| ReadDownloadRegionFeagiRequestMessageResponse { bytes }),
            ),
            GenomeFileRequests::ReadDownloadGenomePlus(_) => GenomeFileResponses::ReadDownloadGenomePlus(
                self.learned_file(GenomeFileKind::GenomePlus)
                    .await
                    .map(|(bytes, left_out)| ReadDownloadGenomePlusFeagiRequestMessageResponse { bytes, left_out }),
            ),
            GenomeFileRequests::ReadDownloadConnectome(_) => GenomeFileResponses::ReadDownloadConnectome(
                self.learned_file(GenomeFileKind::Connectome)
                    .await
                    .map(|(bytes, left_out)| ReadDownloadConnectomeFeagiRequestMessageResponse { bytes, left_out }),
            ),
            GenomeFileRequests::ReadFileName(_) => {
                GenomeFileResponses::ReadFileName(Ok(ReadFileNameFeagiRequestMessageResponse { genome_file_name: self.brain_file_name() }))
            }
            GenomeFileRequests::CreateReset(_) => GenomeFileResponses::CreateReset(self.reset().await),
            GenomeFileRequests::CreateSave(request) => GenomeFileResponses::CreateSave(self.save(request).await),
            GenomeFileRequests::CreateUploadBarebones(_) => GenomeFileResponses::CreateUploadBarebones(
                self.load_built_in(GenomeSource::Barebones).await.map(|loaded| CreateUploadBarebonesFeagiRequestMessageResponse {
                    cortical_area_count: loaded.cortical_area_count,
                    brain_region_count: loaded.brain_region_count,
                }),
            ),
            GenomeFileRequests::CreateUploadEssential(_) => GenomeFileResponses::CreateUploadEssential(
                self.load_built_in(GenomeSource::Essential).await.map(|loaded| CreateUploadEssentialFeagiRequestMessageResponse {
                    cortical_area_count: loaded.cortical_area_count,
                    brain_region_count: loaded.brain_region_count,
                }),
            ),
            GenomeFileRequests::Nothing => GenomeFileResponses::Nothing,
        }
    }

    /// The genome as the genome manager has it now
    async fn running_genome(&mut self) -> Result<GenomeStorageLite<FIQ>, GenomeFileError> {
        match self.running_copy(GenomeFileKind::Genome).await? {
            (GenomeStorageLiteOrFull::Lite(genome), _) => Ok(genome),
            (GenomeStorageLiteOrFull::Full(_), _) => Err(GenomeFileError::CannotReadBrain),
        }
    }

    /// The brain as the genome manager has it now, in the form of this kind of file
    async fn running_copy(&mut self, kind: GenomeFileKind) -> Result<(GenomeStorageLiteOrFull<FIQ>, LeftOut), GenomeFileError> {
        let (genome, left_out) = self
            .genome
            .make_request_in_place(
                |question: &mut GenomeCopyQuestion| question.0 = kind,
                |copy| (core::mem::replace(&mut copy.genome, Err(GenomeFileError::GenomeLoading)), copy.left_out),
            )
            .await
            .map_err(|_| GenomeFileError::EngineGone)?;
        Ok((genome?, left_out))
    }

    /// The bytes of a Genome+ or connectome file of the running brain, and what they leave out
    async fn learned_file(&mut self, kind: GenomeFileKind) -> Result<(Vec<u8>, LeftOut), GenomeFileError> {
        let (GenomeStorageLiteOrFull::Full(brain), left_out) = self.running_copy(kind).await? else {
            return Err(GenomeFileError::CannotReadBrain);
        };
        let bytes = brain.to_learned_file_bytes(kind).map_err(cannot_save)?;
        Ok((bytes, left_out))
    }

    async fn upload<Uploads: UploadCalls>(
        &mut self,
        request: <Uploads::Category as FeagiRequestCategory>::RequestEnum,
    ) -> <Uploads::Category as FeagiRequestCategory>::ResponseEnum {
        match Uploads::take(request) {
            Some(Sent::Load(call, Upload { bytes, file_name, scope })) => {
                let read = || Uploads::to_genome_file(bytes).map(|(bytes, report)| (GenomeSource::Upload(bytes), report));
                Uploads::reply(call, self.load(read, file_name, scope).await)
            }
            Some(Sent::Add(call, source)) => {
                let source = match source {
                    GenomeSource::Upload(bytes) => Uploads::to_genome_file(bytes)
                        .map(|(bytes, report)| (GenomeSource::Upload(bytes), Some(report)))
                        .map_err(NotLoaded::Upload),
                    built_in => Ok((built_in, None)),
                };
                let result = match source {
                    Ok((source, report)) => self.queue(source).await.map(|id| (id, report)).map_err(NotLoaded::Load),
                    Err(refused) => Err(refused),
                };
                Uploads::reply_added(call, result)
            }
            None => Recyclable::new_for_recycler(),
        }
    }

    async fn load_built_in(&mut self, source: GenomeSource) -> Result<Loaded, GenomeLoadError> {
        match self.load(|| Ok::<_, Infallible>((source, ())), None, None).await {
            Ok((loaded, ())) => Ok(loaded),
            Err(NotLoaded::Load(error)) => Err(error),
            Err(NotLoaded::Upload(never)) => match never {},
        }
    }

    /// Reads and checks the genome while the old brain runs, then has the manager drop it, and builds the new one
    async fn load<Report, Refusal>(
        &mut self,
        read: impl FnOnce() -> Result<(GenomeSource, Report), Refusal>,
        file_name: Option<String>,
        scope: Option<String>,
    ) -> Result<(Loaded, Report), NotLoaded<Refusal>> {
        self.step(LoadStep::Start).await.map_err(NotLoaded::Load)?;
        let checked = read().map_err(NotLoaded::Upload).and_then(|(source, report)| {
            let checked = check::<FIQ>(source, &self.loading.built_in_genomes).map_err(NotLoaded::Load)?;
            check_runnable(&checked.genome).map_err(NotLoaded::Load)?;
            Ok((checked, report))
        });
        let (checked, report) = match checked {
            Ok(checked) => checked,
            Err(refused) => {
                self.step(LoadStep::Refused).await.map_err(NotLoaded::Load)?;
                return Err(refused);
            }
        };
        let scope = scope.map(|scope| scope.trim().to_string()).filter(|scope| !scope.is_empty());
        self.step(LoadStep::Scope(scope)).await.map_err(NotLoaded::Load)?;
        let agents_forgotten = self.replace_brain(checked.genome).await.map_err(NotLoaded::Load)?;
        let loaded = Loaded {
            cortical_area_count: checked.cortical_areas,
            brain_region_count: checked.brain_regions,
            agents_forgotten,
            left_out: checked.left_out,
        };
        self.file_name = file_name;
        Ok((loaded, report))
    }

    async fn replace_brain(&mut self, genome: GenomeStorageLiteOrFull<FIQ>) -> Result<u32, GenomeLoadError> {
        self.drop_brain().await?;
        match build(genome, self.loading.connectome.clone()).await {
            Ok(designer) => self.step(LoadStep::Built(Some(designer))).await,
            Err(error) => {
                self.step(LoadStep::Built(None)).await?;
                Err(error)
            }
        }
    }

    /// Has the genome manager drop the brain, and waits until it is gone
    async fn drop_brain(&mut self) -> Result<(), GenomeLoadError> {
        self.step(LoadStep::Replace).await?;
        self.loading.old_brain_gone.wait().await.map_err(|_| GenomeLoadError::EngineGone)
    }

    /// The first half of a load: the old brain is dropped and the engine cleared, and nothing is built
    async fn reset(&mut self) -> Result<CreateResetFeagiRequestMessageResponse, CreateResetFeagiRequestMessageError> {
        // The one thing that can go wrong here is that the engine or the genome manager doesn't answer
        let gone = |_: GenomeLoadError| CreateResetFeagiRequestMessageError::EngineGone;
        self.step(LoadStep::Start).await.map_err(gone)?;
        self.drop_brain().await.map_err(gone)?;
        if !clear(&mut self.loading.connectome).await {
            feagi_error!(component::GENOME, "The engine did not drop its connectome for a reset");
            self.step(LoadStep::Built(None)).await.map_err(gone)?;
            return Err(CreateResetFeagiRequestMessageError::EngineGone);
        }
        self.step(LoadStep::Reset).await.map_err(gone)?;
        Ok(CreateResetFeagiRequestMessageResponse { message: "The brain was reset. There is no brain now. Load a brain".to_string() })
    }

    /// Reads and checks a genome as for a load, and has the manager let it wait. The brain isn't touched
    async fn queue(&mut self, source: GenomeSource) -> Result<String, GenomeLoadError> {
        let connectome = matches!(&source, GenomeSource::Upload(bytes) if kind_of_file_start(bytes) == Some(GenomeFileKind::Connectome));
        // A block is a design, without what a brain learned
        let genome = match check::<FIQ>(source, &self.loading.built_in_genomes)?.genome {
            GenomeStorageLiteOrFull::Lite(genome) => genome,
            GenomeStorageLiteOrFull::Full(_) if connectome => return Err(GenomeLoadError::IsAConnectome),
            GenomeStorageLiteOrFull::Full(_) => return Err(GenomeLoadError::IsAGenomePlus),
        };
        let region = BrainRegionID::new_now();
        let summary = AmalgamationPendingSummary {
            amalgamation_id: region.to_uuid_string(),
            genome_title: genome.get_root_brain_region().get_metadata().name.clone(),
            port_sizes: genome.port_sizes(),
        };
        let amalgamation_id = summary.amalgamation_id.clone();
        self.step(LoadStep::Queue(summary, region, genome)).await?;
        Ok(amalgamation_id)
    }

    async fn step(&mut self, step: LoadStep<FIQ>) -> Result<u32, GenomeLoadError> {
        self.loading
            .steps
            .make_request_in_place(|slot| *slot = step, |done| done.0)
            .await
            .map_err(|_| GenomeLoadError::EngineGone)?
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
        let written = file_bytes(genome).and_then(|bytes| write_genome_file(&target, &bytes, request.overwrite.unwrap_or(false)));
        self.tell_saving(false);
        written?;
        self.file_name = target.file_name().map(|name| name.to_string_lossy().into_owned());
        Ok(CreateSaveFeagiRequestMessageResponse { message: "Genome saved".to_string(), file_path: target.display().to_string() })
    }
}

/// The bytes of a genome file
fn file_bytes<FIQ: FeagiIndexQuantization>(genome: GenomeStorageLite<FIQ>) -> Result<Vec<u8>, GenomeFileError> {
    GenomeStorageLiteOrFull::Lite(genome).to_file_bytes().map_err(cannot_save)
}

fn cannot_save(error: GenomeFileSaveError) -> GenomeFileError {
    feagi_error!(component::GENOME, "The genome can't be saved. {error}");
    GenomeFileError::CannotSave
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

/// Writes `bytes` to a file beside `target`, then gives it that name, so that there is never half a file. Only a genome file
/// is overwritten, and one with what a brain learned only if `overwrite` says so
fn write_genome_file(target: &Path, bytes: &[u8], overwrite: bool) -> Result<(), GenomeFileError> {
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
                .take(GENOME_FILE_HEADER_LENGTH as u64)
                .read_to_end(&mut start)
                .map_err(cannot_write)?;
            match kind_of_file_start(&start) {
                None => return Err(GenomeFileError::WouldOverwriteAnotherFile),
                Some(GenomeFileKind::GenomePlus | GenomeFileKind::Connectome) if !overwrite => return Err(GenomeFileError::WouldOverwriteLearnedBrain),
                Some(_) => {}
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
