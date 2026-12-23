//! Finds the cortical areas of sensor and motor units, and areas to stimulate, for whatever connects bodies to the brain. Not a request
//! category, as the answer is only of use next to the burst engine

use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInner;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::foundation::signal::CoreSignal;
use crate::basis::cortical_area::foundation::CorticalIdentifierFoundation;
use crate::basis::cortical_unit::{AreaCoding, CorticalUnitSpawnRequest, CreationFailure, Frames, Unit, UnitArea, UnitAreaRole};
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::data::genomes::designer::{GenomeDesigner, NotMade};
use std::collections::HashMap;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelBuilder;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::quantization::quantizable::QuantizedElementBase;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstInputArea, NeuronSignal};
use feagi_io_units::CoderRule;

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
}

/// Asks for the areas of these units, or says they are not used any more
#[derive(Debug, Default)]
pub struct UnitAreasQuestion {
    /// Given back with the answer
    pub number: u32,
    pub kind: UnitAreasQuestionKind,
    /// Only for `Find`
    pub units: Vec<CorticalUnitSpawnRequest>,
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
    pub max_stimulated_voxels: u64,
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
    /// Not an answer to a question. An agent registered over REST, and `registered` says as what
    Registered,
    /// Not an answer to a question. `stimuli` go to the burst loop once. In this channel, so that they can't overtake
    /// `AreasChanged`, or it them
    Stimulate,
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
    /// Only for `Registered`. The agent's ID, its units, and the registration the program sent
    pub registered: Option<(String, Vec<CorticalUnitSpawnRequest>, Option<String>)>,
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
    pub(crate) fn neuron_at(&self, voxel: [u32; 3]) -> Option<CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>> {
        let is_inside = voxel.iter().zip(&self.size).all(|(axis, side)| axis < side);
        let voxel = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(voxel.map(|axis| axis as usize));
        is_inside.then(|| self.layout.voxel_neuron_to_index(&voxel, QuantizedElementBase::QUANT_ZERO))
    }
}

/// Why an area can't be stimulated. Follows the name of the area in a sentence
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NotStimulated {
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

/// The longest ID of an agent that registers over REST
const MAX_AGENT_ID_BYTES: usize = 128;

/// Why a registration over REST is refused
#[derive(Debug, thiserror::Error)]
pub(crate) enum RestRefusal {
    #[error("This brain takes no registrations over REST")]
    NotAllowed,
    #[error("The agent ID must have 1 to 128 bytes")]
    AgentId,
    #[error("The units have more areas or voxels than one agent may have")]
    TooMuch,
    #[error("The motor rate is above the burst rate")]
    MotorRate { rate_hz: f32, bursts_per_second: f64 },
    #[error("Areas have another size or number of channels in the genome")]
    SizeDiffers(Vec<SizeConflict>),
    #[error("The brain is too busy")]
    Busy,
    #[error("The areas were made, but the registration could not be kept")]
    NotKept,
    #[error(transparent)]
    Areas(#[from] UnitAreasError),
}

impl Recyclable for UnitAreasQuestion {
    fn new_for_recycler() -> Self {
        Self::default()
    }

    fn recycle_self(&mut self) {
        self.units.clear();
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
            registered: None,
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
        self.registered = None;
    }
}

type Transmitter<T> = <FeagiChannelAllocBuilder<T> as FeagiChannelBuilder<T>>::Transmitter;
type Receiver<T> = <FeagiChannelAllocBuilder<T> as FeagiChannelBuilder<T>>::Receiver;

/// Two channels instead of a requester, so that whoever asks can go on until the answer is there
pub struct UnitAreasRequester<FIQ: FeagiIndexQuantization> {
    pub questions: Transmitter<UnitAreasQuestion>,
    pub answers: Receiver<UnitAreasAnswer<FIQ>>,
}

/// Held by the genome manager
pub struct UnitAreasResponder<FIQ: FeagiIndexQuantization> {
    questions: Receiver<UnitAreasQuestion>,
    answers: Transmitter<UnitAreasAnswer<FIQ>>,
    /// The sensor areas noted for each question
    sensors: HashMap<u32, Vec<CorticalIdentifier>>,
    /// What was last refused for memory, and the genome it was refused for. Agents ask again several times a second
    refused_for_memory: Option<(Vec<CorticalUnitSpawnRequest>, u64, UnitAreasError)>,
    /// None: nothing can be registered over REST
    rest_limits: Option<RestRegistrationLimits>,
}

/// What registering over REST may do
#[derive(Debug, Clone, Copy)]
pub struct RestRegistrationLimits {
    /// Whether areas the genome doesn't have are made
    pub creates_missing_areas: bool,
    pub max_areas: u64,
    pub max_voxels: u64,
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
            rest_limits: None,
        },
    )
}

impl<FIQ: FeagiIndexQuantization> UnitAreasResponder<FIQ> {
    pub fn allow_rest_registrations(&mut self, limits: RestRegistrationLimits) {
        self.rest_limits = Some(limits);
    }

    /// Makes what the units lack and passes the registration on to be kept. Gives the areas made. Claims no area, as no
    /// agent is connected by this
    pub(crate) async fn register_by_rest(
        &mut self,
        genome: &mut GenomeDesigner<FIQ>,
        agent_id: &str,
        units: &[CorticalUnitSpawnRequest],
        motor_rate_hz: Option<f32>,
        as_sent: Option<String>,
    ) -> Result<Vec<CorticalIdentifier>, RestRefusal> {
        let limits = self.rest_limits.ok_or(RestRefusal::NotAllowed)?;
        if agent_id.is_empty() || agent_id.len() > MAX_AGENT_ID_BYTES {
            return Err(RestRefusal::AgentId);
        }
        let (mut number_areas, mut number_voxels) = (0u64, 0u64);
        for (unit, request) in units.iter().enumerate() {
            let checked = request.check().map_err(|_| UnitAreasError::UnitRefused { unit: unit as u8 })?;
            for area in checked.areas(0) {
                number_areas += 1;
                number_voxels = number_voxels.saturating_add(area.size().iter().map(|side| u64::from(*side)).product());
            }
        }
        if number_areas > limits.max_areas || number_voxels > limits.max_voxels {
            return Err(RestRefusal::TooMuch);
        }
        let bursts_per_second = genome.get_target_frequency().tick_frequency();
        if let Some(rate_hz) = motor_rate_hz.filter(|rate| is_above_burst_rate(*rate, bursts_per_second)) {
            return Err(RestRefusal::MotorRate { rate_hz, bursts_per_second });
        }
        // Before anything is made. The room stays, as nothing else sends on this channel while this borrows it
        if self.answers.remaining() == 0 {
            return Err(RestRefusal::Busy);
        }
        let mut conflicts = Vec::new();
        let mut made = Vec::new();
        match find_unit_areas(genome, units, &mut conflicts) {
            Ok(_) => {}
            Err(UnitAreasError::SizeDiffers) => return Err(RestRefusal::SizeDiffers(conflicts)),
            Err(UnitAreasError::AreaMissing { .. }) if limits.creates_missing_areas => {
                made = genome.create_missing_unit_areas(units, is_supported).await.map_err(UnitAreasError::from)?;
            }
            Err(error) => return Err(error.into()),
        }
        let mut answer = UnitAreasAnswer::new_for_recycler();
        answer.kind = UnitAreasAnswerKind::Registered;
        answer.registered = Some((agent_id.to_owned(), units.to_vec(), as_sent));
        // There is room, so this only fails when the brain is shutting down
        self.answers.try_send(answer).map_err(|_| if made.is_empty() { RestRefusal::Busy } else { RestRefusal::NotKept })?;
        Ok(made)
    }

    /// Answers the next question, if there is one. Returns whether one was answered
    pub(crate) async fn answer_next(&mut self, genome: &mut GenomeDesigner<FIQ>) -> bool {
        let Ok(mut received) = self.questions.try_recv_ref() else { return false };
        // Taken out, as the channel must not be held while areas are made
        let question = core::mem::take(&mut *received);
        drop(received);
        if question.kind == UnitAreasQuestionKind::Release {
            genome.release_areas_used_by_agent(question.number);
            self.sensors.remove(&question.number);
            return true;
        }
        let mut answer = UnitAreasAnswer::new_for_recycler();
        let mut looked = find_unit_areas(genome, &question.units, &mut answer.size_conflicts);
        let mut made = Vec::new();
        if let (Err(UnitAreasError::AreaMissing { .. }), Some(limits)) = (&looked, &question.creation) {
            looked = match self.create_missing(genome, &question, limits).await {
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
        // If it doesn't fit, whoever asked gave up on several answers already, and releases the areas when it gives up on this one
        let _ = self.answers.try_send(answer);
        true
    }

    /// Makes what is missing, if nothing else stands in the way of the registration
    async fn create_missing(
        &mut self,
        genome: &mut GenomeDesigner<FIQ>,
        question: &UnitAreasQuestion,
        limits: &CreationLimits,
    ) -> Result<Vec<CorticalIdentifier>, UnitAreasError> {
        let (stimulated, _) = find_stimulated_areas(genome, &question.stimulated_areas)?;
        let voxels = |size: &[u32; 3]| size.iter().map(|side| u64::from(*side)).product::<u64>();
        if stimulated.iter().map(|area| voxels(&area.size)).sum::<u64>() > limits.max_stimulated_voxels {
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
        genome.create_missing_unit_areas(&question.units, is_supported).await.map_err(|not_made| {
            let error = UnitAreasError::from(not_made);
            if matches!(error, UnitAreasError::NotCreated { reason: CreationFailure::NotEnoughMemory { .. }, .. }) {
                self.refused_for_memory = Some((question.units.clone(), genome.structure_version(), error));
            }
            error
        })
    }

    /// Says that all areas found so far can't be used any more. To be called when the whole genome was replaced, before the next
    /// question is answered. False if there is no room, and it has to be called again
    // TODO nothing calls it yet, as no request can replace the genome
    #[must_use]
    pub fn tell_areas_changed(&self) -> bool {
        let mut answer = UnitAreasAnswer::new_for_recycler();
        answer.kind = UnitAreasAnswerKind::AreasChanged;
        self.answers.try_send(answer).is_ok()
    }

    /// Passes on what is stimulated by hand. False if there is no room, and nothing was passed on
    #[must_use]
    pub(crate) fn stimulate(&self, stimuli: Stimuli<FIQ>) -> bool {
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

pub(crate) fn find_stimulated_area<FIQ: FeagiIndexQuantization>(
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

/// Not connected yet: pictures and grids that say what changed since the last frame, which has to be added up, and units with
/// rules of their own for how their values are written (on and off, text, sound, notes, and the joints of a pose)
fn is_supported(unit_area: &UnitArea) -> bool {
    match (unit_area.unit(), unit_area.coding()) {
        (Unit::Sensor(_), AreaCoding::Percentage { frames, .. }) => frames == Frames::Absolute,
        (Unit::Sensor(sensor), AreaCoding::Picture { frames } | AreaCoding::Grid { frames }) => {
            frames == Frames::Absolute && matches!(sensor.definition().coder, CoderRule::Picture | CoderRule::Grid)
        }
        (Unit::Motor(_), AreaCoding::Percentage { .. }) => true,
        (Unit::Motor(motor), AreaCoding::Picture { frames } | AreaCoding::Grid { frames }) => {
            frames == Frames::Absolute && matches!(motor.definition().coder, CoderRule::Picture | CoderRule::Grid)
        }
        _ => false,
    }
}
