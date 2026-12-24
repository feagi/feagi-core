//! Classifier records: which areas and which circuit region make up one classifier. A record holds
//! only what the rest of the genome does not. The sample inputs are the memory inputs of the sample
//! memory, the class inputs and their outputs are the memory inputs of the class memory and their
//! twins, and reward training and its modulators are on the learned mapping from the sample memory
//! to the class memory. No genome file holds these records yet

use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::data::containers::GenomeObjectCoordinate3D;
use feagi_basis::feagi_id::feagi_id;

feagi_id! {
    /// Defines a specific classifier of a genome
    pub ClassifierID: 8,
    random,
    base64 = Base64EncodedClassifierID,
}

/// One classifier of a genome
#[derive(Debug, Clone, PartialEq)]
pub struct Classifier {
    pub id: ClassifierID,
    pub name: String,
    /// The region made for this classifier
    pub circuit_region: BrainRegionID,
    pub position_3d: GenomeObjectCoordinate3D,
    pub sample_memory: CorticalIdentifier,
    pub class_memory: CorticalIdentifier,
    /// A 1x1x1 area that fires on a wrong answer
    pub error_area: Option<CorticalIdentifier>,
    /// A 1x1x1 area that fires on a right answer
    pub correct_area: Option<CorticalIdentifier>,
    /// Stored and echoed only: nothing in the engine reads this and the three fields after it
    pub answer_feedback_area: Option<CorticalIdentifier>,
    pub answer_latency_bursts: u32,
    pub learn_area: Option<CorticalIdentifier>,
    pub confidence_area: Option<CorticalIdentifier>,
}

/// Why a classifier record does not fit its genome
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ClassifierError {
    #[error("There is a classifier of ID {0} already")]
    IdTaken(ClassifierID),
    #[error("Brain region {0} does not exist or is the root region")]
    CircuitRegionNotInnerRegion(BrainRegionID),
    #[error("Brain region {0} is the circuit of another classifier")]
    CircuitRegionTaken(BrainRegionID),
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("Cortical area {0} is not a memory area")]
    NotMemory(CorticalIdentifier),
    #[error("Cortical area {0} is not a 1x1x1 Interconnect area")]
    NotAnswerArea(CorticalIdentifier),
    #[error("Cortical area {0} is used twice by classifiers")]
    OwnedAreaTaken(CorticalIdentifier),
}

impl Classifier {
    /// The areas that are part of the classifier itself
    pub fn owned_areas(&self) -> impl Iterator<Item = CorticalIdentifier> {
        [Some(self.sample_memory), Some(self.class_memory), self.error_area, self.correct_area]
            .into_iter()
            .flatten()
    }
}
