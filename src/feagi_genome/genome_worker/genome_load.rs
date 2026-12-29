//! Loading a genome into a running server: what is loaded, the checks made while the old brain still runs, the build of the
//! new brain, and what the genome file worker and the genome manager tell each other meanwhile.
//!
//! The file worker does everything that takes long. The manager keeps answering, and only swaps the brains: the file worker asks it
//! to start, then to replace the brain, waits for the manager's signal that the old one is gone, builds, and hands the new one over

use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::AmalgamationPendingSummary;
use crate::feagi_genome::data::genomes::designer::{GenomeConnectomeEditError, GenomeDesigner, LoadGenomeError};
use crate::feagi_genome::data::genomes::file::{kind_of_file_start, GenomeFileKind, GenomeFileLoadError};
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{GenomeLoadError, OwnerDamage, GenomePart, LeftOut};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use crate::basis::feagi_error;
use crate::basis::observability::component;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use crate::basis::parallelism::feagi_channel::request_response_channel::FeagiRequestResponseChannelBackend;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditError;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepClear};
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use crate::feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};

/// Longest genome file that is loaded
// Bytes of a file, not a quantity of the brain: fixed
pub const MAX_GENOME_FILE_BYTES: usize = 64 * 1024 * 1024;

/// The genomes that are part of the program, as genome files
#[derive(Debug, Clone, Copy, Default)]
pub struct BuiltInGenomes {
    pub barebones: Option<&'static [u8]>,
    pub essential: Option<&'static [u8]>,
}

//region Between the file worker and the genome manager

/// What the file worker asks of the genome manager during a load, in this order
#[allow(clippy::large_enum_variant)]
pub enum LoadStep<FIQ: FeagiIndexQuantization> {
    Nothing,
    /// A genome is checked. No edit of the brain may get lost, so none is taken
    Start,
    /// The checks refused it. The old brain stays
    Refused,
    /// The genome is good. The manager stops and drops the old brain, and then signals
    Replace,
    /// The new brain, or none as the build failed
    Built(Option<GenomeDesigner<FIQ>>),
    /// The scope that came with the load that is built next
    Scope(Option<String>),
    /// A reset: the engine holds nothing any more, and no brain follows
    Reset,
    /// A block that passed the checks waits to be added to the running brain. This isn't a step of a load
    Queue(AmalgamationPendingSummary, BrainRegionID, GenomeStorageLite<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> Recyclable for LoadStep<FIQ> {
    fn new_for_recycler() -> Self {
        Self::Nothing
    }
}

/// Whether the manager could do the step. For a new brain, how many agents it forgot for its scope
pub struct LoadStepDone(pub Result<u32, GenomeLoadError>);

impl Recyclable for LoadStepDone {
    fn new_for_recycler() -> Self {
        Self(Ok(0))
    }
}

/// Held by the genome file worker
pub type LoadStepRequester<FIQ> = FeagiRequesterAlloc<LoadStep<FIQ>, LoadStepDone>;

/// Held by the genome manager
pub type LoadStepResponder<FIQ> = FeagiResponderAlloc<LoadStep<FIQ>, LoadStepDone>;

pub fn create_load_step_channels<FIQ: FeagiIndexQuantization>() -> (LoadStepRequester<FIQ>, LoadStepResponder<FIQ>) {
    // One load at a time, one step at a time
    FeagiRequestResponseChannelsAllocBackend::create_channels(1)
}

//endregion

//region Checks

/// Which genome to load
pub enum GenomeSource {
    /// The bytes of a genome file
    Upload(Vec<u8>),
    Barebones,
    Essential,
}

/// A genome that passed the checks
pub(in crate::feagi_genome) struct Checked<FIQ: FeagiIndexQuantization> {
    pub genome: GenomeStorageLiteOrFull<FIQ>,
    pub cortical_areas: u32,
    pub brain_regions: u32,
    /// What the brain had that the file does not hold
    pub left_out: LeftOut,
}

/// Everything that can be told before the old brain is touched
pub(in crate::feagi_genome) fn check<FIQ: FeagiIndexQuantization>(
    source: GenomeSource,
    built_ins: &BuiltInGenomes,
) -> Result<Checked<FIQ>, GenomeLoadError> {
    let built_in = |genome: Option<&'static [u8]>| read_file::<FIQ>(genome.ok_or(GenomeLoadError::BuiltInGenomeMissing)?);
    let connectome = matches!(&source, GenomeSource::Upload(bytes) if kind_of_file_start(bytes) == Some(GenomeFileKind::Connectome));
    let genome = match source {
        GenomeSource::Barebones => built_in(built_ins.barebones)?,
        GenomeSource::Essential => built_in(built_ins.essential)?,
        GenomeSource::Upload(bytes) => {
            if bytes.len() > MAX_GENOME_FILE_BYTES {
                return Err(GenomeLoadError::FileTooLarge);
            }
            read_file(&bytes)?
        }
    };
    if !genome.has_cortical_areas() {
        return Err(GenomeLoadError::GenomeWithoutCorticalAreas);
    }
    let (cortical_areas, brain_regions) = match &genome {
        GenomeStorageLiteOrFull::Lite(genome) => (genome.get_cortical_areas().len(), genome.get_inner_brain_regions().len() + 1),
        GenomeStorageLiteOrFull::Full(genome) => (genome.get_cortical_areas().len(), genome.get_inner_brain_regions().len() + 1),
    };
    // u32 holds the area count of every index level, and regions have no quantization type
    let count = |number: usize| u32::try_from(number).map_err(|_| GenomeLoadError::FileTooLarge);
    let left_out = left_out_of(&genome, connectome);
    Ok(Checked { genome, cortical_areas: count(cortical_areas)?, brain_regions: count(brain_regions)?, left_out })
}

/// What a learned file of this brain does not hold. A file of schema 13 says it; an older one may lack learned links and replay patterns
fn left_out_of<FIQ: FeagiIndexQuantization>(genome: &GenomeStorageLiteOrFull<FIQ>, connectome: bool) -> LeftOut {
    match genome {
        GenomeStorageLiteOrFull::Lite(_) => LeftOut::default(),
        GenomeStorageLiteOrFull::Full(genome) => match genome.learned() {
            Some(learned) => LeftOut { learned_links: false, replay_patterns: learned.replay_patterns_left_out, run_state: connectome },
            None => LeftOut {
                learned_links: !genome.get_learned_mappings().is_empty(),
                replay_patterns: genome.get_memory_inputs().values().any(|input| input.twin.is_some()),
                run_state: connectome,
            },
        },
    }
}

/// What the neural engine runs. It refuses the others itself, but in a load the old brain is gone by then
pub(in crate::feagi_genome) fn engine_runs(kind: NMKind) -> bool {
    match kind {
        NMKind::ExclusivePower(power) => matches!(power, NMExclusivePowerQuantKind::Float32(_)),
        NMKind::FeagiLegacy(_) | NMKind::FeagiLegacyMemory(_) => true,
        NMKind::ExclusiveDeath(_) | NMKind::FeagiSimple(_) | NMKind::FeagiAdvanced(_) => false,
    }
}

/// Refuses a genome with an area that the engine can't run. Must be asked while the old brain runs
pub(in crate::feagi_genome) fn check_runnable<FIQ: FeagiIndexQuantization>(genome: &GenomeStorageLiteOrFull<FIQ>) -> Result<(), GenomeLoadError> {
    let refused = match genome {
        GenomeStorageLiteOrFull::Lite(genome) => genome
            .get_cortical_areas()
            .values()
            .find(|area| !engine_runs(NMEnum::from(area.neurogenesis.copy_neurogenesis_as_generator::<FIQ>()).kind()))
            .map(|area| area.metadata.name.as_str()),
        GenomeStorageLiteOrFull::Full(genome) => genome
            .get_cortical_areas()
            .values()
            .find(|area| !engine_runs(NMEnum::from(area.neurogenesis.copy_neurogenesis_as_generator::<FIQ>()).kind()))
            .map(|area| area.metadata.name.as_str()),
    };
    let Some(name) = refused else {
        return Ok(());
    };
    feagi_error!(component::GENOME, "The neural engine can't run cortical area {name}, so the brain isn't loaded");
    Err(GenomeLoadError::NotImplemented)
}

fn read_file<FIQ: FeagiIndexQuantization>(bytes: &[u8]) -> Result<GenomeStorageLiteOrFull<FIQ>, GenomeLoadError> {
    GenomeStorageLiteOrFull::from_any_file_bytes(bytes).map_err(|error| {
        feagi_error!(component::GENOME, "The genome file can't be loaded. {error}");
        match error {
            GenomeFileLoadError::WrongMarker => GenomeLoadError::NotAGenome,
            GenomeFileLoadError::UnsupportedSchema { found, expected } => GenomeLoadError::UnsupportedVersion { found, expected },
            GenomeFileLoadError::IndexSizeLevelMismatch { found, expected } => GenomeLoadError::WrongIndexSize { found, expected },
            GenomeFileLoadError::IsAGenomePlus => GenomeLoadError::IsAGenomePlus,
            GenomeFileLoadError::IsAConnectome => GenomeLoadError::IsAConnectome,
            GenomeFileLoadError::OwnedAreaMissing(id) => GenomeLoadError::AgentsDamaged(OwnerDamage::AreaMissing(id.to_base_64())),
            GenomeFileLoadError::AreaOwnedTwice(id) => GenomeLoadError::AgentsDamaged(OwnerDamage::AreaShared(id.to_base_64())),
            GenomeFileLoadError::OwnerListedTwice => GenomeLoadError::AgentsDamaged(OwnerDamage::ListedTwice),
            GenomeFileLoadError::OwnedUnitWithoutAreas => GenomeLoadError::AgentsDamaged(OwnerDamage::UnitWithoutAreas),
            GenomeFileLoadError::OwnedAreaDiffers(id) => GenomeLoadError::AgentsDamaged(OwnerDamage::AreaDiffers(id.to_base_64())),
            _ => GenomeLoadError::FileDamaged,
        }
    })
}

//endregion

//region Build

/// Drops whatever the engine holds. False if it doesn't answer or refuses
pub(in crate::feagi_genome) async fn clear<FIQ: FeagiIndexQuantization>(connectome: &mut ConnectomeRequester<FIQ, SingleEngineIndexing>) -> bool {
    let request = NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, ConnectomeReshapeStepClear.into());
    matches!(connectome.make_request(request).await, Ok(NeuralProcessingUnitResultant::ConnectomeEdit(_, Ok(_))))
}

/// Builds the brain in the engine, which the old one must be gone from
pub(in crate::feagi_genome) async fn build<FIQ: FeagiIndexQuantization>(
    genome: GenomeStorageLiteOrFull<FIQ>,
    mut connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
) -> Result<GenomeDesigner<FIQ>, GenomeLoadError> {
    if !clear(&mut connectome).await {
        feagi_error!(component::GENOME, "The engine did not drop its connectome, so no other genome can be loaded");
        return Err(GenomeLoadError::EngineGone);
    }
    match GenomeDesigner::new_from_lite_or_full(genome, connectome.clone()).await {
        Ok(designer) => Ok(designer),
        Err(error) => {
            feagi_error!(component::GENOME, "The brain could not be built, at the step `{}`. {error}", part_of(&error));
            // No half built brain is left
            let _ = clear(&mut connectome).await;
            Err(match memory_limit_of(&error) {
                Some(most_bytes) => GenomeLoadError::BrainTooLarge { limit_mb: most_bytes / (1024 * 1024) },
                None => GenomeLoadError::BuildFailed { part: part_of(&error) },
            })
        }
    }
}

/// The engine's memory limit, if that is what refused the build
fn memory_limit_of<FIQ: FeagiIndexQuantization>(error: &LoadGenomeError<FIQ>) -> Option<u64> {
    let edit = match error {
        LoadGenomeError::CorticalArea { error, .. } | LoadGenomeError::Mapping { error, .. } => error,
        LoadGenomeError::MemoryInput(error) | LoadGenomeError::LearnedMapping(error) | LoadGenomeError::Modulators(error) => error,
        _ => return None,
    };
    match edit {
        GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory {
            most_bytes,
            ..
        })) => Some(*most_bytes),
        _ => None,
    }
}

fn part_of<FIQ: FeagiIndexQuantization>(error: &LoadGenomeError<FIQ>) -> GenomePart {
    match error {
        LoadGenomeError::UnreachableRegion(_) => GenomePart::BrainRegion,
        LoadGenomeError::CorticalArea { .. } => GenomePart::CorticalArea,
        LoadGenomeError::Mapping { .. } => GenomePart::Connection,
        LoadGenomeError::MemoryInput(_) => GenomePart::MemoryInput,
        LoadGenomeError::LearnedMapping(_) => GenomePart::LearnedConnection,
        LoadGenomeError::Modulators(_) => GenomePart::Modulators,
        _ => GenomePart::Brain,
    }
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

    /// Asked here, as a web call may refuse a long body before the file is checked
    #[test]
    fn a_file_is_refused_for_its_length_only_over_64_mib() {
        let checked = |length| check::<FeagiIndexQuantizationLegacy>(GenomeSource::Upload(vec![0; length]), &BuiltInGenomes::default()).err();
        assert!(matches!(checked(16 * 1024 * 1024 + 1), Some(GenomeLoadError::NotAGenome)));
        assert!(matches!(checked(64 * 1024 * 1024), Some(GenomeLoadError::NotAGenome)));
        assert!(matches!(checked(64 * 1024 * 1024 + 1), Some(GenomeLoadError::FileTooLarge)));
    }
}
