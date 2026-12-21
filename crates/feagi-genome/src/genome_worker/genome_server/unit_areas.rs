//! Finds the cortical areas of sensor and motor units, for whatever connects bodies to the brain. Not a request
//! category, as the answer is only of use next to the burst engine

use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_unit::{AreaCoding, CorticalUnitSpawnRequest, Frames, Unit, UnitArea};
use crate::data::genomes::designer::GenomeDesigner;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelBuilder;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_io_units::CoderRule;

/// How many questions and answers can wait
const CHANNEL_SLOTS: usize = 4;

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
}

/// What an answer says
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnitAreasAnswerKind {
    /// Which areas belong to the units of the question with the same number, or why they could not be found
    #[default]
    Find,
    /// Not an answer to a question. All areas found before may be gone or be others, so they must not be used any more
    AreasChanged,
}

pub struct UnitAreasAnswer<FIQ: FeagiIndexQuantization> {
    /// Of the question. Only for `Find`
    pub number: u32,
    pub kind: UnitAreasAnswerKind,
    /// All areas of all units, in the order of the units and their area numbers. Empty if `refused`
    pub areas: Vec<FoundUnitArea<FIQ>>,
    /// Why not all areas could be found, if so
    pub refused: Option<UnitAreasError>,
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

/// `unit` is the place of the unit in the question
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnitAreasError {
    #[error("Unit {unit} asks for something its kind does not allow")]
    UnitRefused { unit: u8 },
    #[error("The genome has no area {area} of unit {unit}")]
    AreaMissing { unit: u8, area: u8 },
    #[error("Area {area} of unit {unit} has another size or number of channels in the genome: {found:?} instead of {asked:?}")]
    SizeDiffers { unit: u8, area: u8, asked: [u32; 3], found: [u32; 3] },
    #[error("Area {area} of unit {unit} is of a kind that can't be connected yet")]
    NotSupportedYet { unit: u8, area: u8 },
}

impl Recyclable for UnitAreasQuestion {
    fn new_for_recycler() -> Self {
        Self::default()
    }

    fn recycle_self(&mut self) {
        self.units.clear();
    }
}

impl<FIQ: FeagiIndexQuantization> Recyclable for UnitAreasAnswer<FIQ> {
    fn new_for_recycler() -> Self {
        Self {
            number: 0,
            kind: UnitAreasAnswerKind::Find,
            areas: Vec::new(),
            refused: None,
        }
    }

    fn recycle_self(&mut self) {
        self.kind = UnitAreasAnswerKind::Find;
        self.areas.clear();
        self.refused = None;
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
}

pub fn create_unit_areas_channels<FIQ: FeagiIndexQuantization>() -> (UnitAreasRequester<FIQ>, UnitAreasResponder<FIQ>) {
    let (questions, questions_receiver) = FeagiChannelAllocBuilder::create_channels(CHANNEL_SLOTS);
    let (answers, answers_receiver) = FeagiChannelAllocBuilder::create_channels(CHANNEL_SLOTS);
    (
        UnitAreasRequester {
            questions,
            answers: answers_receiver,
        },
        UnitAreasResponder {
            questions: questions_receiver,
            answers,
        },
    )
}

impl<FIQ: FeagiIndexQuantization> UnitAreasResponder<FIQ> {
    /// Answers the next question, if there is one. Returns whether one was answered
    pub(crate) fn answer_next(&self, genome: &mut GenomeDesigner<FIQ>) -> bool {
        let Ok(question) = self.questions.try_recv_ref() else { return false };
        if question.kind == UnitAreasQuestionKind::Release {
            genome.release_areas_used_by_agent(question.number);
            return true;
        }
        let (areas, refused) = match find_unit_areas(genome, &question.units) {
            Ok((areas, ids)) => {
                // Noted before the answer is sent, and by the same loop that deletes, so nothing can delete them in between
                genome.note_areas_used_by_agent(question.number, ids);
                (areas, None)
            }
            Err(error) => (Vec::new(), Some(error)),
        };
        let answer = UnitAreasAnswer {
            number: question.number,
            kind: UnitAreasAnswerKind::Find,
            areas,
            refused,
        };
        // If it doesn't fit, whoever asked gave up on several answers already, and releases the areas when it gives up on this one
        let _ = self.answers.try_send(answer);
        true
    }

    /// Says that all areas found so far can't be used any more. To be called when the whole genome was replaced, before the next
    /// question is answered. False if there is no room, and it has to be called again
    // TODO nothing calls it yet, as no request can replace the genome
    #[must_use]
    pub fn tell_areas_changed(&self) -> bool {
        let answer = UnitAreasAnswer {
            number: 0,
            kind: UnitAreasAnswerKind::AreasChanged,
            areas: Vec::new(),
            refused: None,
        };
        self.answers.try_send(answer).is_ok()
    }
}

fn find_unit_areas<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    units: &[CorticalUnitSpawnRequest],
) -> Result<(Vec<FoundUnitArea<FIQ>>, Vec<CorticalIdentifier>), UnitAreasError> {
    let mut found = Vec::new();
    let mut ids = Vec::new();
    for (unit, request) in units.iter().enumerate() {
        let unit = unit as u8;
        let checked = request.check().map_err(|_| UnitAreasError::UnitRefused { unit })?;
        // Where a new unit would go doesn't matter here
        for asked in checked.areas(0) {
            let asked_area = asked.unit_area();
            let area = asked_area.area();
            let (cortical_id, (container, context)) = genome
                .get_cortical_areas()
                .iter()
                .find(|(_, (container, _))| {
                    container
                        .get_unit_area()
                        .is_some_and(|unit_area| unit_area.occupies_same_place(&asked_area))
                })
                .ok_or(UnitAreasError::AreaMissing { unit, area })?;
            let unit_area = container.get_unit_area().expect("was just compared");

            let not_supported = UnitAreasError::NotSupportedYet { unit, area };
            if !is_supported(&unit_area) {
                return Err(not_supported);
            }
            let neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> = container
                .neurogenesis
                .copy_neurogenesis_as_generator::<FIQ>()
                .into_storage_or_generator::<FIQ>()
                .into();
            let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))) = neurogenesis
            else {
                return Err(not_supported);
            };
            let layout = generator.neuron_layout;
            let [x, y, z, density] = layout.get_cortical_layout_context().as_slice().map(|side| side.quant_to_usize() as u32);
            if density != 1 {
                return Err(not_supported);
            }
            let size = [x, y, z];
            let has_other_channels = unit_area.channels().is_some() && unit_area.channels() != asked_area.channels();
            if size != asked.size() || has_other_channels {
                return Err(UnitAreasError::SizeDiffers {
                    unit,
                    area,
                    asked: asked.size(),
                    found: size,
                });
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
    Ok((found, ids))
}

/// Not connected yet: changes since the last frame, which have to be added up, sensors with rules of their own for frames that
/// come together (on and off, text, sound, notes), and motors that need the potential a neuron fired with
fn is_supported(unit_area: &UnitArea) -> bool {
    match (unit_area.unit(), unit_area.coding()) {
        (Unit::Sensor(_), AreaCoding::Percentage { frames, .. }) => frames == Frames::Absolute,
        (Unit::Sensor(sensor), AreaCoding::Picture { frames } | AreaCoding::Grid { frames }) => {
            frames == Frames::Absolute && matches!(sensor.definition().coder, CoderRule::Picture | CoderRule::Grid)
        }
        (Unit::Motor(_), AreaCoding::Percentage { .. }) => true,
        _ => false,
    }
}
