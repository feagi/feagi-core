//! Image sliders: the brain's voxels reach the agent as typed slider commands

use super::genome::connected_genome;
use super::*;
use crate::io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, SensorUnit, SlidersState, Unit};

const SENSOR: usize = 0;
const SLIDERS: usize = 1;
/// Along the depth of each column
const CELLS: u32 = 10;

/// A sensor whose voxels drive the same voxels of the sliders, which have `width` columns
fn units(frames: Frames, width: u32) -> [CorticalUnitSpawnRequest; 2] {
    let sized = |unit| CorticalUnitSpawnRequest::new(unit).with_channel_size(0, [width, 1, CELLS]);
    [
        sized(Unit::Sensor(SensorUnit::MiscInput)).expect("a sensor area"),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::ImageEnhancements))
            .with_frames(frames)
            .with_placement(Placement::Linear)
            .with_channel_size(0, [width, 1, CELLS])
            .expect("a sliders area"),
    ]
}

/// Fires these voxels, as column and depth, until a take says that a slider was commanded
fn command(agent: &mut FeagiAgent, width: u32, voxels: &[(u32, u32)]) -> SlidersState {
    let mut values = vec![0.0; (width * CELLS) as usize];
    for (x, z) in voxels {
        values[(x * CELLS + z) as usize] = 1.0;
    }
    let start = Instant::now();
    loop {
        agent.set_sensor(SENSOR, 0, 0, &values).unwrap();
        agent.send();
        next_burst(agent);
        let sliders = agent.take_sliders(SLIDERS).expect("connected");
        if sliders.difference_commanded() || sliders.brightness_commanded() || sliders.contrast_commanded() {
            return sliders;
        }
        assert!(start.elapsed() < LIMIT, "no command");
    }
}

fn run(frames: Frames, width: u32, check: impl FnOnce(&mut FeagiAgent)) {
    let address = free_address();
    let units = units(frames, width);
    let brain = start_brain_with_genome(address, free_address(), connected_genome(BURSTS_PER_SECOND, &units, &[(0, 1)]));
    let mut agent = FeagiAgent::new(network(address), test_uuid("sliders"), id("sliders"), &units, SafeStop::LeftToController).unwrap();
    assert!(agent.set_sliders_start(SLIDERS, SlidersState::try_new(0.2, 0.3, 0.4, 0.6).unwrap()));
    next_burst(&mut agent);
    check(&mut agent);
    agent.disconnect();
    stop_brain(brain);
}

#[test]
fn an_absolute_voxel_sets_only_its_slider() {
    run(Frames::Absolute, 3, |agent| {
        let sliders = command(agent, 3, &[(1, 0)]);
        assert_eq!(
            [sliders.difference(), sliders.difference_upper(), sliders.brightness(), sliders.contrast()],
            [0.2, 0.3, 1.0, 0.6]
        );
        assert!(sliders.brightness_commanded() && !sliders.difference_commanded() && !sliders.contrast_commanded());
    });
}

#[test]
fn an_incremental_voxel_nudges_its_slider_from_the_start_value() {
    run(Frames::Incremental, 6, |agent| {
        // Contrast down, fully
        let sliders = command(agent, 6, &[(5, 0)]);
        assert_eq!([sliders.difference(), sliders.brightness(), sliders.contrast()], [0.2, 0.4, 0.0]);
        assert!(sliders.contrast_commanded() && !sliders.difference_commanded() && !sliders.brightness_commanded());
    });
}
