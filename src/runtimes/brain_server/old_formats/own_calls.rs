//! The calls that are answered here, as the genome has no such calls, or doesn't know the names in them. The brain server worker answers
//! them, beside its other work

use core::cell::Cell;
use core::convert::Infallible;
use core::future::{pending, poll_fn, Future};
use core::pin::{pin, Pin};
use core::task::Poll;

use crate::basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::{CorticalMappingRequestCategory, MorphologyRequestCategory};
use crate::feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerRequesters;
use crate::feagi_interop::transport::rest::server::server_basis::RestRefusals;

use super::agent_plates::{answer_plates, AgentPlateRequestCategory, AgentPlateRequests, Connectome};
use super::area_edits::{answer, CorticalAreas, OldAreaEditRequestCategory, OldAreaEditRequests};
use super::old_rule_names::{answer_mapping, answer_rule, Mappings, Rules};
use super::repeated_changes::{answer_change, Genome, RepeatedChangeRequestCategory, RepeatedChangeRequests};
use crate::runtimes::brain_server::rest_refusals::BrainRefusals;

/// How many calls of a category can be queued on the brain server worker at once, as on the genome manager
const QUEUE_LENGTH: usize = 8;

type Channels = FeagiRequestResponseChannelsAllocBackend;

/// What the REST server sends these calls to. It stands before the genome manager's, as the paths are the same
pub(crate) type OldCallRequesters = (
    FeagiCategoryRequester<OldAreaEditRequestCategory, Channels>,
    FeagiCategoryRequester<CorticalMappingRequestCategory, Channels>,
    FeagiCategoryRequester<MorphologyRequestCategory, Channels>,
    FeagiCategoryRequester<RepeatedChangeRequestCategory, Channels>,
    FeagiCategoryRequester<AgentPlateRequestCategory, Channels>,
);

/// What answers these calls. Each of them waits on the genome manager
pub(crate) struct OldCallsWork {
    old_edits: FeagiCategoryResponder<OldAreaEditRequestCategory, Channels>,
    mapping_calls: FeagiCategoryResponder<CorticalMappingRequestCategory, Channels>,
    rule_calls: FeagiCategoryResponder<MorphologyRequestCategory, Channels>,
    change_calls: FeagiCategoryResponder<RepeatedChangeRequestCategory, Channels>,
    plate_calls: FeagiCategoryResponder<AgentPlateRequestCategory, Channels>,
    connectome: Connectome,
    cortical_areas: CorticalAreas,
    mappings: Mappings,
    rules: Rules,
    genome: Genome,
}

pub(crate) fn create_old_calls(genome: &GenomeManagerRequesters<Channels>) -> (OldCallRequesters, OldCallsWork) {
    create_old_calls_to(genome.cortical_area.clone(), genome.cortical_mapping.clone(), genome.morphology.clone(), genome.genome.clone(), genome.connectome.clone())
}

/// As [`create_old_calls`], with only what the calls are sent on to
pub(crate) fn create_old_calls_to(
    cortical_areas: CorticalAreas,
    mappings: Mappings,
    rules: Rules,
    genome: Genome,
    connectome: Connectome,
) -> (OldCallRequesters, OldCallsWork) {
    let (edit_requester, old_edits) = OldAreaEditRequestCategory::spawn_alloc_requester_responser_pair(QUEUE_LENGTH);
    let (mapping_requester, mapping_calls) = CorticalMappingRequestCategory::spawn_alloc_requester_responser_pair(QUEUE_LENGTH);
    let (rule_requester, rule_calls) = MorphologyRequestCategory::spawn_alloc_requester_responser_pair(QUEUE_LENGTH);
    let (change_requester, change_calls) = RepeatedChangeRequestCategory::spawn_alloc_requester_responser_pair(QUEUE_LENGTH);
    let (plate_requester, plate_calls) = AgentPlateRequestCategory::spawn_alloc_requester_responser_pair(QUEUE_LENGTH);
    let work = OldCallsWork { old_edits, mapping_calls, rule_calls, change_calls, plate_calls, connectome, cortical_areas, mappings, rules, genome };
    ((edit_requester, mapping_requester, rule_requester, change_requester, plate_requester), work)
}

#[allow(clippy::type_complexity)]
pub(crate) fn old_call_configurables() -> (
    &'static <OldAreaEditRequestCategory as FeagiRequestCategory>::Configurables,
    &'static <CorticalMappingRequestCategory as FeagiRequestCategory>::Configurables,
    &'static <MorphologyRequestCategory as FeagiRequestCategory>::Configurables,
    &'static <RepeatedChangeRequestCategory as FeagiRequestCategory>::Configurables,
    &'static <AgentPlateRequestCategory as FeagiRequestCategory>::Configurables,
) {
    (
        OldAreaEditRequestCategory::EMPTY_CONFIGURABLES.expect("the category of old edit calls declares no configurables"),
        CorticalMappingRequestCategory::EMPTY_CONFIGURABLES.expect("the category of mappings declares no configurables"),
        MorphologyRequestCategory::EMPTY_CONFIGURABLES.expect("the category of morphologies declares no configurables"),
        RepeatedChangeRequestCategory::EMPTY_CONFIGURABLES.expect("the category of repeated changes declares no configurables"),
        AgentPlateRequestCategory::EMPTY_CONFIGURABLES.expect("the category of agent plates declares no configurables"),
    )
}

/// As the genome's own edits
impl RestRefusals<OldAreaEditRequestCategory> for BrainRefusals {
    fn refuse(&self, method: FeagiMessageEnum, _request: &OldAreaEditRequests) -> Option<(u16, &'static str)> {
        self.without_brain(method)
    }
}

impl RestRefusals<RepeatedChangeRequestCategory> for BrainRefusals {
    fn refuse(&self, method: FeagiMessageEnum, _request: &RepeatedChangeRequests) -> Option<(u16, &'static str)> {
        self.without_brain(method)
    }
}

impl RestRefusals<AgentPlateRequestCategory> for BrainRefusals {
    fn refuse(&self, method: FeagiMessageEnum, request: &AgentPlateRequests) -> Option<(u16, &'static str)> {
        match request {
            AgentPlateRequests::EditIoPlateScope(_) => self.without_brain_but_for_a_scope(method),
            _ => self.without_brain(method),
        }
    }
}

impl OldCallsWork {
    /// Answers the calls until the server stops. Each category has a loop of its own, which owns the responder and takes one request
    /// after another with `async_process_next`. It is dropped before the worker stops only if the genome's worker is gone
    pub(crate) async fn answer(self) -> Infallible {
        let Self { old_edits, mapping_calls, rule_calls, change_calls, plate_calls, mut connectome, cortical_areas, mut mappings, rules, mut genome } =
            self;
        let (mut edited_areas, mut mapped_areas, mut changed_areas) = (cortical_areas.clone(), cortical_areas.clone(), cortical_areas);
        let (mut mapping_rules, mut changed_rules, mut rules) = (rules.clone(), rules.clone(), rules);
        // Only a closed channel fails, and then nothing more comes
        let edits = pin!(async {
            while old_edits.async_process_next(async |request| answer(&mut edited_areas, request).await).await.is_ok() {}
            pending::<Infallible>().await
        });
        let mapping = pin!(async {
            answer_while_genome(mapping_calls, async |request| {
                answer_mapping(&mut mappings, &mut mapping_rules, &mut mapped_areas, request).await
            })
            .await;
            pending::<Infallible>().await
        });
        let naming = pin!(async {
            answer_while_genome(rule_calls, async |request| answer_rule(&mut rules, request).await).await;
            pending::<Infallible>().await
        });
        let repeating = pin!(async {
            answer_while_genome(change_calls, async |request| {
                answer_change(&mut genome, &mut changed_areas, &mut changed_rules, request).await
            })
            .await;
            pending::<Infallible>().await
        });
        let plates = pin!(async {
            answer_while_genome(plate_calls, async |request| answer_plates(&mut connectome, request).await).await;
            pending::<Infallible>().await
        });
        side_by_side(edits, mapping, naming, repeating, plates).await
    }
}

/// Answers one call after another until `answer` gives None, as the genome's worker is gone. The call it was asked for and all later
/// ones then fail on their channel, as they do without this worker in between
async fn answer_while_genome<Category: FeagiRequestCategory>(
    calls: FeagiCategoryResponder<Category, Channels>,
    mut answer: impl AsyncFnMut(Category::RequestEnum) -> Option<Category::ResponseEnum>,
) {
    let is_gone = Cell::new(false);
    let mut answering = pin!(async {
        let mut answer_or_wait = async |request| match answer(request).await {
            Some(response) => response,
            None => {
                is_gone.set(true);
                pending().await
            }
        };
        while calls.async_process_next(&mut answer_or_wait).await.is_ok() {}
    });
    // Returning drops the call that waits, and the responder
    poll_fn(|context| {
        let polled = answering.as_mut().poll(context);
        if is_gone.get() { Poll::Ready(()) } else { polled }
    })
    .await
}

/// Moves all five on each time it is polled, so that none waits for another
async fn side_by_side(
    mut first: impl Future<Output = Infallible> + Unpin,
    mut second: impl Future<Output = Infallible> + Unpin,
    mut third: impl Future<Output = Infallible> + Unpin,
    mut fourth: impl Future<Output = Infallible> + Unpin,
    mut fifth: impl Future<Output = Infallible> + Unpin,
) -> Infallible {
    poll_fn(|context| {
        // They never end
        let _ = Pin::new(&mut first).poll(context);
        let _ = Pin::new(&mut second).poll(context);
        let _ = Pin::new(&mut third).poll(context);
        let _ = Pin::new(&mut fourth).poll(context);
        let _ = Pin::new(&mut fifth).poll(context);
        Poll::Pending
    })
    .await
}
