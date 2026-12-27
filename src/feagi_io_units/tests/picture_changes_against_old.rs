//! The changed pixels step against recorded answers of the old quick diff stage and picture encoder (old core 1e7c21b9).
//! The old stage kept every picture, so `last` is replaced after every one.

use core::num::NonZeroU16;

use crate::feagi_io_units::coders::picture::{Colours, PictureLayout, PictureShape};
use crate::feagi_io_units::{ChangedShare, PictureChanges};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    old_commit: String,
    sequences: Vec<Sequence>,
}

#[derive(Deserialize)]
struct Sequence {
    shape: [u32; 3],
    change: [u8; 2],
    share: [f32; 2],
    pictures: Vec<Vec<u8>>,
    /// Whether the old stage skipped the picture, and x, y, z and strength of every voxel written
    answers: Vec<(bool, Vec<[u32; 4]>)>,
}

#[test]
fn the_voxels_and_the_skipped_pictures_are_those_of_the_old_core() {
    let fixture: Fixture = serde_json::from_str(include_str!("data/old_picture_changes.json")).expect("the fixture reads");
    assert_eq!(fixture.old_commit, "1e7c21b9");
    let (mut sent, mut skipped) = (0, 0);
    for (number, sequence) in fixture.sequences.iter().enumerate() {
        let [width, height, colours] = sequence.shape;
        let shape = PictureShape::new(width, height, Colours::from_count(colours).expect("colours")).expect("shape");
        let layout = PictureLayout::new(NonZeroU16::MIN, shape).expect("layout");
        let [low, high] = sequence.change;
        let [fewest, most] = sequence.share;
        let step = PictureChanges::new(shape, low..=high, fewest..=most).expect("limits");
        let mut last: Option<&[u8]> = None;
        assert_eq!(sequence.pictures.len(), sequence.answers.len());
        for (at, (picture, (old_skipped, old_voxels))) in sequence.pictures.iter().zip(&sequence.answers).enumerate() {
            let changed = step.count(last, picture, 0..height).expect("counts");
            let allowed = step.share_of(changed) == ChangedShare::Allowed;
            let mut voxels = vec![];
            if allowed {
                step.encode(&layout, 0, last, picture, 0..height, |voxel| {
                    let [x, y, z] = voxel.xyz();
                    voxels.push([x, y, z, voxel.strength_value() as u32]);
                    Ok(())
                })
                .expect("encodes");
                sent += 1;
            } else {
                skipped += 1;
            }
            assert_eq!((!allowed, &voxels), (*old_skipped, old_voxels), "sequence {number}, picture {at}");
            last = Some(picture);
        }
    }
    assert!(sent > 20 && skipped > 20, "{sent} sent, {skipped} skipped");
}
