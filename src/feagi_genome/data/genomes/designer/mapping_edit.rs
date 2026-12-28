//! Editing the mappings between cortical areas in the genome and the connectome together

use super::modulators::LeftOut;
use super::{BoardRuleError, ConnectivityRulesDesignerContext, CorticalMappingDesignerContext, GenomeConnectomeEditError, GenomeDesigner};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMappingIdentifier;
use crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::modulator::ModulatorListError;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::feagi_genome::data::containers::modulator::acts_on_mappings;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperInitError;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleInternal, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticPropertiesError,
    SMV2VPlasticQuantEnum,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use std::collections::HashMap;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{AxonBundleRemovalRefusal, ConnectomeEditCheckAxonBundleRemoval, ConnectomeEditResultantEnum};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisPropertiesTag;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepAxonBundlePlasticityReplace, ConnectomeReshapeStepAxonBundleRemove, ConnectomeReshapeStepResultantEnum,
};

/// Why a mapping could not be deleted. Each, except `Connectome`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum DeleteMappingError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    /// The playback goes with the memory input it plays back
    #[error("The connection from {from} to {to} is the playback of a twin, which can't be deleted on its own")]
    MemoryInputNotEditable { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("Cortical area {0} plays back the memory input, and is used by something connected to the brain")]
    TwinUsedByAgent(CorticalIdentifier),
    #[error("The connectome refuses to remove an axon bundle of the mapping from {from} to {to}")]
    EngineRefusedRemoval { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    /// The connectome failed after some of the axon bundles were removed
    #[error(transparent)]
    Connectome(GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<GenomeConnectomeEditError<FIQ>> for DeleteMappingError<FIQ> {
    fn from(error: GenomeConnectomeEditError<FIQ>) -> Self {
        match error {
            GenomeConnectomeEditError::EngineDamaged => Self::EngineDamaged,
            other => Self::Connectome(other),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Deletes the mapping from one area to another, with every synapse of it, or the memory input with its twin and the learned mapping with its links. A pair that has no mapping is left as it is. Everything is
    /// checked first, so a refusal changes nothing. The connectome is paused for the edit, and resumed at the end
    pub(in crate::feagi_genome) async fn delete_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<(), DeleteMappingError<FIQ>> {
        let result = self.delete_mapping_edit(source, destination).await;
        self.refresh_ports();
        result
    }

    async fn delete_mapping_edit(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<(), DeleteMappingError<FIQ>> {
        if self.is_engine_damaged {
            return Err(DeleteMappingError::EngineDamaged);
        }
        for id in [&source, &destination] {
            if !self.cortical_areas.contains_key(id) {
                return Err(DeleteMappingError::CorticalAreaNotFound(*id));
            }
        }
        let input_id = CorticalMappingMemoryInputIdentifier { source, memory: destination };
        if self.memory_inputs.contains_key(&input_id) {
            self.remove_memory_input(input_id).await?;
        } else if self.is_playback(&source, &destination) {
            return Err(DeleteMappingError::MemoryInputNotEditable { from: source, to: destination });
        }
        self.remove_learned_mapping(source, destination).await?;
        let pair = CorticalMappingVoxelToVoxelIdentifier { source, destination };
        let Some((_, context)) = self.mappings_voxel_to_voxel.get(&pair) else {
            return Ok(());
        };
        let mut bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>> = context.axon_bundle_indexes.values().copied().collect();
        bundles.sort_by_key(|bundle| bundle.quant_to_usize());

        // Asked of the connectome without pausing it
        if !self.bundles_can_be_removed(&pair, &bundles).await? {
            return Err(DeleteMappingError::EngineRefusedRemoval { from: source, to: destination });
        }

        let edit_paused = self.edit_will_pause();
        let result = self.remove_axon_bundles_of(&[pair], &bundles).await;
        if result.is_ok() {
            self.forget_mapping(&pair);
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        Ok(resumed?)
    }

    /// Removes the axon bundles of some mappings from the connectome only, and before that the lists of modulators of those mappings. If that
    /// fails, the lists are put back
    async fn remove_axon_bundles_of(
        &mut self,
        pairs: &[CorticalMappingVoxelToVoxelIdentifier],
        bundles: &[EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>],
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        self.leave_out_modulators(LeftOut::Mappings(pairs)).await?;
        let removed = self.remove_axon_bundles(bundles.to_vec()).await;
        if removed.is_err() {
            let _ = self.restore_modulators().await;
        }
        removed
    }

    /// Asks the connectome, without pausing it, whether it removes every one of the axon bundles of a mapping, once its lists of modulators are
    /// taken off
    async fn bundles_can_be_removed(&mut self, pair: &CorticalMappingVoxelToVoxelIdentifier, bundles: &[EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>]) -> Result<bool, GenomeConnectomeEditError<FIQ>> {
        for bundle in bundles {
            let refusal = match self.request_edit(ConnectomeEditCheckAxonBundleRemoval { bundle: *bundle }.into()).await? {
                ConnectomeEditResultantEnum::CheckAxonBundleRemoval(answer) => answer.0,
                _ => return Err(FeagiRequestResponseError::UnexpectedResponse.into()),
            };
            match refusal {
                None => {}
                Some(AxonBundleRemovalRefusal::HasMappingList) if self.has_modulators(LeftOut::Mappings(core::slice::from_ref(pair))) => {}
                Some(_) => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Whether the connection from one area to another is a memory input, the playback of a twin, or a learned mapping, and not a mapping.
    /// None of them can be given the rules of a mapping
    fn is_memory_input_pair(&self, source: &CorticalIdentifier, destination: &CorticalIdentifier) -> bool {
        self.memory_inputs.contains_key(&CorticalMappingMemoryInputIdentifier { source: *source, memory: *destination })
            || self.is_playback(source, destination)
            || self.learned_mappings.contains_key(&CorticalMappingLearnedMappingIdentifier { source: *source, destination: *destination })
    }

    /// Whether one area is a memory area, and the other a twin it plays a memory input back to
    fn is_playback(&self, memory: &CorticalIdentifier, twin: &CorticalIdentifier) -> bool {
        self.memory_inputs.iter().any(|(input_id, input)| input_id.memory == *memory && input.twin == Some(*twin))
    }

    /// Removes these axon bundles from the connectome only, all or none
    pub(super) async fn remove_axon_bundles(&mut self, bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        if bundles.is_empty() {
            return Ok(());
        }
        match self.request_edit(ConnectomeReshapeStepAxonBundleRemove { bundles }.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundleRemove(_)) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Changes the genome as the connectome removed every axon bundle of the mapping: the mapping, the uses of its connectivity rules,
    /// and the connection noted on both areas if nothing else connects them
    pub(super) fn forget_mapping(&mut self, pair: &CorticalMappingVoxelToVoxelIdentifier) {
        let Some((mapping, _)) = self.mappings_voxel_to_voxel.remove(pair) else { return };
        for entry in mapping.get_mappings().values() {
            if let Some((_, rule)) = self.connectivity_rules.get_mut(&entry.connectivity_rule_id()) {
                rule.number_uses = rule.number_uses.saturating_sub(1);
            }
        }
        self.forget_connection(&pair.source, &pair.destination);
    }

    /// Takes the connection noted on both areas away, if nothing connects them any more
    pub(super) fn forget_connection(&mut self, source: &CorticalIdentifier, destination: &CorticalIdentifier) {
        if self.is_connected(source, destination) {
            return;
        }
        if let Some((_, context)) = self.cortical_areas.get_mut(source) {
            context.outgoing_mappings.remove(destination);
        }
        if let Some((_, context)) = self.cortical_areas.get_mut(destination) {
            context.incoming_mappings.remove(source);
        }
    }
}

//region Replacing a mapping

/// The rules of a new mapping, each made for the layouts of the two areas
pub(super) type PreparedRules<FIQ> = Vec<(NewMappingRule, SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>)>;

/// The entries of a new mapping that the connectome holds: the connectivity rule, the axon bundle, and what the genome keeps
type AddedEntries<FIQ> = Vec<(NewMappingRule, EngineAxonBundleIndex<<FIQ as FeagiIndexQuantization>::AxonBundleIndexCountQuant>, SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>)>;

/// What a requested rule does to the signal: it multiplies it by a fixed number, or it learns the weights
#[derive(Clone, Debug)]
pub(in crate::feagi_genome) enum NewMappingKind {
    /// The synapses pass on the signal multiplied by this number, which may be below 0
    Fixed { multiplier: f32 },
    /// The synapses have weights of their own that change by these settings. Mode `Off` learns nothing, and keeps the weights
    Learning(SMV2VPlasticDataAxonBundleProperties),
}

/// One rule of the mapping that replaces another: which connectivity rule, what it does to the signal, after how many bursts it arrives, and
/// which modulators act on it
#[derive(Clone, Debug)]
pub(in crate::feagi_genome) struct NewMappingRule {
    pub rule: ConnectivityRuleIdentifier,
    pub kind: NewMappingKind,
    pub delay: SynapticDelay,
    /// In the order their effects are combined
    pub modulators: Vec<ModulatorID>,
}

impl NewMappingRule {
    /// A rule that multiplies by a fixed number, without modulators
    pub(in crate::feagi_genome) fn fixed(rule: ConnectivityRuleIdentifier, multiplier: f32, delay: SynapticDelay) -> Self {
        Self { rule, kind: NewMappingKind::Fixed { multiplier }, delay, modulators: Vec::new() }
    }

    /// The number the signal is multiplied by, with its sign. For a rule that learns, the size of the weights it starts with
    fn signed_multiplier(&self) -> f32 {
        match &self.kind {
            NewMappingKind::Fixed { multiplier } => *multiplier,
            NewMappingKind::Learning(properties) => signed_start_weight(properties),
        }
    }
}

fn signed_start_weight(properties: &SMV2VPlasticDataAxonBundleProperties) -> f32 {
    if properties.is_inhibitory {
        -properties.start_weight
    } else {
        properties.start_weight
    }
}

/// How a replaced mapping was applied
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::feagi_genome) enum MappingApplied {
    /// Nothing changed, or only plasticity settings and modulators were set where the synapses stand. Learned weights stay
    InPlace,
    /// Axon bundles were added or removed
    Rebuilt,
}

/// Why a mapping could not be replaced. Each, except `AddRefused`, `Connectome` and `EngineDamaged`, is found before anything is changed.
/// After `AddRefused` the old mapping is untouched too, and after a refused plasticity step the steps before it are undone
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum ReplaceMappingError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    /// A memory input, the playback of a twin and a learned mapping take no rules of a mapping, and the playback can't be deleted
    #[error("The connection from {from} to {to} is a memory input, the playback of a twin or a learned mapping, and not a mapping")]
    MemoryInputNotEditable { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("Cortical area {0} plays back the memory input, and is used by something connected to the brain")]
    TwinUsedByAgent(CorticalIdentifier),
    #[error(transparent)]
    BoardRule(#[from] BoardRuleError),
    #[error("Cortical area {0} has no voxels to connect, as it is a memory area")]
    NotVoxelArea(CorticalIdentifier),
    #[error("The connectivity rule {0:?} is not in this genome")]
    UnknownRule(ConnectivityRuleIdentifier),
    #[error("The connectivity rule {0:?} can't be made for the layouts of these two areas")]
    RuleCannotSpawnMapper(ConnectivityRuleIdentifier),
    #[error("The connectivity rule {0:?} would make more synapses than the connectome can index")]
    TooManySynapses(ConnectivityRuleIdentifier),
    #[error("A multiplier is not a finite number")]
    MultiplierNotFinite,
    /// The settings of a rule that learns are ones the model can't learn with
    #[error("A connection can't learn with these settings: {0}")]
    PlasticSettings(SMV2VPlasticPropertiesError),
    #[error("The modulators of a rule are refused: {0}")]
    Modulators(ModulatorListError),
    /// A brain could learn to reward itself
    #[error("Something learns into cortical area {0}, which would give a reward to something that learns")]
    LearningIntoRewardDriver(CorticalIdentifier),
    #[error("The connectome refuses to remove an axon bundle of the mapping from {from} to {to}")]
    EngineRefusedRemoval { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    /// The connectome refused to add a new axon bundle (memory limit, too many synapses, indexes). The old mapping is as it was
    #[error("The connectome refused to add an axon bundle: {0}. While the new synapses are made, the old ones are still held")]
    AddRefused(GenomeConnectomeEditError<FIQ>),
    /// The connectome failed after the new axon bundles were added and before the old ones were removed, or refused a plasticity step or the
    /// modulators (the steps before it were undone)
    #[error(transparent)]
    Connectome(GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<GenomeConnectomeEditError<FIQ>> for ReplaceMappingError<FIQ> {
    fn from(error: GenomeConnectomeEditError<FIQ>) -> Self {
        match error {
            GenomeConnectomeEditError::EngineDamaged => Self::EngineDamaged,
            other => Self::Connectome(other),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> From<DeleteMappingError<FIQ>> for ReplaceMappingError<FIQ> {
    fn from(error: DeleteMappingError<FIQ>) -> Self {
        match error {
            DeleteMappingError::CorticalAreaNotFound(id) => Self::CorticalAreaNotFound(id),
            DeleteMappingError::MemoryInputNotEditable { from, to } => Self::MemoryInputNotEditable { from, to },
            DeleteMappingError::TwinUsedByAgent(twin) => Self::TwinUsedByAgent(twin),
            DeleteMappingError::EngineRefusedRemoval { from, to } => Self::EngineRefusedRemoval { from, to },
            DeleteMappingError::EngineDamaged => Self::EngineDamaged,
            DeleteMappingError::Connectome(error) => Self::Connectome(error),
        }
    }
}

//region Pairing

/// What a stored entry does, as far as a request can say it
enum StoredKind<FIQ: FeagiIndexQuantization> {
    Fixed { multiplier: f32 },
    Plastic {
        properties: SMV2VPlasticDataAxonBundleProperties,
        /// Belongs to the brain: stays when the settings change
        internal: SMV2VPlasticDataAxonBundleInternal,
        mapper: ConnectivityRuleMapperEnum<FIQ>,
    },
}

/// A stored entry of the mapping, with the axon bundle that holds it
struct StoredRule<FIQ: FeagiIndexQuantization> {
    entry: MappingEntryID,
    bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    rule: ConnectivityRuleIdentifier,
    delay: SynapticDelay,
    kind: StoredKind<FIQ>,
    modulators: Vec<ModulatorID>,
}

impl<FIQ: FeagiIndexQuantization> StoredRule<FIQ> {
    fn signed_multiplier(&self) -> f32 {
        match &self.kind {
            StoredKind::Fixed { multiplier } => *multiplier,
            StoredKind::Plastic { properties, .. } => signed_start_weight(properties),
        }
    }
}

/// What a request would ask for to get the stored rule again, with its modulators. What was learned is not in it
impl<FIQ: FeagiIndexQuantization> From<StoredRule<FIQ>> for NewMappingRule {
    fn from(stored: StoredRule<FIQ>) -> Self {
        Self {
            rule: stored.rule,
            kind: match stored.kind {
                StoredKind::Fixed { multiplier } => NewMappingKind::Fixed { multiplier },
                StoredKind::Plastic { properties, .. } => NewMappingKind::Learning(properties),
            },
            delay: stored.delay,
            modulators: stored.modulators,
        }
    }
}

/// A stored entry as a request would give it. None if its axon bundle is not noted
fn stored_rule<FIQ: FeagiIndexQuantization>(
    entry: MappingEntryID,
    container: &CorticalMappingEntryContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
    context: &CorticalMappingDesignerContext<FIQ>,
) -> Option<StoredRule<FIQ>> {
    use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
    let kind = match container.synapse_model_parameters() {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => StoredKind::Fixed { multiplier: generator.axon_bundle_properties().multiplier.quant_to_f32() },
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => StoredKind::Plastic {
            properties: generator.copy_properties(),
            internal: *generator.axon_bundle_internal(),
            mapper: generator.connectivity_rule().clone(),
        },
    };
    Some(StoredRule {
        entry,
        bundle: *context.axon_bundle_indexes.get(&entry)?,
        rule: container.connectivity_rule_id(),
        delay: container.delay(),
        kind,
        modulators: container.modulators().to_vec(),
    })
}

/// The rounds in which a stored rule is given to a requested one. Earlier rounds come first, so that a rule finds its exact twin before it
/// takes one that has to change
#[derive(Clone, Copy)]
enum PairingRound {
    /// The same kind and the same settings
    Equal,
    /// A rule that doesn't learn, and a stored one that is switched off
    StoredOff,
    /// A rule that learns, and a stored one that learns or is switched off: new settings in place
    NewSettings,
    /// A rule that doesn't learn, and a stored one that learns: mode Off in place, the other settings stay
    SwitchOff,
}

/// Whether the stored rule serves the requested one in this round, whatever its modulators, as those can be set in place too. The inner option is the settings to set, None if nothing changes. Both
/// need the same connectivity rule, delay and signed multiplier
fn serves<FIQ: FeagiIndexQuantization>(
    round: PairingRound,
    new: &NewMappingRule,
    old: &StoredRule<FIQ>,
) -> Option<Option<SMV2VPlasticDataAxonBundleProperties>> {
    if new.rule != old.rule || new.delay != old.delay || new.signed_multiplier() != old.signed_multiplier() {
        return None;
    }
    match round {
        PairingRound::Equal => match (&new.kind, &old.kind) {
            (NewMappingKind::Fixed { .. }, StoredKind::Fixed { .. }) => Some(None),
            (NewMappingKind::Learning(asked), StoredKind::Plastic { properties, .. }) => (asked == properties).then_some(None),
            (NewMappingKind::Fixed { .. }, StoredKind::Plastic { .. }) => None,
            (NewMappingKind::Learning(_), StoredKind::Fixed { .. }) => None,
        },
        PairingRound::StoredOff => match (&new.kind, &old.kind) {
            (NewMappingKind::Fixed { .. }, StoredKind::Plastic { properties, .. }) => (properties.mode == PlasticityMode::Off).then_some(None),
            (NewMappingKind::Fixed { .. }, StoredKind::Fixed { .. }) => None,
            (NewMappingKind::Learning(_), StoredKind::Plastic { .. }) => None,
            (NewMappingKind::Learning(_), StoredKind::Fixed { .. }) => None,
        },
        PairingRound::NewSettings => match (&new.kind, &old.kind) {
            (NewMappingKind::Learning(asked), StoredKind::Plastic { .. }) => Some(Some(asked.clone())),
            (NewMappingKind::Learning(_), StoredKind::Fixed { .. }) => None,
            (NewMappingKind::Fixed { .. }, StoredKind::Plastic { .. }) => None,
            (NewMappingKind::Fixed { .. }, StoredKind::Fixed { .. }) => None,
        },
        PairingRound::SwitchOff => match (&new.kind, &old.kind) {
            (NewMappingKind::Fixed { .. }, StoredKind::Plastic { properties, .. }) => {
                Some(Some(SMV2VPlasticDataAxonBundleProperties { mode: PlasticityMode::Off, ..properties.clone() }))
            }
            (NewMappingKind::Fixed { .. }, StoredKind::Fixed { .. }) => None,
            (NewMappingKind::Learning(_), StoredKind::Plastic { .. }) => None,
            (NewMappingKind::Learning(_), StoredKind::Fixed { .. }) => None,
        },
    }
}

/// For each requested rule, the stored rule that serves it and settings to set, matching modulators first; None means rebuild.
fn pair_rules<FIQ: FeagiIndexQuantization>(
    new: &[NewMappingRule],
    old: &[StoredRule<FIQ>],
) -> Option<Vec<(usize, Option<SMV2VPlasticDataAxonBundleProperties>)>> {
    if new.len() != old.len() {
        return None;
    }
    let mut taken = vec![false; old.len()];
    let mut paired: Vec<Option<(usize, Option<SMV2VPlasticDataAxonBundleProperties>)>> = vec![None; new.len()];
    for round in [PairingRound::Equal, PairingRound::StoredOff, PairingRound::NewSettings, PairingRound::SwitchOff] {
        for (index, requested) in new.iter().enumerate() {
            if paired[index].is_some() {
                continue;
            }
            let mut serving = old.iter().enumerate().filter(|(place, _)| !taken[*place]).filter_map(|(place, stored)| Some((place, serves(round, requested, stored)?)));
            let first = serving.next();
            let same_modulators = first.iter().cloned().chain(serving).find(|(place, _)| old[*place].modulators == requested.modulators);
            if let Some((place, change)) = same_modulators.or(first) {
                taken[place] = true;
                paired[index] = Some((place, change));
            }
        }
    }
    paired.into_iter().collect()
}

/// A new list of modulators for an entry
struct ModulatorsChange {
    entry: MappingEntryID,
    after: Vec<ModulatorID>,
}

/// One plasticity step to send, with what the genome and an undo need
struct PlasticityChange<FIQ: FeagiIndexQuantization> {
    entry: MappingEntryID,
    bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    rule: ConnectivityRuleIdentifier,
    delay: SynapticDelay,
    before: SMV2VPlasticDataAxonBundleProperties,
    after: SMV2VPlasticDataAxonBundleProperties,
    /// The entry as the genome keeps it afterwards: the new properties and their scratch, with its internal part and mapper as they were
    genome_entry: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
}

//endregion

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// How many synapses the mapping from one area to another has, the learned ones included. 0 if they have none
    pub(in crate::feagi_genome) fn mapping_synapse_count(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> u64 {
        let learned = CorticalMappingLearnedMappingIdentifier { source, destination };
        let learned = self.learned_mappings.contains_key(&learned).then(|| self.learned_counts.get(&learned)).flatten();
        self.wired_synapse_count(source, destination) + learned.map_or(0, |&(count, _)| count.quant_to_u64_unchecked())
    }

    /// The synapses of the learned mapping of a pair and its synapse limit. None if the pair has none
    pub(in crate::feagi_genome) fn learned_synapse_counts(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> Option<(FIQ::SynapseIndexCountQuant, FIQ::SynapseIndexCountQuant)> {
        let learned = CorticalMappingLearnedMappingIdentifier { source, destination };
        self.learned_mappings.contains_key(&learned).then(|| self.learned_counts.get(&learned)).flatten().copied()
    }

    /// If an area is an end of a learned mapping, so that its counts grow while the brain learns
    pub(in crate::feagi_genome) fn has_learned_synapses(&self, id: CorticalIdentifier) -> bool {
        self.learned_mappings.keys().any(|pair| pair.source == id || pair.destination == id)
    }

    /// The synapses the rules made
    fn wired_synapse_count(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> u64 {
        let Some((mapping, _)) = self.mappings_voxel_to_voxel.get(&CorticalMappingVoxelToVoxelIdentifier { source, destination }) else { return 0 };
        mapping
            .get_mappings()
            .values()
            .map(|entry| match entry.synapse_model_parameters() {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => generator.connectivity_rule().number_of_neuron_pairs().quant_to_usize(),
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => generator.connectivity_rule().number_of_neuron_pairs().quant_to_usize(),
            } as u64)
            .sum()
    }

    /// How many synapses all mappings together have
    pub(in crate::feagi_genome) fn total_synapse_count(&self) -> u64 {
        let wired: u64 = self.mappings_voxel_to_voxel.keys().map(|pair| self.wired_synapse_count(pair.source, pair.destination)).sum();
        let learned = self.learned_counts.iter().filter(|(pair, _)| self.learned_mappings.contains_key(*pair));
        wired + learned.map(|(_, &(count, _))| count.quant_to_u64_unchecked()).sum::<u64>()
    }

    /// The layout of the voxels of an area. None if it has none, or does not exist
    pub(super) fn voxel_layout_of(&self, id: &CorticalIdentifier) -> Option<NeuronLayoutVoxel<FIQ>> {
        match self.cortical_areas.get(id)?.0.neurogenesis.get_layout_cortical_context::<FIQ>() {
            CorticalLayoutContextEnum::Voxel(dimensions) => Some(NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions)),
            CorticalLayoutContextEnum::Linear(_) => None,
        }
    }

    /// The settings of the stored rule of the mapping that has this connectivity rule and learns or is switched off. If several do, the one
    /// with the highest axon bundle index. None if the pair has none. What a left out number of a rule that learns is kept from
    pub(in crate::feagi_genome) fn stored_plasticity_of_rule(
        &self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        rule: ConnectivityRuleIdentifier,
    ) -> Option<SMV2VPlasticDataAxonBundleProperties> {
        let (mapping, context) = self.mappings_voxel_to_voxel.get(&CorticalMappingVoxelToVoxelIdentifier { source, destination })?;
        mapping
            .get_mappings()
            .iter()
            .filter(|(_, entry)| entry.connectivity_rule_id() == rule)
            .filter_map(|(id, entry)| {
                let bundle = context.axon_bundle_indexes.get(id)?.quant_to_usize();
                match entry.synapse_model_parameters() {
                    SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => Some((bundle, generator.copy_properties())),
                    SMV2VData::Multiplier(_) => None,
                }
            })
            .max_by_key(|(bundle, _)| *bundle)
            .map(|(_, properties)| properties)
    }

    /// Replaces a mapping's rules; all checked first, no rules removes it. Changes of only plasticity or modulators keep what was learned, else it
    /// is lost; new bundles go in before old ones go, so a refusal keeps the old mapping.
    pub(in crate::feagi_genome) async fn replace_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        rules: &[NewMappingRule],
    ) -> Result<MappingApplied, ReplaceMappingError<FIQ>> {
        let result = self.replace_mapping_edit(source, destination, rules).await;
        self.refresh_ports();
        result
    }

    async fn replace_mapping_edit(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        rules: &[NewMappingRule],
    ) -> Result<MappingApplied, ReplaceMappingError<FIQ>> {
        use ReplaceMappingError as Error;
        let pair = CorticalMappingVoxelToVoxelIdentifier { source, destination };
        if rules.is_empty() {
            let had_mapping = self.is_connected(&source, &destination);
            self.delete_mapping(source, destination).await?;
            return Ok(if had_mapping { MappingApplied::Rebuilt } else { MappingApplied::InPlace });
        }
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        for id in [&source, &destination] {
            if !self.cortical_areas.contains_key(id) {
                return Err(Error::CorticalAreaNotFound(*id));
            }
        }
        if self.is_memory_input_pair(&source, &destination) {
            return Err(Error::MemoryInputNotEditable { from: source, to: destination });
        }
        self.board().check_new_wires(&[(source, destination)])?;
        // New axon bundles of a mapping whose learning is stopped don't learn either, until it is started
        let prepared = self.prepare_rules(&pair, rules, self.are_bundles_frozen(&pair) == Some(true))?;

        // The same conversion for what is stored and what is asked
        if let Some(stored) = self.stored_rules(&pair) {
            if let Some(pairs) = pair_rules(rules, &stored) {
                // What is stored with weights keeps them when it is switched off, and counts as something that learns
                let learning = rules.iter().zip(&pairs).filter(|(_, (place, _))| matches!(stored[*place].kind, StoredKind::Plastic { .. }));
                let learning: Vec<&[ModulatorID]> = learning.map(|(new, _)| &new.modulators[..]).collect();
                if let Some(area) = self.learning_into_reward_driver(Some((pair, &learning))) {
                    return Err(Error::LearningIntoRewardDriver(area));
                }
                self.check_lists_fit(rules.iter().filter(|new| !new.modulators.is_empty()).count())?;
                let mut changes: Vec<PlasticityChange<FIQ>> = Vec::new();
                let mut lists: Vec<ModulatorsChange> = Vec::new();
                for (new, (place, change)) in rules.iter().zip(pairs) {
                    let old = &stored[place];
                    if old.modulators != new.modulators {
                        lists.push(ModulatorsChange { entry: old.entry, after: new.modulators.clone() });
                    }
                    let Some(after) = change else { continue };
                    let (before, internal, mapper) = match &old.kind {
                        StoredKind::Plastic { properties, internal, mapper } => (properties.clone(), *internal, mapper),
                        // Only a rule that learns is given settings to set
                        StoredKind::Fixed { .. } => continue,
                    };
                    let mut parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(after.clone()).map_err(Error::PlasticSettings)?;
                    parameters.axon_bundle_internal = internal;
                    let generator = VoxelToVoxelSynaptogenesisGenerator::<FIQ, SMV2VPlasticFloat32Definition>::new(mapper.clone(), parameters);
                    changes.push(PlasticityChange {
                        entry: old.entry,
                        bundle: old.bundle,
                        rule: old.rule,
                        delay: old.delay,
                        before,
                        after,
                        genome_entry: SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)),
                    });
                }
                return self.change_mapping_in_place(pair, changes, lists).await;
            }
        }

        let learning = rules.iter().filter(|new| matches!(new.kind, NewMappingKind::Learning(_)));
        let learning: Vec<&[ModulatorID]> = learning.map(|new| &new.modulators[..]).collect();
        if let Some(area) = self.learning_into_reward_driver(Some((pair, &learning))) {
            return Err(Error::LearningIntoRewardDriver(area));
        }
        self.rebuild_mappings(vec![(pair, prepared)]).await??;
        Ok(MappingApplied::Rebuilt)
    }

    /// Redefines a user connectivity rule (kind and ID may change) and rebuilds its mappings in one pause, losing what they learned.
    /// A refusal changes nothing.
    pub(in crate::feagi_genome) async fn redefine_connectivity_rule(
        &mut self,
        old_id: ConnectivityRuleIdentifier,
        new_id: ConnectivityRuleIdentifier,
        definition: ConnectivityRuleMappingContainerEnum<FIQ>,
    ) -> Result<(), ReplaceMappingError<FIQ>> {
        let result = self.redefine_connectivity_rule_edit(old_id, new_id, definition).await;
        self.refresh_ports();
        result
    }

    async fn redefine_connectivity_rule_edit(
        &mut self,
        old_id: ConnectivityRuleIdentifier,
        new_id: ConnectivityRuleIdentifier,
        definition: ConnectivityRuleMappingContainerEnum<FIQ>,
    ) -> Result<(), ReplaceMappingError<FIQ>> {
        use ReplaceMappingError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        let (old_definition, old_context) = self.connectivity_rules.remove(&old_id).ok_or(Error::UnknownRule(old_id))?;
        let number_uses = old_context.number_uses;
        // As many mapping entries use the rule afterwards. A rebuild counts them down and up again if the identifier stays
        let uses_before_rebuild = if new_id == old_id { number_uses } else { 0 };
        self.connectivity_rules.insert(new_id, (definition, ConnectivityRulesDesignerContext { number_uses: uses_before_rebuild }));

        let result = match self.prepare_mappings_of_rule(old_id, new_id) {
            Ok(mappings) if mappings.is_empty() => Ok(Ok(())),
            Ok(mappings) => self.rebuild_mappings(mappings).await,
            Err(error) => Err(error),
        };
        match result {
            Ok(resumed) => Ok(resumed?),
            Err(error) => {
                self.connectivity_rules.remove(&new_id);
                self.connectivity_rules.insert(old_id, (old_definition, old_context));
                Err(error)
            }
        }
    }

    /// Every mapping from or to an area, made for a copy of it that has the same layout. A mapping of the area to itself becomes one of the
    /// copy to itself
    pub(super) fn prepare_mappings_of_copy(
        &self,
        area: CorticalIdentifier,
        copy: CorticalIdentifier,
    ) -> Result<Vec<(CorticalMappingVoxelToVoxelIdentifier, PreparedRules<FIQ>)>, ReplaceMappingError<FIQ>> {
        let instead = |id: CorticalIdentifier| if id == area { copy } else { id };
        let mut mappings = Vec::new();
        for pair in self.mappings_voxel_to_voxel.keys().filter(|pair| pair.source == area || pair.destination == area) {
            // Every entry has an axon bundle, unless the genome and the engine went apart
            let stored = self.stored_rules(pair).ok_or(ReplaceMappingError::EngineDamaged)?;
            let rules: Vec<NewMappingRule> = stored.into_iter().map(NewMappingRule::from).collect();
            let of_copy = CorticalMappingVoxelToVoxelIdentifier { source: instead(pair.source), destination: instead(pair.destination) };
            // The copy learns, also if the learning of the other mapping is stopped
            mappings.push((of_copy, self.prepare_rules(pair, &rules, false)?));
        }
        Ok(mappings)
    }

    /// Every mapping that uses one connectivity rule, made as it is stored, but with the other rule in its place
    fn prepare_mappings_of_rule(
        &self,
        rule: ConnectivityRuleIdentifier,
        other: ConnectivityRuleIdentifier,
    ) -> Result<Vec<(CorticalMappingVoxelToVoxelIdentifier, PreparedRules<FIQ>)>, ReplaceMappingError<FIQ>> {
        let mut mappings = Vec::new();
        for (pair, (mapping, _)) in &self.mappings_voxel_to_voxel {
            if !mapping.get_mappings().values().any(|entry| entry.connectivity_rule_id() == rule) {
                continue;
            }
            // Every entry has an axon bundle, unless the genome and the engine went apart
            let stored = self.stored_rules(pair).ok_or(ReplaceMappingError::EngineDamaged)?;
            let mut rules: Vec<NewMappingRule> = stored.into_iter().map(NewMappingRule::from).collect();
            for new in rules.iter_mut().filter(|new| new.rule == rule) {
                new.rule = other;
            }
            mappings.push((*pair, self.prepare_rules(pair, &rules, self.are_bundles_frozen(pair) == Some(true))?));
        }
        Ok(mappings)
    }

    /// The stored rules of a mapping, by the index of their axon bundle. None if there is no such mapping, or an axon bundle is not noted
    fn stored_rules(&self, pair: &CorticalMappingVoxelToVoxelIdentifier) -> Option<Vec<StoredRule<FIQ>>> {
        let (mapping, context) = self.mappings_voxel_to_voxel.get(pair)?;
        let mut stored = mapping.get_mappings().iter().map(|(id, entry)| stored_rule(*id, entry, context)).collect::<Option<Vec<StoredRule<FIQ>>>>()?;
        stored.sort_by_key(|rule| rule.bundle.quant_to_usize());
        Some(stored)
    }

    /// Makes every rule for the layouts of the two areas, and checks its modulators. With `is_frozen` those that learn start with their learning stopped
    fn prepare_rules(&self, pair: &CorticalMappingVoxelToVoxelIdentifier, rules: &[NewMappingRule], is_frozen: bool) -> Result<PreparedRules<FIQ>, ReplaceMappingError<FIQ>> {
        use ReplaceMappingError as Error;
        let source_layout = self.voxel_layout_of(&pair.source).ok_or(Error::NotVoxelArea(pair.source))?;
        let destination_layout = self.voxel_layout_of(&pair.destination).ok_or(Error::NotVoxelArea(pair.destination))?;
        let mut prepared: PreparedRules<FIQ> = Vec::with_capacity(rules.len());
        for new in rules {
            if !new.signed_multiplier().is_finite() {
                return Err(Error::MultiplierNotFinite);
            }
            let (rule, _) = self.connectivity_rules.get(&new.rule).ok_or(Error::UnknownRule(new.rule))?;
            let data = Self::rule_synapse_data(&source_layout, &destination_layout, rule, new, is_frozen)?;
            self.check_list(&new.modulators, acts_on_mappings).map_err(Error::Modulators)?;
            prepared.push((new.clone(), data));
        }
        Ok(prepared)
    }

    /// The synapses of one rule between two layouts. With `is_frozen` a learning one starts with its learning stopped
    pub(super) fn rule_synapse_data(
        source_layout: &NeuronLayoutVoxel<FIQ>,
        destination_layout: &NeuronLayoutVoxel<FIQ>,
        rule: &ConnectivityRuleMappingContainerEnum<FIQ>,
        new: &NewMappingRule,
        is_frozen: bool,
    ) -> Result<SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>, ReplaceMappingError<FIQ>> {
        use ReplaceMappingError as Error;
        let mapper = rule.spawn_mapper(source_layout.clone(), destination_layout.clone()).map_err(|error| match error {
            ConnectivityRuleMapperInitError::TooManySynapses => Error::TooManySynapses(new.rule),
            _ => Error::RuleCannotSpawnMapper(new.rule),
        })?;
        Ok(match &new.kind {
            NewMappingKind::Fixed { multiplier } => {
                let generator = VoxelToVoxelSynaptogenesisGenerator::<FIQ, SMV2VMultiplierFloat32Definition>::new(
                    mapper,
                    VoxelToVoxelSynaptogenesisGeneratorParameters {
                        axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(*multiplier) },
                        axon_bundle_internal: (),
                        axon_bundle_scratch: (),
                        axon_bundle_variance: (),
                    },
                );
                SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into()
            }
            NewMappingKind::Learning(properties) => {
                let mut parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties.clone()).map_err(Error::PlasticSettings)?;
                parameters.axon_bundle_internal.is_frozen = is_frozen;
                let generator = VoxelToVoxelSynaptogenesisGenerator::<FIQ, SMV2VPlasticFloat32Definition>::new(mapper, parameters);
                SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into()
            }
        })
    }

    /// Rebuilds these mappings in one pause, new bundles before removing old, so a refused add changes nothing.
    /// On error the genome has the old mappings.
    pub(super) async fn rebuild_mappings(
        &mut self,
        mappings: Vec<(CorticalMappingVoxelToVoxelIdentifier, PreparedRules<FIQ>)>,
    ) -> Result<Result<(), GenomeConnectomeEditError<FIQ>>, ReplaceMappingError<FIQ>> {
        use ReplaceMappingError as Error;
        let pairs: Vec<CorticalMappingVoxelToVoxelIdentifier> = mappings.iter().map(|(pair, _)| *pair).collect();
        let new_lists = mappings.iter().flat_map(|(_, prepared)| prepared).filter(|(new, _)| !new.modulators.is_empty()).count();
        self.check_lists_fit(new_lists)?;
        let has_modulators = new_lists > 0 || self.has_modulators(LeftOut::Mappings(&pairs));
        let mut old_bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>> = Vec::new();
        for (pair, _) in &mappings {
            let Some((_, context)) = self.mappings_voxel_to_voxel.get(pair) else { continue };
            let mut bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>> = context.axon_bundle_indexes.values().copied().collect();
            bundles.sort_by_key(|bundle| bundle.quant_to_usize());
            if !self.bundles_can_be_removed(pair, &bundles).await? {
                return Err(Error::EngineRefusedRemoval { from: pair.source, to: pair.destination });
            }
            old_bundles.append(&mut bundles);
        }

        let edit_paused = self.edit_will_pause();

        // Add first. The old synapses stay until every new bundle is in
        let mut added: Vec<(CorticalMappingVoxelToVoxelIdentifier, AddedEntries<FIQ>)> = Vec::with_capacity(mappings.len());
        let mut refused = None;
        'mappings: for (pair, prepared) in mappings {
            let source_index = self.cortical_areas[&pair.source].1.cortical_area_index;
            let destination_index = self.cortical_areas[&pair.destination].1.cortical_area_index;
            added.push((pair, Vec::with_capacity(prepared.len())));
            for (rule, data) in prepared {
                let for_genome = data.copy_as_generator();
                let delay = rule.delay;
                match self.add_mapping_entry_to_connectome(source_index, destination_index, data, delay).await {
                    Ok(bundle) => added.last_mut().expect("just pushed").1.push((rule, bundle, for_genome)),
                    Err(error) => {
                        refused = Some(error);
                        break 'mappings;
                    }
                }
            }
        }
        if let Some(error) = refused {
            // The old mappings stay. The ones just added go
            let new_bundles = added.iter().flat_map(|(_, entries)| entries).map(|(_, bundle, _)| *bundle).collect();
            let undone = self.remove_axon_bundles(new_bundles).await;
            let resumed = self.resume_after_edit(edit_paused).await;
            if let Err(failure) = undone {
                return Err(failure.into());
            }
            resumed?;
            return Err(match error {
                GenomeConnectomeEditError::EngineDamaged => Error::EngineDamaged,
                other => Error::AddRefused(other),
            });
        }

        // Then the old ones go. They were all asked about, so only a damaged connectome fails
        let mut removed = self.remove_axon_bundles_of(&pairs, &old_bundles).await;
        if removed.is_ok() {
            let new_bundles: Vec<_> = added.iter().flat_map(|(_, entries)| entries).map(|(_, bundle, _)| *bundle).collect();
            for (pair, entries) in added {
                self.forget_mapping(&pair);
                self.remember_mapping(pair, entries);
            }
            if has_modulators && !old_bundles.is_empty() {
                removed = self.restore_modulators().await;
            } else if has_modulators {
                removed = self.send_modulators().await;
                if removed.is_err() {
                    // Nothing old is gone, and the new connections have no list yet, so they go again
                    for pair in &pairs {
                        self.forget_mapping(pair);
                    }
                    if self.remove_axon_bundles(new_bundles).await.is_err() {
                        self.is_engine_damaged = true;
                    }
                }
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        removed?;
        Ok(resumed)
    }

    /// Gives entries of a mapping these modulators in the genome, and gives back the changes that undo it
    fn swap_modulators(&mut self, pair: &CorticalMappingVoxelToVoxelIdentifier, lists: Vec<ModulatorsChange>) -> Vec<ModulatorsChange> {
        let Some((mapping, _)) = self.mappings_voxel_to_voxel.get_mut(pair) else { return Vec::new() };
        let mut before = Vec::with_capacity(lists.len());
        for change in lists {
            let Some(entry) = mapping.get_mappings_mut().get_mut(&change.entry) else { continue };
            before.push(ModulatorsChange { entry: change.entry, after: entry.modulators().to_vec() });
            entry.set_modulators(change.after);
        }
        before
    }

    /// Sets modulators and plasticity of bundles in place in one pause; a refused step undoes the earlier ones.
    async fn change_mapping_in_place(
        &mut self,
        pair: CorticalMappingVoxelToVoxelIdentifier,
        changes: Vec<PlasticityChange<FIQ>>,
        lists: Vec<ModulatorsChange>,
    ) -> Result<MappingApplied, ReplaceMappingError<FIQ>> {
        if changes.is_empty() && lists.is_empty() {
            return Ok(MappingApplied::InPlace);
        }
        let edit_paused = self.edit_will_pause();
        let lists_before = self.swap_modulators(&pair, lists);
        if !lists_before.is_empty() {
            // Refused as a whole, so then there is nothing to undo in the connectome
            if let Err(error) = self.send_modulators().await {
                self.swap_modulators(&pair, lists_before);
                let _ = self.resume_after_edit(edit_paused).await;
                return Err(error.into());
            }
        }
        let mut done = 0;
        let mut refused = None;
        for change in &changes {
            match self.replace_bundle_plasticity(change.bundle, change.after.clone()).await {
                Ok(()) => done += 1,
                Err(error) => {
                    refused = Some(error);
                    break;
                }
            }
        }
        if let Some(error) = refused {
            let mut undone: Result<(), GenomeConnectomeEditError<FIQ>> = Ok(());
            for change in changes[..done].iter().rev() {
                if let Err(failure) = self.replace_bundle_plasticity(change.bundle, change.before.clone()).await {
                    undone = Err(failure);
                    break;
                }
            }
            if !lists_before.is_empty() {
                self.swap_modulators(&pair, lists_before);
                undone = undone.and(self.restore_modulators().await);
            }
            let resumed = self.resume_after_edit(edit_paused).await;
            if let Err(failure) = undone {
                return Err(failure.into());
            }
            resumed?;
            return Err(error.into());
        }
        for change in changes {
            if let Some(entry) = self.mappings_voxel_to_voxel.get_mut(&pair).and_then(|(mapping, _)| mapping.get_mappings_mut().get_mut(&change.entry)) {
                *entry = CorticalMappingEntryContainer::new(change.rule, change.genome_entry, change.delay, entry.modulators().to_vec());
            }
        }
        Ok(self.resume_after_edit(edit_paused).await.map(|()| MappingApplied::InPlace)?)
    }

    /// Gives one plastic axon bundle of the connectome new plasticity settings, keeping its synapses
    async fn replace_bundle_plasticity(
        &mut self,
        bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
        properties: SMV2VPlasticDataAxonBundleProperties,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let step = ConnectomeReshapeStepAxonBundlePlasticityReplace {
            bundle,
            properties: SMV2VPlasticQuantEnum::<SMVoxelToVoxelSynaptogenesisPropertiesTag>::Float32(properties),
        };
        match self.request_edit(step.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundlePlasticityReplace(_)) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Notes in the genome a mapping that the connectome holds: its entries, the uses of their connectivity rules, and the connection on both
    /// areas
    fn remember_mapping(
        &mut self,
        pair: CorticalMappingVoxelToVoxelIdentifier,
        added: AddedEntries<FIQ>,
    ) {
        let mut entries = HashMap::new();
        let mut context = CorticalMappingDesignerContext { axon_bundle_indexes: HashMap::new() };
        for (new, bundle, generator) in added {
            let entry = MappingEntryID::new_random();
            context.axon_bundle_indexes.insert(entry, bundle);
            entries.insert(entry, CorticalMappingEntryContainer::new(new.rule, generator, new.delay, new.modulators));
            if let Some((_, uses)) = self.connectivity_rules.get_mut(&new.rule) {
                uses.number_uses += 1;
            }
        }
        if let Some((_, area)) = self.cortical_areas.get_mut(&pair.source) {
            area.outgoing_mappings.insert(pair.destination);
        }
        if let Some((_, area)) = self.cortical_areas.get_mut(&pair.destination) {
            area.incoming_mappings.insert(pair.source);
        }
        self.mappings_voxel_to_voxel.insert(pair, (CorticalMappingVoxelToVoxelContainer::new(entries), context));
    }
}

//endregion
