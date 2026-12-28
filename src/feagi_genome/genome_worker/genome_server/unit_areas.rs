//! Finds the cortical areas of sensor and motor units, and areas to stimulate, for whatever connects bodies to the brain. Not a request
//! category, as the answer is only of use next to the burst engine

use core::cell::Cell;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::foundation::signal::CoreSignal;
use crate::feagi_genome::basis::cortical_area::foundation::CorticalIdentifierFoundation;
use crate::feagi_genome::basis::cortical_unit::{AreaCoding, CorticalUnitSpawnRequest, CreationFailure, Frames, Unit, UnitArea, UnitAreaRole};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::genomes::designer::{GenomeDesigner, NotMade};
use crate::feagi_connectome::connectome_basis::visualization::VisualizationStructureChangeCounter;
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
#[derive(Debug, Default)]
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
    /// Only for `Find`. Areas of the units that the genome doesn't have are made, all of them or none
    pub creation: Option<CreationLimits>,
}

/// What has to hold before areas are made, as nothing is made for a registration that is refused anyway
#[derive(Debug, Default)]
pub struct CreationLimits {
    pub motor_rate_hz: Option<f32>,
    /// What the stimulated areas may have together
    pub max_stimulated_voxels: u32,
    /// The numbers of the questions of the agents that stay. A sensor one of them feeds is not for this one
    pub other_agents: Vec<u32>,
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

/// Why an area can't be stimulated. Follows the name of the area in a sentence
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(in crate::feagi_genome) enum NotStimulated {
    #[error("does not exist")]
    Missing,
    #[error("is a memory area, which can't be stimulated")]
    Memory,
    #[error("is Power, which can't be stimulated, as it fires in every burst")]
    Power,
    #[error("is of a kind that can't be stimulated yet")]
    NotSupportedYet,
}

/// `unit` is the place of the unit in the question, and `place` the one of the stimulated area
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnitAreasError {
    #[error("Unit {unit} asks for something its kind does not allow")]
    UnitRefused { unit: u8 },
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
    #[error("Area {area} of unit {unit} is missing and was not made: {reason}")]
    NotCreated { unit: u8, area: u8, reason: CreationFailure },
    #[error("The motor rate is above the burst rate")]
    MotorRateRefused,
    #[error("The areas have too many voxels")]
    TooManyVoxels,
    /// `agent` is the number of the question of the agent that feeds it
    #[error("Area {area} of unit {unit} is a sensor another agent feeds")]
    SensorInUse { unit: u8, area: u8, agent: u32 },
}

impl From<NotMade> for UnitAreasError {
    fn from(not_made: NotMade) -> Self {
        match not_made {
            NotMade::NotSupportedYet { unit, area } => Self::NotSupportedYet { unit, area },
            NotMade::Failed { unit, area, reason } => Self::NotCreated { unit, area, reason },
        }
    }
}

impl Recyclable for UnitAreasQuestion {
    fn new_for_recycler() -> Self {
        Self::default()
    }

    fn recycle_self(&mut self) {
        self.units.clear();
        self.unit_names.clear();
        self.stimulated_areas.clear();
        self.creation = None;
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
    /// The sensor areas noted for each question
    sensors: HashMap<u32, Vec<CorticalIdentifier>>,
    /// What was last refused for memory, and the genome it was refused for. Agents ask again several times a second
    refused_for_memory: Option<(Vec<CorticalUnitSpawnRequest>, VisualizationStructureChangeCounter, UnitAreasError)>,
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
            sensors: HashMap::new(),
            refused_for_memory: None,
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
        let Ok(mut received) = self.questions.try_recv_ref() else { return answered_asker };
        // Taken out, as the channel must not be held while areas are made
        let question = core::mem::take(&mut *received);
        drop(received);
        let mut answer = UnitAreasAnswer::new_for_recycler();
        self.answer(genome, &question, &mut answer).await;
        if question.kind == UnitAreasQuestionKind::Find {
            // If it doesn't fit, whoever asked gave up on several answers already, and releases the areas when it gives up on this one
            let _ = self.answers.try_send(answer);
        }
        true
    }

    async fn answer_asker(&mut self, genome: &mut GenomeDesigner<FIQ>) -> bool {
        // Taken out, as answering needs the rest of this
        let Some(asker) = self.asker.take() else { return false };
        let answered = asker.try_process_next_in_place(async |question: &mut UnitAreasQuestion, answer: &mut UnitAreasAnswer<FIQ>| {
            // The slot may hold the answer to an earlier question
            answer.recycle_self();
            self.answer(genome, question, answer).await;
        });
        let answered = answered.await.is_ok();
        self.asker = Some(asker);
        answered
    }

    /// Fills in `answer`, which is empty. A `Release` has nothing to say
    async fn answer(&mut self, genome: &mut GenomeDesigner<FIQ>, question: &UnitAreasQuestion, answer: &mut UnitAreasAnswer<FIQ>) {
        if question.kind == UnitAreasQuestionKind::Release {
            genome.release_areas_used_by_agent(question.number);
            self.sensors.remove(&question.number);
            return;
        }
        if question.kind == UnitAreasQuestionKind::AreasChangedSeen {
            return;
        }
        let mut looked = find_unit_areas(genome, &question.units, &mut answer.size_conflicts);
        let mut made = Vec::new();
        if let (Err(UnitAreasError::AreaMissing { .. }), Some(limits)) = (&looked, &question.creation) {
            looked = match self.create_missing(genome, question, limits).await {
                Ok(ids) => {
                    made = ids;
                    find_unit_areas(genome, &question.units, &mut answer.size_conflicts)
                }
                Err(error) => Err(error),
            };
        }
        let found = looked
            .and_then(|(areas, ids)| Ok((areas, ids, find_stimulated_areas(genome, &question.stimulated_areas)?)));
        answer.number = question.number;
        answer.bursts_per_second = genome.get_target_frequency().tick_frequency();
        match found {
            Ok((areas, mut ids, (stimulated_areas, stimulated_ids))) => {
                // `ids` is in the order of `areas` here
                answer.created = (0u8..).zip(ids.iter().copied()).filter(|(_, id)| made.contains(id)).collect();
                let sensors = areas
                    .iter()
                    .zip(&ids)
                    .filter(|(area, _)| matches!(area.unit_area.role(), UnitAreaRole::Sensor { .. }));
                self.sensors.insert(question.number, sensors.map(|(_, id)| *id).collect());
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

    /// Makes what is missing, if nothing else stands in the way of the registration
    async fn create_missing(
        &mut self,
        genome: &mut GenomeDesigner<FIQ>,
        question: &UnitAreasQuestion,
        limits: &CreationLimits,
    ) -> Result<Vec<CorticalIdentifier>, UnitAreasError> {
        let (stimulated, _) = find_stimulated_areas(genome, &question.stimulated_areas)?;
        let voxels = |size: &[u32; 3]| size.iter().fold(1u32, |voxels, side| voxels.saturating_mul(*side));
        if stimulated.iter().fold(0u32, |sum, area| sum.saturating_add(voxels(&area.size))) > limits.max_stimulated_voxels {
            return Err(UnitAreasError::TooManyVoxels);
        }
        let bursts_per_second = genome.get_target_frequency().tick_frequency();
        if limits.motor_rate_hz.is_some_and(|rate| is_above_burst_rate(rate, bursts_per_second)) {
            return Err(UnitAreasError::MotorRateRefused);
        }
        for (unit, request) in question.units.iter().enumerate() {
            let checked = request.check().expect("was checked when the areas were looked for");
            for asked in checked.areas(0).map(|new| new.unit_area()) {
                if !matches!(asked.role(), UnitAreaRole::Sensor { .. }) {
                    continue;
                }
                let there = genome
                    .get_cortical_areas()
                    .iter()
                    .find(|(_, (container, _))| container.get_unit_area().is_some_and(|other| other.occupies_same_place(&asked)));
                let Some((id, _)) = there else { continue };
                let feeds_it = |agent: &&u32| self.sensors.get(*agent).is_some_and(|sensors| sensors.contains(id));
                if let Some(&agent) = limits.other_agents.iter().find(feeds_it) {
                    return Err(UnitAreasError::SensorInUse {
                        unit: unit as u8,
                        area: asked.area(),
                        agent,
                    });
                }
            }
        }
        if let Some((units, version, error)) = &self.refused_for_memory {
            if *units == question.units && *version == genome.structure_version() {
                return Err(*error);
            }
        }
        let made = genome.create_missing_unit_areas(&question.units, &question.unit_names, is_supported).await;
        made.map_err(|not_made| {
            let error = UnitAreasError::from(not_made);
            if matches!(error, UnitAreasError::NotCreated { reason: CreationFailure::NotEnoughMemory { .. }, .. }) {
                self.refused_for_memory = Some((question.units.clone(), genome.structure_version(), error));
            }
            error
        })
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

fn find_unit_areas<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    units: &[CorticalUnitSpawnRequest],
    size_conflicts: &mut Vec<SizeConflict>,
) -> Result<(Vec<FoundUnitArea<FIQ>>, Vec<CorticalIdentifier>), UnitAreasError> {
    let mut found = Vec::new();
    let mut ids = Vec::new();
    // Told only if nothing is wrong with the areas that are there
    let mut first_missing = None;
    size_conflicts.clear();
    for (unit, request) in units.iter().enumerate() {
        let unit = unit as u8;
        let checked = request.check().map_err(|_| UnitAreasError::UnitRefused { unit })?;
        // An on/off area doesn't say whether changes were asked for, so only the request can
        if request.unit().definition().coder == CoderRule::Boolean && request.frames() == Frames::Incremental {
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

/// An error if input from outside can't reach the neurons, or voxels have several of them
fn size_and_layout<FIQ: FeagiIndexQuantization>(
    container: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>,
) -> Result<([u32; 3], NeuronLayoutVoxel<FIQ>), NotStimulated> {
    let neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> = container
        .neurogenesis
        .copy_neurogenesis_as_generator::<FIQ>()
        .into_storage_or_generator::<FIQ>()
        .into();
    let generator = match neurogenesis {
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))) => generator,
        NMEnum::ExclusivePower(_) => return Err(NotStimulated::Power),
        NMEnum::FeagiLegacyMemory(_) => return Err(NotStimulated::Memory),
        _ => return Err(NotStimulated::NotSupportedYet),
    };
    let layout = generator.neuron_layout;
    let [x, y, z, density] = layout.get_cortical_layout_context().as_slice().map(|side| side.quant_to_usize() as u32);
    if density == 1 {
        Ok(([x, y, z], layout))
    } else {
        Err(NotStimulated::NotSupportedYet)
    }
}

/// Not connected yet: pictures and grids that say what changed since the last frame, which has to be added up, and text
/// that the brain gives. A sensor's percentages may be changes: the newest frame replaces the one before, and nothing is added up
fn is_supported(unit_area: &UnitArea) -> bool {
    match (unit_area.unit(), unit_area.coding()) {
        (_, AreaCoding::Boolean) => true,
        (Unit::Sensor(_), AreaCoding::Percentage { .. }) => true,
        (Unit::Sensor(sensor), AreaCoding::Picture { frames } | AreaCoding::Grid { frames }) => {
            let coder = sensor.definition().coder;
            frames == Frames::Absolute && matches!(coder, CoderRule::Picture | CoderRule::Grid | CoderRule::Text | CoderRule::Spectrum | CoderRule::Midi)
        }
        (Unit::Motor(_), AreaCoding::Percentage { .. }) => true,
        (Unit::Motor(motor), AreaCoding::Picture { frames } | AreaCoding::Grid { frames }) => {
            let coder = motor.definition().coder;
            frames == Frames::Absolute && matches!(coder, CoderRule::Picture | CoderRule::Grid | CoderRule::Spectrum | CoderRule::Midi)
        }
        (Unit::Motor(_), AreaCoding::Pose { frames, .. }) => frames == Frames::Absolute,
        _ => false,
    }
}
