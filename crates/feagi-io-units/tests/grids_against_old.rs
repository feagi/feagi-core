//! The grid, text and pose coders against recorded answers of the old core.
//!
//! `data/old_grid_coders.json` holds what the old misc encoder and decoder, the old text helpers on top of
//! them, and the old pose decoder (`feagi-sensorimotor`, old core commit 1e7c21b9) answered for chosen
//! inputs. The file is written by a program that contains only the old code. Every voxel, value and joint
//! is compared bit for bit.

mod common;

use core::num::NonZeroU16;

use common::{same_voxels, strength, voxels};
use feagi_io_units::{GridLayout, JointScratch, PoseLayout, TextLayout, Voxel};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Fixture {
    old_commit: String,
    grid_encode: Vec<Value>,
    grid_decode: Vec<GridDecode>,
    text_encode: Vec<(u32, Vec<u32>, Value)>,
    text_decode: Vec<TextDecode>,
    pose_decode: Vec<PoseDecode>,
}

#[derive(Deserialize)]
struct GridDecode {
    grid: [u32; 4],
    bursts: Vec<(Value, Vec<Vec<Value>>, Vec<u8>)>,
}

#[derive(Deserialize)]
struct TextDecode {
    text: [u32; 2],
    bursts: Vec<(Value, Vec<Option<u32>>, Vec<u8>)>,
}

/// A joint as the bits of x, y and the confidence.
type JointBits = Option<[u32; 3]>;

#[derive(Deserialize)]
struct PoseDecode {
    pose: [u32; 4],
    bursts: Vec<(Value, Vec<JointBits>, Vec<u8>)>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("data/old_grid_coders.json")).expect("the fixture is not valid")
}

fn channels(n: u32) -> NonZeroU16 {
    NonZeroU16::new(n as u16).expect("channels")
}

fn flags(values: &[u8]) -> Vec<bool> {
    values.iter().map(|c| *c == 1).collect()
}

/// The numbers of a list of grids: `null` is not a number.
fn numbers(grids: &[Vec<Value>]) -> Vec<Vec<f32>> {
    grids.iter().map(|grid| grid.iter().map(strength).collect()).collect()
}

/// The same bits, with every not-a-number equal to every other.
fn same_numbers(a: &[Vec<f32>], b: &[Vec<f32>]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.to_bits() == q.to_bits() || (p.is_nan() && q.is_nan())))
}

#[test]
fn the_fixture_names_its_old_commit_and_stays_small() {
    let f = fixture();
    assert_eq!(f.old_commit, "1e7c21b9");
    let size = include_str!("data/old_grid_coders.json").len();
    println!(
        "fixture: {} grid encodes, {} grid decode groups, {} text encodes, {} text decode groups, {} pose decode groups, {size} bytes",
        f.grid_encode.len(),
        f.grid_decode.len(),
        f.text_encode.len(),
        f.text_decode.len(),
        f.pose_decode.len()
    );
    assert!(size < 60_000, "the fixture is {size} bytes");
}

#[test]
fn the_grid_encoder_writes_what_the_old_encoder_wrote() {
    let f = fixture();
    let (mut compared, mut voxels_compared) = (0, 0);
    for (index, case) in f.grid_encode.iter().enumerate() {
        let case = case.as_array().expect("a case");
        let [w, h, d, n] = [0, 1, 2, 3].map(|i| case[i].as_u64().expect("a number") as u32);
        let layout = GridLayout::new(channels(n), w, h, d).expect("layout");
        let grids: Vec<Vec<Value>> = serde_json::from_value(case[4].clone()).expect("grids");
        let mut out = vec![];
        for (channel, grid) in numbers(&grids).iter().enumerate() {
            layout
                .encode(channel as u16, grid, |v| {
                    out.push(v);
                    Ok(())
                })
                .unwrap_or_else(|e| panic!("case {index}: {e}"));
        }
        let old = voxels(&case[5]);
        assert!(
            same_voxels(&out, &old),
            "case {index}: {w}x{h}x{d} {n} channels: new {out:?}, old {old:?}"
        );
        voxels_compared += old.len();
        compared += 1;
    }
    println!("grid encoder: {compared} cases, {voxels_compared} voxels, 0 differences");
    assert!(compared >= 15);
}

#[test]
fn the_grid_decoder_reads_what_the_old_decoder_read() {
    let f = fixture();
    let (mut bursts_compared, mut values_compared) = (0, 0);
    for group in &f.grid_decode {
        let [w, h, d, n] = group.grid;
        let layout = GridLayout::new(channels(n), w, h, d).expect("layout");
        let mut grids = vec![0.0f32; layout.values_total()];
        for (index, (input, want_grids, want_changed)) in group.bursts.iter().enumerate() {
            // the flags start false in every burst, as the old decoder's do
            let mut changed = vec![false; n as usize];
            layout.decode(voxels(input).iter(), &mut grids, &mut changed).expect("decodes");
            let got: Vec<Vec<f32>> = grids.chunks(layout.values()).map(<[f32]>::to_vec).collect();
            assert!(same_numbers(&got, &numbers(want_grids)), "{:?} burst {index}: {got:?}", group.grid);
            assert_eq!(changed, flags(want_changed), "{:?} burst {index}", group.grid);
            bursts_compared += 1;
            values_compared += grids.len();
        }
    }
    println!("grid decoder: {bursts_compared} bursts, {values_compared} values, 0 differences");
    assert!(bursts_compared >= 30);
}

#[test]
fn the_text_encoder_writes_what_the_old_helpers_wrote() {
    let f = fixture();
    let (mut written, mut refused) = (0, 0);
    for (depth, tokens, old) in &f.text_encode {
        let layout = TextLayout::new(channels(tokens.len() as u32), *depth).expect("layout");
        let mut out: Vec<Voxel> = vec![];
        let result: Result<(), _> = tokens.iter().enumerate().try_for_each(|(channel, token)| {
            layout.encode(channel as u16, *token, |v| {
                out.push(v);
                Ok(())
            })
        });
        match old {
            Value::Null => {
                assert!(
                    result.is_err(),
                    "depth {depth} tokens {tokens:?}: the old code refused and the new one did not"
                );
                refused += 1;
            }
            old => {
                result.unwrap_or_else(|e| panic!("depth {depth} tokens {tokens:?}: {e}"));
                let old = voxels(old);
                assert!(same_voxels(&out, &old), "depth {depth} tokens {tokens:?}: new {out:?}, old {old:?}");
                written += 1;
            }
        }
    }
    println!("text encoder: {written} written, {refused} refused by both, 0 differences");
    assert!(written >= 20 && refused >= 5);
}

#[test]
fn the_text_decoder_reads_what_the_old_decoder_read() {
    let f = fixture();
    let mut bursts_compared = 0;
    for group in &f.text_decode {
        let [depth, n] = group.text;
        let layout = TextLayout::new(channels(n), depth).expect("layout");
        let mut tokens = vec![None; n as usize];
        for (index, (input, want_tokens, want_changed)) in group.bursts.iter().enumerate() {
            let mut changed = vec![false; n as usize];
            layout.decode(voxels(input).iter(), &mut tokens, &mut changed).expect("decodes");
            assert_eq!(&tokens, want_tokens, "{:?} burst {index}", group.text);
            assert_eq!(changed, flags(want_changed), "{:?} burst {index}", group.text);
            bursts_compared += 1;
        }
    }
    println!("text decoder: {bursts_compared} bursts, 0 differences");
    assert!(bursts_compared >= 30);
}

#[test]
fn the_pose_decoder_reads_what_the_old_decoder_read() {
    let f = fixture();
    let (mut bursts_compared, mut joints_compared, mut missing) = (0, 0, 0);
    for group in &f.pose_decode {
        let [w, h, joints, n] = group.pose;
        let layout = PoseLayout::new(channels(n), w, h, joints).expect("layout");
        let mut scratch = vec![JointScratch::default(); layout.scratch_joints()];
        let mut held = vec![None; layout.joints_total()];
        for (index, (input, want_joints, want_changed)) in group.bursts.iter().enumerate() {
            let mut changed = vec![false; n as usize];
            layout
                .decode(voxels(input).iter(), &mut scratch, &mut held, &mut changed)
                .expect("decodes");
            let got: Vec<JointBits> = held
                .iter()
                .map(|joint| joint.map(|j| [j.x.to_bits(), j.y.to_bits(), j.confidence.to_bits()]))
                .collect();
            assert_eq!(&got, want_joints, "{:?} burst {index}", group.pose);
            assert_eq!(changed, flags(want_changed), "{:?} burst {index}", group.pose);
            bursts_compared += 1;
            joints_compared += got.len();
            missing += got.iter().filter(|joint| joint.is_none()).count();
        }
    }
    println!("pose decoder: {bursts_compared} bursts, {joints_compared} joints ({missing} missing), 0 differences");
    assert!(bursts_compared >= 30 && missing > 0 && missing < joints_compared);
}
