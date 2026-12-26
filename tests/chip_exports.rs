//! A chip that links only this crate can name what it needs for its inputs and outputs
#![cfg(feature = "feagi-io-units")]
#![allow(unused_imports)]

use feagi_core::connectome::neuron_layout::voxel::{NeuronLayoutRestrictionVoxelError, NeuronLayoutVoxel};
use feagi_core::connectome::neuron_layout::{NeuronLayoutError, NeuronLayoutParameters};
use feagi_core::connectome::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
use feagi_core::io_units::{
    AreaCoder, AreaCoding, BooleanLayout, CheckedUnit, CoderError, Column, RequestError, SinkFull, UnitArea, UnitAreaError, UnitCoder, Voxel,
};
use feagi_core::io_units::{CorticalUnitSpawnRequest, SensorUnit, Unit};

#[test]
fn a_digital_input_has_an_on_off_coder() {
    let checked = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::DigitalGpio)).check().unwrap();
    let UnitCoder::Areas(coders) = checked.coder().unwrap() else {
        panic!("a digital input has one coder per area");
    };
    assert!(matches!(coders.get(0), Some(AreaCoder::Boolean(_))));
}
