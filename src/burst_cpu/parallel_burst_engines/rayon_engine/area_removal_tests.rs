//! Area removal tests: a brain after removal must behave and hold the same as one that never had the area.

use super::combined_tests::{connect_data, edit, fired, learns, modulate, modulator};
use super::connectome::RayonTableAxonBundleElement;
use super::plastic_synapses_tests::{
    add_area, add_area_with, add_cortical_area, add_mapping, add_plastic_mapping, add_plastic_mapping_by, all_to_all, area_neurogenesis_with, new_engine, run_burst, Area, Engine,
    Fiq, PlasticMapping,
};
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeStepAxonBundleRemove, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepCorticalAreaRemove,
    ConnectomeReshapeStepCorticalAreaResize,
    ConnectomeReshapeStepLearnedMappingAdd, ConnectomeReshapeStepLearnedMappingRemove, ConnectomeReshapeStepMemoryInputAdd,
    ConnectomeReshapeStepMemoryInputRemove, ConnectomeReshapeStepMemoryReplayAdd, ConnectomeReshapeStepModulationReplace, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::modulation::{
    ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings, ModulatorStrength, ModulatorTiming,
};
use crate::burst_basis::connectome_reshaping::ModulatorPlacement;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use super::leak_regulation_tests::{leak_edit, neuron_state, state_after_last_burst};
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::FiringFingerprint;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::replay::ReplayBlock;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalVariance,
    NMFeagiLegacyMemoryDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::connectome_basis::visualization::BurstVisualizationData;
use core::num::{NonZeroU16, NonZeroU32};
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronPotential};
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

pub(super) type Bundle = EngineAxonBundleIndex<u32>;
pub(super) type RemoveError = ConnectomeReshapeError<Fiq>;

//region A brain made from a list

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    /// Fires when the script says so
    Input,
    /// Fires by chance when it gets an input
    Relay,
    Memory,
}

/// How many neurons a memory area of these tests has
pub(super) const MEMORY_SLOTS: usize = 8;

pub(super) struct Placed {
    pub(super) id: usize,
    pub(super) area: Area,
    pub(super) neurons: usize,
    pub(super) kind: Kind,
    /// What a fire sends, and the share of its charge a neuron loses in each burst. A resize makes the area again from these
    pub(super) psp: f32,
    pub(super) leak: f32,
    pub(super) homeostat: Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>,
}

pub(super) struct Link {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) bundle: Bundle,
    pub(super) plastic: Option<PlasticMapping>,
    /// The delay of the connection
    pub(super) delay: SynapticDelay,
}

/// A twin, as the engine knows it
pub(super) struct Twin {
    pub(super) twin: usize,
    pub(super) source: usize,
    pub(super) memory: usize,
}

pub(super) struct Brain {
    pub(super) engine: Engine,
    /// In the order they were added, which is the order of their neurons
    pub(super) areas: Vec<Placed>,
    pub(super) links: Vec<Link>,
    pub(super) twins: Vec<Twin>,
    /// (memory area, source), in the order they were added
    pub(super) inputs: Vec<(usize, usize)>,
    pub(super) burst: usize,
    /// If relays leave whether they fire to chance. What chance does depends on the number of a neuron in the engine, so a brain that
    /// has an area removed before others fires by chance in other bursts than one that never had it
    pub(super) chance: bool,
}

pub(super) fn mix(first: u64, second: u64, third: u64) -> u64 {
    let mut z = first.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ second.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ third.wrapping_mul(0x94D0_49BB_1331_11EB);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// What the tests need of a random number
pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix(self.0, 1, 2)
    }

    pub(super) fn below(&mut self, number: usize) -> usize {
        (self.next() % number as u64) as usize
    }
}

pub(super) fn homeostat_settings() -> LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit> {
    LeakHomeostatSettings {
        rule: LeakRule::Proportional,
        target: LeakTarget::Coefficient,
        set_point: LeakSetPoint::Area,
        silent_neurons: SilentNeurons::OneSided,
        target_firing_per_burst: 0.1,
        rate_ema_tau_bursts: 50.0,
        gain: 0.2,
        min: 0.02,
        max: 0.5,
        update_every_n_bursts: 1.0,
        arm_bursts: 20.0,
        arm_tau_bursts: None,
        min_target_firing_per_burst: 0.001,
        leak_levels: 2.0,
        counter_timeout_bursts: 1.0,
    }
}

pub(super) fn remove_step(area: Area) -> ConnectomeEditEnum<Fiq> {
    ConnectomeReshapeStepCorticalAreaRemove { area }.into()
}

/// Takes the axon bundles, learned mappings and memory inputs of the area off, in the order the genome does before it removes an area
pub(super) fn detach(engine: &mut Engine, area: Area) {
    let (allocator, data) = engine.get_connectome_allocator_and_connectome_data();
    let mut steps: Vec<ConnectomeEditEnum<Fiq>> = Vec::new();
    if let Some(details) = allocator.cortical_areas.get(area.quant_to_usize()).and_then(Option::as_ref) {
        let mut bundles = details.incoming_axon_bundles.clone();
        bundles.extend(details.outgoing_axon_bundles.iter().filter(|bundle| !details.incoming_axon_bundles.contains(bundle)));
        steps.push(ConnectomeReshapeStepAxonBundleRemove { bundles }.into());
    }
    let learned = data.learned_mappings.mappings.iter().filter(|mapping| mapping.source == area || mapping.destination == area);
    steps.extend(learned.map(|mapping| {
        ConnectomeReshapeStepLearnedMappingRemove { source_index: mapping.source, destination_index: mapping.destination }.into()
    }));
    for memory in data.memory_areas.all() {
        for input in &memory.inputs {
            let source = data.memory_areas.sources[input.source].cortical_index;
            if source == area || memory.cortical_index == area {
                steps.push(ConnectomeReshapeStepMemoryInputRemove { source_index: source, memory_index: memory.cortical_index }.into());
            }
        }
    }
    for step in steps {
        edit(engine, step);
    }
}

impl Brain {
    pub(super) fn new() -> Self {
        Self {
            engine: new_engine(),
            areas: vec![],
            links: vec![],
            twins: vec![],
            inputs: vec![],
            burst: 0,
            chance: true,
        }
    }

    pub(super) fn without_chance() -> Self {
        Self { chance: false, ..Self::new() }
    }

    pub(super) fn area(&self, id: usize) -> Area {
        self.areas.iter().find(|placed| placed.id == id).unwrap_or_else(|| panic!("no area {id}")).area
    }

    pub(super) fn placed(&self, id: usize) -> &Placed {
        self.areas.iter().find(|placed| placed.id == id).unwrap()
    }

    /// Areas that fire when the script says so, or when they get an input, by chance if the brain has any. `psp` is what a fire sends, so
    /// 0 makes an area that changes nothing in the areas it is connected to
    pub(super) fn add(&mut self, id: usize, neurons: usize, kind: Kind, psp: f32) {
        self.add_leaking(id, neurons, kind, psp, 0.0);
    }

    /// As `add`, with a share of its charge that every neuron loses in each burst
    pub(super) fn add_leaking(&mut self, id: usize, neurons: usize, kind: Kind, psp: f32, leak: f32) {
        let cortical_area_neurogenesis = neurogenesis_of(kind, neurons, psp, leak, None, self.chance);
        let area = add_cortical_area(&mut self.engine, ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis });
        self.areas.push(Placed { id, area, neurons, kind, psp, leak, homeostat: None });
    }

    /// Remembers patterns of up to `MEMORY_SLOTS` neurons, over `depth` bursts
    pub(super) fn add_memory(&mut self, id: usize, depth: u16) {
        let area = add_cortical_area(&mut self.engine, ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: memory_neurogenesis(depth) });
        self.areas.push(Placed { id, area, neurons: MEMORY_SLOTS, kind: Kind::Memory, psp: 1.0, leak: 0.0, homeostat: None });
    }
}

/// The neurons of an area that fires by chance, if the brain has any, and else as the script says
pub(super) fn neurogenesis_of(
    kind: Kind,
    neurons: usize,
    psp: f32,
    leak: f32,
    homeostat: Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>,
    chance: bool,
) -> Neurogenesis {
    let excitability = if chance { 0.5 } else { 1.0 };
    match kind {
        Kind::Input => area_neurogenesis_with(neurons, psp, |properties| properties.homeostat = homeostat),
        Kind::Relay if leak > 0.0 => area_neurogenesis_with(neurons, psp, |properties| {
            properties.firing_threshold = CorticalAreaNeuronPotential::new(2.0);
            properties.is_accumulating_charge = true;
            properties.leak_coefficient = CorticalAreaNeuronPotential::new(leak);
            properties.homeostat = homeostat;
            properties.excitability = CorticalAreaNeuronPotential::new(excitability);
        }),
        Kind::Relay => area_neurogenesis_with(neurons, psp, |properties| {
            properties.firing_threshold = CorticalAreaNeuronPotential::QUANT_ONE;
            properties.is_accumulating_charge = false;
            properties.homeostat = homeostat;
            properties.excitability = CorticalAreaNeuronPotential::new(excitability);
        }),
        Kind::Memory => panic!("memory areas are made by `add_memory`"),
    }
}

pub(super) type Neurogenesis = NMEnum<crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag<Fiq>>;

/// The neurons of a memory area of these tests
pub(super) fn memory_neurogenesis(depth: u16) -> Neurogenesis {
    {
        let one = CorticalAreaNeuronPotential::QUANT_ONE;
        let generator = NeurogenesisGeneratorUniformDefault::<Fiq, NMFeagiLegacyMemoryQuantStandard32Bit> {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: one,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: NeuronLayoutLinear::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(MEMORY_SLOTS)),
            cortical_properties: NMFeagiLegacyMemoryDataCorticalProperties::new(
                NonZeroU16::new(depth).unwrap(),
                memory_wrapped::Period::new(1_000.0),
                memory_wrapped::Period::new(1.0),
                memory_wrapped::Period::new(2_000.0),
                None,
                true,
                one,
                one,
                CorticalAreaNeuronPotential::QUANT_ZERO,
                memory_wrapped::Period::new(0.0),
                0,
                memory_wrapped::Period::new(0.0),
            ),
            cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
            cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
            neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
        };
        NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator)))
    }
}

impl Brain {
    pub(super) fn add_memory_input(&mut self, memory: usize, source: usize) {
        // The key tells the sources of a memory area apart, so it comes from the source, as the genome gives it
        let step = ConnectomeReshapeStepMemoryInputAdd {
            source_index: self.area(source),
            memory_index: self.area(memory),
            source_key: 7 + source as u64,
        };
        edit(&mut self.engine, step.into());
        self.inputs.push((memory, source));
    }

    /// Plays back what `memory` saw in `source`. A twin plays what it is given, so it fires only by that
    pub(super) fn add_twin(&mut self, twin: usize, source: usize, memory: usize) {
        let neurons = self.placed(source).neurons;
        self.add(twin, neurons, Kind::Input, 1.0);
        self.play_back_into(twin, source, memory);
    }

    /// As `add_twin`, for an area that is there
    pub(super) fn play_back_into(&mut self, twin: usize, source: usize, memory: usize) {
        let step = ConnectomeReshapeStepMemoryReplayAdd {
            source_index: self.area(source),
            memory_index: self.area(memory),
            twin_index: self.area(twin),
        };
        edit(&mut self.engine, step.into());
        self.twins.push(Twin { twin, source, memory });
    }

    pub(super) fn link(&mut self, from: usize, to: usize) {
        self.link_delayed(from, to, SynapticDelay::SHORTEST);
    }

    pub(super) fn link_delayed(&mut self, from: usize, to: usize, delay: SynapticDelay) {
        let (a, b) = ((self.area(from), self.placed(from).neurons), (self.area(to), self.placed(to).neurons));
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: a.0,
            destination_index: b.0,
            synaptogenesis: connect_data(a.1, b.1),
            delay,
        };
        let bundle = add_mapping(&mut self.engine, add);
        self.links.push(Link { from, to, bundle, plastic: None, delay });
    }

    pub(super) fn learn(&mut self, from: usize, to: usize) {
        self.learn_delayed(from, to, SynapticDelay::SHORTEST);
    }

    pub(super) fn learn_delayed(&mut self, from: usize, to: usize, delay: SynapticDelay) {
        let (a, b) = ((self.area(from), self.placed(from).neurons), (self.area(to), self.placed(to).neurons));
        let mapping = add_plastic_mapping_by(&mut self.engine, a.0, b, all_to_all(a.1, b.1), learns(), delay, |place| 90.0 + place as f32);
        self.links.push(Link { from, to, bundle: mapping.axon_bundle, plastic: Some(mapping), delay });
    }

    /// Gives the area a leak that tunes itself
    pub(super) fn set_homeostat(&mut self, id: usize) {
        let step = leak_edit(&self.engine.rayon_data, self.area(id), 0.0, Some(homeostat_settings()));
        edit(&mut self.engine, step.into());
        self.areas.iter_mut().find(|placed| placed.id == id).unwrap().homeostat = Some(homeostat_settings());
    }

    pub(super) fn bundle_of(&self, from: usize, to: usize) -> Bundle {
        self.links.iter().find(|link| link.from == from && link.to == to).unwrap().bundle
    }

    /// Every neuron of an input area that the script lets fire in this burst
    pub(super) fn stimulate(&mut self) {
        for placed in &self.areas {
            if placed.kind != Kind::Input || self.twins.iter().any(|twin| twin.twin == placed.id) {
                continue;
            }
            for neuron in 0..placed.neurons {
                if mix(self.burst as u64, placed.id as u64, neuron as u64).is_multiple_of(3) {
                    super::plastic_synapses_tests::fire(&mut self.engine, &placed.area, neuron);
                }
            }
        }
    }

    /// Which neurons fired, by area id, in the order of ids
    pub(super) fn fires(&self) -> Vec<(usize, Vec<usize>)> {
        let mut fires: Vec<_> = self.areas.iter().map(|placed| (placed.id, fired(&self.engine, placed.area))).collect();
        fires.sort_by_key(|(id, _)| *id);
        fires
    }

    pub(super) fn run(&mut self, bursts: usize) -> Vec<Vec<(usize, Vec<usize>)>> {
        (0..bursts)
            .map(|_| {
                self.stimulate();
                run_burst(&mut self.engine);
                self.burst += 1;
                self.fires()
            })
            .collect()
    }

    /// Bursts without any input from outside
    pub(super) fn run_silent(&mut self, bursts: usize) {
        for _ in 0..bursts {
            run_burst(&mut self.engine);
            self.burst += 1;
        }
    }

    //region Removing

    pub(super) fn try_remove(&mut self, id: usize) -> Result<(), RemoveError> {
        let area = self.area(id);
        let answer = block_on_thread(self.engine.run_connectome_edit(remove_step(area)));
        match answer {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaRemove(moved))) => {
                assert!(moved.new_start.is_none());
                self.forget(id);
                Ok(())
            }
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            _ => panic!("the engine answered with something else"),
        }
    }

    /// Detaches the area as the genome does, then removes it
    pub(super) fn remove(&mut self, id: usize) {
        let area = self.area(id);
        detach(&mut self.engine, area);
        self.try_remove(id).unwrap_or_else(|error| panic!("area {id} was not removed: {error}"));
    }

    /// What the brain knows of an area that is gone. A twin of a memory area that went stays, with nothing to play
    pub(super) fn forget(&mut self, id: usize) {
        self.areas.retain(|placed| placed.id != id);
        self.links.retain(|link| link.from != id && link.to != id);
        self.inputs.retain(|(memory, source)| *memory != id && *source != id);
        self.twins.retain(|twin| twin.memory != id && twin.source != id);
    }

    //endregion
}

//endregion

//region Looking

/// The text of a memory neuron with its lifespans and rest as plain numbers, the form in which the fingerprints of
/// `area_edit_fingerprint_tests` were written down
fn plain_numbers(mut text: String) -> String {
    for name in ["Lifespan(", "Period("] {
        while let Some(start) = text.find(name) {
            let end = start + text[start..].find(')').expect("a closing bracket");
            let number = text[start + name.len()..end].trim_end_matches(".0").to_string();
            text.replace_range(start..=end, &number);
        }
    }
    text
}

#[derive(Debug, PartialEq, Clone)]
pub(super) struct AreaState {
    pub(super) charges: Vec<u32>,
    /// Internal data, scratch and variance of each neuron
    pub(super) neurons: Vec<String>,
    /// How many synapses leave each neuron. Changes when an area it connects to goes
    pub(super) inverse: Vec<String>,
    pub(super) flags: Vec<crate::burst_cpu::shared_structs::PerNeuronUbiquitousFlags>,
    /// The words of each neuron's spike train. None if they are not kept
    pub(super) spike_trains: Option<Vec<Vec<u32>>>,
    /// How many synapses enter each neuron
    pub(super) inputs: Vec<usize>,
    /// What the homeostat of each neuron has measured, and the leak it makes of it, if the area has one
    pub(super) homeostats: Vec<Option<(u32, u32)>>,
}

#[derive(Debug, PartialEq, Clone)]
pub(super) struct LinkState {
    pub(super) from: usize,
    pub(super) to: usize,
    /// Local index of the neuron each synapse starts at, in the order they are stored
    pub(super) sources: Vec<usize>,
    /// The same for the neuron each learning synapse ends at
    pub(super) destinations: Option<Vec<usize>>,
    /// Weight and trace of each synapse that learns, by source then destination
    pub(super) learned: Option<Vec<(u32, u32)>>,
}

#[derive(Debug, PartialEq, Clone)]
pub(super) struct MemoryState {
    pub(super) id: usize,
    pub(super) window: Vec<u64>,
    pub(super) window_position: String,
    pub(super) index: Vec<u32>,
    pub(super) short_term: Vec<u32>,
    /// Source id and the key that tells it apart
    pub(super) inputs: Vec<(usize, String)>,
    /// Twin id and the place of its input
    pub(super) twins: Option<Vec<(usize, usize)>>,
    pub(super) blocks: Option<(Vec<ReplayBlock<Fiq>>, u32, Vec<u32>)>,
}

#[derive(Debug, PartialEq, Clone)]
pub(super) struct BrainState {
    pub(super) areas: Vec<(usize, AreaState)>,
    pub(super) links: Vec<LinkState>,
    pub(super) memories: Vec<MemoryState>,
    /// What the memory areas fingerprinted of each source in the burst before, by source id
    pub(super) fingerprints: Vec<(usize, FiringFingerprint)>,
}

impl BrainState {
    /// Without how many synapses leave and enter each neuron, which changes when an area it is connected to goes
    pub(super) fn without_inverse(mut self) -> Self {
        for (_, area) in &mut self.areas {
            area.inverse.clear();
            area.inputs.clear();
        }
        self
    }

    /// Without the spike trains, which an area keeps until it goes itself, whether or not the connection that asked for them is still there
    pub(super) fn without_spike_trains(mut self) -> Self {
        for (_, area) in &mut self.areas {
            area.spike_trains = None;
        }
        self
    }

    /// Without what concerns the area
    pub(super) fn without(mut self, id: usize) -> Self {
        self.areas.retain(|(area, _)| *area != id);
        self.links.retain(|link| link.from != id && link.to != id);
        self
    }
}

impl Brain {
    pub(super) fn id_of(&self, area: Area) -> usize {
        self.areas.iter().find(|placed| placed.area == area).unwrap().id
    }

    pub(super) fn area_state(&self, placed: &Placed) -> AreaState {
        let data = &self.engine.rayon_data;
        let table = data.table_cortical.cortical_lookups.get(placed.area).unwrap();
        let (engine_start, model_start, count) = (table.engine_neuron_start.quant_to_usize(), table.model_neuron_quant_start.quant_to_usize(), placed.neurons);
        let (charges, neurons, inverse): (Vec<u32>, Vec<String>, Vec<String>) = match table.neuron_model_quant_identifier {
            NMKind::FeagiLegacy(_) => {
                let potentials = &data.neuron_potentials.feagi_legacy_32_bit.store()[model_start..model_start + count];
                let elements = &data.neuron_model_data.feagi_legacy_32_bit.store()[model_start..model_start + count];
                (
                    potentials.iter().map(|charge| charge.deref().to_bits()).collect(),
                    elements.iter().map(|e| format!("{:?}", (&e.internal, &e.scratch, &e.variance))).collect(),
                    elements.iter().map(|e| format!("{:?}", e.inversed_outgoing_connection_count)).collect(),
                )
            }
            NMKind::FeagiLegacyMemory(_) => {
                let potentials = &data.neuron_potentials.feagi_legacy_memory_32_bit.store()[model_start..model_start + count];
                let elements = &data.neuron_model_data.feagi_legacy_memory_32_bit.store()[model_start..model_start + count];
                (
                    potentials.iter().map(|charge| charge.deref().to_bits()).collect(),
                    elements
                        .iter()
                        .map(|e| plain_numbers(format!("{:?}", (&e.internal, &e.scratch, &e.variance))))
                        .collect(),
                    elements.iter().map(|e| format!("{:?}", e.inversed_outgoing_connection_count)).collect(),
                )
            }
            other => panic!("the tests use no area of {other:?}"),
        };
        let flags = data.phase_2_neuron_dynamics.neuron_flags.store()[engine_start..engine_start + count].to_vec();
        let spike_trains = data
            .firing
            .has_spike_trains(&placed.area)
            .then(|| (0..count).map(|local| data.firing.spike_train(&placed.area, local).words().to_vec()).collect());
        let inputs = data.phase_6_consolidator_dynamics.neuron_inputs.store()[engine_start..engine_start + count]
            .iter()
            .map(|slots| slots.count.quant_to_usize())
            .collect();
        let homeostats = (0..count)
            .map(|local| state_after_last_burst(data, placed.area, local).map(|(average, leak)| (average.to_bits(), leak.to_bits())))
            .collect();
        AreaState { charges, neurons, inverse, flags, spike_trains, inputs, homeostats }
    }

    pub(super) fn link_state(&self, link: &Link) -> LinkState {
        let data = &self.engine.rayon_data;
        let table: &RayonTableAxonBundleElement<Fiq> = data.table_axon_bundle.axon_bundle_lookups.get(link.bundle).unwrap();
        let (start, count) = (table.engine_synapse_start.quant_to_usize(), table.number_synapses.quant_to_usize());
        let local_of = |id: usize| data.table_cortical.cortical_lookups.get(self.area(id)).unwrap().engine_neuron_start.quant_to_usize();
        let (from_start, to_start) = (local_of(link.from), local_of(link.to));
        let sources = data.phase_5_synapse_dynamics.synapses.store()[start..start + count]
            .iter()
            .map(|synapse| synapse.source_neuron.quant_to_usize() - from_start)
            .collect();
        let model_start = table.model_synapse_quant_start.quant_to_usize();
        let destinations = link.plastic.as_ref().map(|_| {
            data.synapse_model_data.voxel_plastic_float_32_destination_neurons.store()[model_start..model_start + count]
                .iter()
                .map(|neuron| neuron.quant_to_usize() - to_start)
                .collect()
        });
        let learned = link
            .plastic
            .as_ref()
            .map(|mapping| mapping.synapses(&self.engine).iter().map(|synapse| (synapse.weight.to_bits(), synapse.trace.to_bits())).collect());
        LinkState { from: link.from, to: link.to, sources, destinations, learned }
    }

    pub(super) fn memory_state(&self, area: &super::memory::RayonMemoryArea<Fiq>) -> MemoryState {
        let memory = &self.engine.rayon_data.memory_areas;
        let depth = area.window.len();
        MemoryState {
            id: self.id_of(area.cortical_index),
            window: area.window.clone(),
            window_position: format!("{:?}", area.window_position),
            index: area.index.clone(),
            short_term: area.short_term.clone(),
            inputs: area
                .inputs
                .iter()
                .map(|input| (self.id_of(memory.sources[input.source].cortical_index), format!("{:?}", input.key)))
                .collect(),
            twins: area
                .replay
                .as_ref()
                .map(|replay| replay.twins.iter().map(|twin| (self.id_of(twin.twin), twin.input)).collect()),
            blocks: area.replay.as_ref().map(|replay| (replay.blocks.clone(), replay.first_free, replay.first_of_slot.clone())),
        }
    }

    pub(super) fn state(&self) -> BrainState {
        let mut areas: Vec<_> = self.areas.iter().map(|placed| (placed.id, self.area_state(placed))).collect();
        areas.sort_by_key(|(id, _)| *id);
        let mut links: Vec<_> = self.links.iter().map(|link| self.link_state(link)).collect();
        links.sort_by_key(|link| (link.from, link.to));
        let memory = &self.engine.rayon_data.memory_areas;
        let mut memories: Vec<_> = memory.all().map(|area| self.memory_state(area)).collect();
        memories.sort_by_key(|state| state.id);
        let mut fingerprints: Vec<_> = memory
            .sources
            .iter()
            .zip(&memory.fingerprints)
            .map(|(source, fingerprint)| (self.id_of(source.cortical_index), *fingerprint))
            .collect();
        fingerprints.sort_by_key(|(id, _)| *id);
        BrainState { areas, links, memories, fingerprints }
    }

    /// How long the arrays of neurons and synapses are
    pub(super) fn lengths(&self) -> Vec<usize> {
        let data = &self.engine.rayon_data;
        vec![
            data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len(),
            data.phase_2_neuron_dynamics.neuron_flags.len(),
            data.phase_6_consolidator_dynamics.neuron_inputs.len(),
            data.neuron_model_data.feagi_legacy_32_bit.len(),
            data.neuron_potentials.feagi_legacy_32_bit.len(),
            data.neuron_model_data.feagi_legacy_memory_32_bit.len(),
            data.neuron_potentials.feagi_legacy_memory_32_bit.len(),
            data.phase_5_synapse_dynamics.synapses.len(),
            data.synapse_model_data.voxel_multiplier_float_32.len(),
            data.synapse_model_data.voxel_plastic_float_32.len(),
            data.synapse_model_data.voxel_plastic_float_32_destination_neurons.len(),
        ]
    }

    /// Everything that has to hold for any brain: the arrays are as long as the areas and axon bundles that exist, nothing overlaps, and
    /// everything that holds the place of a neuron or a synapse points to the right one
    pub(super) fn check_integrity(&self) {
        let data = &self.engine.rayon_data;
        let allocator = &self.engine.connectome_allocator;

        //region Neurons
        let mut live: Vec<_> = allocator.cortical_areas.iter().enumerate().filter_map(|(place, details)| details.as_ref().map(|d| (place, d))).collect();
        assert_eq!(live.len(), self.areas.len(), "areas of the allocator and of the test");
        live.sort_by_key(|(_, details)| details.occupied_phase_2_engine_neuron_slots.0.quant_to_usize());
        let mut next = 0;
        for (place, details) in &live {
            let (start, end) = (details.occupied_phase_2_engine_neuron_slots.0.quant_to_usize(), details.occupied_phase_2_engine_neuron_slots.1.quant_to_usize());
            assert_eq!(start, next, "the neurons of areas follow each other");
            next = end;
            let area = EngineCorticalIndex::quant_from_usize_unchecked(*place);
            for neuron in start..end {
                let belongs = data.phase_2_neuron_dynamics.neuron_indexes_dynamics.store()[neuron];
                assert_eq!(belongs, area, "neuron {neuron}");
            }
            let table = data.table_cortical.cortical_lookups.get(area).unwrap();
            assert_eq!(table.engine_neuron_start, details.occupied_phase_2_engine_neuron_slots.0);
            assert_eq!(table.model_neuron_quant_start, details.occupied_model_neuron_slots.0);
            let (model_start, model_end) = (details.occupied_model_neuron_slots.0.quant_to_usize(), details.occupied_model_neuron_slots.1.quant_to_usize());
            assert_eq!(model_end - model_start, end - start);
        }
        assert_eq!(data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len(), next);
        assert_eq!(data.phase_2_neuron_dynamics.neuron_flags.len(), next);
        assert_eq!(data.phase_6_consolidator_dynamics.neuron_inputs.len(), next);
        // Every area runs its cortical level dynamics once: two places in this list would write the same data at the same time
        let mut listed: Vec<usize> = data.phase_1_cortical_dynamics.cortical_indexes_dynamics.iter().map(|area| area.quant_to_usize()).collect();
        listed.sort_unstable();
        let mut places: Vec<usize> = live.iter().map(|(place, _)| *place).collect();
        places.sort_unstable();
        assert_eq!(listed, places, "every area listed once, and no removed one");
        // The neurons of each neuron model follow each other too
        for (is_memory, length) in [(false, data.neuron_model_data.feagi_legacy_32_bit.len()), (true, data.neuron_model_data.feagi_legacy_memory_32_bit.len())] {
            let mut ranges: Vec<(usize, usize)> = live
                .iter()
                .filter(|(_, details)| matches!(details.neuron_model, NMKind::FeagiLegacyMemory(_)) == is_memory)
                .map(|(_, details)| (details.occupied_model_neuron_slots.0.quant_to_usize(), details.occupied_model_neuron_slots.1.quant_to_usize()))
                .collect();
            ranges.sort();
            let mut next = 0;
            for (start, end) in ranges {
                assert_eq!(start, next, "neurons of a neuron model follow each other");
                next = end;
            }
            assert_eq!(next, length, "length of the neurons of a neuron model");
        }
        assert_eq!(data.neuron_potentials.feagi_legacy_32_bit.len(), data.neuron_model_data.feagi_legacy_32_bit.len());
        assert_eq!(data.neuron_potentials.feagi_legacy_memory_32_bit.len(), data.neuron_model_data.feagi_legacy_memory_32_bit.len());
        //endregion

        //region Axon bundles and synapses
        let lookups = &data.table_axon_bundle.axon_bundle_lookups;
        assert_eq!(lookups.len(), allocator.axon_bundles.len());
        let mut ranges = vec![];
        let mut plastic_ranges = vec![];
        let mut multiplier_ranges = vec![];
        for (place, details) in allocator.axon_bundles.iter().enumerate() {
            let table = &lookups.store()[place];
            let Some(details) = details else {
                assert_eq!(table.engine_synapse_start.quant_to_usize(), 0, "a free axon bundle holds no range");
                assert_eq!(table.number_synapses.quant_to_usize(), 0, "a free axon bundle holds no synapses");
                continue;
            };
            assert_eq!(details.engine_synapse_start, table.engine_synapse_start);
            let (start, count) = (table.engine_synapse_start.quant_to_usize(), table.number_synapses.quant_to_usize());
            ranges.push((start, count, place));
            let model = (table.model_synapse_quant_start.quant_to_usize(), count);
            if self.links.iter().any(|link| link.bundle.quant_to_usize() == place && link.plastic.is_some()) {
                plastic_ranges.push(model);
            } else {
                multiplier_ranges.push(model);
            }
            let source = data.table_cortical.cortical_lookups.get(table.source_cortical_index).unwrap();
            let destination = data.table_cortical.cortical_lookups.get(table.destination_cortical_index).unwrap();
            let source_start = source.engine_neuron_start.quant_to_usize();
            let source_count = allocator.cortical_areas[table.source_cortical_index.quant_to_usize()].as_ref().unwrap().occupied_phase_2_engine_neuron_slots.1.quant_to_usize() - source_start;
            for synapse in &data.phase_5_synapse_dynamics.synapses.store()[start..start + count] {
                assert_eq!(synapse.axon_bundle.quant_to_usize(), place);
                let neuron = synapse.source_neuron.quant_to_usize();
                assert!((source_start..source_start + source_count).contains(&neuron), "a synapse starts in the area of its axon bundle");
            }
            let _ = destination;
        }
        ranges.sort();
        let mut next = 0;
        for (start, count, place) in &ranges {
            assert_eq!(*start, next, "synapses of axon bundle {place} follow the others");
            next += count;
        }
        assert_eq!(next, data.phase_5_synapse_dynamics.synapses.len());
        for (mut ranges, length) in [
            (plastic_ranges, data.synapse_model_data.voxel_plastic_float_32.len()),
            (multiplier_ranges, data.synapse_model_data.voxel_multiplier_float_32.len()),
        ] {
            ranges.sort();
            let mut next = 0;
            for (start, count) in ranges {
                assert_eq!(start, next, "synapses of a synapse model follow each other");
                next += count;
            }
            assert_eq!(next, length);
        }
        assert_eq!(data.synapse_model_data.voxel_plastic_float_32_destination_neurons.len(), data.synapse_model_data.voxel_plastic_float_32.len());
        for listed in data.phase_4_axon_bundle_dynamics.axon_bundle_indexes_dynamics.iter() {
            assert!(allocator.axon_bundles[listed.quant_to_usize()].is_some(), "only existing axon bundles have dynamics");
        }
        for link in self.links.iter().filter(|link| link.plastic.is_some()) {
            let table = lookups.get(link.bundle).unwrap();
            let destination = data.table_cortical.cortical_lookups.get(self.area(link.to)).unwrap().engine_neuron_start.quant_to_usize();
            let count = self.placed(link.to).neurons;
            let model = table.model_synapse_quant_start.quant_to_usize();
            for neuron in &data.synapse_model_data.voxel_plastic_float_32_destination_neurons.store()[model..model + table.number_synapses.quant_to_usize()] {
                assert!((destination..destination + count).contains(&neuron.quant_to_usize()), "a synapse that learns ends in the area of its axon bundle");
            }
        }
        //endregion

        //region Input slots: each synapse has one of its own, within those of the neuron it ends at
        let mut used = std::collections::BTreeSet::new();
        for (_, details) in &live {
            let (start, end) = (details.occupied_phase_2_engine_neuron_slots.0.quant_to_usize(), details.occupied_phase_2_engine_neuron_slots.1.quant_to_usize());
            let mut next = details.occupied_input_slots.start;
            let mut total = 0;
            for slots in &data.phase_6_consolidator_dynamics.neuron_inputs.store()[start..end] {
                if slots.count.quant_to_usize() == 0 {
                    continue;
                }
                assert_eq!(slots.start.quant_to_usize(), next, "the slots of neurons follow each other");
                next += slots.count.quant_to_usize();
                total += slots.count.quant_to_usize();
            }
            assert_eq!(next, details.occupied_input_slots.start + total);
            assert!(total == details.occupied_input_slots.len());
            let incoming: usize = details
                .incoming_axon_bundles
                .iter()
                .map(|bundle| lookups.get(*bundle).unwrap().number_synapses.quant_to_usize())
                .sum();
            // Each learned mapping into the area takes one slot of every neuron
            let learned = details.learned_incoming.len() * (end - start);
            assert_eq!(total, incoming + learned, "a slot for every synapse that enters an area, and for every learned mapping of every neuron");
        }
        for (_, details) in &live {
            for bundle in &details.incoming_axon_bundles {
                let table = lookups.get(*bundle).unwrap();
                let destination = allocator.cortical_areas[table.destination_cortical_index.quant_to_usize()].as_ref().unwrap();
                let start = table.engine_synapse_start.quant_to_usize();
                for synapse in &data.phase_5_synapse_dynamics.synapses.store()[start..start + table.number_synapses.quant_to_usize()] {
                    let slot = synapse.output_slot.quant_to_usize();
                    assert!(destination.occupied_input_slots.contains(&slot), "a slot of the area it enters");
                    assert!(used.insert(slot), "no two synapses share a slot");
                }
            }
        }
        assert!(allocator.input_slots_free.iter().all(|(_, free)| free.iter().all(|range| !used.iter().any(|slot| range.contains(slot)))));
        //endregion

        //region Rings of delayed inputs: one list entry for every area that has them, each as long as its neurons and slots need
        let mut listed = std::collections::BTreeSet::new();
        for (place, details) in &live {
            let table = data.table_cortical.cortical_lookups.get(EngineCorticalIndex::quant_from_usize_unchecked(*place)).unwrap();
            let longest = details
                .incoming_axon_bundles
                .iter()
                .map(|bundle| allocator.axon_bundles[bundle.quant_to_usize()].as_ref().unwrap().delay)
                .max()
                .unwrap_or(SynapticDelay::SHORTEST);
            let Some(index) = table.delayed_inputs else {
                assert_eq!(longest, SynapticDelay::SHORTEST, "an area that a delay enters has rings");
                continue;
            };
            assert!(listed.insert(index.quant_to_usize()), "no two areas share rings");
            assert!(index.quant_to_usize() < data.delayed_inputs.number_of_areas());
            let (ring, flags, pending, delays, slots_start) =
                data.delayed_inputs.shape_of(index, crate::basis::quantization::quantizable::DecimalQuantizationLevel::F32).unwrap();
            let neurons = details.occupied_phase_2_engine_neuron_slots.1.quant_to_usize() - details.occupied_phase_2_engine_neuron_slots.0.quant_to_usize();
            assert!(ring >= usize::from(longest.bursts()), "rings as long as the longest delay");
            assert_eq!(flags, neurons * ring, "a place in the ring of every neuron");
            assert!(pending >= flags, "a place to hold what is on its way for every neuron");
            assert_eq!(delays, details.occupied_input_slots.len(), "a delay for every input slot of the area");
            assert_eq!(slots_start, details.occupied_input_slots.start, "the rings start where the slots of the area do");
        }
        assert_eq!(listed.len(), data.delayed_inputs.number_of_areas(), "every entry of the list belongs to an area");
        //endregion

        //region The firing phase and the visualization: groups follow each other area by area, as the visualization does
        let (groups, fired_words) = data.firing.groups_for_tests();
        assert_eq!(groups.len(), fired_words, "a word of who fired for every group");
        let shown = data.phase_3_visualization.areas_for_tests();
        assert_eq!(shown.len(), self.areas.len(), "every area is in the visualization once");
        let (mut group_place, mut byte_place) = (0usize, 0usize);
        for (area, kind, neurons) in &shown {
            let table = data.table_cortical.cortical_lookups.get(*area).unwrap();
            let engine_start = table.engine_neuron_start.quant_to_usize();
            assert_eq!(table.first_group.quant_to_usize(), group_place, "the first group of area {}", area.quant_to_usize());
            for (number, group) in groups[group_place..group_place + neurons.div_ceil(32)].iter().enumerate() {
                let first = engine_start + number * 32;
                assert_eq!(*group, (*area, first, (engine_start + neurons - first).min(32)), "group {number} of area {}", area.quant_to_usize());
            }
            group_place += neurons.div_ceil(32);
            match kind {
                super::connectome::RayonVisualizedAreaKind::EveryNeuron => {
                    assert_eq!(table.visualization_start.map(|start| start.quant_to_usize()), Some(byte_place), "where area {} starts in the visualization", area.quant_to_usize());
                    byte_place += neurons.div_ceil(8).next_multiple_of(4);
                }
                super::connectome::RayonVisualizedAreaKind::AnyNeuron => {
                    assert_eq!(table.visualization_start, None, "an area shown as a single voxel has no start");
                    byte_place += 4;
                }
            }
        }
        assert_eq!(group_place, groups.len(), "no group belongs to an area that is gone");
        assert_eq!(byte_place, data.phase_3_visualization.number_bytes(), "the visualization is as long as its areas");
        //endregion
    }

    /// The bit of each neuron in the visualization is that of its flags, from where the area starts
    pub(super) fn check_visualization(&mut self) {
        let mut visualization = BurstVisualizationData::<Fiq>::new();
        // The phase also moves the spike trains on by one burst, which the check must not do
        let firing = self.engine.rayon_data.firing.clone();
        self.engine.rayon_data.burst_phase_3_firing(Some(&mut visualization));
        self.engine.rayon_data.firing = firing;
        let bytes = visualization.bit_data.store();
        let mut start = 0;
        for placed in &self.areas {
            let length = match placed.kind {
                Kind::Memory => 1usize,
                _ => placed.neurons.div_ceil(8),
            };
            let table = self.engine.rayon_data.table_cortical.cortical_lookups.get(placed.area).unwrap();
            let engine_start = table.engine_neuron_start.quant_to_usize();
            let flags = &self.engine.rayon_data.phase_2_neuron_dynamics.neuron_flags.store()[engine_start..engine_start + placed.neurons];
            match placed.kind {
                Kind::Memory => assert_eq!(bytes[start] & 1 == 1, flags.iter().any(|f| f.scratch_is_firing()), "area {}", placed.id),
                _ => {
                    for (neuron, flag) in flags.iter().enumerate() {
                        assert_eq!((bytes[start + neuron / 8] >> (neuron % 8)) & 1 == 1, flag.scratch_is_firing(), "area {} neuron {neuron}", placed.id);
                    }
                }
            }
            start += length.next_multiple_of(4);
        }
        assert_eq!(bytes.len(), start, "the visualization is as long as its areas");
    }
}

pub(super) fn compare_runs(edited: &[Vec<(usize, Vec<usize>)>], reference: &[Vec<(usize, Vec<usize>)>], what: &str) {
    assert_eq!(edited.len(), reference.len());
    for (burst, (edited, reference)) in edited.iter().zip(reference).enumerate() {
        assert_eq!(edited, reference, "{what}: burst {burst}");
    }
}

pub(super) fn some_fire_everywhere(fires: &[Vec<(usize, Vec<usize>)>], ids: &[usize]) {
    for id in ids {
        let active = fires.iter().filter(|burst| burst.iter().any(|(area, neurons)| area == id && !neurons.is_empty())).count();
        assert!(active > 5 && active < fires.len(), "area {id} fires in {active} of {} bursts, so it shows nothing", fires.len());
    }
}

//endregion

//region Worlds

/// The ids of the world
pub(super) mod id {
    pub const X: usize = 0;
    pub const INPUT: usize = 1;
    pub const R: usize = 2;
    pub const S: usize = 3;
    pub const SELF: usize = 4;
    pub const Q: usize = 5;
    pub const DRIVER: usize = 6;
    pub const MEMORY: usize = 7;
    pub const TWIN_S: usize = 8;
    pub const TWIN_Q: usize = 9;
    pub const Z: usize = 10;
    pub const HOMEOSTAT_BEFORE: usize = 11;
    pub const HOMEOSTAT_BEHIND: usize = 12;
    pub const BLOCK: usize = 13;
}

/// Test brain with plain, learning, self, memory and modulator parts. `with_x` adds a removable first area with two connections into it.
pub(super) fn world(with_x: bool, chance: bool) -> Brain {
    let mut brain = if chance { Brain::new() } else { Brain::without_chance() };
    // One that tunes its leak before the area that goes, and one behind it
    brain.add_leaking(id::HOMEOSTAT_BEFORE, 3, Kind::Relay, 1.0, 0.1);
    if with_x {
        brain.add(id::X, 3, Kind::Relay, 0.0);
    }
    brain.add(id::INPUT, 2, Kind::Input, 1.0);
    brain.add(id::R, 4, Kind::Relay, 1.0);
    brain.add(id::S, 5, Kind::Relay, 1.0);
    brain.add(id::SELF, 3, Kind::Relay, 1.0);
    brain.add(id::Q, 3, Kind::Relay, 1.0);
    brain.add(id::DRIVER, 2, Kind::Relay, 1.0);
    brain.add_leaking(id::HOMEOSTAT_BEHIND, 4, Kind::Relay, 1.0, 0.1);
    // Fires when the script says so, and blocks the memory area from forming memories while it does
    brain.add(id::BLOCK, 1, Kind::Input, 1.0);
    brain.link(id::INPUT, id::HOMEOSTAT_BEFORE);
    brain.link(id::INPUT, id::HOMEOSTAT_BEHIND);
    if with_x {
        brain.link(id::INPUT, id::X);
        brain.learn(id::X, id::R);
    }
    brain.link(id::INPUT, id::R);
    brain.learn(id::R, id::S);
    brain.link(id::INPUT, id::S);
    brain.link(id::INPUT, id::SELF);
    brain.link(id::SELF, id::SELF);
    brain.link(id::INPUT, id::Q);
    brain.learn(id::Q, id::Q);
    brain.link(id::INPUT, id::DRIVER);
    brain.set_homeostat(id::HOMEOSTAT_BEFORE);
    brain.set_homeostat(id::HOMEOSTAT_BEHIND);
    brain.add_memory(id::MEMORY, 3);
    brain.add_memory_input(id::MEMORY, id::S);
    brain.add_memory_input(id::MEMORY, id::Q);
    brain.add_twin(id::TWIN_S, id::S, id::MEMORY);
    brain.add_twin(id::TWIN_Q, id::Q, id::MEMORY);
    let driver = brain.area(id::DRIVER);
    let own = brain.area(id::BLOCK);
    let graded = ModulatorStrength::Graded { full_scale: 2.0 };
    let gain = modulator(driver, ModulatorKind::TransmissionGain, 100.0, graded, ModulatorTiming::EVERY_FIRE);
    let blocks = modulator(own, ModulatorKind::MemoryFormation, -100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE);
    let gained = brain.bundle_of(id::INPUT, id::R);
    let memory = brain.area(id::MEMORY);
    modulate(&mut brain.engine, vec![(gain, gained)], Some((blocks, memory)));
    brain
}

//endregion

//region A: an area made and removed again

/// Made after 200 bursts, with connections of every kind, and removed again after 50
#[test]
pub(super) fn an_area_made_and_removed_again_leaves_the_brain_as_if_it_never_was() {
    let mut edited = world(false, true);
    let mut reference = world(false, true);
    let before = edited.run(200);
    let before_reference = reference.run(200);
    compare_runs(&before, &before_reference, "before");
    some_fire_everywhere(&before, &[id::R, id::S, id::Q, id::MEMORY]);
    let lengths = edited.lengths();

    // Sends nothing, so the others do not notice it, though it is connected in every way
    edited.add(id::Z, 3, Kind::Relay, 0.0);
    edited.link(id::INPUT, id::Z);
    edited.link(id::R, id::Z);
    edited.learn(id::R, id::Z);
    edited.learn(id::Z, id::S);
    edited.link(id::Z, id::R);
    edited.link(id::Z, id::Z);
    edited.learn(id::Z, id::Z);
    edited.check_integrity();
    let with_it = edited.run(50);
    let with_it_reference = reference.run(50);
    let with_it: Vec<_> = with_it.iter().map(|burst| burst.iter().filter(|(area, _)| *area != id::Z).cloned().collect::<Vec<_>>()).collect();
    compare_runs(&with_it, &with_it_reference, "area alive");
    edited.remove(id::Z);
    edited.check_integrity();
    assert_eq!(edited.lengths(), lengths, "the arrays of neurons and synapses are as long as before");

    let after = edited.run(500);
    let after_reference = reference.run(500);
    compare_runs(&after, &after_reference, "after");
    assert_eq!(edited.state(), reference.state());
    edited.check_integrity();
    edited.check_visualization();
}

//endregion

//region B: what is left stays as it was

/// With chance, the neurons behind the area have other numbers in the engine after it, so they fire by chance in other bursts: only
/// what the brain holds right after the removal is compared. Without chance, the brain goes on as the one that never had the area
pub(super) fn area_before_others_goes(chance: bool) {
    let mut edited = world(true, chance);
    let mut reference = world(false, chance);
    let first = edited.run(500);
    some_fire_everywhere(&first, &[id::R, id::S, id::Q, id::MEMORY, id::TWIN_S]);
    if !chance {
        let first_reference = reference.run(500);
        for (burst, (edited, reference)) in first.iter().zip(&first_reference).enumerate() {
            let edited: Vec<_> = edited.iter().filter(|(area, _)| *area != id::X).cloned().collect();
            assert_eq!(&edited, reference, "before the removal: burst {burst}");
        }
    }
    assert!(edited.engine.rayon_data.firing.spike_train_bursts(&edited.area(id::MEMORY)) > 0, "the memory area keeps spike trains, so their places can move");

    // Marked, so that a fingerprint at the wrong place shows
    let (before_markers, real) = markers(&mut edited);
    let before = edited.state().without(id::X).without_inverse();

    edited.remove(id::X);
    edited.check_integrity();
    edited.check_visualization();
    let after = edited.state();
    assert_eq!(after.fingerprints, before_markers, "the fingerprints of the sources are where they were");
    put_back(&mut edited, &real);
    let after = after.without_inverse();
    for ((id, before), (_, after)) in before.areas.iter().zip(&after.areas) {
        assert_eq!(before, after, "area {id}");
    }
    assert_eq!(before.links, after.links, "links");
    for (before, after) in before.memories.iter().zip(&after.memories) {
        assert_eq!(before, after, "memory area {}", before.id);
    }
    assert_eq!(before, after, "everything that stays is as it was");

    let second = edited.run(500);
    edited.check_integrity();
    edited.check_visualization();
    if !chance {
        let second_reference = reference.run(500);
        compare_runs(&second, &second_reference, "after the removal");
        assert_eq!(edited.state(), reference.state());
    }
}

#[test]
pub(super) fn what_is_left_is_what_it_was_when_an_area_before_it_goes() {
    area_before_others_goes(true);
}

#[test]
pub(super) fn without_chance_the_rest_goes_on_as_the_brain_that_never_had_the_area() {
    area_before_others_goes(false);
}

//endregion

//region C: the ends of the lists, and everything

#[test]
pub(super) fn the_newest_area_and_the_oldest_go_and_the_rest_goes_on() {
    let mut edited = world(true, false);
    edited.add(id::Z, 2, Kind::Relay, 0.0);
    edited.link(id::R, id::Z);
    edited.learn(id::Z, id::Q);
    edited.link(id::Z, id::Z);
    let mut reference = world(false, false);
    edited.run(100);
    reference.run(100);
    edited.remove(id::Z);
    edited.check_integrity();
    edited.remove(id::X);
    edited.check_integrity();
    let after = edited.run(200);
    let after_reference = reference.run(200);
    compare_runs(&after, &after_reference, "after");
    // The two ran alike for the bursts before, apart from the area that went. What learned there is the same too
    assert_eq!(edited.state().without_spike_trains(), reference.state().without_spike_trains());
    edited.check_visualization();
}

/// A small brain with every kind of connection
pub(super) fn small(brain: &mut Brain) {
    brain.add(20, 2, Kind::Input, 1.0);
    brain.add(21, 3, Kind::Relay, 1.0);
    brain.add(22, 3, Kind::Relay, 1.0);
    brain.link(20, 21);
    brain.learn(21, 22);
    brain.link(22, 22);
    brain.learn(21, 21);
}

#[test]
pub(super) fn a_brain_emptied_of_every_area_takes_a_new_area_as_a_new_brain() {
    let mut edited = world(true, true);
    edited.run(60);
    // The modulators on the memory area and on a driver stand in the way, so they go first. Then the memory area, and its twins are free
    clear_modulators(&mut edited);
    let order = [
        id::MEMORY, id::TWIN_S, id::TWIN_Q, id::SELF, id::Z, id::DRIVER, id::Q, id::S, id::R, id::INPUT, id::X, id::HOMEOSTAT_BEFORE, id::HOMEOSTAT_BEHIND, id::BLOCK,
    ];
    for area in order {
        if edited.areas.iter().any(|placed| placed.id == area) {
            edited.remove(area);
            edited.check_integrity();
        }
    }
    assert!(edited.areas.is_empty());
    assert!(edited.lengths().iter().all(|length| *length == 0), "{:?}", edited.lengths());

    edited.burst = 0;
    small(&mut edited);
    let mut fresh = Brain::new();
    small(&mut fresh);
    let edited_fires = edited.run(100);
    let fresh_fires = fresh.run(100);
    compare_runs(&edited_fires, &fresh_fires, "new brain");
    assert_eq!(edited.state(), fresh.state());
    edited.check_integrity();
    edited.check_visualization();
}

/// Takes every list off every area and axon bundle, and the modulators with them
pub(super) fn clear_modulators(brain: &mut Brain) {
    let replace = ConnectomeReshapeStepModulationReplace {
        modulators: vec![],
        lists: vec![],
        areas: vec![],
        mappings: vec![],
        learned_mappings: vec![],
    };
    edit(&mut brain.engine, replace.into());
}

/// The new area takes the place of the removed one, among the areas and in the list of those that run their cortical level dynamics
#[test]
fn an_area_in_the_place_of_a_removed_one_is_listed_once_and_runs_on_several_threads() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    pool.install(|| {
        let mut brain = Brain::without_chance();
        small(&mut brain);
        brain.run(20);
        let place = brain.area(22);
        brain.remove(22);
        brain.check_integrity();
        brain.add(23, 5, Kind::Relay, 1.0);
        assert_eq!(brain.area(23), place, "the new area takes the place of the removed one");
        brain.link(20, 23);
        brain.check_integrity();
        let fires = brain.run(20);
        for id in [21, 23] {
            let fired = fires.iter().any(|burst| burst.iter().any(|(area, neurons)| *area == id && !neurons.is_empty()));
            assert!(fired, "area {id} never fires");
        }
        brain.resize(23, 7);
        brain.check_integrity();
        brain.run(20);
    });
}

#[test]
pub(super) fn the_oldest_area_alone_can_go_and_come_back() {
    let mut brain = Brain::new();
    small(&mut brain);
    brain.run(30);
    brain.remove(20);
    brain.remove(21);
    brain.remove(22);
    brain.check_integrity();
    small(&mut brain);
    brain.check_integrity();
    brain.run(30);
    brain.check_visualization();
}

//endregion

//region D: edited against fresh

#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    Area { id: usize, neurons: usize, kind: Kind },
    Link { from: usize, to: usize, learns: bool },
    Remove { id: usize },
}

pub(super) fn random_steps(seed: u64) -> Vec<Step> {
    let mut rng = Rng(seed);
    let mut live: Vec<usize> = vec![];
    let mut next_id = 0;
    let mut steps = vec![];
    for _ in 0..30 {
        let choice = rng.below(100);
        if live.len() < 3 || choice < 35 {
            let kind = if rng.below(10) < 3 { Kind::Input } else { Kind::Relay };
            steps.push(Step::Area { id: next_id, neurons: 1 + rng.below(4), kind });
            live.push(next_id);
            next_id += 1;
        } else if choice < 75 {
            steps.push(Step::Link { from: live[rng.below(live.len())], to: live[rng.below(live.len())], learns: rng.below(10) < 3 });
        } else {
            let place = rng.below(live.len());
            steps.push(Step::Remove { id: live.remove(place) });
        }
    }
    steps
}

/// Links that name an area that went are not made, as the genome has none either
pub(super) fn apply(brain: &mut Brain, step: Step) {
    match step {
        Step::Area { id, neurons, kind } => brain.add(id, neurons, kind, 1.0),
        Step::Link { from, to, learns } => {
            if learns {
                brain.learn(from, to)
            } else {
                brain.link(from, to)
            }
        }
        Step::Remove { id } => brain.remove(id),
    }
}

#[test]
pub(super) fn a_brain_edited_before_its_first_burst_is_the_brain_made_from_what_is_left() {
    for seed in 0..50u64 {
        let steps = random_steps(seed);
        let mut edited = Brain::new();
        for step in &steps {
            apply(&mut edited, *step);
        }
        edited.check_integrity();

        // The same areas in the same order, and the same connections in the same order
        let mut fresh = Brain::new();
        for placed in &edited.areas {
            fresh.add(placed.id, placed.neurons, placed.kind, 1.0);
        }
        for link in &edited.links {
            if link.plastic.is_some() {
                fresh.learn(link.from, link.to);
            } else {
                fresh.link(link.from, link.to);
            }
        }
        let edited_fires = edited.run(300);
        let fresh_fires = fresh.run(300);
        compare_runs(&edited_fires, &fresh_fires, &format!("seed {seed}"));
        assert_eq!(edited.state().without_spike_trains(), fresh.state().without_spike_trains(), "seed {seed}");
        edited.check_integrity();
        edited.check_visualization();
    }
}

//endregion

//region E: refusals

/// Two lists of modulators and a memory area with a twin: everything that stands in the way of a removal
pub(super) struct Refusals {
    pub(super) brain: Brain,
}

pub(super) const GAIN_FROM: usize = 40;
pub(super) const GAIN_TO: usize = 41;
pub(super) const GAIN_DRIVER: usize = 42;
pub(super) const LEAK_AREA: usize = 43;
pub(super) const LEAK_DRIVER: usize = 44;
pub(super) const FORMATION_DRIVER: usize = 45;
pub(super) const FREE_SOURCE: usize = 46;
pub(super) const SILENT_SOURCE: usize = 47;

pub(super) fn refusals() -> Refusals {
    let mut brain = Brain::new();
    brain.add(id::INPUT, 2, Kind::Input, 1.0);
    for area in [GAIN_FROM, GAIN_TO, GAIN_DRIVER, LEAK_AREA, LEAK_DRIVER, FORMATION_DRIVER, FREE_SOURCE, SILENT_SOURCE] {
        brain.add(area, 2, Kind::Relay, 1.0);
    }
    brain.link(id::INPUT, GAIN_FROM);
    brain.link(GAIN_FROM, GAIN_TO);
    brain.learn(GAIN_FROM, FREE_SOURCE);
    brain.link(id::INPUT, FREE_SOURCE);
    brain.add_memory(id::MEMORY, 1);
    brain.add_memory_input(id::MEMORY, FREE_SOURCE);
    brain.add_memory_input(id::MEMORY, SILENT_SOURCE);
    brain.add_twin(id::TWIN_S, FREE_SOURCE, id::MEMORY);

    let placement = |driver: usize, kind: ModulatorKind| ModulatorPlacement::<Fiq> {
        settings: ModulatorSettings::new(kind, 50.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE).unwrap(),
        driver: Some(brain.area(driver)),
        previous: None,
    };
    let plan = ConnectomeReshapeStepModulationReplace {
        modulators: vec![
            placement(GAIN_DRIVER, ModulatorKind::TransmissionGain),
            placement(FORMATION_DRIVER, ModulatorKind::MemoryFormation),
            placement(LEAK_DRIVER, ModulatorKind::Leak),
        ],
        // Each target takes what acts on it
        lists: vec![(0..3).map(ModulatorIndex::new).collect()],
        areas: vec![(brain.area(LEAK_AREA), ModulatorListIndex::new(1)), (brain.area(id::MEMORY), ModulatorListIndex::new(1))],
        mappings: vec![(brain.bundle_of(GAIN_FROM, GAIN_TO), ModulatorListIndex::new(1))],
        learned_mappings: vec![],
    };
    edit(&mut brain.engine, plan.into());
    Refusals { brain }
}

/// Each kind of attachment keeps an area from being removed or resized, and a refusal changes nothing
#[test]
fn whatever_is_attached_refuses_removal_and_resize_and_changes_nothing() {
    const LEARNED_INTO: usize = 48;
    let Refusals { mut brain } = refusals();
    brain.add(LEARNED_INTO, 2, Kind::Relay, 1.0);
    let mut properties = learns();
    properties.rule.is_associative = true;
    let learned = ConnectomeReshapeStepLearnedMappingAdd {
        source_index: brain.area(id::MEMORY),
        destination_index: brain.area(LEARNED_INTO),
        properties: SMV2VPlasticQuantEnum::Float32(properties),
        delay: SynapticDelay::SHORTEST,
        most_links: None,
        links_refused: 0,
        was_ever_full: false,
    };
    edit(&mut brain.engine, learned.into());
    brain.run(40);
    // Drives a modulator, has a list, has bundles with and without one, feeds or is a memory area, plays it back, or is learned into
    let attached = [
        GAIN_DRIVER, FORMATION_DRIVER, LEAK_DRIVER, LEAK_AREA, GAIN_FROM, GAIN_TO, id::INPUT, FREE_SOURCE, SILENT_SOURCE, id::MEMORY,
        id::TWIN_S, LEARNED_INTO,
    ];
    for area in attached {
        let before = (brain.state(), brain.lengths());
        let error = brain.try_remove(area).expect_err("the engine refuses");
        assert!(matches!(error, ConnectomeReshapeError::CorticalAreaStillConnected(_)) && !error.is_corrupted(), "area {area}: {error}");
        assert_eq!((brain.state(), brain.lengths()), before, "nothing changed by the refusal of area {area}");
        // Whatever the new neurons are, as what is attached is looked at first
        let step = ConnectomeReshapeStepCorticalAreaResize { area: brain.area(area), cortical_area_neurogenesis: memory_neurogenesis(1) };
        let error = brain.run_resize(step).expect_err("the engine refuses");
        assert!(matches!(error, ConnectomeReshapeError::CorticalAreaStillConnected(_)) && !error.is_corrupted(), "area {area}: {error}");
        assert_eq!((brain.state(), brain.lengths()), before, "nothing changed by the refusal to resize area {area}");
        brain.check_integrity();
    }

    // An area that never existed
    let missing = EngineCorticalIndex::quant_from_usize_unchecked(999);
    let answer = block_on_thread(brain.engine.run_connectome_edit(remove_step(missing)));
    let Err(ConnectomeEditError::ConnectomeReshapingError(error)) = answer else {
        panic!("the engine takes it");
    };
    assert!(matches!(error, ConnectomeReshapeError::InvalidCorticalAreaIndex(_)) && !error.is_corrupted());

    // Once nothing is attached, each goes
    for area in [LEARNED_INTO, SILENT_SOURCE, FREE_SOURCE, id::TWIN_S, id::INPUT] {
        brain.remove(area);
        brain.check_integrity();
        brain.run(5);
    }
}

//endregion

//region F: memory

/// A memory area with a silent source and an active one, each with a twin. A silent source adds nothing to a pattern, so the brain
/// remembers as one without it
pub(super) fn memory_world(with_silent: bool, with_twin_of_silent: bool, with_active: bool) -> Brain {
    const SILENT: usize = 50;
    const ACTIVE: usize = 51;
    const TWIN_OF_SILENT: usize = 52;
    const TWIN_OF_ACTIVE: usize = 53;
    const DRIVE: usize = 54;
    let mut brain = Brain::without_chance();
    if with_silent {
        brain.add(SILENT, 4, Kind::Relay, 1.0);
    }
    brain.add(id::INPUT, 2, Kind::Input, 1.0);
    brain.add(DRIVE, 3, Kind::Relay, 1.0);
    brain.link(id::INPUT, DRIVE);
    if with_active {
        brain.add(ACTIVE, 5, Kind::Relay, 1.0);
        brain.link(id::INPUT, ACTIVE);
    }
    brain.add_memory(id::MEMORY, 3);
    if with_silent {
        brain.add_memory_input(id::MEMORY, SILENT);
    }
    if with_active {
        brain.add_memory_input(id::MEMORY, ACTIVE);
    }
    if with_silent && with_twin_of_silent {
        brain.add_twin(TWIN_OF_SILENT, SILENT, id::MEMORY);
    }
    if with_active {
        brain.add_twin(TWIN_OF_ACTIVE, ACTIVE, id::MEMORY);
        brain.link(TWIN_OF_ACTIVE, DRIVE);
    }
    brain
}

/// Puts a fingerprint of its own on every source, gives what each got by the id of its source. `real` has what they were
type Fingerprints = Vec<(usize, FiringFingerprint)>;

pub(super) fn markers(brain: &mut Brain) -> (Fingerprints, Fingerprints) {
    let real = brain.state().fingerprints;
    let sources = brain.engine.rayon_data.memory_areas.sources.len();
    brain.engine.rayon_data.memory_areas.fingerprints = (0..sources)
        .map(|place| {
            let mut fingerprint = FiringFingerprint::default();
            fingerprint.add(1000 + place as u64);
            fingerprint
        })
        .collect();
    let mut by_id: Vec<_> = brain
        .engine
        .rayon_data
        .memory_areas
        .sources
        .iter()
        .zip(&brain.engine.rayon_data.memory_areas.fingerprints)
        .map(|(source, fingerprint)| (brain.id_of(source.cortical_index), *fingerprint))
        .collect();
    by_id.sort_by_key(|(id, _)| *id);
    (by_id, real)
}

/// What the sources fingerprinted before the markers, which the next burst reads, put back
pub(super) fn put_back(brain: &mut Brain, real: &[(usize, FiringFingerprint)]) {
    let ids: Vec<usize> = brain.engine.rayon_data.memory_areas.sources.iter().map(|source| brain.id_of(source.cortical_index)).collect();
    brain.engine.rayon_data.memory_areas.fingerprints = ids
        .iter()
        .map(|id| real.iter().find(|(source, _)| source == id).expect("the source was there before").1)
        .collect();
}

pub(super) fn memory_case(with_twin_of_silent: bool, goes: impl Fn(&mut Brain)) {
    let mut edited = memory_world(true, with_twin_of_silent, true);
    let mut reference = memory_world(false, false, true);
    let first = edited.run(150);
    let first_reference = reference.run(150);
    some_fire_everywhere(&first_reference, &[id::MEMORY, 53]);
    for (burst, (edited, reference)) in first.iter().zip(&first_reference).enumerate() {
        let edited: Vec<_> = edited.iter().filter(|(area, _)| *area != 50 && *area != 52).cloned().collect();
        assert_eq!(&edited, reference, "before: burst {burst}");
    }
    let (before, real) = markers(&mut edited);
    goes(&mut edited);
    edited.check_integrity();
    edited.check_visualization();
    let after = edited.state().fingerprints;
    let expected: Vec<_> = before.into_iter().filter(|(area, _)| *area != 50).collect();
    assert_eq!(after, expected, "the fingerprints stay with their sources");
    let real: Vec<_> = real.into_iter().filter(|(area, _)| *area != 50).collect();
    put_back(&mut edited, &real);
    // Losing an input starts the window again
    empty_windows(&mut reference);
    let second = edited.run(300);
    let second_reference = reference.run(300);
    compare_runs(&second, &second_reference, "after");
    assert_eq!(edited.state(), reference.state());
}

/// Has every memory area start its window again, as one whose inputs changed does
pub(super) fn empty_windows(brain: &mut Brain) {
    for area in brain.engine.rayon_data.memory_areas.all_mut() {
        area.empty_window(area.window.len());
    }
}

#[test]
pub(super) fn a_source_goes_and_the_memory_area_remembers_and_replays_as_before() {
    memory_case(false, |brain| brain.remove(50));
}

#[test]
pub(super) fn a_source_with_a_twin_goes_and_the_twin_goes_after_it() {
    memory_case(true, |brain| {
        // The twin of the source is a twin until the source goes
        assert!(matches!(brain.try_remove(52), Err(ConnectomeReshapeError::CorticalAreaStillConnected(_))));
        brain.remove(50);
        brain.remove(52);
    });
}

#[test]
pub(super) fn the_memory_area_goes_and_what_it_watched_goes_on() {
    let mut edited = memory_world(true, true, true);
    edited.run(100);
    edited.remove(id::MEMORY);
    edited.check_integrity();
    for twin in [52, 53] {
        edited.remove(twin);
        edited.check_integrity();
    }
    edited.check_visualization();
    edited.run(100);
    assert!(edited.engine.rayon_data.memory_areas.all().next().is_none());
    assert!(edited.engine.rayon_data.memory_areas.sources.is_empty());
    assert!(edited.engine.rayon_data.memory_areas.fingerprints.is_empty());
}

//endregion

//region Two memory areas

/// Two memory areas that each have a source with a twin. The first goes, and the second is the one of a brain that never had it
pub(super) fn two_memories(with_first: bool) -> Brain {
    const S1: usize = 60;
    const S2: usize = 61;
    const M1: usize = 62;
    const M2: usize = 63;
    const T1: usize = 64;
    const T2: usize = 65;
    let mut brain = Brain::without_chance();
    brain.add(id::INPUT, 2, Kind::Input, 1.0);
    brain.add(S1, 3, Kind::Relay, 1.0);
    brain.add(S2, 4, Kind::Relay, 1.0);
    brain.link(id::INPUT, S1);
    brain.link(id::INPUT, S2);
    if with_first {
        brain.add_memory(M1, 3);
        brain.add_memory_input(M1, S1);
    }
    brain.add_memory(M2, 3);
    brain.add_memory_input(M2, S2);
    if with_first {
        brain.add_twin(T1, S1, M1);
    }
    brain.add_twin(T2, S2, M2);
    brain
}

#[test]
pub(super) fn a_memory_area_goes_and_the_one_behind_it_remembers_and_replays_as_before() {
    let mut edited = two_memories(true);
    let mut reference = two_memories(false);
    let first = edited.run(150);
    let first_reference = reference.run(150);
    some_fire_everywhere(&first_reference, &[63, 65]);
    let _ = (first, first_reference);
    edited.remove(62);
    edited.remove(64);
    edited.check_integrity();
    edited.check_visualization();
    let second = edited.run(300);
    let second_reference = reference.run(300);
    compare_runs(&second, &second_reference, "after");
    assert_eq!(edited.state().without_spike_trains(), reference.state().without_spike_trains());
}

//endregion

//region G: slots are reused

#[test]
pub(super) fn slots_of_areas_axon_bundles_and_inputs_do_not_grow_with_every_edit() {
    let mut rng = Rng(7);
    let mut brain = Brain::new();
    let mut next_id = 0;
    let (mut most_areas, mut most_bundles, mut most_inputs) = (1, 1, 1);
    for round in 0..300 {
        let choice = rng.below(100);
        if brain.areas.len() < 3 || choice < 40 {
            let kind = if rng.below(4) == 0 { Kind::Input } else { Kind::Relay };
            brain.add(next_id, 1 + rng.below(5), kind, 1.0);
            next_id += 1;
        } else if choice < 70 {
            let from = brain.areas[rng.below(brain.areas.len())].id;
            let to = brain.areas[rng.below(brain.areas.len())].id;
            if rng.below(3) == 0 {
                brain.learn(from, to);
            } else {
                brain.link(from, to);
            }
        } else {
            let id = brain.areas[rng.below(brain.areas.len())].id;
            brain.remove(id);
        }
        let inputs: usize = brain
            .links
            .iter()
            .map(|link| brain.placed(link.from).neurons * brain.placed(link.to).neurons)
            .sum();
        most_areas = most_areas.max(brain.areas.len());
        most_bundles = most_bundles.max(brain.links.len());
        most_inputs = most_inputs.max(inputs);
        let data = &brain.engine.rayon_data;
        assert!(data.table_cortical.cortical_lookups.len() <= 2 * most_areas, "round {round}: slots of areas");
        assert!(data.table_axon_bundle.axon_bundle_lookups.len() <= 2 * most_bundles, "round {round}: slots of axon bundles");
        assert!(data.neuron_input_slots.float_32.len() <= 2 * most_inputs, "round {round}: input slots {} for at most {most_inputs}", data.neuron_input_slots.float_32.len());
        assert!(data.cortical_model_data.feagi_legacy_32_bit.len() <= 2 * most_areas, "round {round}: slots of areas in their neuron model");
        assert!(data.axon_bundle_model_data.voxel_plastic_float_32.len() + data.axon_bundle_model_data.voxel_multiplier_float_32.len() <= 2 * most_bundles);
        if round % 25 == 24 {
            brain.check_integrity();
            brain.run(5);
            brain.check_visualization();
        }
    }
}

//endregion

//region Leak settings

/// What the leak settings of an area say is for its slot, and a new area in it must not inherit them
#[test]
pub(super) fn a_new_area_in_the_slot_of_one_with_a_homeostat_has_no_leak_regulation() {
    let mut brain = Brain::new();
    brain.add(1, 2, Kind::Input, 1.0);
    brain.add_leaking(2, 3, Kind::Relay, 1.0, 0.1);
    brain.add_leaking(3, 3, Kind::Relay, 1.0, 0.1);
    brain.link(1, 2);
    brain.link(1, 3);
    brain.set_homeostat(2);
    brain.set_homeostat(3);
    brain.run(60);
    let slot = brain.area(2);
    assert!(brain.state().areas.iter().any(|(id, area)| *id == 2 && area.homeostats.iter().all(Option::is_some)));
    brain.remove(2);
    brain.add_leaking(4, 3, Kind::Relay, 1.0, 0.1);
    assert_eq!(brain.area(4), slot);
    // Giving another area a homeostat lays the states out again
    brain.add_leaking(5, 3, Kind::Relay, 1.0, 0.1);
    brain.set_homeostat(5);
    assert!((0..3).all(|neuron| neuron_state(&brain.engine.rayon_data, brain.area(4), neuron).is_none()));
    // The areas that kept theirs, still have them
    let state = brain.state();
    for id in [3, 5] {
        let (_, area) = state.areas.iter().find(|(area, _)| *area == id).unwrap();
        assert!(area.homeostats.iter().all(Option::is_some), "area {id}");
    }
    brain.run(20);
    brain.check_integrity();
}

//endregion

//region Not tests of removal, but of what they stand on

/// A removed area's slot goes to the next one, as a whole new element
#[test]
pub(super) fn a_new_area_takes_the_slot_of_a_removed_one() {
    let mut brain = Brain::new();
    brain.add(1, 2, Kind::Input, 1.0);
    brain.add(2, 2, Kind::Relay, 1.0);
    brain.link(1, 2);
    let slot = brain.area(1);
    brain.remove(1);
    brain.add(3, 2, Kind::Relay, 1.0);
    assert_eq!(brain.area(3), slot);
    assert!(!brain.engine.rayon_data.firing.has_spike_trains(&slot));
    brain.link(3, 2);
    assert_eq!(brain.links[0].bundle.quant_to_usize(), 0, "the slot of the axon bundle is reused");
    brain.check_integrity();
    brain.run(10);
}

//endregion

/// A cleared engine holds what it held at the start, and keeps the structure number going
#[test]
fn a_clear_leaves_the_engine_holding_nothing() {
    let mut brain = world(true, false);
    let held = brain.engine.rayon_data.estimate_held().needed();
    let structure = brain.engine.rayon_data.phase_3_visualization.change_counter().0;
    assert!(held > 0);
    let clear = crate::burst_basis::connectome_reshaping::ConnectomeReshapeStepClear;
    crate::basis::parallelism::block_on_thread(BurstEngine::<Fiq, ()>::run_connectome_edit(&mut brain.engine, clear.into())).unwrap();
    assert_eq!(brain.engine.rayon_data.estimate_held().needed(), 0);
    assert_eq!(brain.engine.rayon_data.phase_3_visualization.change_counter().0, structure.wrapping_add(1));
}
