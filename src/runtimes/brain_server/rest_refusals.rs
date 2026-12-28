//! What the brain server's REST server refuses without asking a worker. The genome manager says on a signal where it is
//! with its brain. A request can still reach it just after a change, and it answers that safely itself

use crate::runtimes::brain_server::request_agents::{AgentInputRequestCategory, AgentRegistrationRequestCategory, RegisteredAgentsRequestCategory};
use crate::runtimes::brain_server::request_system::SystemRequestCategory;
use crate::runtimes::brain_server::request_network::NetworkRequestCategory;
use core::cell::{Cell, RefCell};
use crate::basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiRequestCategory;
use crate::basis::parallelism::feagi_signal::implementations::std_signal::FeagiSignalListenerStd;
use crate::basis::parallelism::feagi_signal::signal_traits::FeagiSignalListener;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::FeagiGenomeRequestCategory;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{GenomeFileRequestCategory, GenomeFileRequests};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::neuroplasticity::NeuroplasticityRequestCategory;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::ConnectomeRequests;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_upload::{GenomeUploadRequestCategory, GenomeUploadRequests};
use crate::feagi_interop::transport::rest::server::server_basis::RestRefusals;

pub(crate) const FILES_BUSY: &str = r#"{"error":"FilesBusy","message":"FEAGI is busy with other files. Try again in a moment. The brain is unchanged"}"#;
const LOADING: &str = r#"{"error":"GenomeLoading","message":"A brain is being loaded. Try again when it is done"}"#;
const NO_BRAIN: &str = r#"{"error":"NoGenome","message":"There is no brain. Load a brain"}"#;

pub(crate) struct BrainRefusals {
    changes: RefCell<FeagiSignalListenerStd<BrainAccess>>,
    access: Cell<BrainAccess>,
}

impl BrainRefusals {
    pub(crate) fn new(changes: FeagiSignalListenerStd<BrainAccess>) -> Self {
        Self { changes: RefCell::new(changes), access: Cell::new(BrainAccess::Replacing) }
    }

    /// As [`Self::without_brain`] for the call that says where brains are loaded, which is also taken without one
    pub(crate) fn without_brain_but_for_a_scope(&self, method: FeagiMessageEnum) -> Option<(u16, &'static str)> {
        self.without_brain(method).filter(|_| self.access.get() != BrainAccess::NoBrain)
    }

    /// What refuses a request that needs the brain
    pub(crate) fn without_brain(&self, method: FeagiMessageEnum) -> Option<(u16, &'static str)> {
        // A closed signal means the genome manager is gone. What it said last stays
        if let Ok(Some(access)) = self.changes.borrow_mut().try_take() {
            self.access.set(access);
        }
        match self.access.get() {
            BrainAccess::Running => None,
            // The old brain can still be read
            BrainAccess::Checking if method == FeagiMessageEnum::Read => None,
            BrainAccess::Checking | BrainAccess::Replacing => Some((409, LOADING)),
            BrainAccess::NoBrain => Some((409, NO_BRAIN)),
        }
    }
}

impl RestRefusals<GenomeFileRequestCategory> for BrainRefusals {
    // A file can take as long as the disk does
    fn when_crowded(&self) -> Option<(u16, &'static str)> {
        Some((503, FILES_BUSY))
    }

    fn refuse(&self, method: FeagiMessageEnum, request: &GenomeFileRequests) -> Option<(u16, &'static str)> {
        match request {
            GenomeFileRequests::ReadDownload(_)
            | GenomeFileRequests::ReadDownloadShared(_)
            | GenomeFileRequests::ReadDownloadRegion(_)
            | GenomeFileRequests::ReadDownloadGenomePlus(_)
            | GenomeFileRequests::ReadDownloadConnectome(_)
            | GenomeFileRequests::CreateSave(_) => {
                self.without_brain(method)
            }
            // Also taken when there is nothing left to drop
            GenomeFileRequests::CreateReset(_) => self.without_brain(method).filter(|_| self.access.get() != BrainAccess::NoBrain),
            // The name is known without a brain
            GenomeFileRequests::ReadFileName(_) | GenomeFileRequests::Nothing => None,
            // A load brings a brain, so it passes in every state
            GenomeFileRequests::CreateUploadBarebones(_)
            | GenomeFileRequests::CreateUploadEssential(_) => None,
        }
    }
}

// An upload that loads brings a brain, so it passes in every state
impl RestRefusals<GenomeUploadRequestCategory> for BrainRefusals {
    // A block is added to a running brain
    fn refuse(&self, method: FeagiMessageEnum, request: &GenomeUploadRequests) -> Option<(u16, &'static str)> {
        match request {
            GenomeUploadRequests::CreateAmalgamationByPayload(_)
            | GenomeUploadRequests::CreateAmalgamationByUpload(_)
            | GenomeUploadRequests::CreateAmalgamationByFilename(_) => self.without_brain(method),
            GenomeUploadRequests::CreateUpload(_) | GenomeUploadRequests::CreateUploadFile(_) | GenomeUploadRequests::Nothing => None,
        }
    }

    // A file can take as long as the disk does
    fn when_crowded(&self) -> Option<(u16, &'static str)> {
        Some((503, FILES_BUSY))
    }
}

impl RestRefusals<ConnectomeRequestCategory> for BrainRefusals {
    fn refuse(&self, method: FeagiMessageEnum, request: &ConnectomeRequests) -> Option<(u16, &'static str)> {
        match request {
            ConnectomeRequests::EditAgentAreasScope(_) => self.without_brain_but_for_a_scope(method),
            _ => self.without_brain(method),
        }
    }
}

/// For categories whose every request the genome manager answers with its brain
macro_rules! refuses_without_brain {
    ($($category:ty),+) => {
        $(impl RestRefusals<$category> for BrainRefusals {
            fn refuse(&self, method: FeagiMessageEnum, _request: &<$category as FeagiRequestCategory>::RequestEnum) -> Option<(u16, &'static str)> {
                self.without_brain(method)
            }
        })+
    };
}

refuses_without_brain!(
    AgentRequestCategory,
    BurstEngineRequestCategory,
    CorticalAreaRequestCategory,
    CorticalMappingRequestCategory,
    GenomeRequestCategory,
    ModulatorRequestCategory,
    MorphologyRequestCategory,
    RegionRequestCategory
);

/// For categories of which nothing is refused
macro_rules! refuses_nothing {
    ($($category:ty),+) => {
        $(impl RestRefusals<$category> for BrainRefusals {})+
    };
}

refuses_nothing!(
    NetworkRequestCategory,
    FeagiGenomeRequestCategory,
    NeuroplasticityRequestCategory,
    SystemRequestCategory,
    RegisteredAgentsRequestCategory,
    AgentInputRequestCategory,
    // Answered by the brain server itself, which says why it could not
    AgentRegistrationRequestCategory
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basis::parallelism::feagi_signal::implementations::std_signal::FeagiSignalStdBackend;
    use crate::basis::parallelism::feagi_signal::signal_traits::FeagiSignalNotifier;
    use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{
        ReadDownloadFeagiRequestMessage, ReadFileNameFeagiRequestMessage,
    };

    #[test]
    fn what_needs_a_brain_is_refused_while_a_genome_loads() {
        let (changes, listener) = FeagiSignalStdBackend::create_signal_pair();
        let refusals = BrainRefusals::new(listener);
        let download: GenomeFileRequests = ReadDownloadFeagiRequestMessage {}.into();
        let name: GenomeFileRequests = ReadFileNameFeagiRequestMessage {}.into();
        let file = |method, request| RestRefusals::<GenomeFileRequestCategory>::refuse(&refusals, method, request);
        let (read, create) = (FeagiMessageEnum::Read, FeagiMessageEnum::Create);

        // Before the genome manager has said anything
        assert_eq!(refusals.without_brain(read), Some((409, LOADING)));
        changes.notify(BrainAccess::Checking);
        assert_eq!((refusals.without_brain(read), refusals.without_brain(create)), (None, Some((409, LOADING))));
        assert_eq!(file(read, &download), None);
        changes.notify(BrainAccess::Replacing);
        assert_eq!(refusals.without_brain(read), Some((409, LOADING)));
        assert_eq!((file(read, &download), file(read, &name)), (Some((409, LOADING)), None));
        changes.notify(BrainAccess::NoBrain);
        assert_eq!(refusals.without_brain(create), Some((409, NO_BRAIN)));
        changes.notify(BrainAccess::Running);
        assert_eq!((refusals.without_brain(create), file(read, &download)), (None, None));
    }
}
