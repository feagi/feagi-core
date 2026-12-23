//! The charge read after a burst is the one the neurons entered it with

use super::combined_tests::{add_memory, add_twin, connect, edit, fired};
use super::plastic_synapses_tests::{add_area, add_area_with, area_neurogenesis_with, fire, new_engine, run_burst, Area, Engine, Fiq};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaRemove, ConnectomeReshapeStepCorticalAreaResize, ConnectomeReshapeStepLeakRegulationSet, ResizeMemories,
};
use burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronIoError, NeuronSignal};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::LeakRegulationSettings;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

pub(super) fn input(engine: &mut Engine, area: Area, neuron: usize, potential: f32) {
    let signal = NeuronSignal::<Fiq> {
        neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
        potential,
    };
    engine.add_neuron_input(area, &[signal]).unwrap();
}

/// The neurons that fired in the last burst and what with
fn charges(engine: &Engine, area: Area) -> Result<Vec<(usize, f32)>, NeuronIoError> {
    let mut charges = vec![];
    engine.for_each_fired_neuron_with_charge(area, |neuron, charge| charges.push((neuron.quant_to_usize(), charge)))?;
    Ok(charges)
}

/// Runs a burst that keeps the charges of an area
pub(super) fn burst(engine: &mut Engine, area: Area) -> Vec<(usize, f32)> {
    engine.keep_charges(&[area]);
    run_burst(engine);
    charges(engine, area).unwrap()
}

/// Neurons that fire at a charge of 1
fn add_output(engine: &mut Engine, neurons: usize, psp: f32, keeps_charge: bool, leak: f32) -> Area {
    add_area_with(engine, neurons, psp, |properties| {
        properties.firing_threshold = CorticalAreaNeuronPotential::QUANT_ONE;
        properties.is_accumulating_charge = keeps_charge;
        properties.leak_coefficient = CorticalAreaNeuronPotential::new(leak);
    })
}

/// Its outgoing potential is 0.25 and it has an outgoing mapping, which both must not matter
#[test]
fn a_neuron_gives_the_charge_it_fired_with_and_not_what_it_sends() {
    let mut engine = new_engine();
    let output = add_output(&mut engine, 3, 0.25, false, 0.0);
    let behind = add_area(&mut engine, 1, 1.0);
    connect(&mut engine, (output, 3), (behind, 1));
    input(&mut engine, output, 0, 1.3);
    input(&mut engine, output, 1, 0.9);
    input(&mut engine, output, 2, 700.1);
    assert_eq!(burst(&mut engine, output), [(0, 1.3), (2, 700.1)]);
    assert_eq!(burst(&mut engine, output), []);
}

#[test]
fn input_through_synapses_and_from_outside_adds_up() {
    let mut engine = new_engine();
    let source = add_area(&mut engine, 2, 0.7);
    let output = add_output(&mut engine, 1, 1.0, false, 0.0);
    connect(&mut engine, (source, 2), (output, 1));
    fire(&mut engine, &source, 0);
    fire(&mut engine, &source, 1);
    assert_eq!(burst(&mut engine, output), []);
    input(&mut engine, output, 0, 0.1);
    assert_eq!(burst(&mut engine, output), [(0, 0.7 + 0.7 + 0.1)]);
}

/// What is left of earlier input counts after its leak, whichever way the area leaks
#[test]
fn what_was_left_of_earlier_input_is_in_the_charge() {
    for (leak, constant_leak) in [(0.0, None), (0.1, None), (0.1, Some(0.05))] {
        let mut engine = new_engine();
        let output = add_output(&mut engine, 1, 1.0, true, leak);
        if let Some(constant_leak) = constant_leak {
            let settings = Some(LeakRegulationSettings {
                constant_leak,
                homeostat: None,
            });
            edit(&mut engine, ConnectomeReshapeStepLeakRegulationSet { area: output, settings }.into());
        }
        input(&mut engine, output, 0, 0.8);
        assert_eq!(burst(&mut engine, output), []);
        input(&mut engine, output, 0, 0.6);
        let expected = 0.8 * (1.0 - leak) - constant_leak.unwrap_or(0.0) + 0.6;
        let [(0, charge)] = burst(&mut engine, output)[..] else {
            panic!("it fires")
        };
        assert!((charge - expected).abs() < 1e-6, "{charge} instead of {expected}");
        // It starts over after a fire
        input(&mut engine, output, 0, 1.25);
        assert_eq!(burst(&mut engine, output), [(0, 1.25)]);
    }
}

/// A neuron that is made to fire has what it got, which can be nothing
#[test]
fn a_forced_fire_gives_the_charge_there_was() {
    let mut engine = new_engine();
    let output = add_output(&mut engine, 2, 1.0, false, 0.0);
    fire(&mut engine, &output, 0);
    fire(&mut engine, &output, 1);
    input(&mut engine, output, 1, 0.4);
    assert_eq!(burst(&mut engine, output), [(0, 0.0), (1, 0.4)]);
}

/// The memory area gives its twin the charge at the start of the burst, after which the charges are taken
#[test]
fn a_twin_gives_the_charge_of_the_replay() {
    let mut engine = new_engine();
    let source = add_area(&mut engine, 2, 1.0);
    let memory = add_memory(&mut engine, source);
    let twin = add_twin(&mut engine, (source, 2), memory);
    fire(&mut engine, &source, 1);
    let seen: Vec<_> = (0..6).map(|_| burst(&mut engine, twin)).collect();
    assert_eq!(seen, [vec![], vec![], vec![], vec![(1, 1.0)], vec![], vec![]]);
}

#[test]
fn only_the_chosen_areas_are_kept() {
    let mut engine = new_engine();
    let (first, second) = (add_output(&mut engine, 2, 1.0, false, 0.0), add_output(&mut engine, 1, 1.0, false, 0.0));
    let unknown = Area::quant_from_usize_unchecked(7);
    engine.keep_charges(&[second, unknown, first]);
    input(&mut engine, first, 1, 2.0);
    input(&mut engine, second, 0, 3.0);
    run_burst(&mut engine);
    assert_eq!(charges(&engine, first), Ok(vec![(1, 2.0)]));
    assert_eq!(charges(&engine, second), Ok(vec![(0, 3.0)]));
    assert_eq!(charges(&engine, unknown), Err(NeuronIoError::UnknownArea));

    engine.keep_charges(&[second]);
    input(&mut engine, first, 1, 2.0);
    run_burst(&mut engine);
    assert_eq!(charges(&engine, first), Err(NeuronIoError::ChargesNotKept));
    assert_eq!(fired(&engine, first), [1]);
    engine.keep_charges(&[]);
    assert_eq!(engine.rayon_data.areas_with_charges.charges.bytes_held(), 0);
}

/// Areas move in the engine when another is removed or gets more neurons
#[test]
fn areas_may_move_and_change_their_size() {
    let mut engine = new_engine();
    let removed = add_output(&mut engine, 3, 1.0, false, 0.0);
    let resized = add_output(&mut engine, 2, 1.0, false, 0.0);
    let output = add_output(&mut engine, 2, 1.0, false, 0.0);
    let chosen = [removed, resized, output];
    engine.keep_charges(&chosen);
    run_burst(&mut engine);

    edit(&mut engine, ConnectomeReshapeStepCorticalAreaRemove { area: removed }.into());
    assert_eq!(charges(&engine, removed), Err(NeuronIoError::UnknownArea));
    for neurons in [5, 1] {
        let step = ConnectomeReshapeStepCorticalAreaResize {
            areas: vec![(
                resized,
                area_neurogenesis_with(neurons, 1.0, |properties| {
                    properties.firing_threshold = CorticalAreaNeuronPotential::QUANT_ONE;
                    properties.is_accumulating_charge = false;
                }),
            )],
            mappings: vec![],
            memories: ResizeMemories::Refuse,
        };
        edit(&mut engine, step.into());
        assert_eq!(
            charges(&engine, resized),
            Err(NeuronIoError::ChargesNotKept),
            "those of the old size say nothing"
        );
        engine.keep_charges(&chosen);
        input(&mut engine, resized, neurons - 1, 1.5);
        input(&mut engine, output, 1, 2.5);
        run_burst(&mut engine);
        assert_eq!(charges(&engine, resized), Ok(vec![(neurons - 1, 1.5)]));
        assert_eq!(charges(&engine, output), Ok(vec![(1, 2.5)]));
    }
}

/// More neurons than one task takes, so they are split up
#[test]
fn every_neuron_of_a_large_area_gives_its_own_charge() {
    const NEURONS: usize = 5000;
    let mut engine = new_engine();
    let output = add_output(&mut engine, NEURONS, 1.0, false, 0.0);
    let expected: Vec<(usize, f32)> = (0..NEURONS).map(|neuron| (neuron, 1.0 + neuron as f32 / 7.0)).collect();
    for (neuron, charge) in &expected {
        input(&mut engine, output, *neuron, *charge);
    }
    assert_eq!(burst(&mut engine, output), expected);
}
