//! The pose coder: a joint is the strength-weighted centre of the voxels of one Z layer.

use core::num::NonZeroU16;

use crate::feagi_io_units::{AreaCoder, CoderError, CorticalUnitSpawnRequest, Joint, JointScratch, MotorUnit, PoseLayout, Unit, UnitCoder, Voxel};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).expect("not 0")
}

fn layout(n: u16, width: u32, height: u32, joints: u32) -> PoseLayout {
    PoseLayout::new(channels(n), width, height, joints).expect("layout")
}

/// What a decode keeps and writes, for a burst that comes in one piece.
struct Run {
    l: PoseLayout,
    scratch: Vec<JointScratch>,
    joints: Vec<Option<Joint>>,
    changed: Vec<bool>,
}

impl Run {
    fn new(l: PoseLayout) -> Self {
        Self {
            l,
            scratch: vec![JointScratch::default(); l.scratch_joints()],
            joints: vec![None; l.joints_total()],
            changed: vec![false; usize::from(l.channels().get())],
        }
    }

    fn decode(&mut self, voxels: &[Voxel]) {
        self.l
            .decode(voxels.iter(), &mut self.scratch, &mut self.joints, &mut self.changed)
            .expect("decodes");
    }

    fn joint(&self, channel: usize, joint: usize) -> Option<Joint> {
        self.joints[channel * self.l.scratch_joints() + joint]
    }
}

fn voxel(x: u32, y: u32, z: u32, strength: f32) -> Voxel {
    Voxel::new(x, y, z, strength)
}

#[test]
fn one_voxel_counts_as_it_is_also_without_weight() {
    let mut run = Run::new(layout(1, 5, 3, 2));
    run.decode(&[voxel(1, 2, 0, 0.5), voxel(4, 0, 1, 0.0)]);
    assert_eq!(
        run.joint(0, 0),
        Some(Joint {
            x: 0.25,
            y: 1.0,
            confidence: 0.5
        })
    );
    assert_eq!(
        run.joint(0, 1),
        Some(Joint {
            x: 1.0,
            y: 0.0,
            confidence: 0.0
        })
    );
    assert_eq!(run.changed, [true]);
}

#[test]
fn the_strength_is_its_size_at_most_one() {
    let mut run = Run::new(layout(1, 3, 3, 3));
    run.decode(&[voxel(0, 0, 0, -0.5), voxel(0, 0, 1, 7.0), voxel(0, 0, 2, f32::NEG_INFINITY)]);
    let confidence = |z| run.joint(0, z).map(|joint| joint.confidence);
    assert_eq!([confidence(0), confidence(1), confidence(2)], [Some(0.5), Some(1.0), Some(1.0)]);
}

#[test]
fn a_width_or_height_of_one_gives_zero() {
    let mut run = Run::new(layout(1, 1, 1, 1));
    run.decode(&[voxel(0, 0, 0, 0.75)]);
    assert_eq!(
        run.joint(0, 0),
        Some(Joint {
            x: 0.0,
            y: 0.0,
            confidence: 0.75
        })
    );
}

#[test]
fn several_voxels_give_the_weighted_centre_and_the_mean_weight() {
    let mut run = Run::new(layout(1, 101, 101, 1));
    run.decode(&[voxel(50, 50, 0, 1.0), voxel(52, 48, 0, 0.5)]);
    let (x1, x2, y1, y2): (f32, f32, f32, f32) = (0.5, 0.52, 0.5, 0.48);
    let total = 1.0f32 + 0.5;
    let want = Joint {
        x: (x1 * 1.0 + x2 * 0.5) / total,
        y: (y1 * 1.0 + y2 * 0.5) / total,
        confidence: total / 2.0,
    };
    assert_eq!(run.joint(0, 0), Some(want));
}

#[test]
fn the_sums_are_added_in_the_order_the_voxels_arrive() {
    // all three voxels are in one place, so only the order of the sums can show
    let values = [0.1f32, 0.2, 0.3];
    let order = |reversed: bool| {
        let mut voxels: Vec<Voxel> = values.iter().map(|v| voxel(1, 0, 0, *v)).collect();
        if reversed {
            voxels.reverse();
        }
        let mut run = Run::new(layout(1, 3, 1, 1));
        run.decode(&voxels);
        run.joint(0, 0).expect("one joint").confidence
    };
    assert_eq!(order(false), (0.1f32 + 0.2 + 0.3) / 3.0);
    assert_eq!(order(true), (0.3f32 + 0.2 + 0.1) / 3.0);
}

#[test]
fn a_voxel_too_far_from_the_centre_makes_the_joint_missing() {
    // two equal voxels lie half their gap from the centre, so a gap of 300 columns of 1000 is the edge
    let present = |gap: u32| {
        let mut run = Run::new(layout(1, 1001, 1, 1));
        run.decode(&[voxel(500, 0, 0, 1.0), voxel(500 + gap, 0, 0, 1.0)]);
        run.joint(0, 0).is_some()
    };
    assert!(present(1) && present(200) && present(299));
    assert!(!present(302) && !present(400) && !present(500));
}

#[test]
fn a_neighbour_close_to_a_far_voxel_does_not_save_the_joint() {
    let mut run = Run::new(layout(1, 101, 101, 1));
    // two close voxels and one far: the centre lies between, and the far one is beyond 0.15
    run.decode(&[voxel(10, 10, 0, 1.0), voxel(11, 10, 0, 1.0), voxel(90, 10, 0, 1.0)]);
    assert_eq!(run.joint(0, 0), None);
    // the same without the far voxel
    run.decode(&[voxel(10, 10, 0, 1.0), voxel(11, 10, 0, 1.0)]);
    assert!(run.joint(0, 0).is_some());
}

#[test]
fn weights_that_add_up_to_nothing_make_the_joint_missing_but_one_voxel_stays() {
    let mut run = Run::new(layout(1, 11, 11, 2));
    run.decode(&[voxel(5, 5, 0, 0.0), voxel(5, 5, 0, 0.0), voxel(5, 5, 1, 0.0)]);
    assert_eq!(run.joint(0, 0), None);
    assert_eq!(
        run.joint(0, 1),
        Some(Joint {
            x: 0.5,
            y: 0.5,
            confidence: 0.0
        })
    );
}

#[test]
fn every_channel_reads_its_own_columns_and_all_are_set_anew() {
    let mut run = Run::new(layout(2, 3, 3, 1));
    run.decode(&[voxel(0, 0, 0, 1.0)]);
    assert_eq!(
        run.joint(0, 0),
        Some(Joint {
            x: 0.0,
            y: 0.0,
            confidence: 1.0
        })
    );
    assert_eq!(run.joint(1, 0), None);
    run.decode(&[voxel(5, 2, 0, 0.5)]);
    assert_eq!(run.joint(0, 0), None, "the first channel got no voxel in this burst and is set anew");
    assert_eq!(
        run.joint(1, 0),
        Some(Joint {
            x: 1.0,
            y: 1.0,
            confidence: 0.5
        })
    );
    assert_eq!(run.changed, [true, true]);
}

#[test]
fn a_burst_without_voxels_changes_nothing_and_one_outside_sets_everything_anew() {
    let mut run = Run::new(layout(2, 3, 3, 2));
    run.decode(&[voxel(0, 0, 0, 1.0), voxel(3, 1, 1, 1.0)]);
    let before = (run.joints.clone(), run.changed.clone());
    run.changed = vec![false; 2];
    run.decode(&[]);
    assert_eq!((run.joints.clone(), run.changed.clone()), (before.0.clone(), vec![false; 2]));
    // outside the area in X, Y and Z
    for outside in [
        voxel(6, 0, 0, 1.0),
        voxel(0, 3, 0, 1.0),
        voxel(0, 0, 2, 1.0),
        voxel(u32::MAX, u32::MAX, u32::MAX, 1.0),
    ] {
        run.decode(&[voxel(0, 0, 0, 1.0)]);
        assert!(run.joints.iter().any(Option::is_some));
        run.changed = vec![false; 2];
        run.decode(&[outside]);
        assert!(run.joints.iter().all(Option::is_none), "{outside:?}");
        assert_eq!(run.changed, [true, true]);
    }
}

#[test]
fn not_a_number_does_not_stop_the_decode() {
    let mut run = Run::new(layout(1, 3, 3, 1));
    run.decode(&[voxel(0, 0, 0, f32::NAN)]);
    assert!(run.joint(0, 0).is_some_and(|joint| joint.confidence.is_nan()));
    run.decode(&[voxel(0, 0, 0, f32::NAN), voxel(1, 1, 0, 1.0)]);
    assert!(run.joint(0, 0).is_some());
}

#[test]
fn buffers_that_are_too_short_are_errors() {
    let l = layout(2, 3, 3, 4);
    let ok = |s: usize, j: usize, c: usize| {
        l.decode(
            [voxel(0, 0, 0, 1.0)].iter(),
            &mut vec![JointScratch::default(); s],
            &mut vec![None; j],
            &mut vec![false; c],
        )
    };
    assert_eq!(ok(4, 8, 2), Ok(()));
    assert_eq!(ok(3, 8, 2), Err(CoderError::BufferTooSmall { needed: 4 }));
    assert_eq!(ok(4, 7, 2), Err(CoderError::BufferTooSmall { needed: 8 }));
    assert_eq!(ok(4, 8, 1), Err(CoderError::BufferTooSmall { needed: 2 }));
}

#[test]
fn layouts_that_cannot_be_are_refused() {
    let n = channels(2);
    assert_eq!(PoseLayout::new(n, 0, 1, 1).err(), Some(CoderError::BadLayout));
    assert_eq!(PoseLayout::new(n, 1, 0, 1).err(), Some(CoderError::BadLayout));
    assert_eq!(PoseLayout::new(n, 1, 1, 0).err(), Some(CoderError::NoDepth));
    assert_eq!(PoseLayout::new(n, 1 << 16, 1 << 16, 1).err(), Some(CoderError::AreaTooLarge));
}

#[test]
fn a_request_gives_the_pose_layout() {
    let unit = Unit::Motor(MotorUnit::PoseEstimation);
    let UnitCoder::Areas(coders) = CorticalUnitSpawnRequest::new(unit)
        .with_channels(channels(2))
        .check()
        .unwrap()
        .coder()
        .unwrap()
    else {
        panic!("areas")
    };
    assert_eq!(coders.get(0), Some(&AreaCoder::Pose(layout(2, 64, 64, 17))));
    let request = CorticalUnitSpawnRequest::new(unit).with_channel_size(0, [40, 30, 21]).unwrap();
    let UnitCoder::Areas(coders) = request.check().unwrap().coder().unwrap() else {
        panic!("areas")
    };
    assert_eq!(coders.get(0), Some(&AreaCoder::Pose(layout(1, 40, 30, 21))));
}
