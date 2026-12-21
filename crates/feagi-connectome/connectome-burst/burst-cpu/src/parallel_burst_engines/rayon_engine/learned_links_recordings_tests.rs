//! The recordings of the old core for learned connections, played through the engine. `tests/memory_traces/memory_links.json` holds four rigs
//! (`memory_links_recording.rs` of the old core made them): a memory area into an ordinary area, with and without reward and punishment,
//! two memory areas whose memories expire, and an inhibiting mapping. In every burst the recording holds the input, the memories and
//! neurons that fired, the memories that are alive and long-term, the connections with weight and trace as the bits of an `f32`, and the
//! charge of the destination neurons.
//!
//! What is expected here is read from the recording, never from what the engine did. The differences that are allowed are the ones the
//! design (`17-memory-design.md`) names, and each is checked for its shape: a difference that is not exactly that one fails the test.
//!
//! **The shift of one burst.** The old core makes a memory fire one burst after its pattern and the new core two, so what the old core
//! shows at the end of burst `b` is what the new engine shows at the end of burst `b + 1`. Patterns are given in the same burst as the old
//! core got them, and what the old core fired by itself (neurons of the destination, rewards) one burst later, so the whole circuit keeps its
//! distances

use super::area_removal_tests::{Brain, Kind, Placed};
use super::learned_links_tests::{
    add_memory_with, give_reward_list, hold_learning_back, links, memories, memory_fires, props, scene, tick, try_learned, MemorySpec, MEM, MEM2,
    ORD, UP, UP2,
};
use super::plastic_synapses_tests::{add_cortical_area, add_mapping, area_neurogenesis_with, layout};
use burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd};
use connectome_basis::modulation::{
    step_modulators, DriverCommand, DriverFiring, LevelsMut, MappingModulation, MemoryModulation, ModulatorIndex, ModulatorKind, ModulatorSettings,
    ModulatorState, ModulatorStrength, ModulatorTiming, NeuronModulation, Subscription,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use serde::Deserialize;
use std::collections::BTreeMap;

//region The recording

#[derive(Deserialize)]
struct Recordings {
    rigs: Vec<RigRecording>,
}

#[derive(Deserialize, Clone)]
struct RigRecording {
    name: String,
    settings: Settings,
    bursts: Vec<Row>,
}

#[derive(Deserialize, Clone)]
struct Settings {
    mapping_rule: Rule,
    memory_area: MemoryAreaSettings,
    plan: Plan,
}

#[derive(Deserialize, Clone)]
struct Rule {
    plasticity_mode: String,
    plasticity_constant: i64,
    ltp_multiplier: i8,
    ltd_multiplier: i8,
    plasticity_window: u16,
    plasticity_eta: f32,
    #[serde(default)]
    eligibility_decay_bursts: u32,
}

#[derive(Deserialize, Clone)]
struct MemoryAreaSettings {
    init_lifespan: u32,
    longterm_mem_threshold: u32,
    postsynaptic_current: f32,
    psp_uniform_distribution: bool,
    temporal_depth: u16,
}

#[derive(Deserialize, Clone)]
struct Plan {
    inhibit: bool,
    rewards: u8,
    two_memories: bool,
    accumulating: bool,
}

/// One burst of the old core
#[derive(Deserialize, Clone)]
struct Row {
    up: Vec<usize>,
    #[serde(default)]
    up2: Vec<usize>,
    #[serde(default)]
    dst: Vec<usize>,
    #[serde(default)]
    dst_weak: Vec<usize>,
    #[serde(default)]
    reward: i32,
    fires: Vec<String>,
    #[serde(default)]
    dst_fires: Vec<usize>,
    alive: Option<Vec<String>>,
    lt: Option<Vec<String>>,
    links: Option<Vec<String>>,
    gone: Option<Vec<String>>,
    charge: Option<Vec<String>>,
}

/// What the old core held at the end of a burst, put together from the rows up to it
#[derive(Default)]
struct OldState {
    /// `<source>><target>` to `<weight bits>:<trace bits>`
    links: BTreeMap<String, String>,
    alive: Vec<String>,
    long_term: Vec<String>,
    charge: Vec<String>,
}

impl OldState {
    fn take(&mut self, row: &Row) {
        for link in row.links.iter().flatten() {
            let (name, value) = link.split_once(':').expect("a link has a value");
            self.links.insert(name.to_string(), value.to_string());
        }
        for name in row.gone.iter().flatten() {
            assert!(self.links.remove(name).is_some(), "the old core dropped a connection it did not have");
        }
        if let Some(alive) = &row.alive {
            self.alive.clone_from(alive);
        }
        if let Some(long_term) = &row.lt {
            self.long_term.clone_from(long_term);
        }
        if let Some(charge) = &row.charge {
            self.charge.clone_from(charge);
        }
    }
}

//endregion

//region The engine

/// The levels of the reward list of a mapping, with a reward modulator and a punishment, one of which may fire. List 1 has both
fn reward_and_punishment(level: i32) -> Vec<MappingModulation> {
    let settings = [
        ModulatorSettings::new(
            ModulatorKind::Reward,
            100.0,
            ModulatorStrength::Fixed,
            ModulatorTiming::FollowsDriver,
            None,
        )
        .unwrap(),
        ModulatorSettings::new(
            ModulatorKind::Reward,
            -100.0,
            ModulatorStrength::Fixed,
            ModulatorTiming::FollowsDriver,
            None,
        )
        .unwrap(),
    ];
    let mut states = vec![ModulatorState::IDLE; 2];
    let mut commands = vec![DriverCommand::Free; 2];
    let firing = [
        DriverFiring {
            fired: level == 1,
            potential: 1.0,
        },
        DriverFiring {
            fired: level == -1,
            potential: 1.0,
        },
    ];
    let subscriptions = [
        Subscription {
            list: 1u32,
            modulator: ModulatorIndex::new(0),
        },
        Subscription {
            list: 1u32,
            modulator: ModulatorIndex::new(1),
        },
    ];
    let mut levels = vec![MappingModulation::NONE; 2];
    let (mut of_neurons, mut of_memory) = ([NeuronModulation::NONE], [MemoryModulation::NONE]);
    let tables = LevelsMut::new(&mut levels, &mut of_neurons, &mut of_memory);
    step_modulators(&settings, &mut states, &firing, &subscriptions, tables, &mut commands);
    levels
}

/// An ordinary destination that keeps its charge and fires at 2, as the old core's rig makes it
fn add_accumulating(brain: &mut Brain, id: usize, neurons: usize) {
    let area = add_cortical_area(
        &mut brain.engine,
        ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: area_neurogenesis_with(neurons, 1.0, |properties| {
                properties.firing_threshold = CorticalAreaNeuronPotential::new(2.0);
                properties.is_accumulating_charge = true;
            }),
        },
    );
    brain.areas.push(Placed {
        id,
        area,
        neurons,
        kind: Kind::Relay,
        psp: 1.0,
        leak: 0.0,
    });
}

/// A neuron that sends 1.5 to every neuron of the destination: the old core's stimulus of less than the threshold, as an input that is added
/// up in the burst like any other, so that it meets what a learned connection sends in that burst
const WEAK: usize = 7;
/// One neuron for each neuron of the destination, which sends 10 to it alone: the old core's stimulus, which adds to what the neuron gets
/// in that burst, so a strong inhibition can keep a neuron from firing
const STRONG: usize = 8;

fn build(rig: &RigRecording, delay: SynapticDelay) -> Brain {
    let (area, rule, plan) = (&rig.settings.memory_area, &rig.settings.mapping_rule, &rig.settings.plan);
    let spec = MemorySpec {
        depth: area.temporal_depth,
        slots: 64,
        lifespan: area.init_lifespan,
        threshold: area.longterm_mem_threshold,
        uniform: area.psp_uniform_distribution,
        damped: false,
        psp: area.postsynaptic_current,
    };
    let mut brain = scene(spec);
    let destination = if plan.two_memories {
        brain.add(UP2, 4, Kind::Input, 1.0);
        add_memory_with(&mut brain, MEM2, spec);
        brain.add_memory_input(MEM2, UP2);
        MEM2
    } else if plan.accumulating {
        add_accumulating(&mut brain, ORD, 5);
        brain.add(WEAK, 1, Kind::Input, 1.5);
        brain.link(WEAK, ORD);
        brain.add(STRONG, 5, Kind::Input, 10.0);
        let pairs = (0..5)
            .map(|neuron| {
                (
                    CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
                    CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
                )
            })
            .collect();
        let mapper = ConnectivityRuleMapperKnownList::init_generator(layout(5), layout(5), ConnectivityRuleKnownListParameters(pairs))
            .unwrap()
            .into_enum();
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: brain.area(STRONG),
            destination_index: brain.area(ORD),
            synaptogenesis: SMV2VMultiplierQuantEnum::Float32(
                SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum(),
            )
            .into(),
            delay: SynapticDelay::SHORTEST,
        };
        add_mapping(&mut brain.engine, add);
        ORD
    } else {
        // Fires when it gets 1 or more, and keeps nothing
        brain.add(ORD, 5, Kind::Relay, 1.0);
        ORD
    };
    let mode = if rule.plasticity_mode == "rstdp" {
        PlasticityMode::RewardGated
    } else {
        PlasticityMode::CoFiring
    };
    let mut properties = props(
        rule.plasticity_window,
        rule.plasticity_constant,
        rule.ltp_multiplier,
        rule.ltd_multiplier,
        mode,
    );
    properties.rule.learning_rate = rule.plasticity_eta;
    properties.rule.trace_decay_bursts = rule.eligibility_decay_bursts;
    properties.is_inhibitory = plan.inhibit;
    try_learned(&mut brain, MEM, destination, properties, delay, None).unwrap_or_else(|error| panic!("{error}"));
    if plan.rewards > 0 {
        give_reward_list(&mut brain, MEM, destination);
    }
    brain
}

/// The charge of every neuron of the ordinary destination as (position, bits), for those with a charge
fn charges(brain: &Brain, id: usize) -> Vec<(usize, String)> {
    let table = brain.engine.rayon_data.table_cortical.cortical_lookups.get(brain.area(id)).unwrap();
    let start = table.model_neuron_quant_start.quant_to_usize();
    let potentials = &brain.engine.rayon_data.neuron_potentials.feagi_legacy_32_bit.store()[start..start + brain.placed(id).neurons];
    let values: Vec<f32> = potentials.iter().map(|charge| charge.deref()).collect();
    values
        .iter()
        .enumerate()
        .filter(|(_, charge)| **charge != 0.0)
        .map(|(position, charge)| (position, format!("{:x}", charge.to_bits())))
        .collect()
}

/// What the engine holds at the end of a burst, as the old core's rows say it
struct NewState {
    fires: Vec<String>,
    dst_fires: Vec<usize>,
    alive: Vec<String>,
    long_term: Vec<String>,
    /// As `OldState::links`
    links: BTreeMap<String, String>,
    charge: Vec<String>,
}

/// `charge_before` is the charge of the destination as the neurons saw it when they decided to fire in this burst. See `play`
fn new_state(brain: &mut Brain, plan: &Plan, charge_before: &[(usize, String)]) -> NewState {
    let destination = if plan.two_memories { MEM2 } else { ORD };
    let mut fires = Vec::new();
    let (mut alive, mut long_term) = (Vec::new(), Vec::new());
    for (area, id) in [(1, Some(MEM)), (2, plan.two_memories.then_some(MEM2))] {
        let Some(id) = id else { continue };
        let known = memories(brain, id);
        for slot in memory_fires(brain, id) {
            let (_, birth, _) = known.iter().find(|(place, _, _)| *place == slot).expect("a memory that fired is alive");
            fires.push(format!("{area}.{birth}"));
        }
        for (_, birth, is_long_term) in &known {
            alive.push(format!("{area}.{birth}"));
            if *is_long_term {
                long_term.push(format!("{area}.{birth}"));
            }
        }
    }
    let mut map = BTreeMap::new();
    for (_, source_birth, destination_neuron, destination_birth, weight, trace) in links(brain, MEM, destination) {
        let target = if plan.two_memories {
            format!("2.{destination_birth}")
        } else {
            format!("d{destination_neuron}")
        };
        map.insert(
            format!("1.{source_birth}>{target}"),
            format!("{:x}:{:x}", weight.to_bits(), trace.to_bits()),
        );
    }
    let dst_fires = if plan.two_memories { Vec::new() } else { memory_fires(brain, ORD) };
    // The old core shows a neuron that fired with no charge, and the others with the charge they had when they decided
    let charge = charge_before
        .iter()
        .filter(|(position, _)| !dst_fires.contains(position))
        .map(|(position, bits)| format!("{position}:{bits}"))
        .collect();
    for list in [&mut fires, &mut alive, &mut long_term] {
        list.sort();
    }
    NewState {
        fires,
        dst_fires,
        alive,
        long_term,
        links: map,
        charge,
    }
}

//endregion

//region Comparing

/// A difference between the old and the new, in one burst of the old core
#[derive(Debug, Clone, PartialEq)]
struct Difference {
    /// The row of the old core
    row: usize,
    what: &'static str,
    old: String,
    new: String,
}

fn compare(row: usize, old: &OldState, row_data: &Row, new: &NewState, plan: &Plan) -> Vec<Difference> {
    let mut found = Vec::new();
    let mut check = |what: &'static str, old: String, new: String| {
        if old != new {
            found.push(Difference { row, what, old, new });
        }
    };
    let mut old_fires = row_data.fires.clone();
    old_fires.sort();
    check("memories fired", format!("{old_fires:?}"), format!("{:?}", new.fires));
    if !plan.two_memories {
        let mut dst = row_data.dst_fires.clone();
        dst.sort_unstable();
        check("neurons of the destination fired", format!("{dst:?}"), format!("{:?}", new.dst_fires));
    }
    let mut old_alive = old.alive.clone();
    old_alive.sort();
    check("memories alive", format!("{old_alive:?}"), format!("{:?}", new.alive));
    let mut old_long_term = old.long_term.clone();
    old_long_term.sort();
    check("memories long-term", format!("{old_long_term:?}"), format!("{:?}", new.long_term));
    check("connections", format!("{:?}", old.links), format!("{:?}", new.links));
    if plan.accumulating {
        check("charge of the destination", format!("{:?}", old.charge), format!("{:?}", new.charge));
    }
    found
}

/// A burst in which a destination memory goes in phase 1 while a source that has a link to it fires: design 25.7. The source still divides
/// by the number of links it had, as the count changes in phase 1 of the burst after, so what it sends to its other links is that much less
#[derive(Debug, PartialEq)]
struct DivisorEvent {
    /// The tick of the new engine
    tick: usize,
    /// What the destination memory that stayed got, and what the old divisor and the one without the memory that went make of it
    got: f32,
    with_old_divisor: f32,
    with_new_divisor: f32,
}

/// What a play found
struct Played {
    differences: Vec<Difference>,
    events: Vec<DivisorEvent>,
    /// Exact shape of 25.7 failed in these ticks: a link got something else than weight x strength / the old number of links
    wrong_shape: Vec<usize>,
    /// What the new engine held in each row of the old core, as `OldState::links`
    new_links: Vec<BTreeMap<String, String>>,
}

/// What is changed in the play so that it must differ from the old core, to show that the comparison is sharp
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spoil {
    Nothing,
    /// A step of learning that is one more
    StepUpOffByOne,
    /// What the connections send arrives one burst later
    SendsOneBurstLate,
}

/// Plays a rig and lists every difference between it and the old core, and the bursts of 25.7
fn play_spoiled(rig: &RigRecording, spoil: Spoil) -> Played {
    play(rig, spoil, None)
}

/// Plays a rig as `play_spoiled` does, with every learned mapping cut into `pieces` pieces (but not more than its destination has neurons) if
/// that is given. This is the one place that builds the brain
fn play(rig: &RigRecording, spoil: Spoil, pieces: Option<usize>) -> Played {
    let plan = &rig.settings.plan;
    let mut brain = if spoil == Spoil::StepUpOffByOne {
        let mut changed = rig.clone();
        changed.settings.mapping_rule.ltp_multiplier += 1;
        build(&changed, SynapticDelay::SHORTEST)
    } else if spoil == Spoil::SendsOneBurstLate {
        build(rig, SynapticDelay::new(2).unwrap())
    } else {
        build(rig, SynapticDelay::SHORTEST)
    };
    if let Some(pieces) = pieces {
        let sizes: Vec<_> = brain
            .areas
            .iter()
            .map(|placed| (placed.area, placed.neurons, placed.kind == Kind::Memory))
            .collect();
        for mapping in &mut brain.engine.rayon_data.learned_mappings.mappings {
            let (_, neurons, is_memory) = sizes.iter().find(|(area, _, _)| *area == mapping.destination).copied().unwrap();
            mapping.force_pieces(pieces, if is_memory { neurons } else { 0 }, neurons);
        }
    }
    let strength = rig.settings.memory_area.postsynaptic_current;
    let mut old = OldState::default();
    let mut played = Played {
        differences: Vec::new(),
        events: Vec::new(),
        wrong_shape: Vec::new(),
        new_links: Vec::new(),
    };
    let rows = rig.bursts.len();
    for tick_number in 0..=rows {
        let mut fires: Vec<(usize, usize)> = Vec::new();
        // Patterns in the burst the old core had them
        if let Some(row) = rig.bursts.get(tick_number) {
            fires.extend(row.up.iter().map(|neuron| (UP, *neuron)));
            fires.extend(row.up2.iter().map(|neuron| (UP2, *neuron)));
            if plan.accumulating {
                fires.extend(row.dst.iter().map(|neuron| (STRONG, *neuron)));
            }
            // Added up in the burst in which the old core got it, as the memories that fired the burst before it send
            if !row.dst_weak.is_empty() {
                assert_eq!(row.dst_weak.len(), 5, "the weak stimulus goes to every neuron");
                fires.push((WEAK, 0));
            }
        }
        // What the old core's neurons did by themselves, one burst later, as the memories that answer them
        if tick_number >= 1 && !plan.accumulating {
            fires.extend(rig.bursts[tick_number - 1].dst.iter().map(|neuron| (ORD, *neuron)));
        }
        if plan.rewards > 0 {
            let level = if tick_number >= 2 { rig.bursts[tick_number - 2].reward } else { 0 };
            brain.engine.rayon_data.modulation.set_mapping_levels(reward_and_punishment(level));
        }
        hold_learning_back(
            &mut brain,
            MEM,
            if plan.two_memories { MEM2 } else { ORD },
            rig.settings.mapping_rule.plasticity_window,
            tick_number,
        );
        let before_links = if plan.two_memories { links(&mut brain, MEM, MEM2) } else { Vec::new() };
        let before_alive = if plan.two_memories { memories(&brain, MEM2) } else { Vec::new() };
        // The new engine adds up what a burst sends at the end of that burst, and the old core in the burst after, before its neurons
        // decide. So the charge the old core shows after a burst is the one the new engine holds before the burst that answers it
        let charge_before = if plan.accumulating { charges(&brain, ORD) } else { Vec::new() };
        tick(&mut brain, &fires);
        if plan.two_memories {
            check_divisor(&brain, tick_number, strength, &before_links, &before_alive, &mut played);
        }
        if tick_number >= 1 {
            let row = &rig.bursts[tick_number - 1];
            old.take(row);
            let new = new_state(&mut brain, plan, &charge_before);
            played.new_links.push(new.links.clone());
            played.differences.extend(compare(tick_number - 1, &old, row, &new, plan));
        }
    }
    played
}

/// Design 25.7, checked for its exact shape. What every destination memory got in this tick must be the sum, over the sources that fired and
/// have a link to it, of weight x strength / the number of links the source had before the tick. In a burst in which a destination memory
/// went, that number still counts it, and so a link of the same source to a memory that stayed gets less than it would with the new number
fn check_divisor(
    brain: &Brain,
    tick_number: usize,
    strength: f32,
    before_links: &[super::learned_links_tests::LinkRow],
    before_alive: &[(usize, u32, bool)],
    played: &mut Played,
) {
    let after_alive = memories(brain, MEM2);
    let fired = memory_fires(brain, MEM);
    let gone: Vec<u32> = before_alive
        .iter()
        .filter(|(_, birth, _)| !after_alive.iter().any(|(_, now, _)| now == birth))
        .map(|(_, birth, _)| *birth)
        .collect();
    for (slot, birth, _) in &after_alive {
        let mut expected = 0.0f32;
        let mut expected_new = 0.0f32;
        let mut loses_a_link = false;
        for source in before_links.iter().filter(|link| link.3 == *birth && fired.contains(&(link.0 as usize))) {
            let count = before_links.iter().filter(|link| link.1 == source.1).count() as f32;
            let gone_links = before_links.iter().filter(|link| link.1 == source.1 && gone.contains(&link.3)).count() as f32;
            expected += source.4 * strength / count;
            expected_new += source.4 * strength / (count - gone_links);
            loses_a_link |= gone_links > 0.0;
        }
        if !loses_a_link {
            continue;
        }
        let got = super::learned_links_tests::input_of(brain, MEM2, *slot, 0);
        let close = |a: f32, b: f32| (a - b).abs() <= 1e-5 * b.abs().max(1.0);
        if !close(got, expected) || close(got, expected_new) {
            played.wrong_shape.push(tick_number);
        }
        played.events.push(DivisorEvent {
            tick: tick_number,
            got,
            with_old_divisor: expected,
            with_new_divisor: expected_new,
        });
    }
}

//endregion

//region The differences that are named

/// A memory fires by recall in the last burst of its life: it goes at the end of that burst in the old core, and in phase 1 of the next in the
/// new engine, which is before neurons fire, so the new engine never lets it fire. **Not a difference the design names**; it is a known
/// difference (`17-memory-design.md` 26.9), whose cause is the order of the phases, and a fix would change the burst loop. The check accepts
/// exactly this and nothing that follows from it, because nothing does: the memory is gone at the end of the row in both, so no link, no
/// memory and no other fire depends on that fire. Shape, all of it:
/// - the difference is of the fires of memories, and it is the only difference in its row, and the row before has none either;
/// - what the old core fired and the new engine did not are memories of the destination area, and each is alive at the end of the row before
///   and gone at the end of this one (it was in its last burst);
/// - the new engine fired nothing the old core did not
fn is_last_fire_of_a_memory_that_goes(difference: &Difference, all: &[Difference], rig: &RigRecording) -> bool {
    if difference.what != "memories fired" || !rig.settings.plan.two_memories || difference.row == 0 {
        return false;
    }
    if all.iter().any(|other| other.row == difference.row && other != difference) {
        return false;
    }
    let (mut before, mut after) = (OldState::default(), OldState::default());
    for (row, data) in rig.bursts.iter().enumerate().take(difference.row + 1) {
        if row < difference.row {
            before.take(data);
        }
        after.take(data);
    }
    let old = &rig.bursts[difference.row].fires;
    let new_fires: Vec<&String> = old.iter().filter(|label| difference.new.contains(&format!("\"{label}\""))).collect();
    let missing: Vec<&String> = old.iter().filter(|label| !new_fires.contains(label)).collect();
    // The new engine fired nothing the old core did not: every label in its text is one of the old core's
    let new_count = difference.new.matches('"').count() / 2;
    !missing.is_empty()
        && new_count == new_fires.len()
        && missing
            .iter()
            .all(|label| label.starts_with("2.") && before.alive.contains(label) && !after.alive.contains(label))
}

//endregion

fn recordings() -> Recordings {
    serde_json::from_str(include_str!("../../../../../connectome-basis/tests/memory_traces/memory_links.json")).unwrap()
}

/// For each rig: how many differences there are. All are of the known kind above, and the other rigs have none
const KNOWN_DIFFERENCES: [(&str, usize); 7] = [
    ("links_cofiring_ordinary", 0),
    ("links_reward_punishment", 0),
    ("links_two_memory_areas", 1),
    ("links_inhibiting", 0),
    ("links_two_memory_areas_window_3_depth_1", 2),
    ("links_two_memory_areas_window_3_depth_3", 2),
    ("links_two_memory_areas_window_60_depth_1", 3),
];

#[test]
fn the_recordings_of_the_old_core_play_with_only_the_differences_that_are_named() {
    play_known(None);
}

/// With every mapping in several pieces, and in as many as its destination has neurons, the same differences are named, no more and no fewer
#[test]
fn the_recordings_play_with_the_same_differences_in_several_pieces() {
    play_known(Some(3));
    play_known(Some(usize::MAX));
}

fn play_known(pieces: Option<usize>) {
    let all = recordings();
    assert_eq!(all.rigs.len(), KNOWN_DIFFERENCES.len());
    for (rig, (name, expected_last_fires)) in all.rigs.iter().zip(KNOWN_DIFFERENCES) {
        assert_eq!(rig.name, name);
        let played = play(rig, Spoil::Nothing, pieces);
        let last_fires = played
            .differences
            .iter()
            .filter(|difference| is_last_fire_of_a_memory_that_goes(difference, &played.differences, rig))
            .count();
        assert_eq!(
            played.differences.len(),
            last_fires,
            "{}: differences that nothing names: {:?}",
            rig.name,
            played.differences
        );
        assert_eq!(last_fires, expected_last_fires, "{}: {:?}", rig.name, played.differences);
        assert!(
            played.wrong_shape.is_empty(),
            "{}: a burst of 25.7 has another shape than the design: {:?}",
            rig.name,
            played.wrong_shape
        );
        if rig.settings.plan.two_memories {
            assert!(
                !played.events.is_empty(),
                "{}: the recording has no burst in which a destination memory goes while its source fires",
                rig.name
            );
        }
    }
}

#[test]
fn the_comparison_is_sharp_sends_that_arrive_one_burst_late_fail_it_in_every_rig() {
    for rig in &recordings().rigs {
        let spoiled = play_spoiled(rig, Spoil::SendsOneBurstLate);
        assert!(!spoiled.differences.is_empty(), "{}: nothing differs with sends one burst late", rig.name);
    }
}

#[test]
fn the_comparison_is_sharp_a_step_of_learning_that_is_one_more_fails_it_in_every_rig() {
    for rig in &recordings().rigs {
        let spoiled = play_spoiled(rig, Spoil::StepUpOffByOne);
        assert!(
            spoiled.differences.iter().any(|difference| difference.what == "connections"),
            "{}: nothing differs with a step that is one more",
            rig.name
        );
    }
}

/// Prints the differences, for the one who reads the test. `FEAGI_LINKS_FILE` names another file of recordings, and `FEAGI_LINKS_PIECES` (a
/// number) cuts every learned mapping into that many pieces, at the most as many as its destination has neurons
#[test]
#[ignore = "prints every difference, for reading"]
fn print_the_differences_of_every_rig() {
    let from_file: Option<Recordings> = std::env::var("FEAGI_LINKS_FILE")
        .ok()
        .map(|path| serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap());
    let all = from_file.unwrap_or_else(recordings);
    let pieces: Option<usize> = std::env::var("FEAGI_LINKS_PIECES")
        .ok()
        .map(|number| number.parse().expect("FEAGI_LINKS_PIECES is a number"));
    for (number, rig) in all.rigs.iter().enumerate() {
        let played = play(rig, Spoil::Nothing, pieces);
        let named = played
            .differences
            .iter()
            .filter(|difference| is_last_fire_of_a_memory_that_goes(difference, &played.differences, rig))
            .count();
        println!(
            "RIG {number} {}: {} differences, {named} last fires of memories that go, {} bursts of 25.7, wrong shape {:?}",
            rig.name,
            played.differences.len(),
            played.events.len(),
            played.wrong_shape
        );
        for difference in played.differences.iter().take(400) {
            println!(
                "  row {} {}: old {} new {}",
                difference.row, difference.what, difference.old, difference.new
            );
        }
    }
}
