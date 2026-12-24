//! The calls that are answered here, as the genome has no such calls. The brain server worker answers them, beside its other work

use core::convert::Infallible;
use core::future::pending;

use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerRequesters;
use feagi_interop::transport::rest::server::server_basis::RestRefusals;

use super::area_edits::{answer, CorticalAreas, OldAreaEditRequestCategory, OldAreaEditRequests};
use crate::runtimes::brain_server::rest_refusals::BrainRefusals;

/// How many old edit calls can be queued on the brain server worker at once
const OLD_EDIT_QUEUE_LENGTH: usize = 8;

/// What the REST server sends these calls to. It stands before the genome manager's, as the paths are the same
pub(crate) type OldCallRequesters = FeagiCategoryRequester<OldAreaEditRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

/// What answers these calls. Each of them waits on the genome manager
pub(crate) struct OldCallsWork {
    pub(crate) old_edits: FeagiCategoryResponder<OldAreaEditRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    pub(crate) cortical_areas: CorticalAreas,
}

pub(crate) fn create_old_calls(genome: &GenomeManagerRequesters<FeagiRequestResponseChannelsAllocBackend>) -> (OldCallRequesters, OldCallsWork) {
    let (requester, old_edits) = OldAreaEditRequestCategory::spawn_alloc_requester_responser_pair(OLD_EDIT_QUEUE_LENGTH);
    (requester, OldCallsWork { old_edits, cortical_areas: genome.cortical_area.clone() })
}

pub(crate) fn old_call_configurables() -> &'static <OldAreaEditRequestCategory as FeagiRequestCategory>::Configurables {
    OldAreaEditRequestCategory::EMPTY_CONFIGURABLES.expect("the category of old edit calls declares no configurables")
}

/// As the genome's own edits
impl RestRefusals<OldAreaEditRequestCategory> for BrainRefusals {
    fn refuse(&self, method: FeagiMessageEnum, _request: &OldAreaEditRequests) -> Option<(u16, &'static str)> {
        self.without_brain(method)
    }
}

impl OldCallsWork {
    /// Answers the calls until the server stops. Each category has a loop of its own, which owns the responder, takes one request after
    /// another with `async_process_next` and then pends. It is not dropped before the worker stops, so no request is received and then
    /// dropped
    pub(crate) async fn answer(self) -> Infallible {
        let Self { old_edits, mut cortical_areas } = self;
        // Only a closed channel fails, and then nothing more comes
        while old_edits.async_process_next(async |request| answer(&mut cortical_areas, request).await).await.is_ok() {}
        pending().await
    }
}
