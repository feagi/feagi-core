//! A chip that links only this crate can name what it needs for its inputs and outputs
#![cfg(feature = "feagi-io-units")]
#![allow(unused_imports)]

use feagi::connectome::neuron_layout::voxel::{NeuronLayoutRestrictionVoxelError, NeuronLayoutVoxel};
use feagi::connectome::neuron_layout::{NeuronLayoutError, NeuronLayoutParameters};
use feagi::connectome::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
use feagi::io_units::{
    AreaCoder, AreaCoding, BooleanLayout, CheckedUnit, CoderError, Column, RequestError, SinkFull, UnitArea, UnitAreaError, UnitCoder, Voxel,
};
use feagi::io_units::{CorticalUnitSpawnRequest, SensorUnit, Unit};

#[test]
fn a_digital_input_has_an_on_off_coder() {
    let checked = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::DigitalGpio)).check().unwrap();
    let UnitCoder::Areas(coders) = checked.coder().unwrap() else {
        panic!("a digital input has one coder per area");
    };
    assert!(matches!(coders.get(0), Some(AreaCoder::Boolean(_))));
}

/// A voxel's place in its area, and the numbers in it
#[test]
fn a_voxel_can_be_named_by_its_place() {
    use feagi::prelude::QuantizedUnsignedIntegerTrait;
    use feagi::voxels::{CorticalAreaVoxelCoordinates, CorticalAreaVoxelLinearIndex};

    let place = CorticalAreaVoxelCoordinates::new([3u16, 0, 0].map(CorticalAreaVoxelLinearIndex::new));
    assert_eq!(place.as_slice().map(|axis| axis.quant_to_usize()), [3, 0, 0]);
}

/// What the firmware puts between its burst loop and its pins
#[cfg(all(feature = "burst-esp32", feature = "embassy"))]
mod burst_loop {
    use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
    use feagi::connectome::burst_basis::neuron_io::NeuronSignal;
    use feagi::connectome::burst_esp32::esp_32_s3::input_output::S3BurstInput;
    use feagi::connectome::quantization_levels::FeagiIndexQuantizationLow;
    use feagi::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex};
    use feagi::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
    use feagi::parallelism::feagi_channel::base_channels::implementations::embassy_channels::{
        FeagiChannelEmbassy, FeagiEmbassyReceiver, FeagiEmbassyTransmitter,
    };
    use feagi::parallelism::feagi_channel::recycling::Recyclable;
    use feagi::prelude::QuantizedUnsignedIntegerTrait;

    type Input = S3BurstInput<FeagiIndexQuantizationLow, 1, 2>;

    #[test]
    fn a_message_for_the_burst_loop_goes_through_an_embassy_channel() {
        let mut slot = Input::new_for_recycler();
        let mut channel = FeagiChannelEmbassy::<CriticalSectionRawMutex, _, 1>::new([&mut slot]);
        let (pins, burst_loop): (FeagiEmbassyTransmitter<_, _, 1>, FeagiEmbassyReceiver<_, _, 1>) = channel.split();

        pins.try_send_ref().unwrap().number = 7;

        assert_eq!(burst_loop.try_recv_ref().unwrap().number, 7);
    }

    #[test]
    fn a_signal_names_a_neuron_of_its_area() {
        let neurons = CorticalAreaNeuronCount::new(4u16);
        let last = CorticalAreaNeuronLocalIndex::new(neurons.quant_to_u16_unchecked() - 1);
        let signal = NeuronSignal::<FeagiIndexQuantizationLow> { neuron: last, potential: 1.0 };
        assert_eq!(signal.neuron.quant_to_usize(), 3);
    }
}
