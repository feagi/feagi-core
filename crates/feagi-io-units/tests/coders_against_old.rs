//! The percentage coders against recorded answers of the old core.
//!
//! `data/old_percentage_coders.json` holds what the old encoders, decoders and tool paths of
//! `feagi-sensorimotor` (old core commit 1e7c21b9) answered for chosen inputs, mostly edges: the limits and
//! their neighbours, every kind of bin edge, depths 1 to 1024, voxels outside the area, strength 0 and
//! not a number, values that are refused, and runs of several bursts with kept values. The file is written
//! by a program that contains only the old code. Every number is compared bit for bit.
//!
//! Left out because the old answer is wrong and the new code differs on purpose: signed values with 2 to
//! 4 parts in the decoder (the old decoder reads the wrong columns), and boolean units with more than one
//! pin (the old encoder repeats each pin once per pin).
//!
//! Recorded cases that hold an old bug the user decided to fix are marked as such and counted apart, never
//! edited: a fractional value in an area deeper than 149 also lit every voxel from Z 149 on, and
//! hovering that named the wrong channel of an area with several values per channel.

use core::num::NonZeroU16;

use feagi_io_units::coders::boolean::BooleanLayout;
use feagi_io_units::coders::{Column, Voxel};
use feagi_io_units::inspect::{bin_for_value, voxel_meaning};
use feagi_io_units::{
    Frames, GazeLayout, GazeState, PercentageLayout, Placement, PointerForm, PointerKind, PointerLayout, PointerState, ServoLayout, ServoState,
    SlidersLayout, SlidersState, ValueCount,
};
use serde::Deserialize;

/// A strength: `null` is not a number.
type Strength = Option<f32>;
type VoxelIn = (u32, u32, u32, Strength);

/// values, signed, fractional, depth, channels, the values of every channel (`null` is not a number, 1e39 is
/// infinity), and the voxels as
/// X and Z pairs (all at Y 0 with strength 1), or `null` when the old encoder refused the call.
#[derive(Deserialize)]
struct EncoderCase(u8, u8, u8, u32, u32, Vec<Vec<Strength>>, Option<Vec<u32>>);

/// whether the pin is on, and the voxels
#[derive(Deserialize)]
struct BooleanCase(bool, Vec<VoxelIn>);

/// depth, fractional, the values of the three sensors (three numbers each), the three areas
#[derive(Deserialize)]
struct ImuCase(u32, bool, Vec<Vec<Strength>>, Vec<Vec<VoxelIn>>);

/// The input voxels of every area, the values every channel holds after the burst, and which channels changed.
#[derive(Deserialize)]
struct Burst(Vec<Vec<VoxelIn>>, Vec<Vec<f32>>, Vec<u8>);

/// kind, values, signed, fractional, depth, depth of the incremental area, channels, speed area, step,
/// size of the centre, incremental, width
#[derive(Deserialize)]
struct KindSpec(String, u8, u8, u8, u32, u32, u32, u8, f32, [u32; 3], u8, u32);

#[derive(Deserialize)]
struct DecoderGroup {
    kind: KindSpec,
    bursts: Vec<Burst>,
}

/// values, signed, fractional, depth, negative lobe, bin, value (`null` for a refusal)
#[derive(Deserialize)]
struct BinToValue(u8, u8, u8, u32, u8, u32, Option<f32>);

/// values, signed, fractional, depth, target as f64 bits, bin (`null` for a refusal)
#[derive(Deserialize)]
struct ValueToBin(u8, u8, u8, u32, u64, Option<u32>);

/// values, signed, fractional, depth, channels, voxel X, voxel Z, and the channel and 0..1 value shown (`null` for a refusal)
#[derive(Deserialize)]
struct Hover(u8, u8, u8, u32, u32, u32, u32, Option<(u32, f32)>);

#[derive(Deserialize)]
struct Fixture {
    old_commit: String,
    encoders: Vec<EncoderCase>,
    boolean: Vec<BooleanCase>,
    raw_imu: Vec<ImuCase>,
    decoders: Vec<DecoderGroup>,
    bin_to_value: Vec<BinToValue>,
    value_to_bin: Vec<ValueToBin>,
    hover: Vec<Hover>,
}

/// How many recorded cases hold each old bug. They differ on purpose; the numbers are fixed so that a case cannot slip in.
const BUG_3_CASES: usize = 51;
const BUG_6_CASES: usize = 120;

/// Read as `f64` first, so that 1e39 becomes an infinite `f32`. Read directly, it is an error if any crate of the same build turns on
/// `float_roundtrip` of `serde_json`.
fn fixture() -> Fixture {
    let numbers: serde_json::Value = serde_json::from_str(include_str!("data/old_percentage_coders.json")).expect("the fixture is not JSON");
    serde_json::from_value(numbers).expect("the fixture is not valid")
}

fn placement(fractional: bool) -> Placement {
    if fractional {
        Placement::Fractional
    } else {
        Placement::Linear
    }
}

fn count(values: u8) -> ValueCount {
    match values {
        1 => ValueCount::One,
        2 => ValueCount::Two,
        3 => ValueCount::Three,
        _ => ValueCount::Four,
    }
}

fn channels(n: u32) -> NonZeroU16 {
    NonZeroU16::new(u16::try_from(n).unwrap()).unwrap()
}

fn layout(values: u8, signed: bool, fractional: bool, depth: u32, n: u32) -> PercentageLayout {
    PercentageLayout::new(channels(n), count(values), signed, placement(fractional), depth).unwrap()
}

fn voxel(v: &VoxelIn) -> Voxel {
    Voxel::new(v.0, v.1, v.2, v.3.unwrap_or(f32::NAN))
}

fn plain(v: &Voxel) -> VoxelIn {
    let [x, y, z] = v.xyz();
    (x, y, z, Some(v.strength_value()))
}

fn same_voxels(a: &[Voxel], b: &[VoxelIn]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            plain(x).0 == y.0 && plain(x).1 == y.1 && plain(x).2 == y.2 && x.strength_value().to_bits() == y.3.unwrap_or(f32::NAN).to_bits()
        })
}

/// Collects what a layout writes for every channel, or `None` when it refuses.
fn encode_all(l: &PercentageLayout, input: &[Vec<Strength>]) -> Option<Vec<Voxel>> {
    let mut out = vec![];
    if input.len() != usize::from(l.channels().get()) {
        return None;
    }
    for (channel, values) in input.iter().enumerate() {
        let values: Vec<f32> = values.iter().map(|v| v.unwrap_or(f32::NAN)).collect();
        l.encode(channel as u16, &values, |v| {
            out.push(v);
            Ok(())
        })
        .ok()?;
    }
    Some(out)
}

fn report(what: &str, total: usize, failures: &[String]) {
    println!("{what}: {total} cases, {} differences", failures.len());
    assert!(
        failures.is_empty(),
        "{what}: {} of {total} differ from the old core, first ones:\n{}",
        failures.len(),
        failures.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn the_fixture_names_its_old_commit() {
    let f = fixture();
    assert_eq!(f.old_commit, "1e7c21b9");
    let total = f.encoders.len()
        + f.boolean.len()
        + f.raw_imu.len()
        + f.decoders.iter().map(|d| d.bursts.len()).sum::<usize>()
        + f.bin_to_value.len()
        + f.value_to_bin.len()
        + f.hover.len();
    println!("fixture: {total} cases");
    assert!(total >= 3000, "the fixture should hold about 3400 cases, it has {total}");
}

/// The old voxels of a fractional case in an area deeper than 149 without the voxels from Z 149 on
/// that only lit because their weight was 0. A value that is exactly 0 has one real voxel at the last Z.
fn without_weightless(c: &EncoderCase, want: &[u32]) -> Vec<u32> {
    let mut zero_columns = vec![];
    for (channel, values) in c.5.iter().enumerate() {
        for (j, value) in values.iter().enumerate() {
            if *value == Some(0.0) {
                let index = (channel * usize::from(c.0) + j) as u32;
                if c.1 == 1 {
                    zero_columns.extend([2 * index, 2 * index + 1]);
                } else {
                    zero_columns.push(index);
                }
            }
        }
    }
    want.chunks(2)
        .filter(|w| w[1] < 149 || zero_columns.contains(&w[0]))
        .flatten()
        .copied()
        .collect()
}

#[test]
fn encoders_write_what_the_old_encoders_wrote() {
    let f = fixture();
    let mut failures = vec![];
    let mut bug_3 = 0;
    for (i, c) in f.encoders.iter().enumerate() {
        let l = layout(c.0, c.1 == 1, c.2 == 1, c.3, c.4);
        let got = encode_all(&l, &c.5);
        let matches = |v: &[Voxel], want: &[u32]| {
            v.len() * 2 == want.len()
                && v.iter()
                    .zip(want.chunks(2))
                    .all(|(v, w)| v.xyz() == [w[0], 0, w[1]] && v.strength_value() == 1.0)
        };
        let ok = match (&got, &c.6) {
            (None, None) => true,
            (Some(v), Some(want)) if matches(v, want) => true,
            (Some(v), Some(want)) if c.2 == 1 && c.3 > 149 && matches(v, &without_weightless(c, want)) => {
                bug_3 += 1;
                true
            }
            _ => false,
        };
        if !ok {
            failures.push(format!(
                "case {i}: values {} signed {} fractional {} depth {} channels {} input {:?}: new {:?}, old {:?}",
                c.0,
                c.1,
                c.2,
                c.3,
                c.4,
                c.5,
                got.map(|v| v.len()),
                c.6
            ));
        }
    }
    println!("encoders: {bug_3} cases hold the old deep-fractional behaviour and differ on purpose");
    assert_eq!(bug_3, BUG_3_CASES, "the recorded cases that hold the old deep-fractional behaviour");
    report("encoders", f.encoders.len(), &failures);
}

#[test]
fn boolean_pins_and_raw_imu_match() {
    let f = fixture();
    let mut failures = vec![];
    for c in &f.boolean {
        let mut out = vec![];
        BooleanLayout::new(channels(1))
            .encode(0, c.0, |v| {
                out.push(v);
                Ok(())
            })
            .unwrap();
        if !same_voxels(&out, &c.1) {
            failures.push(format!("boolean {}: new {out:?} old {:?}", c.0, c.1));
        }
    }
    for c in &f.raw_imu {
        let l = layout(3, true, c.1, c.0, 1);
        for sub in 0..3 {
            let got = encode_all(&l, &[c.2[sub].clone()]).unwrap();
            if !same_voxels(&got, &c.3[sub]) {
                failures.push(format!(
                    "imu depth {} fractional {} sensor {sub}: new {} voxels, old {}",
                    c.0,
                    c.1,
                    got.len(),
                    c.3[sub].len()
                ));
            }
        }
    }
    report("boolean and raw IMU", f.boolean.len() + f.raw_imu.len(), &failures);
}

/// A decoder as a caller of the new coders builds it: layout, scratch and kept values.
enum Decoder {
    Percent {
        l: PercentageLayout,
        columns: Vec<Column>,
        values: Vec<f32>,
        per: usize,
    },
    Servo {
        l: ServoLayout,
        scratch: Vec<Column>,
        states: Vec<ServoState>,
        speed: bool,
    },
    Gaze {
        l: GazeLayout,
        scratch: Vec<Column>,
        states: Vec<GazeState>,
    },
    Sliders {
        l: SlidersLayout,
        scratch: Vec<Column>,
        state: SlidersState,
    },
    Pointer {
        l: PointerLayout,
        scratch: Vec<Column>,
        states: Vec<PointerState>,
    },
}

impl Decoder {
    fn new(spec: &KindSpec) -> Self {
        let KindSpec(name, values, signed, frac, depth, inc_depth, n_channels, speed, step, ecc, incremental, width) = spec;
        let (signed, frac, speed, incremental) = (*signed == 1, *frac == 1, *speed == 1, *incremental == 1);
        let (depth, n) = (*depth, *n_channels as usize);
        match name.as_str() {
            "percent" | "muscle" => {
                let l = if name == "muscle" {
                    PercentageLayout::muscle(channels(*n_channels), placement(frac), depth).unwrap()
                } else {
                    layout(*values, signed, frac, depth, *n_channels)
                };
                let per = usize::from(*values);
                Decoder::Percent {
                    columns: vec![Column::default(); l.scratch_columns()],
                    values: vec![0.0; per * n],
                    per,
                    l,
                }
            }
            "servo" => {
                let l = ServoLayout::new(channels(*n_channels), placement(frac), depth, *inc_depth, speed.then_some(depth))
                    .unwrap()
                    .with_step(*step)
                    .unwrap();
                Decoder::Servo {
                    l,
                    scratch: vec![Column::default(); 4 * n],
                    states: vec![ServoState::new(); n],
                    speed,
                }
            }
            "gaze" => {
                let l = GazeLayout::new(channels(*n_channels), placement(frac), *ecc, depth).unwrap();
                Decoder::Gaze {
                    l,
                    scratch: vec![Column::default(); 3 * n],
                    states: vec![GazeState::new(); n],
                }
            }
            "image" => {
                let frames = if incremental { Frames::Incremental } else { Frames::Absolute };
                Decoder::Sliders {
                    l: SlidersLayout::new(placement(frac), frames, depth).unwrap(),
                    scratch: vec![Column::default(); 6],
                    state: SlidersState::new(),
                }
            }
            "spatial" | "angular" => {
                let kind = if name == "spatial" { PointerKind::Spatial } else { PointerKind::Angular };
                let form = if incremental {
                    PointerForm::Incremental
                } else if *width == 1 {
                    PointerForm::AbsoluteOneColumn
                } else {
                    PointerForm::Absolute
                };
                let l = PointerLayout::new(channels(*n_channels), kind, form, placement(frac), depth).unwrap();
                Decoder::Pointer {
                    scratch: vec![Column::default(); l.scratch_columns()],
                    states: vec![PointerState::default(); n],
                    l,
                }
            }
            other => panic!("unknown decoder kind {other}"),
        }
    }

    /// One burst: the values every channel holds afterwards and which channels changed.
    fn burst(&mut self, areas: &[Vec<VoxelIn>], channels: usize) -> (Vec<Vec<f32>>, Vec<u8>) {
        let area = |i: usize| -> Vec<Voxel> { areas.get(i).map(|a| a.iter().map(voxel).collect()).unwrap_or_default() };
        let (a0, a1, a2) = (area(0), area(1), area(2));
        let mut changed = vec![false; channels];
        let values = match self {
            Decoder::Percent { l, columns, values, per } => {
                l.decode(a0.iter(), columns, values, &mut changed).unwrap();
                values.chunks(*per).map(<[f32]>::to_vec).collect()
            }
            Decoder::Servo { l, scratch, states, speed } => {
                l.decode(a0.iter(), a1.iter(), a2.iter(), scratch, states, &mut changed).unwrap();
                states
                    .iter()
                    .map(|s| if *speed { vec![s.target(), s.speed()] } else { vec![s.target()] })
                    .collect()
            }
            Decoder::Gaze { l, scratch, states } => {
                l.decode(a0.iter(), a1.iter(), scratch, states, &mut changed).unwrap();
                states.iter().map(|s| vec![s.x(), s.y(), s.size()]).collect()
            }
            Decoder::Sliders { l, scratch, state } => {
                changed[0] = l.decode(a0.iter(), scratch, state).unwrap();
                vec![vec![state.difference(), state.difference_upper(), state.brightness(), state.contrast()]]
            }
            Decoder::Pointer { l, scratch, states } => {
                l.decode(a0.iter(), scratch, states, &mut changed).unwrap();
                states.iter().map(|s| s.values().to_vec()).collect()
            }
        };
        (values, changed.iter().map(|c| u8::from(*c)).collect())
    }
}

#[test]
fn decoders_read_what_the_old_decoders_read() {
    let f = fixture();
    let mut failures = vec![];
    let mut total = 0;
    for group in &f.decoders {
        let k = &group.kind;
        let n = k.6 as usize;
        let mut decoder = Decoder::new(k);
        for (i, b) in group.bursts.iter().enumerate() {
            total += 1;
            let (values, changed) = decoder.burst(&b.0, n);
            let same = changed == b.2
                && values.len() == b.1.len()
                && values
                    .iter()
                    .zip(&b.1)
                    .all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.to_bits() == q.to_bits()));
            if !same {
                failures.push(format!(
                    "{} (values {}, signed {}, fractional {}, depth {}, channels {}) burst {i}: new {values:?} {changed:?}, old {:?} {:?}",
                    k.0, k.1, k.2, k.3, k.4, k.6, b.1, b.2
                ));
            }
        }
    }
    report("decoders", total, &failures);
}

#[test]
fn bins_and_values_match_the_tools_path() {
    let f = fixture();
    let mut failures = vec![];
    for c in &f.bin_to_value {
        let l = layout(c.0, c.1 == 1, c.2 == 1, c.3, 1);
        let got = voxel_meaning(&l, u32::from(c.4), c.5).ok().map(|m| m.value);
        let same = match (got, c.6) {
            (Some(a), Some(b)) => a.to_bits() == b.to_bits(),
            (None, None) => true,
            _ => false,
        };
        if !same {
            failures.push(format!("bin to value {:?}: new {got:?}, old {:?}", (c.0, c.1, c.2, c.3, c.4, c.5), c.6));
        }
    }
    for c in &f.value_to_bin {
        let l = layout(c.0, c.1 == 1, c.2 == 1, c.3, 1);
        let got = bin_for_value(&l, f64::from_bits(c.4)).ok();
        if got != c.5 {
            failures.push(format!(
                "value to bin {:?} target {:e}: new {got:?}, old {:?}",
                (c.0, c.1, c.2, c.3),
                f64::from_bits(c.4),
                c.5
            ));
        }
    }
    report("bins and values", f.bin_to_value.len() + f.value_to_bin.len(), &failures);
}

#[test]
fn the_channel_shown_for_a_voxel_matches() {
    let f = fixture();
    let mut failures = vec![];
    let mut bug_6 = 0;
    for c in &f.hover {
        let l = layout(c.0, c.1 == 1, c.2 == 1, c.3, c.4);
        let got = voxel_meaning(&l, c.5, c.6).ok().map(|m| (m.channel, m.unit_interval));
        // the right channel is the column divided by the columns of a channel
        let columns = if c.1 == 1 {
            if c.0 == 1 && c.2 == 0 {
                1
            } else {
                2 * u32::from(c.0)
            }
        } else {
            u32::from(c.0)
        };
        let same = match (got, c.7) {
            (Some(a), Some(b)) if a.0 == b.0 && a.1.to_bits() == b.1.to_bits() => true,
            // the same value, and the channel the old core named is not the right one
            (Some(a), Some(b)) if a.1.to_bits() == b.1.to_bits() && a.0 == c.5 / columns => {
                bug_6 += 1;
                true
            }
            (None, Some(_)) if c.5 / columns >= c.4 => {
                bug_6 += 1;
                true
            }
            // the old core refused a voxel the area has, because it named a channel past the last
            (Some(a), None) if a.0 == c.5 / columns => {
                bug_6 += 1;
                true
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            failures.push(format!("hover {:?}: new {got:?}, old {:?}", (c.0, c.1, c.2, c.3, c.4, c.5, c.6), c.7));
        }
    }
    println!("hover: {bug_6} cases hold the old wrong-channel behaviour and differ on purpose");
    assert_eq!(bug_6, BUG_6_CASES, "the recorded cases that hold the old wrong-channel behaviour");
    report("the channel shown for a voxel", f.hover.len(), &failures);
}
