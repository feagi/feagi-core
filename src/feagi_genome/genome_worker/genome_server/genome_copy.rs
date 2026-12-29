//! Hands a copy of the running brain to whoever makes a file of it. Not a request category, as the answer is the genome's
//! struct itself, which depends on the quantization and only goes between parts of this program

use crate::feagi_genome::data::genomes::designer::{GenomeConnectomeEditError, GenomeDesigner, ReadOutError};
use crate::feagi_genome::data::genomes::file::GenomeFileKind;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{GenomeFileError, LeftOut};
use crate::basis::feagi_error;
use crate::basis::observability::component;
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::{FeagiChannelReceiveError, FeagiChannelTransmitError};
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// Copies that can wait for the genome manager
const COPY_QUEUE_CAPACITY: usize = 1;

/// Asks for a copy of the brain as it is now, in the form a file of this kind holds
pub struct GenomeCopyQuestion(pub GenomeFileKind);

impl Recyclable for GenomeCopyQuestion {
    fn new_for_recycler() -> Self {
        Self(GenomeFileKind::Genome)
    }
}

pub struct GenomeCopy<FIQ: FeagiIndexQuantization> {
    /// The brain, or why there is no copy of it
    pub genome: Result<GenomeStorageLiteOrFull<FIQ>, GenomeFileError>,
    /// What the brain holds that the copy does not
    pub left_out: LeftOut,
}

impl<FIQ: FeagiIndexQuantization> Recyclable for GenomeCopy<FIQ> {
    fn new_for_recycler() -> Self {
        Self { genome: Err(GenomeFileError::GenomeLoading), left_out: LeftOut::default() }
    }

    /// A brain is large, so none is left lying in a slot
    fn recycle_self(&mut self) {
        *self = Self::new_for_recycler();
    }
}

/// Held by the genome file worker
pub type GenomeCopyRequester<FIQ> = FeagiRequesterAlloc<GenomeCopyQuestion, GenomeCopy<FIQ>>;

/// Held by the genome manager
pub type GenomeCopyResponder<FIQ> = FeagiResponderAlloc<GenomeCopyQuestion, GenomeCopy<FIQ>>;

pub fn create_genome_copy_channels<FIQ: FeagiIndexQuantization>() -> (GenomeCopyRequester<FIQ>, GenomeCopyResponder<FIQ>) {
    FeagiRequestResponseChannelsAllocBackend::create_channels(COPY_QUEUE_CAPACITY)
}

/// Answers a waiting question, if any, without waiting for one. The copy is made here, between two edits
pub(in crate::feagi_genome) async fn answer_genome_copy<FIQ: FeagiIndexQuantization>(
    responder: &GenomeCopyResponder<FIQ>,
    designer: Result<&mut GenomeDesigner<FIQ>, BrainAccess>,
) -> bool {
    responder
        .try_process_next(async |question: GenomeCopyQuestion| match designer {
            Ok(designer) => match copy_of_brain(designer, question.0).await {
                Ok((genome, left_out)) => GenomeCopy { genome: Ok(genome), left_out },
                Err(error) => no_copy(error),
            },
            Err(BrainAccess::NoBrain) => no_copy(GenomeFileError::NoGenome),
            Err(BrainAccess::Running | BrainAccess::Checking | BrainAccess::Replacing) => no_copy(GenomeFileError::GenomeLoading),
        })
        .await
        .is_ok()
}

fn no_copy<FIQ: FeagiIndexQuantization>(error: GenomeFileError) -> GenomeCopy<FIQ> {
    GenomeCopy { genome: Err(error), left_out: LeftOut::default() }
}

/// A genome is made at once. The learned forms are read out of the connectome, which takes some bursts
async fn copy_of_brain<FIQ: FeagiIndexQuantization>(
    designer: &mut GenomeDesigner<FIQ>,
    kind: GenomeFileKind,
) -> Result<(GenomeStorageLiteOrFull<FIQ>, LeftOut), GenomeFileError> {
    let connectome = match kind {
        GenomeFileKind::Genome => return Ok((GenomeStorageLiteOrFull::Lite(designer.to_storage()), LeftOut::default())),
        GenomeFileKind::GenomePlus => false,
        GenomeFileKind::Connectome => true,
    };
    let read = designer.to_storage_full(connectome).await.map(|brain| {
        let replay_patterns = brain.learned().is_some_and(|learned| learned.replay_patterns_left_out);
        (GenomeStorageLiteOrFull::Full(brain), LeftOut { learned_links: false, replay_patterns, run_state: connectome })
    });
    read.map_err(|error| why_not_read(&error, designer.is_engine_damaged()))
}

fn why_not_read<FIQ: FeagiIndexQuantization>(error: &ReadOutError<FIQ>, is_engine_damaged: bool) -> GenomeFileError {
    feagi_error!(component::GENOME, "The brain could not be read out. {error}");
    match error {
        // Only these say the engine is gone. It wins over damage
        ReadOutError::Connectome(GenomeConnectomeEditError::Request(
            FeagiRequestResponseError::RequestNotSent(FeagiChannelTransmitError::ChannelClosed)
            | FeagiRequestResponseError::ReplyNotReceived(FeagiChannelReceiveError::ChannelClosed)
            | FeagiRequestResponseError::ResponderDroppedRequest,
        )) => GenomeFileError::EngineGone,
        _ if is_engine_damaged => GenomeFileError::EngineDamaged,
        _ => GenomeFileError::CannotReadBrain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;

    /// Errors and damage flags that no test engine can bring about together
    #[test]
    fn why_not_read_says_gone_only_for_a_closed_channel_or_a_dropped_request() {
        use FeagiRequestResponseError as Lost;
        let gone = || [
            Lost::RequestNotSent(FeagiChannelTransmitError::ChannelClosed),
            Lost::ReplyNotReceived(FeagiChannelReceiveError::ChannelClosed),
            Lost::ResponderDroppedRequest,
        ];
        let answering = || [Lost::UnexpectedResponse, Lost::RequestAlreadyOpen, Lost::RequestNotSent(FeagiChannelTransmitError::ChannelFull)];
        let why = |lost, damaged| why_not_read::<FeagiIndexQuantizationStandard>(&ReadOutError::Connectome(GenomeConnectomeEditError::Request(lost)), damaged);
        for damaged in [false, true] {
            for lost in gone() {
                assert_eq!(why(lost, damaged), GenomeFileError::EngineGone);
            }
            let other = if damaged { GenomeFileError::EngineDamaged } else { GenomeFileError::CannotReadBrain };
            for lost in answering() {
                assert_eq!(why(lost, damaged), other);
            }
        }
    }
}
