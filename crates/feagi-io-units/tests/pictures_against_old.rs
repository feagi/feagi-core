//! The picture coders against recorded answers of the old core.
//!
//! `data/old_picture_coders.json` holds what the old picture encoder, the old picture output decoder and the
//! old segmentation (`feagi-sensorimotor`, old core commit 1e7c21b9) answered for chosen inputs. The file is
//! written by a program that contains only the old code. Every byte and every voxel is compared bit for bit.
//!
//! Kept apart, because the old core stops there and the new code differs on purpose: a picture output of
//! fewer than 3 colours that gets a voxel of a colour it lacks, and a greyscale camera cut into
//! greyscale parts. Each of those cases was run on the old code, which stopped.

use core::num::NonZeroU16;

use feagi_io_units::coders::picture::{Colours, PictureLayout, PictureShape};
use feagi_io_units::{ColourSpace, CorticalUnitSpawnRequest, GazeState, Segmentation, SensorUnit, Unit, UnitCoder, Voxel};
use serde::Deserialize;
use serde_json::Value;

/// A strength: `null` is not a number, and 1e39 is infinity.
fn strength(value: &Value) -> f32 {
    value.as_f64().map_or(f32::NAN, |x| x as f32)
}

fn voxel(value: &Value) -> Voxel {
    let v = value.as_array().expect("a voxel is a list");
    let at = |i: usize| v[i].as_u64().expect("a place") as u32;
    Voxel::new(at(0), at(1), at(2), strength(&v[3]))
}

fn voxels(value: &Value) -> Vec<Voxel> {
    value.as_array().expect("voxels").iter().map(voxel).collect()
}

fn same_voxels(a: &[Voxel], b: &[Voxel]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.xyz() == y.xyz() && x.strength_value().to_bits() == y.strength_value().to_bits())
}

#[derive(Deserialize)]
struct Fixture {
    old_commit: String,
    encode: Vec<Value>,
    decode: Vec<Decode>,
    segment: Vec<Segment>,
    old_stops: Vec<Value>,
}

#[derive(Deserialize)]
struct Decode {
    pic: [u32; 4],
    bursts: Vec<(Value, Vec<Vec<u8>>, Vec<u8>)>,
}

#[derive(Deserialize)]
struct Segment {
    camera: [u32; 3],
    gamma: bool,
    parts: [[u32; 2]; 9],
    colours: [u32; 2],
    gaze: [Value; 3],
    bytes: Vec<u8>,
    pictures: Option<Vec<Vec<u8>>>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("data/old_picture_coders.json")).expect("the fixture is not valid")
}

fn layout(width: u32, height: u32, colours: u32, channels: u32) -> PictureLayout {
    let shape = PictureShape::new(width, height, Colours::from_count(colours).expect("colours")).expect("shape");
    PictureLayout::new(NonZeroU16::new(channels as u16).expect("channels"), shape).expect("layout")
}

fn segmentation(s: &Segment) -> Result<Segmentation, feagi_io_units::CoderError> {
    let mut request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SegmentedVision));
    for (part, [w, h]) in s.parts.iter().enumerate() {
        let colours = if part == 4 { s.colours[0] } else { s.colours[1] };
        request = request.with_channel_size(part as u8, [*w, *h, colours]).expect("area");
    }
    let UnitCoder::Areas(coders) = request.check().expect("passes").coder().expect("coder") else {
        panic!("areas")
    };
    let [w, h, c] = s.camera;
    let camera = PictureShape::new(w, h, Colours::from_count(c).expect("colours"))?;
    let gaze = GazeState::from_numbers(strength(&s.gaze[0]), strength(&s.gaze[1]), strength(&s.gaze[2]));
    let space = if s.gamma { ColourSpace::Gamma } else { ColourSpace::Linear };
    Segmentation::new(camera, &coders, gaze, space)
}

fn cut_all(seg: &Segmentation, camera: &[u8]) -> Vec<Vec<u8>> {
    (0..9u8)
        .map(|part| {
            let mut out = vec![0; seg.shape_of(part).unwrap().bytes().unwrap()];
            seg.cut(camera, part, &mut out).expect("cuts");
            out
        })
        .collect()
}

#[test]
fn the_fixture_names_its_old_commit_and_stays_small() {
    let f = fixture();
    assert_eq!(f.old_commit, "1e7c21b9");
    let size = include_str!("data/old_picture_coders.json").len();
    println!(
        "fixture: {} encode, {} decode groups, {} segmentations, {} old stops, {size} bytes",
        f.encode.len(),
        f.decode.len(),
        f.segment.len(),
        f.old_stops.len()
    );
    assert!(size < 60_000, "the fixture is {size} bytes");
}

#[test]
fn the_encoder_writes_what_the_old_encoder_wrote() {
    let f = fixture();
    let (mut compared, mut voxels_compared) = (0, 0);
    for (index, case) in f.encode.iter().enumerate() {
        let case = case.as_array().expect("a case");
        let [w, h, colours, channels] = [0, 1, 2, 3].map(|i| case[i].as_u64().expect("a number") as u32);
        let l = layout(w, h, colours, channels);
        let pictures: Vec<Vec<u8>> = serde_json::from_value(case[4].clone()).expect("pictures");
        let mut out = vec![];
        let result: Result<(), _> = pictures.iter().enumerate().try_for_each(|(channel, picture)| {
            l.encode(channel as u16, picture, |v| {
                out.push(v);
                Ok(())
            })
        });
        match &case[5] {
            Value::Null => assert!(result.is_err(), "case {index}: the old encoder refused and the new one did not"),
            old => {
                result.unwrap_or_else(|e| panic!("case {index}: {e}"));
                let old = voxels(old);
                assert!(
                    same_voxels(&out, &old),
                    "case {index}: {w}x{h}x{colours} {channels} channels: new {out:?}, old {old:?}"
                );
                voxels_compared += old.len();
            }
        }
        compared += 1;
    }
    println!("encoder: {compared} cases, {voxels_compared} voxels, 0 differences");
    assert!(compared >= 30);
}

#[test]
fn the_decoder_reads_what_the_old_decoder_read() {
    let f = fixture();
    let (mut bursts_compared, mut bytes_compared) = (0, 0);
    for group in &f.decode {
        let [w, h, colours, channels] = group.pic;
        let l = layout(w, h, colours, channels);
        let mut pictures = vec![0u8; l.bytes_total().unwrap()];
        for (n, (input, want_pictures, want_changed)) in group.bursts.iter().enumerate() {
            // the flags start false in every burst, as the old decoder's do
            let mut changed = vec![false; channels as usize];
            l.decode(voxels(input).iter(), &mut pictures, &mut changed).expect("decodes");
            let got: Vec<Vec<u8>> = pictures.chunks(pictures.len() / channels as usize).map(<[u8]>::to_vec).collect();
            assert_eq!(&got, want_pictures, "{:?} burst {n}", group.pic);
            let want: Vec<bool> = want_changed.iter().map(|c| *c == 1).collect();
            assert_eq!(changed, want, "{:?} burst {n}", group.pic);
            bursts_compared += 1;
            bytes_compared += pictures.len();
        }
    }
    println!("decoder: {bursts_compared} bursts, {bytes_compared} bytes, 0 differences");
    assert!(bursts_compared >= 30);
}

#[test]
fn the_segmentation_cuts_what_the_old_segmentation_cut() {
    let f = fixture();
    let (mut cut, mut refused) = (0, 0);
    for (index, s) in f.segment.iter().enumerate() {
        let new = segmentation(s);
        match (&s.pictures, new) {
            (Some(old), Ok(seg)) => {
                assert_eq!(&cut_all(&seg, &s.bytes), old, "case {index}: camera {:?} gaze {:?}", s.camera, s.gaze);
                // the voxels are those of the old pictures
                for (part, picture) in old.iter().enumerate() {
                    let [w, h] = s.parts[part];
                    let colours = if part == 4 { s.colours[0] } else { s.colours[1] };
                    let (mut direct, mut through) = (vec![], vec![]);
                    seg.encode(0, &s.bytes, part as u8, |v| {
                        direct.push(v);
                        Ok(())
                    })
                    .expect("encodes");
                    layout(w, h, colours, 1)
                        .encode(0, picture, |v| {
                            through.push(v);
                            Ok(())
                        })
                        .expect("encodes");
                    assert!(same_voxels(&direct, &through), "case {index} part {part}");
                }
                cut += 1;
            }
            (None, Err(_)) => refused += 1,
            (old, new) => panic!(
                "case {index}: camera {:?} gaze {:?}: old {:?}, new {:?}",
                s.camera,
                s.gaze,
                old.is_some(),
                new.map(|_| ())
            ),
        }
    }
    println!("segmentation: {cut} cut, {refused} refused by both, 0 differences");
    // 7 configurations, 7 gazes each: 3 gazes are refused in every one, and the camera of two colours is refused whole
    assert_eq!((cut, refused), (17, 32));
}

/// Where the old code stops, the new code does the documented thing instead.
#[test]
fn where_the_old_code_stops_the_new_code_skips_or_copies() {
    let f = fixture();
    assert_eq!(f.old_stops.len(), 4);
    for case in &f.old_stops {
        match case["what"].as_str().unwrap() {
            "decode" => {
                let [w, h, colours, channels] = [0, 1, 2, 3].map(|i| case["pic"][i].as_u64().unwrap() as u32);
                let l = layout(w, h, colours, channels);
                let mut pictures = vec![7u8; l.bytes_total().unwrap()];
                let mut changed = vec![false; 1];
                l.decode(voxels(&case["voxels"]).iter(), &mut pictures, &mut changed).expect("decodes");
                // the old core stopped; the voxel of a colour the picture lacks is skipped
                assert!(pictures.iter().all(|b| *b == 7) && changed == [false], "{case}");
            }
            "greyscale camera" => {
                let s = Segment {
                    camera: serde_json::from_value(case["camera"].clone()).unwrap(),
                    gamma: false,
                    parts: serde_json::from_value(case["parts"].clone()).unwrap(),
                    colours: serde_json::from_value(case["colours"].clone()).unwrap(),
                    gaze: serde_json::from_value(case["gaze"].clone()).unwrap(),
                    bytes: serde_json::from_value(case["bytes"].clone()).unwrap(),
                    pictures: None,
                };
                // the old core stopped; the new one copies the camera value, so every byte is one of the camera's
                let parts = cut_all(&segmentation(&s).expect("segments"), &s.bytes);
                assert_eq!(parts.len(), 9);
                assert!(parts.iter().flatten().all(|b| s.bytes.contains(b)));
            }
            other => panic!("{other}"),
        }
    }
}
