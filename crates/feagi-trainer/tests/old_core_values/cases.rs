//! The inputs the old core's Trainer was run on to record `values.json`. Plain data: the same
//! file was compiled against the old core, so it names no type of either core.

use std::collections::BTreeMap;
use std::io::Cursor;

use feagi_trainer::binding::profile::{SegmentedVisionBinding, VisionLayout};
use feagi_trainer::binding::{
    BinSpacing, ClassTeacherBinding, DecoderBindingProfile, EncoderBindingProfile, EncodingScheme,
    SegmentationTeacherBinding, StreamBinding, StreamMode,
};
use feagi_trainer::contracts::common::{DatasetVersionId, Modality, OutputType, SampleId, Split};
use feagi_trainer::contracts::ir_sample::{IRSample, Payload, TypedTarget};
use feagi_trainer::metrics::SpectralSequenceScoreConfig;
use serde::{Deserialize, Serialize};

/// One area of a frame: its name, and its voxels in order as x, y, z and the bits of the strength.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaValues {
    pub area: String,
    pub voxels: Vec<[u32; 4]>,
}

/// What a prediction holds: the bits of the scores or of the action, and the labels of a mask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PredictionValues {
    pub score_bits: Vec<u64>,
    pub labels: Vec<u8>,
}

/// Everything recorded from the old core, by the name of the case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedValues {
    pub frames: BTreeMap<String, Vec<AreaValues>>,
    pub predictions: BTreeMap<String, Vec<PredictionValues>>,
    /// The bits of score, distance and silence distance
    pub spectral: BTreeMap<String, [u64; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleEncoder {
    Population,
    Image,
}

pub struct SampleCase {
    pub name: String,
    pub encoder: SampleEncoder,
    pub sample: IRSample,
    pub profile: EncoderBindingProfile,
}

pub struct TickCase {
    pub name: &'static str,
    pub amplitudes: Vec<f64>,
    pub classes: Vec<Option<u32>>,
    pub class_count: u32,
    pub profile: EncoderBindingProfile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotorDecoder {
    Class,
    ContinuousSingle,
    ContinuousPair,
    MiscClass,
    SegmentationMask,
}

pub struct MotorCase {
    pub name: &'static str,
    pub decoder: MotorDecoder,
    pub slots: u32,
    pub profile: DecoderBindingProfile,
    pub voxels: Vec<(u32, u32, u32, f32)>,
}

pub struct SpectralCase {
    pub name: &'static str,
    pub config: SpectralSequenceScoreConfig,
    pub target: Vec<f32>,
    pub attempt: Vec<f32>,
}

fn encoder_profile(channels: u32, scheme: EncodingScheme) -> EncoderBindingProfile {
    EncoderBindingProfile {
        cortical_area_id: "input".to_string(),
        cortical_name: None,
        channels,
        scheme,
        image_width: None,
        image_height: None,
        vision_layout: VisionLayout::Simple,
        segmented_vision: None,
        stream: None,
        teacher: None,
        segmentation_teacher: None,
    }
}

fn population(bins: u32) -> EncodingScheme {
    EncodingScheme::PopulationSingleSpike {
        bins,
        spacing: BinSpacing::Linear,
    }
}

fn sample(payload: Payload, split: Split, target: Option<TypedTarget>) -> IRSample {
    IRSample {
        schema_version: 1,
        sample_id: SampleId("s".to_string()),
        dataset_version_id: DatasetVersionId("d".to_string()),
        split,
        modality: Modality::Tabular,
        payload,
        target,
        output_type: OutputType::Class,
        coordinate_frame: None,
        timestamp: None,
        metadata: BTreeMap::new(),
    }
}

fn class(class_id: u32) -> Option<TypedTarget> {
    Some(TypedTarget::Class {
        class_id,
        label: None,
    })
}

fn teacher(class_count: u32) -> Option<ClassTeacherBinding> {
    Some(ClassTeacherBinding {
        unit: 1,
        cortical_area_id: "teacher".to_string(),
        cortical_name: None,
        class_count,
    })
}

/// A picture with bytes across the whole range, dark ones of 0 and 1 included.
fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(width, height, |x, y| {
        let place = y * width + x;
        image::Rgb([
            (place * 37 % 256) as u8,
            (place % 4) as u8,
            255 - (place * 11 % 256) as u8,
        ])
    });
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(picture)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("a picture in memory is written");
    bytes.into_inner()
}

pub fn sample_cases() -> Vec<SampleCase> {
    let mut cases = Vec::new();
    let mut add = |name: &str, encoder, sample, profile| {
        cases.push(SampleCase {
            name: name.to_string(),
            encoder,
            sample,
            profile,
        });
    };
    let mut with_teacher = encoder_profile(5, population(10));
    with_teacher.teacher = teacher(4);
    let features = vec![0.0, 0.05, 0.3, 0.95, 1.0];
    for (name, split) in [
        ("population train", Split::Train),
        ("population test", Split::Test),
    ] {
        add(
            name,
            SampleEncoder::Population,
            sample(Payload::Tabular(features.clone()), split, class(2)),
            with_teacher.clone(),
        );
    }
    add(
        "values",
        SampleEncoder::Population,
        sample(
            Payload::Tabular(vec![-3.75, 0.0, 0.00005, 0.1, 17.3]),
            Split::Test,
            None,
        ),
        encoder_profile(5, EncodingScheme::Value),
    );

    let mut simple = encoder_profile(1, population(1));
    simple.image_width = Some(7);
    simple.image_height = Some(5);
    let mut simple_with_class = simple.clone();
    simple_with_class.teacher = teacher(10);
    add(
        "picture with class",
        SampleEncoder::Image,
        sample(Payload::Bytes(png(7, 5)), Split::Train, class(3)),
        simple_with_class,
    );
    let mut simple_with_mask = simple;
    simple_with_mask.segmentation_teacher = Some(SegmentationTeacherBinding {
        cortical_area_id: "mask".to_string(),
        cortical_name: None,
        mask_width: 4,
        mask_height: 3,
        class_count: 19,
    });
    let mask = TypedTarget::SegmentationMask {
        width: 4,
        height: 3,
        labels: vec![0, 1, 2, 255, 18, 17, 255, 3, 4, 5, 6, 7],
        ignore_label: Some(255),
    };
    add(
        "picture with mask",
        SampleEncoder::Image,
        sample(Payload::Bytes(png(7, 5)), Split::Train, Some(mask)),
        simple_with_mask,
    );
    for (name, gaze) in [
        ("segmented middle", [0.5, 0.5, 0.5]),
        ("segmented corner", [0.1, 0.9, 0.4]),
        ("segmented small", [0.73, 0.28, 0.25]),
    ] {
        let [gaze_eccentricity_x, gaze_eccentricity_y, gaze_modulation] = gaze;
        let mut segmented = encoder_profile(1, population(1));
        segmented.image_width = Some(23);
        segmented.image_height = Some(17);
        segmented.vision_layout = VisionLayout::Segmented;
        segmented.segmented_vision = Some(SegmentedVisionBinding {
            center_width: 6,
            center_height: 4,
            peripheral_width: 3,
            peripheral_height: 2,
            gaze_eccentricity_x,
            gaze_eccentricity_y,
            gaze_modulation,
        });
        add(
            name,
            SampleEncoder::Image,
            sample(Payload::Bytes(png(23, 17)), Split::Test, None),
            segmented,
        );
    }
    cases
}

pub fn tick_cases() -> Vec<TickCase> {
    let profile = |scheme| {
        let mut profile = encoder_profile(3, scheme);
        profile.stream = Some(StreamBinding {
            parallel_width: 3,
            amplitude_unit: 0,
            teacher_unit: 1,
            teacher_cortical_area_id: "teacher".to_string(),
            teacher_cortical_name: None,
            mode: StreamMode::Train,
        });
        profile
    };
    vec![
        TickCase {
            name: "tick values",
            amplitudes: vec![-1.5, 0.0, 2.3],
            classes: vec![Some(4), None, Some(0)],
            class_count: 5,
            profile: profile(EncodingScheme::Value),
        },
        TickCase {
            name: "tick population",
            amplitudes: vec![1.0, 0.31],
            classes: vec![Some(1), Some(1)],
            class_count: 2,
            profile: profile(population(8)),
        },
    ]
}

fn decoder_profile(class_count: u32, bins: u32) -> DecoderBindingProfile {
    DecoderBindingProfile {
        cortical_area_id: "output".to_string(),
        cortical_name: None,
        class_count,
        bins,
        mask_width: None,
        mask_height: None,
    }
}

pub fn motor_cases() -> Vec<MotorCase> {
    let case = |name, decoder, slots, profile, voxels| MotorCase {
        name,
        decoder,
        slots,
        profile,
        voxels,
    };
    // several voxels in one column, a silent channel, both ends of the depth
    let columns = vec![
        (0, 0, 0, 1.0),
        (1, 0, 9, 1.0),
        (3, 0, 2, 1.0),
        (3, 0, 3, 1.0),
        (3, 0, 7, 0.2),
    ];
    // voxels a decoder must leave alone: strength 0, a Y above the row, places outside the area
    let mut with_strays = columns.clone();
    with_strays.extend([
        (0, 0, 5, 0.0),
        (1, 1, 0, 1.0),
        (4, 0, 0, 1.0),
        (0, 0, 10, 1.0),
    ]);
    let mut mask = decoder_profile(19, 1);
    mask.mask_width = Some(4);
    mask.mask_height = Some(3);
    let pixels = (0..12)
        .filter(|place| place % 5 != 4)
        .map(|place| (place % 4, place / 4, 0, (place * 3 % 19 + 1) as f32 / 19.0))
        .collect();
    vec![
        case(
            "class",
            MotorDecoder::Class,
            1,
            decoder_profile(4, 10),
            columns.clone(),
        ),
        case(
            "class with strays",
            MotorDecoder::Class,
            1,
            decoder_profile(4, 10),
            with_strays,
        ),
        case(
            "class silent",
            MotorDecoder::Class,
            1,
            decoder_profile(4, 10),
            Vec::new(),
        ),
        case(
            "class one bin",
            MotorDecoder::Class,
            1,
            decoder_profile(2, 1),
            vec![(1, 0, 0, 1.0)],
        ),
        case(
            "action single",
            MotorDecoder::ContinuousSingle,
            1,
            decoder_profile(4, 10),
            columns.clone(),
        ),
        case(
            "action pair",
            MotorDecoder::ContinuousPair,
            1,
            decoder_profile(4, 10),
            columns,
        ),
        case(
            "misc class",
            MotorDecoder::MiscClass,
            2,
            decoder_profile(3, 1),
            vec![
                (0, 0, 1, 0.2),
                (0, 0, 1, 0.3),
                (0, 1, 2, -0.7),
                (0, 1, 0, 1.0),
                (0, 2, 0, 1.0),
                (0, 0, 3, 1.0),
            ],
        ),
        case(
            "mask",
            MotorDecoder::SegmentationMask,
            1,
            mask.clone(),
            pixels,
        ),
        case(
            "mask odd strengths",
            MotorDecoder::SegmentationMask,
            1,
            mask,
            vec![
                (0, 0, 0, 0.0),
                (1, 0, 0, 0.01),
                (2, 0, 0, 1.0),
                (3, 0, 0, 1.4),
                (0, 1, 0, -0.5),
                (1, 1, 0, 0.51),
                (1, 1, 0, 0.2),
            ],
        ),
    ]
}

fn tones(parts: &[(f64, f64)], rate: u32, length: usize) -> Vec<f32> {
    (0..length)
        .map(|index| {
            let time = index as f64 / f64::from(rate);
            parts
                .iter()
                .map(|(hertz, amplitude)| amplitude * (std::f64::consts::TAU * hertz * time).sin())
                .sum::<f64>() as f32
        })
        .collect()
}

pub fn spectral_cases() -> Vec<SpectralCase> {
    let config = |window_size, hop_size, band_count, min_frequency_hz, max_frequency_hz| {
        SpectralSequenceScoreConfig {
            sample_rate_hz: 16_000,
            window_size,
            hop_size,
            band_count,
            phase_steps: 1,
            min_frequency_hz,
            max_frequency_hz,
            magnitude_floor_db: -90,
            magnitude_ceiling_db: 0,
        }
    };
    let target = tones(
        &[(310.0, 0.2), (870.0, 0.1), (2_240.0, 0.05)],
        16_000,
        4_096,
    );
    let attempt = tones(
        &[(330.0, 0.15), (1_150.0, 0.12), (3_100.0, 0.02)],
        16_000,
        5_000,
    );
    let case = |name, config| SpectralCase {
        name,
        config,
        target: target.clone(),
        attempt: attempt.clone(),
    };
    vec![
        case("short window", config(256, 128, 16, 200, 4_000)),
        // more bands than the lowest octaves have FFT bins, so some bands borrow the nearest one
        case("narrow low bands", config(512, 200, 48, 60, 8_000)),
    ]
}
