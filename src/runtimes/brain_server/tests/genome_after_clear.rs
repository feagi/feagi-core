//! A brain loaded into an engine that was cleared fires as in a FEAGI that was started with it. The reference genomes are
//! outside the repository: `FEAGI_REFERENCE_SET` names their folder

use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeStepClear, ConnectomeReshapeStepResultantEnum};
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronSignal};
use crate::feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::feagi_connectome::connectome_burst::worker_commands::{NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::basis::parallelism::feagi_signal::implementations::std_signal::{FeagiSignalListenerStd, FeagiSignalStdBackend};
use crate::basis::parallelism::feagi_signal::signal_traits::FeagiSignalListener;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use std::path::PathBuf;
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;
type Engine = CPURayonBurstEngine<FIQ, ()>;
type Area =
    EngineCorticalIndex<<FIQ as crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

const BURSTS: usize = 1000;
const RUN_SEED: u64 = 7;

/// An engine and its areas, in the order they were added
struct Brain {
    engine: Engine,
    areas: Vec<Area>,
}

fn new_engine(most_bytes: u64) -> Engine {
    let parameters = CPURayonBurstEngineInitParameters {
        run_seed: RUN_SEED,
        most_bytes,
        ..Default::default()
    };
    block_on_thread(<Engine as BurstEngine<FIQ, ()>>::init_burst_engine(parameters, BurstEngineIndex(0), ())).unwrap()
}

/// Loads a genome into the engine as the loader does. Returns the engine also when the load failed
fn load(mut engine: Engine, genome: GenomeStorageLiteOrFull<FIQ>) -> (Brain, Result<(), String>) {
    block_on_thread(engine.run_connectome_edit(ConnectomeReshapeStepClear.into())).unwrap();
    let (requester, responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
    let connectome = std::thread::spawn(move || {
        let mut areas = Vec::new();
        while block_on_thread(responder.async_process_next(async |request| match request {
            NeuralProcessingUnitRequest::Nothing => NeuralProcessingUnitResultant::Nothing,
            NeuralProcessingUnitRequest::BurstRate(_) => NeuralProcessingUnitResultant::BurstRate,
            NeuralProcessingUnitRequest::VisualizationRate(_) => NeuralProcessingUnitResultant::VisualizationRate,
            NeuralProcessingUnitRequest::Pause => NeuralProcessingUnitResultant::Paused,
            NeuralProcessingUnitRequest::Resume => NeuralProcessingUnitResultant::Resumed,
            NeuralProcessingUnitRequest::ConnectomeEdit(index, edit) => {
                let result = engine.run_connectome_edit(edit).await;
                if let Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(done))) = &result {
                    areas.push(done.new_cortical_index);
                }
                NeuralProcessingUnitResultant::ConnectomeEdit(index, result)
            }
        }))
        .is_ok()
        {}
        (engine, areas)
    });
    let (state, mut changes) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
    let builder = GenomeManagerWorkerBuilder::with_genome(genome).with_state_signal(state);
    let (_requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut manager, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, requester)).unwrap();
    let start = Instant::now();
    let loaded = loop {
        match changes.try_take().unwrap() {
            Some(BrainAccess::Running) => break Ok(()),
            Some(BrainAccess::NoBrain) => break Err("the load failed".to_string()),
            _ => {}
        }
        assert!(start.elapsed().as_secs() < 120, "the genome was neither loaded nor refused");
        std::thread::sleep(core::time::Duration::from_millis(1));
    };
    // The manager is gone, and with it the channel, so the thread ends
    block_on_thread(manager.stop()).unwrap();
    manager.join().unwrap();
    let (engine, areas) = connectome.join().unwrap();
    (Brain { engine, areas }, loaded)
}

/// Every neuron that fired, as burst, place of the area in the order of adding, neuron and the bits of its charge
fn fires(brain: &mut Brain) -> Vec<(usize, usize, usize, u32)> {
    let mut fired = Vec::new();
    for burst in 0..BURSTS {
        // The same input for every brain, so that those that need input fire too
        if burst % 20 == 0 {
            for area in &brain.areas {
                let _ = brain.engine.add_neuron_input(*area, &input());
            }
        }
        BurstEngineNeuronIo::<FIQ>::keep_charges(&mut brain.engine, &brain.areas);
        block_on_thread(BurstEngine::<FIQ, ()>::run_burst(&mut brain.engine, false));
        for (place, area) in brain.areas.iter().enumerate() {
            let with_charge = BurstEngineNeuronIo::<FIQ>::for_each_fired_neuron_with_charge(&brain.engine, *area, |neuron, charge| {
                fired.push((burst, place, neuron.quant_to_usize(), charge.to_bits()));
            });
            // Some models keep no charge. Areas whose neurons the engine does not give out at all, as memory areas, show in what they make fire
            if with_charge.is_err() {
                let _ = BurstEngineNeuronIo::<FIQ>::for_each_fired_neuron(&brain.engine, *area, |neuron| {
                    fired.push((burst, place, neuron.quant_to_usize(), 0))
                });
            }
        }
    }
    fired
}

fn input() -> [NeuronSignal<FIQ>; 1] {
    [NeuronSignal {
        neuron: crate::basis::neurons::CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0),
        potential: 1000.0,
    }]
}

/// Runs the brain a while with input from outside, and leaves input waiting, so that there is something to forget
fn dirty(brain: &mut Brain) {
    let signals = input();
    for _ in 0..100 {
        for area in &brain.areas {
            let _ = brain.engine.add_neuron_input(*area, &signals);
        }
        block_on_thread(BurstEngine::<FIQ, ()>::run_burst(&mut brain.engine, false));
    }
    for area in &brain.areas {
        let _ = brain.engine.add_neuron_input(*area, &signals);
        let _ = brain.engine.force_neurons_to_fire(*area, &signals);
    }
}

fn reference_genomes() -> Vec<(String, Vec<u8>)> {
    let set = PathBuf::from(std::env::var("FEAGI_REFERENCE_SET").expect("FEAGI_REFERENCE_SET must name the folder of the reference set"));
    let mut names: Vec<PathBuf> = std::fs::read_dir(set.join("genomes"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    names.sort();
    names
        .iter()
        .map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(path).unwrap()))
        .collect()
}

fn converted(bytes: &[u8]) -> GenomeStorageLiteOrFull<FIQ> {
    crate::feagi_migrator::migrate_genome(bytes).unwrap().genome
}

#[test]
#[ignore = "needs the reference set, a folder outside the repository: set FEAGI_REFERENCE_SET to it"]
fn a_brain_loaded_after_a_clear_fires_as_one_started_with_it() {
    let genomes = reference_genomes();
    let all = CPURayonBurstEngineInitParameters::default().most_bytes;
    let mut silent = Vec::new();
    for (number, (name, bytes)) in genomes.iter().enumerate() {
        // Each after another genome, so that what a clear leaves of it would show
        let (other_name, other) = &genomes[(number + 1) % genomes.len()];
        let (mut fresh, loaded) = load(new_engine(all), converted(bytes));
        loaded.unwrap_or_else(|error| panic!("{name}: {error}"));
        let expected = fires(&mut fresh);

        let (mut used, loaded) = load(new_engine(all), converted(other));
        loaded.unwrap_or_else(|error| panic!("{other_name}: {error}"));
        dirty(&mut used);
        let (mut again, loaded) = load(used.engine, converted(bytes));
        loaded.unwrap_or_else(|error| panic!("{name} after {other_name}: {error}"));
        let found = fires(&mut again);
        assert_eq!(found.len(), expected.len(), "{name} after {other_name}");
        assert!(found == expected, "{name} after {other_name}: other neurons or charges");
        if expected.is_empty() {
            silent.push(name);
        }
        println!("{name} after {other_name}: {} fires", expected.len());
    }
    println!("{} genomes, of which silent: {silent:?}", genomes.len());
}

#[test]
#[ignore = "needs the reference set, a folder outside the repository: set FEAGI_REFERENCE_SET to it"]
fn a_brain_loaded_after_a_failed_build_fires_as_one_started_with_it() {
    let genomes = reference_genomes();
    let (name, bytes) = genomes.iter().find(|(name, _)| name.contains("essential")).unwrap();
    let all = CPURayonBurstEngineInitParameters::default().most_bytes;
    let (mut fresh, loaded) = load(new_engine(all), converted(bytes));
    loaded.unwrap();
    let expected = fires(&mut fresh);

    // An engine with just the room for this genome refuses a larger one halfway
    let room = 32 * 1024 * 1024;
    let mut failed = 0;
    for (_, other) in &genomes {
        let (mut brain, loaded) = load(new_engine(room), converted(other));
        if loaded.is_ok() {
            continue;
        }
        failed += 1;
        let (mut again, loaded) = load(brain.engine, converted(bytes));
        loaded.unwrap_or_else(|error| panic!("{name} after a failed build: {error}"));
        assert!(fires(&mut again) == expected, "{name} after a failed build: other neurons or charges");
    }
    assert!(failed > 0, "no genome was refused");
    println!("{failed} refused builds, each followed by a load that fired the same");
}
