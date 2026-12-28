//! Finds the cortical areas of sensor and motor units, and areas to stimulate, for whatever connects bodies to the brain. Not a request
//! category, as the answer is only of use next to the burst engine

use core::cell::Cell;
use crate::feagi_agent_loop::registration::UnitSet;
use crate::feagi_io_units::RequestError;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::foundation::signal::CoreSignal;
use crate::feagi_genome::basis::cortical_area::foundation::CorticalIdentifierFoundation;
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, CreationFailure, Unit, UnitArea, UnitAreaRole};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::genomes::designer::connectable::{asks_changes_of_on_off, is_supported, size_and_layout};
pub(in crate::feagi_genome) use crate::feagi_genome::data::genomes::designer::connectable::NotStimulated;
use crate::feagi_genome::data::genomes::designer::{
    owner_label, AppliedRegistration, DeleteCorticalAreasError, ResizeCorticalAreaError, GenomeDesigner, Registration, RegistrationFailed, RegistrationRefused, UnitAction,
};
use crate::basis::feagi_info;
use crate::basis::observability::component;
use crate::feagi_interop::node::agent_uuid::{AgentUuidBytes, AGENT_UUID_TEXT_LENGTH};
use crate::feagi_agent_loop::registration::FeagiAgentIdentifier;
use std::collections::HashMap;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelBuilder;
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::FeagiChannelReceiveError;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::QuantizedElementBase;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstInputArea, NeuronSignal};
use crate::feagi_io_units::{CoderRule, GivenName};

/// How many questions can wait
const QUESTION_SLOTS: usize = 4;

/// How many answers can wait. More, as what is stimulated by hand waits with them, and must not cost an agent its answer
const ANSWER_SLOTS: usize = 64;

/// What a question is for
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnitAreasQuestionKind {
    /// Asks for the areas of the units. The genome manager notes them as used under the number of the question, so they can't be
    /// deleted or resized, until the number is released
    #[default]
    Find,
    /// Says the areas found under the number are not used any more. Only the number counts, nothing is answered, and an
    /// unknown number is ignored
    Release,
    /// Says that `AreasChanged` was read, and nothing for the old brain will be sent any more. Nothing is answered
    AreasChangedSeen,
}

/// Asks for the areas of these units, or says they are not used any more
#[derive(Debug, Clone, Default)]
pub struct UnitAreasQuestion {
    /// Given back with the answer
    pub number: u32,
    pub kind: UnitAreasQuestionKind,
    /// Only for `Find`
    pub units: Vec<CorticalUnitSpawnRequest>,
    /// Only for `Find`. In the order of `units`, for the names of areas that are made. Units past the end have no name
    pub unit_names: Vec<Option<GivenName>>,
    /// Only for `Find`. The IDs of areas of any kind that will get extra charge
    pub stimulated_areas: Vec<[u8; 8]>,
    /// Only for `Find`. Who the units are of
    pub agent: Option<AskingAgent>,
}

/// The agent a `Find` is for. Its own units are found first, in the group each is in
#[derive(Debug, Clone)]
pub struct AskingAgent {
    pub uuid: AgentUuidBytes,
    /// None: the name the brain knows it by stays
    pub name: Option<FeagiAgentIdentifier>,
    /// None if nothing may be made, resized, taken or deleted for it
    pub changes: Option<Changes>,
}

/// Makes the areas of the agent exactly the units asked for, all checked before anything is changed
#[derive(Debug, Clone, Default)]
pub struct Changes {
    pub motor_rate_hz: Option<f32>,
    /// What the stimulated areas may have together
    pub max_stimulated_voxels: u32,
    /// The numbers of the questions of the agent's own sessions that end with this
    pub ending: Vec<u32>,
    /// Whether whoever asks is ready for areas to change. If not and one would, the answer says so and nothing changes
    pub is_ready: bool,
}

/// What an answer says
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnitAreasAnswerKind {
    /// Which areas belong to the units of the question with the same number, or why they could not be found
    #[default]
    Find,
    /// Not an answer to a question. All areas found before may be gone or be others, so they must not be used any more
    AreasChanged,
    /// Not an answer to a question. `stimuli` go to the burst loop once. In this channel, so that they can't overtake
    /// `AreasChanged`, or it them
    Stimulate,
    /// Not an answer to a question. A person or a program asked for the bursts to stand still, until `Released`
    Held,
    Released,
}

pub struct UnitAreasAnswer<FIQ: FeagiIndexQuantization> {
    /// Of the question. Only for `Find`
    pub number: u32,
    pub kind: UnitAreasAnswerKind,
    /// All areas of all units, in the order of the units and their area numbers. Empty if `refused`
    pub areas: Vec<FoundUnitArea<FIQ>>,
    /// In the order of the question. Empty if `refused`
    pub stimulated_areas: Vec<FoundStimulatedArea<FIQ>>,
    /// The Death area of the genome, if it has one and the units have a motor. None if `refused`
    pub death_signal: Option<FoundStimulatedArea<FIQ>>,
    /// Bursts per second the genome asks for. Only for `Find`
    pub bursts_per_second: f64,
    /// Why not all areas could be found, if so
    pub refused: Option<UnitAreasError>,
    /// Every area of the units that has another size or number of channels, in the order of `areas`. Only if `refused` is
    /// [`UnitAreasError::SizeDiffers`]
    pub size_conflicts: Vec<SizeConflict>,
    /// The places in `areas` of those that were made for this question
    pub created: Vec<(u8, CorticalIdentifier)>,
    /// Nothing changed, and nothing else is said: ask again once ready, see [`Changes::is_ready`]
    pub is_change_needed: bool,
    /// The group of each unit of the question, in its order
    pub groups: Vec<u16>,
    /// The agent the question was for
    pub owner: Option<AgentUuidBytes>,
    /// Its motor units that were made, resized, taken over or completed, by kind and the group asked for. Also after a
    /// change that was made in part
    pub changed_motors: Vec<(Unit, u16)>,
    /// The same for its sensor units
    pub changed_sensors: Vec<(Unit, u16)>,
    /// Units of its record that were deleted
    pub deleted_units: u8,
    /// Units of the question whose areas hold no connection while another agent has connected areas of the kind
    pub units_apart: UnitSet,
    /// Only for `Stimulate`
    pub stimuli: Stimuli<FIQ>,
}

/// An area of a unit that does not fit what the genome has
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeConflict {
    /// The place of the unit in the question
    pub unit: u8,
    pub area: u8,
    pub cortical_id: CorticalIdentifier,
    pub name: String,
    pub asked: [u32; 3],
    pub found: [u32; 3],
}

/// What is stimulated by hand. As in the input of a burst, the signals of the areas follow each other
pub struct Stimuli<FIQ: FeagiIndexQuantization> {
    pub areas: Vec<BurstInputArea<FIQ>>,
    pub signals: Vec<NeuronSignal<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization> Default for Stimuli<FIQ> {
    fn default() -> Self {
        Self {
            areas: Vec::new(),
            signals: Vec::new(),
        }
    }
}

/// An area of a unit, and where the burst engine has it
pub struct FoundUnitArea<FIQ: FeagiIndexQuantization> {
    /// The place of the unit in the question
    pub unit: u8,
    pub unit_area: UnitArea,
    /// Voxels of the whole area, of one neuron each
    pub size: [u32; 3],
    pub engine_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub layout: NeuronLayoutVoxel<FIQ>,
}

/// An area that can be stimulated, and where the burst engine has it
pub struct FoundStimulatedArea<FIQ: FeagiIndexQuantization> {
    /// Voxels of the whole area, of one neuron each
    pub size: [u32; 3],
    pub engine_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub layout: NeuronLayoutVoxel<FIQ>,
}

impl<FIQ: FeagiIndexQuantization> FoundStimulatedArea<FIQ> {
    /// None if the area has no such voxel
    pub(in crate::feagi_genome) fn neuron_at(&self, voxel: [u32; 3]) -> Option<CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>> {
        let is_inside = voxel.iter().zip(&self.size).all(|(axis, side)| axis < side);
        let voxel = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(voxel.map(|axis| axis as usize));
        is_inside.then(|| self.layout.voxel_neuron_to_index(&voxel, QuantizedElementBase::QUANT_ZERO))
    }
}

/// `unit` is the place of the unit in the question, and `place` the one of the stimulated area
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnitAreasError {
    #[error("Unit {unit} asks for something its kind does not allow")]
    UnitRefused { unit: u8, reason: RequestError },
    #[error("Unit {unit} is asked for twice with the same group")]
    UnitAskedTwice { unit: u8 },
    #[error("There is no brain at the moment")]
    NoBrain,
    #[error("The genome has no area {area} of unit {unit}")]
    AreaMissing { unit: u8, area: u8 },
    #[error("Areas of the units have another size or number of channels in the genome")]
    SizeDiffers,
    #[error("Area {area} of unit {unit} is of a kind that can't be connected yet")]
    NotSupportedYet { unit: u8, area: u8 },
    #[error("The genome has no area with the ID of stimulated area {place}")]
    StimulatedAreaMissing { place: u8 },
    #[error("Stimulated area {place} is of a kind that can't be stimulated")]
    StimulatedAreaNotSupported { place: u8 },
    #[error("A cortical area where part of unit {unit} belongs has another size or belongs to another agent. Delete it, or ask for another group")]
    PlaceTaken { unit: u8 },
    #[error("A cortical area that would change is in use by another agent. Stop that agent's program first")]
    AreaInUse,
    #[error("This change would delete a cortical area that the agent asks to stimulate. Take it out of the areas to stimulate")]
    StimulatedAreaDeleted { place: u8 },
    /// Nothing changed
    #[error("The brain could not change the areas of this agent: {reason}")]
    ChangeRefused { reason: CreationFailure },
    #[error("The change was only partly made, and the brain is paused. Make the embodiment safe, then load your last saved brain")]
    ChangedInPart,
    #[error("The brain is paused after an earlier failure and can't be changed. Load the brain again, or restart FEAGI")]
    StaysPaused,
    #[error("A program with this agent's UUID is already connected")]
    AgentElsewhere,
    #[error("No group is free for another unit {unit}. Delete areas of this kind that you don't need")]
    NoFreeGroup { unit: u8 },
    #[error("There is no room for this change: {reason}. Ask for smaller sizes or fewer units. Nothing was changed")]
    NoRoom { reason: CreationFailure },
    #[error("Area {area} of unit {unit} is missing and was not made: {reason}")]
    NotCreated { unit: u8, area: u8, reason: CreationFailure },
    #[error("The motor rate is above the burst rate")]
    MotorRateRefused,
    #[error("The areas have too many voxels")]
    TooManyVoxels,
}

impl Recyclable for UnitAreasQuestion {
    fn new_for_recycler() -> Self {
        Self::default()
    }

    fn recycle_self(&mut self) {
        self.units.clear();
        self.unit_names.clear();
        self.stimulated_areas.clear();
        self.agent = None;
    }
}

impl<FIQ: FeagiIndexQuantization> Recyclable for UnitAreasAnswer<FIQ> {
    fn new_for_recycler() -> Self {
        Self {
            number: 0,
            kind: UnitAreasAnswerKind::Find,
            areas: Vec::new(),
            stimulated_areas: Vec::new(),
            death_signal: None,
            bursts_per_second: 0.0,
            refused: None,
            size_conflicts: Vec::new(),
            created: Vec::new(),
            is_change_needed: false,
            groups: Vec::new(),
            owner: None,
            changed_motors: Vec::new(),
            changed_sensors: Vec::new(),
            deleted_units: 0,
            units_apart: UnitSet::default(),
            stimuli: Stimuli::default(),
        }
    }

    fn recycle_self(&mut self) {
        self.kind = UnitAreasAnswerKind::Find;
        self.areas.clear();
        self.stimulated_areas.clear();
        self.death_signal = None;
        self.bursts_per_second = 0.0;
        self.refused = None;
        self.size_conflicts.clear();
        self.created.clear();
        self.is_change_needed = false;
        self.groups.clear();
        self.owner = None;
        self.changed_motors.clear();
        self.changed_sensors.clear();
        self.deleted_units = 0;
        self.units_apart = UnitSet::default();
        self.stimuli.areas.clear();
        self.stimuli.signals.clear();
    }
}

type Transmitter<T> = <FeagiChannelAllocBuilder<T> as FeagiChannelBuilder<T>>::Transmitter;
type Receiver<T> = <FeagiChannelAllocBuilder<T> as FeagiChannelBuilder<T>>::Receiver;

/// Two channels instead of a requester, so that whoever asks can go on until the answer is there
pub struct UnitAreasRequester<FIQ: FeagiIndexQuantization> {
    pub questions: Transmitter<UnitAreasQuestion>,
    pub answers: Receiver<UnitAreasAnswer<FIQ>>,
}

/// What a look for a question found while there is no brain
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feagi_genome) enum LookWithoutBrain {
    Nothing,
    Answered,
    AreasChangedSeen,
    /// Whoever asked is gone
    Gone,
}

/// Asks and waits for the answer, unlike [`UnitAreasRequester`]. Only for `Find` and `Release`
pub type UnitAreasAsker<FIQ> = FeagiRequesterAlloc<UnitAreasQuestion, UnitAreasAnswer<FIQ>>;

/// Held by the genome manager
pub struct UnitAreasResponder<FIQ: FeagiIndexQuantization> {
    questions: Receiver<UnitAreasQuestion>,
    answers: Transmitter<UnitAreasAnswer<FIQ>>,
    /// An answer to a `Find` that found no room. No further question is taken before it is sent
    unsent: Option<UnitAreasAnswer<FIQ>>,
    /// One more that asks, and gets each answer in reply to its question
    asker: Option<FeagiResponderAlloc<UnitAreasQuestion, UnitAreasAnswer<FIQ>>>,
    /// A hold or release that had no room yet
    untold_hold: Cell<Option<bool>>,
}

/// Whether motor values are asked for more often than there are bursts
pub fn is_above_burst_rate(rate_hz: f32, bursts_per_second: f64) -> bool {
    // A burst rate is not exact as a float
    f64::from(rate_hz) > bursts_per_second * (1.0 + 1e-6)
}

pub fn create_unit_areas_channels<FIQ: FeagiIndexQuantization>() -> (UnitAreasRequester<FIQ>, UnitAreasResponder<FIQ>) {
    let (questions, questions_receiver) = FeagiChannelAllocBuilder::create_channels(QUESTION_SLOTS);
    let (answers, answers_receiver) = FeagiChannelAllocBuilder::create_channels(ANSWER_SLOTS);
    (
        UnitAreasRequester {
            questions,
            answers: answers_receiver,
        },
        UnitAreasResponder {
            questions: questions_receiver,
            answers,
            unsent: None,
            asker: None,
            untold_hold: Cell::new(None),
        },
    )
}

impl<FIQ: FeagiIndexQuantization> UnitAreasResponder<FIQ> {
    /// One more that asks. Its numbers must differ from those of the others, so it takes random ones too
    pub fn add_asker(&mut self) -> UnitAreasAsker<FIQ> {
        let (asker, answerer) = FeagiRequestResponseChannelsAllocBackend::create_channels(QUESTION_SLOTS);
        self.asker = Some(answerer);
        asker
    }

    /// Answers the next question of each that asks, if there is one. Returns whether one was answered
    pub(in crate::feagi_genome) async fn answer_next(&mut self, genome: &mut GenomeDesigner<FIQ>) -> bool {
        self.say_hold();
        let answered_asker = self.answer_asker(genome).await;
        if self.unsent.is_some() {
            if self.answers.remaining() == 0 {
                return answered_asker;
            }
            if let Some(answer) = self.unsent.take() {
                let _ = self.answers.try_send(answer);
            }
        }
        let Ok(mut received) = self.questions.try_recv_ref() else { return answered_asker };
        // Taken out, as the channel must not be held while areas are made
        let question = core::mem::take(&mut *received);
        drop(received);
        let mut answer = UnitAreasAnswer::new_for_recycler();
        self.answer(genome, &question, &mut answer, false).await;
        if question.kind == UnitAreasQuestionKind::Find {
            // Only this sends here, so what has room goes
            if self.answers.remaining() == 0 {
                self.unsent = Some(answer);
            } else {
                let _ = self.answers.try_send(answer);
            }
        }
        true
    }

    async fn answer_asker(&mut self, genome: &mut GenomeDesigner<FIQ>) -> bool {
        // Taken out, as answering needs the rest of this
        let Some(asker) = self.asker.take() else { return false };
        let answered = asker.try_process_next_in_place(async |question: &mut UnitAreasQuestion, answer: &mut UnitAreasAnswer<FIQ>| {
            // The slot may hold the answer to an earlier question
            answer.recycle_self();
            self.answer(genome, question, answer, true).await;
        });
        let answered = answered.await.is_ok();
        self.asker = Some(asker);
        answered
    }

    /// Fills in `answer`, which is empty. A `Release` has nothing to say
    async fn answer(&mut self, genome: &mut GenomeDesigner<FIQ>, question: &UnitAreasQuestion, answer: &mut UnitAreasAnswer<FIQ>, is_over_rest: bool) {
        if question.kind == UnitAreasQuestionKind::Release {
            genome.release_areas_used_by_agent(question.number);
            return;
        }
        if question.kind == UnitAreasQuestionKind::AreasChangedSeen {
            return;
        }
        answer.number = question.number;
        answer.bursts_per_second = genome.get_target_frequency().tick_frequency();
        answer.owner = question.agent.as_ref().map(|agent| agent.uuid);
        let mut made = Vec::new();
        let mut units = question.units.clone();
        if let Some(agent) = &question.agent {
            let mut changes = agent.changes.as_ref();
            if changes.is_some_and(|changes| genome.has_session_besides(&agent.uuid, &changes.ending)) {
                // Over REST nothing changes for an agent that is connected. A registration of its own is not connected
                // twice, so it asks again
                if !is_over_rest {
                    answer.refused = Some(UnitAreasError::AgentElsewhere);
                    return;
                }
                changes = None;
            }
            if let Some(changes) = changes {
                match self.change(genome, question, agent, changes, answer).await {
                    Ok(Some(done)) => made = done.made,
                    Ok(None) => {
                        answer.is_change_needed = true;
                        return;
                    }
                    Err(error) => {
                        answer.refused = Some(error);
                        return;
                    }
                }
            }
            for unit in &mut units {
                if let Some(own) = genome.own_unit(&agent.uuid, unit.unit(), unit.group()) {
                    *unit = unit.with_group(own.group);
                }
            }
        }
        let looked = find_unit_areas(genome, &units, question.agent.as_ref().map(|agent| agent.uuid), &mut answer.size_conflicts);
        let found = looked
            .and_then(|(areas, ids)| Ok((areas, ids, find_stimulated_areas(genome, &question.stimulated_areas)?)));
        match found {
            Ok((areas, mut ids, (stimulated_areas, stimulated_ids))) => {
                // `ids` is in the order of `areas` here
                answer.created = (0u8..).zip(ids.iter().copied()).filter(|(_, id)| made.contains(id)).collect();
                if let Some(agent) = &question.agent {
                    genome.note_owner_session(question.number, agent.uuid);
                }
                answer.groups = units.iter().map(|unit| unit.group()).collect();
                if let Some(agent) = &question.agent {
                    answer.units_apart = units_apart(genome, agent.uuid, &units, &areas, &ids);
                }
                ids.extend(stimulated_ids);
                // Whoever reads a motor is told when the brain dies
                if areas.iter().any(|area| matches!(area.unit_area.role(), UnitAreaRole::Motor { .. })) {
                    if let Some((id, area)) = find_death_signal(genome) {
                        ids.push(id);
                        answer.death_signal = Some(area);
                    }
                }
                // Noted before the answer is sent, and by the same loop that deletes, so nothing can delete them in between
                genome.note_areas_used_by_agent(question.number, ids);
                answer.areas = areas;
                answer.stimulated_areas = stimulated_areas;
            }
            Err(error) => answer.refused = Some(error),
        }
    }

    /// Answers the next question while there is no brain
    pub(in crate::feagi_genome) fn answer_next_without_brain(&self) -> LookWithoutBrain {
        let question = match self.questions.try_recv_ref() {
            Ok(question) => question,
            Err(error) => {
                return match FeagiChannelReceiveError::from(error) {
                    FeagiChannelReceiveError::ChannelClosed => LookWithoutBrain::Gone,
                    _ => LookWithoutBrain::Nothing,
                }
            }
        };
        match question.kind {
            UnitAreasQuestionKind::Find => {
                let mut answer = UnitAreasAnswer::new_for_recycler();
                answer.number = question.number;
                answer.refused = Some(UnitAreasError::NoBrain);
                let _ = self.answers.try_send(answer);
                LookWithoutBrain::Answered
            }
            UnitAreasQuestionKind::Release => LookWithoutBrain::Answered,
            UnitAreasQuestionKind::AreasChangedSeen => LookWithoutBrain::AreasChangedSeen,
        }
    }

    /// Makes the areas of the agent those it asks for. None if areas would change and whoever asks is not ready
    async fn change(
        &self,
        genome: &mut GenomeDesigner<FIQ>,
        question: &UnitAreasQuestion,
        agent: &AskingAgent,
        changes: &Changes,
        answer: &mut UnitAreasAnswer<FIQ>,
    ) -> Result<Option<AppliedRegistration>, UnitAreasError> {
        let (stimulated, stimulated_ids) = find_stimulated_areas(genome, &question.stimulated_areas)?;
        let voxels = |size: &[u32; 3]| size.iter().fold(1u32, |voxels, side| voxels.saturating_mul(*side));
        if stimulated.iter().fold(0u32, |sum, area| sum.saturating_add(voxels(&area.size))) > changes.max_stimulated_voxels {
            return Err(UnitAreasError::TooManyVoxels);
        }
        let bursts_per_second = genome.get_target_frequency().tick_frequency();
        if changes.motor_rate_hz.is_some_and(|rate| is_above_burst_rate(rate, bursts_per_second)) {
            return Err(UnitAreasError::MotorRateRefused);
        }
        let label = match &agent.name {
            Some(name) => owner_label(name.as_str()),
            None => genome.label_of_owner(&agent.uuid),
        };
        let asked = Registration {
            owner: agent.uuid,
            label,
            units: &question.units,
            stimulated: &stimulated_ids,
            unit_names: &question.unit_names,
            ending: &changes.ending,
        };
        if !changes.is_ready {
            let plan = genome.plan_registration(&asked).await.map_err(|error| refusal(genome, &error, &stimulated_ids))?;
            if !plan.leaves_areas_as_they_are() {
                return Ok(None);
            }
        }
        let left_out = genome.units_left_out(&agent.uuid, &question.units);
        let applied = genome.apply_registration(&asked).await;
        match &applied {
            Ok(done) | Err(RegistrationFailed::ChangedInPart { done, .. }) | Err(RegistrationFailed::NotResumed { done, .. })
                if !done.deleted.is_empty() =>
            {
                answer.deleted_units = left_out;
            }
            _ => {}
        }
        match applied {
            Ok(done) => {
                say_done(&agent.uuid, &asked.label, &done);
                answer.changed_motors = changed_units(&done, true);
                answer.changed_sensors = changed_units(&done, false);
                Ok(Some(done))
            }
            Err(RegistrationFailed::Refused(error)) => Err(refusal(genome, &error, &stimulated_ids)),
            // Nothing changed
            Err(RegistrationFailed::Step(step)) => Err(no_room_or(genome.failure_of_step(&step), |reason| UnitAreasError::ChangeRefused { reason })),
            Err(RegistrationFailed::ChangedInPart { done, .. }) => {
                say_done(&agent.uuid, &asked.label, &done);
                answer.changed_motors = changed_units(&done, true);
                answer.changed_sensors = changed_units(&done, false);
                Err(UnitAreasError::ChangedInPart)
            }
            Err(RegistrationFailed::NotResumed { done, .. }) => {
                say_done(&agent.uuid, &asked.label, &done);
                answer.changed_motors = changed_units(&done, true);
                answer.changed_sensors = changed_units(&done, false);
                Err(UnitAreasError::StaysPaused)
            }
            Err(RegistrationFailed::FailedAndNotResumed { .. }) => Err(UnitAreasError::StaysPaused),
        }
    }

    /// Says that all areas found so far can't be used any more. To be called when the whole genome was replaced, before the next
    /// question is answered. False if there is no room, and it has to be called again
    #[must_use]
    pub fn tell_areas_changed(&self) -> bool {
        let mut answer = UnitAreasAnswer::new_for_recycler();
        answer.kind = UnitAreasAnswerKind::AreasChanged;
        self.answers.try_send(answer).is_ok()
    }

    /// Says that the bursts were asked to stand still, or to go on. Kept and said again until there is room
    pub(in crate::feagi_genome) fn tell_held(&self, is_held: bool) {
        self.untold_hold.set(Some(is_held));
        self.say_hold();
    }

    fn say_hold(&self) {
        let Some(is_held) = self.untold_hold.get() else { return };
        let mut answer = UnitAreasAnswer::new_for_recycler();
        answer.kind = if is_held { UnitAreasAnswerKind::Held } else { UnitAreasAnswerKind::Released };
        if self.answers.try_send(answer).is_ok() {
            self.untold_hold.set(None);
        }
    }

    /// Passes on what is stimulated by hand. False if there is no room, and nothing was passed on
    #[must_use]
    pub(in crate::feagi_genome) fn stimulate(&self, stimuli: Stimuli<FIQ>) -> bool {
        let mut answer = UnitAreasAnswer::new_for_recycler();
        answer.kind = UnitAreasAnswerKind::Stimulate;
        answer.stimuli = stimuli;
        self.answers.try_send(answer).is_ok()
    }
}

/// The motor or the sensor units that were made, resized, taken over or completed, by kind and the group asked for
fn changed_units(done: &AppliedRegistration, are_motors: bool) -> Vec<(Unit, u16)> {
    let changed = done.units.iter().filter(|unit| unit.action != UnitAction::Kept && matches!(unit.kind, Unit::Motor(_)) == are_motors);
    changed.map(|unit| (unit.kind, unit.asked_group)).collect()
}

/// Every area that was made, resized, taken or deleted for an agent goes into the log
fn say_done(uuid: &AgentUuidBytes, name: &str, done: &AppliedRegistration) {
    let mut buffer = [0; AGENT_UUID_TEXT_LENGTH];
    let uuid = uuid.write_uuid_text(&mut buffer);
    let changes = [
        ("Made", &done.made),
        ("Resized", &done.resized),
        ("Took over", &done.taken_over),
        ("Completed", &done.completed),
        ("Deleted", &done.deleted),
    ];
    for (what, ids) in changes {
        for id in ids {
            let id = id.to_base_64();
            feagi_info!(component::GENOME, "{} area {} for agent {:?} ({})", what, id.as_str(), name, uuid);
        }
    }
    for (memory, count) in &done.forgotten {
        let id = memory.to_base_64();
        feagi_info!(component::GENOME, "Memory area {} forgot {} memories for agent {:?} ({})", id.as_str(), count, name, uuid);
    }
}

/// Missing room is told as such, whichever step found it
fn no_room_or(reason: CreationFailure, other: impl FnOnce(CreationFailure) -> UnitAreasError) -> UnitAreasError {
    match reason {
        CreationFailure::NotEnoughMemory { .. } | CreationFailure::TooLarge => UnitAreasError::NoRoom { reason },
        reason => other(reason),
    }
}

/// Why a registration is refused, as whoever asks is told
fn refusal<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    error: &RegistrationRefused<FIQ>,
    stimulated: &[CorticalIdentifier],
) -> UnitAreasError {
    use RegistrationRefused as Refused;
    // A registration has no more units than a byte counts
    let place = |unit: usize| u8::try_from(unit).unwrap_or(u8::MAX);
    let failed = UnitAreasError::ChangeRefused { reason: CreationFailure::Failed };
    match error {
        Refused::EngineDamaged => UnitAreasError::StaysPaused,
        Refused::UnitAskedTwice { unit } => UnitAreasError::UnitAskedTwice { unit: place(*unit) },
        Refused::Request { unit, error } => UnitAreasError::UnitRefused { unit: place(*unit), reason: *error },
        Refused::NotSupportedYet { unit, area } => UnitAreasError::NotSupportedYet { unit: place(*unit), area: *area },
        Refused::PlaceTaken { unit, .. } => UnitAreasError::PlaceTaken { unit: place(*unit) },
        Refused::AreaUsedByAgent(_) => UnitAreasError::AreaInUse,
        Refused::Create { unit, error } => {
            let unit = place(*unit);
            no_room_or(genome.failure_of_create(error), |reason| UnitAreasError::NotCreated { unit, area: 0, reason })
        }
        Refused::StimulatedAreaDeleted(id) => UnitAreasError::StimulatedAreaDeleted {
            place: place(stimulated.iter().position(|asked| asked == id).unwrap_or_default()),
        },
        Refused::Room(error) => no_room_or(genome.failure_of(error), |reason| UnitAreasError::ChangeRefused { reason }),
        Refused::NoFreeGroup { unit } => UnitAreasError::NoFreeGroup { unit: place(*unit) },
        Refused::Delete(DeleteCorticalAreasError::AreaUsedByAgent(_))
        | Refused::Resize { error: ResizeCorticalAreaError::AreaUsedByAgent(_), .. } => UnitAreasError::AreaInUse,
        Refused::Resize { .. } | Refused::Delete(_) => failed,
    }
}

/// `ids` starts with the areas of `areas`, in their order
fn units_apart<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    agent: AgentUuidBytes,
    units: &[CorticalUnitSpawnRequest],
    areas: &[FoundUnitArea<FIQ>],
    ids: &[CorticalIdentifier],
) -> UnitSet {
    let mut apart = UnitSet::default();
    for (place, unit) in (0u8..).zip(units) {
        let is_own_connected = areas.iter().zip(ids).any(|(area, id)| area.unit == place && genome.is_connected_area(id));
        if !is_own_connected && genome.has_connected_unit_of_another(&agent, unit.unit()) {
            apart.insert(place);
        }
    }
    apart
}

fn find_unit_areas<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    units: &[CorticalUnitSpawnRequest],
    agent: Option<AgentUuidBytes>,
    size_conflicts: &mut Vec<SizeConflict>,
) -> Result<(Vec<FoundUnitArea<FIQ>>, Vec<CorticalIdentifier>), UnitAreasError> {
    let mut found = Vec::new();
    let mut ids = Vec::new();
    // Told only if nothing is wrong with the areas that are there
    let mut first_missing = None;
    size_conflicts.clear();
    for (unit, request) in units.iter().enumerate() {
        let unit = unit as u8;
        let checked = request.check().map_err(|reason| UnitAreasError::UnitRefused { unit, reason })?;
        if asks_changes_of_on_off(request) {
            return Err(UnitAreasError::NotSupportedYet { unit, area: 0 });
        }
        // Where a new unit would go doesn't matter here
        for asked in checked.areas(0) {
            let asked_area = asked.unit_area();
            let area = asked_area.area();
            let there = genome.get_cortical_areas().iter().find(|(_, (container, _))| {
                container
                    .get_unit_area()
                    .is_some_and(|unit_area| unit_area.occupies_same_place(&asked_area))
            });
            let Some((cortical_id, (container, context))) = there else {
                first_missing.get_or_insert(UnitAreasError::AreaMissing { unit, area });
                continue;
            };
            let unit_area = container.get_unit_area().expect("was just compared");
            // Never another agent's, also when nothing may be changed
            if genome.owner_of(cortical_id).is_some_and(|owner| Some(owner) != agent) {
                return Err(UnitAreasError::PlaceTaken { unit });
            }

            let not_supported = UnitAreasError::NotSupportedYet { unit, area };
            if !is_supported(&unit_area) {
                return Err(not_supported);
            }
            let (size, layout) = size_and_layout(container).map_err(|_| not_supported)?;
            let has_other_channels = unit_area.channels().is_some() && unit_area.channels() != asked_area.channels();
            if size != asked.size() || has_other_channels {
                // The other areas are still looked at, so that all that don't fit are told at once
                size_conflicts.push(SizeConflict {
                    unit,
                    area,
                    cortical_id: *cortical_id,
                    name: container.metadata.name.clone(),
                    asked: asked.size(),
                    found: size,
                });
                continue;
            }
            ids.push(*cortical_id);
            found.push(FoundUnitArea {
                unit,
                unit_area,
                size,
                engine_index: context.cortical_area_index,
                layout,
            });
        }
    }
    if !size_conflicts.is_empty() {
        return Err(UnitAreasError::SizeDiffers);
    }
    if let Some(missing) = first_missing {
        return Err(missing);
    }
    Ok((found, ids))
}

type StimulatedAreasAndIds<FIQ> = (Vec<FoundStimulatedArea<FIQ>>, Vec<CorticalIdentifier>);

fn find_stimulated_areas<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    asked: &[[u8; 8]],
) -> Result<StimulatedAreasAndIds<FIQ>, UnitAreasError> {
    let mut found = Vec::new();
    let mut ids = Vec::new();
    for (place, bytes) in asked.iter().enumerate() {
        let place = place as u8;
        let missing = UnitAreasError::StimulatedAreaMissing { place };
        let id = CorticalIdentifier::try_from_bytes(*bytes).map_err(|_| missing)?;
        let area = find_stimulated_area(genome, &id).map_err(|reason| match reason {
            NotStimulated::Missing => missing,
            _ => UnitAreasError::StimulatedAreaNotSupported { place },
        })?;
        ids.push(id);
        found.push(area);
    }
    Ok((found, ids))
}

/// None if the genome has no Death area
fn find_death_signal<FIQ: FeagiIndexQuantization>(genome: &GenomeDesigner<FIQ>) -> Option<(CorticalIdentifier, FoundStimulatedArea<FIQ>)> {
    let inner = CorticalIdentifierInner::try_new_from_bytes(CoreSignal::Death.inner_bytes()).ok()?;
    let id = CorticalIdentifier::Foundation(CorticalIdentifierFoundation::Signal(inner));
    Some((id, find_stimulated_area(genome, &id).ok()?))
}

pub(in crate::feagi_genome) fn find_stimulated_area<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    id: &CorticalIdentifier,
) -> Result<FoundStimulatedArea<FIQ>, NotStimulated> {
    let (container, context) = genome.get_cortical_areas().get(id).ok_or(NotStimulated::Missing)?;
    let (size, layout) = size_and_layout(container)?;
    Ok(FoundStimulatedArea {
        size,
        engine_index: context.cortical_area_index,
        layout,
    })
}
