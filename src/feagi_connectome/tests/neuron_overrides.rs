#![cfg(feature = "burst-cpu")]
//! The one-burst override bits: a forced neuron fires whatever its model says, a held one stays silent, and the bits clear themselves

use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::connectome_burst::burst_cpu::shared_structs::{NeuronRandom, SeededRandom, CorticalAreaUbiquitousFlags, InverseOutgoingConnectionCount, PerNeuronUbiquitousFlags};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::BurstIndex;

type FIQ = FeagiIndexQuantizationStandard;
type NM = NMFeagiLegacyQuantStandard32Bit;
type Properties = NMFeagiLegacyDataCorticalProperties<NM>;
type Dynamics = CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind>;

/// What the area sends when one of its neurons fires, unless it sends the potential
const PSP: f32 = 0.75;

fn potential(value: f32) -> CorticalAreaNeuronPotential<f32> {
    CorticalAreaNeuronPotential::new(value)
}

/// Fires at 1, keeps its charge without leaking, and rests for 2 bursts after a fire
fn properties() -> Properties {
    NMFeagiLegacyDataCorticalProperties {
        refractory_period: Period::new(2.0),
        firing_threshold: potential(1.0),
        leak_coefficient: potential(0.0),
        leak_variability: potential(0.0),
        postsynaptic_current: potential(0.0),
        postsynaptic_current_max: potential(0.0),
        degeneration: potential(0.0),
        firing_threshold_limit: potential(0.0),
        excitability: potential(1.0),
        consecutive_fire_count_max: 0,
        snooze_period: Period::QUANT_ZERO,
        is_accumulating_charge: true,
        constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
        homeostat: None,
    }
}

/// One neuron, run through `process_neuron_dynamics_for_psp` a burst at a time
struct Neuron {
    layout: NeuronLayoutVoxel<FIQ>,
    index: CorticalAreaNeuronLocalIndex<u32>,
    properties: Properties,
    internal: NMFeagiLegacyDataNeuronInternal<NM>,
    flags: PerNeuronUbiquitousFlags,
    cortical_flags: CorticalAreaUbiquitousFlags,
    burst: usize,
}

impl Neuron {
    fn new(sends_potential: bool) -> Self {
        let mut cortical_flags = CorticalAreaUbiquitousFlags::default();
        cortical_flags.set_property_is_psp_uniform(true);
        cortical_flags.set_property_is_psp_using_neuron_potential(sends_potential);
        Self {
            layout: NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
                1, 1, 1, 1,
            ])),
            index: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0),
            properties: properties(),
            internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
            flags: PerNeuronUbiquitousFlags::default(),
            cortical_flags,
            burst: 0,
        }
    }

    /// Runs a burst with `input` added up already. Gives if the neuron fired, and the potential it sends if it did
    fn burst(&mut self, input: f32) -> (bool, f32) {
        let mut buffer = potential(input);
        // What phase 6 sets. A neuron of this model only runs its dynamics in a burst it got input in
        self.flags.set_scratch_is_getting_incoming_fire(input != 0.0);
        let cortical_variance = NMFeagiLegacyDataCorticalVariance::<NM> {
            firing_threshold_increment_x: potential(0.0),
            firing_threshold_increment_y: potential(0.0),
            firing_threshold_increment_z: potential(0.0),
        };
        let mut neuron_variance = NM::generate_neuron_variance::<FIQ>(&self.index, &self.layout, &cortical_variance);
        <Dynamics as NeuronCPUParallelDynamics<FIQ, NM>>::process_neuron_dynamics_for_psp(
            &mut buffer,
            &BurstIndex::default(),
            &mut BurstIndex::default(),
            &self.layout,
            &self.index,
            &self.properties,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &mut self.internal,
            &mut Default::default(),
            &mut neuron_variance,
            &self.cortical_flags,
            &potential(PSP),
            &InverseOutgoingConnectionCount::new_from_count::<FIQ>(1),
            &mut self.flags,
            || SpikeTrain::new(&[]),
            NeuronRandom::new(SeededRandom::from_seed(1).with(self.burst as u32), self.index.quant_to_usize()),
        );
        self.burst += 1;
        (self.flags.scratch_is_firing(), buffer.deref())
    }

    fn hold(&mut self) {
        self.flags.set_scratch_is_held_silent(true);
    }

    fn force(&mut self) {
        self.flags.set_scratch_is_forced_to_fire(true);
    }
}

#[test]
fn a_forced_neuron_fires_without_input_and_sends_the_psp() {
    let mut neuron = Neuron::new(false);
    neuron.force();
    assert_eq!(neuron.burst(0.0), (true, PSP));
    assert!(!neuron.flags.scratch_is_forced_to_fire(), "the bit stays set");
    // Nothing forces the next burst
    assert_eq!(neuron.burst(0.0).0, false);
}

#[test]
fn a_forced_neuron_below_its_threshold_fires() {
    let mut neuron = Neuron::new(false);
    neuron.force();
    assert_eq!(neuron.burst(0.5), (true, PSP));
    assert_eq!(neuron.burst(0.5).0, false, "0.5 is below the threshold, so it is a normal burst again");
}

#[test]
fn a_forced_neuron_sends_its_potential_if_the_area_says_so() {
    let mut neuron = Neuron::new(true);
    neuron.force();
    // What it had before its model touched it, which would have left 0.5
    assert_eq!(neuron.burst(0.5), (true, 0.5));
}

#[test]
fn a_forced_neuron_fires_while_refractory() {
    let mut neuron = Neuron::new(false);
    assert_eq!(neuron.burst(1.0), (true, PSP));
    // Resting now, which discards its input
    assert_eq!(neuron.burst(1.0).0, false);
    neuron.force();
    assert_eq!(neuron.burst(1.0), (true, PSP));
    assert!(!neuron.flags.scratch_is_forced_to_fire());
}

#[test]
fn a_forced_neuron_with_input_above_its_threshold_fires_once() {
    let mut neuron = Neuron::new(false);
    neuron.force();
    assert_eq!(neuron.burst(2.0), (true, PSP));
    assert!(!neuron.flags.scratch_is_forced_to_fire());
    // The refractory period of its own fire counts, as for a neuron that was not forced
    assert_eq!(neuron.burst(2.0).0, false);
}

#[test]
fn a_neuron_that_is_probed_silent_stays_silent_and_loses_the_force() {
    let mut neuron = Neuron::new(false);
    neuron.flags.set_property_is_probe_repressing_fire(true);
    neuron.force();
    assert_eq!(neuron.burst(0.0).0, false);
    assert!(!neuron.flags.scratch_is_forced_to_fire());
}

#[test]
fn neurons_that_are_not_forced_are_unchanged() {
    let mut neuron = Neuron::new(false);
    assert_eq!(neuron.burst(0.5).0, false, "below its threshold");
    assert_eq!(neuron.burst(1.0), (true, PSP));
    assert_eq!(neuron.burst(1.0).0, false, "rests after its own fire");
    assert!(!neuron.flags.scratch_is_forced_to_fire());
}

#[test]
fn a_held_neuron_stays_silent_with_input_above_its_threshold() {
    let mut neuron = Neuron::new(false);
    neuron.hold();
    assert_eq!(neuron.burst(2.0), (false, 0.0), "its input is lost");
    assert!(!neuron.flags.scratch_is_held_silent(), "the bit stays set");
    // The next burst is normal
    assert_eq!(neuron.burst(2.0), (true, PSP));
}

#[test]
fn a_held_neuron_keeps_its_refractory_countdown() {
    let mut neuron = Neuron::new(false);
    assert_eq!(neuron.burst(1.0), (true, PSP));
    let countdown = neuron.internal.refractory_countdown;
    neuron.hold();
    assert_eq!(neuron.burst(1.0).0, false);
    assert!(neuron.internal.refractory_countdown == countdown, "the model ran while it was held");
}

#[test]
fn a_neuron_that_is_forced_and_held_fires_and_loses_both() {
    let mut neuron = Neuron::new(false);
    neuron.force();
    neuron.hold();
    assert_eq!(neuron.burst(0.0), (true, PSP));
    assert!(!neuron.flags.scratch_is_forced_to_fire());
    assert!(!neuron.flags.scratch_is_held_silent());
}

#[test]
fn a_neuron_is_held_for_as_many_bursts_as_the_flag_is_set() {
    let mut neuron = Neuron::new(false);
    for _ in 0..3 {
        neuron.hold();
        assert_eq!(neuron.burst(2.0), (false, 0.0));
    }
    assert_eq!(neuron.burst(2.0), (true, PSP));
}
