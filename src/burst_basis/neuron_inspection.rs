//! What the neurons of an area hold now, for tools. Read between bursts, in the types of each neuron model. Nothing is stored for it

use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMPayloadTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::ops::Range;
use crate::basis::neurons::CorticalAreaNeuronPotential;

/// The most neurons in one answer
pub const MOST_NEURONS_PER_ANSWER: usize = 64;

/// Neuron after neuron, each list in the same order
pub struct NeuronStatePiece<NM: NeuronModel> {
    pub potentials: heapless::Vec<CorticalAreaNeuronPotential<NM::MembranePotentialQuant>, MOST_NEURONS_PER_ANSWER>,
    pub internal: heapless::Vec<NM::NeuronDataInternal, MOST_NEURONS_PER_ANSWER>,
    pub scratch: heapless::Vec<NM::NeuronDataScratch, MOST_NEURONS_PER_ANSWER>,
    pub variance: heapless::Vec<NM::NeuronDataVariance, MOST_NEURONS_PER_ANSWER>,
}

/// Tag selecting a piece of the neurons of an area
pub struct NMNeuronStateTag;

impl NMPayloadTag for NMNeuronStateTag {
    type Of<NM: NeuronModel> = NeuronStatePiece<NM>;
}

/// Asks for the neurons of an area in a range of their indexes in the area. Those past the end of the area are left out, and so are all
/// past [`MOST_NEURONS_PER_ANSWER`]
#[derive(Debug, Clone)]
pub struct ConnectomeEditQueryNeuronState<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub neurons: Range<FIQ::NeuronIndexCountQuant>,
}

/// None: there is no such area. A memory area has no neurons to read, so its lists are empty
pub struct ConnectomeEditResultantQueryNeuronState(pub Option<NMEnum<NMNeuronStateTag>>);
