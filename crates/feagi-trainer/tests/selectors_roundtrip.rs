//! Integration tests for the population encoder + class decoder selectors.
//!
//! These exercise the real coders of `feagi-io-units` (no mocking of the subject under
//! test). The decoder test transplants encoder-produced neurons into the OPU area so the
//! decode runs against genuine coder output rather than hand-laid voxels.

use std::collections::BTreeMap;
use std::num::NonZeroU16;

use feagi_io_units::{MotorUnit, PercentageLayout, Placement, Unit, ValueCount, Voxel};
use feagi_trainer::binding::{
    AreaPlace, BinSpacing, ClassDecoder, DecoderBindingProfile, DecoderPlugin,
    EncoderBindingProfile, EncoderPlugin, EncodingScheme, PopulationEncoder, VoxelFrame,
};
use feagi_trainer::contracts::common::{DatasetVersionId, Modality, OutputType, SampleId, Split};
use feagi_trainer::contracts::ir_sample::{IRSample, Payload};
use feagi_trainer::contracts::prediction_record::{ClassReadout, TypedPrediction};

const BINS: u32 = 10;

fn tabular_sample(features: Vec<f64>) -> IRSample {
    IRSample {
        schema_version: 1,
        sample_id: SampleId("s".to_string()),
        dataset_version_id: DatasetVersionId("d".to_string()),
        split: Split::Test,
        modality: Modality::Tabular,
        payload: Payload::Tabular(features),
        target: None,
        output_type: OutputType::Class,
        coordinate_frame: None,
        timestamp: None,
        metadata: BTreeMap::new(),
    }
}

fn population_profile(channels: u32) -> EncoderBindingProfile {
    EncoderBindingProfile {
        cortical_area_id: "iris_ipu".to_string(),
        channels,
        scheme: EncodingScheme::PopulationSingleSpike {
            bins: BINS,
            spacing: BinSpacing::Linear,
        },
        image_width: None,
        image_height: None,
        vision_layout: feagi_trainer::binding::profile::VisionLayout::Simple,
        stream: None,
        teacher: None,
        segmentation_teacher: None,
        segmented_vision: None,
        cortical_name: None,
    }
}

/// A motor frame in which the area the class decoder reads has these voxels.
fn count_output(voxels: Vec<Voxel>) -> VoxelFrame {
    let mut motor = VoxelFrame::new();
    motor.insert(
        AreaPlace::first_of(Unit::Motor(MotorUnit::CountOutput), 0),
        voxels,
    );
    motor
}

#[test]
fn encoder_produces_neurons_for_all_features() {
    let mut encoder = PopulationEncoder::new();
    let frame = encoder
        .encode(
            &tabular_sample(vec![0.1, 0.2, 0.3, 0.4]),
            &population_profile(4),
        )
        .expect("encode");
    let voxels = frame
        .voxels_of(&PopulationEncoder::target_area())
        .expect("misc IPU area present");
    assert!(
        !voxels.is_empty(),
        "expected spikes for the encoded features"
    );
}

/// Encodes a single normalized scalar and decodes it back through the OPU path, returning
/// the recovered activation. Exercises both selectors end-to-end, independent of the
/// internal voxel layout.
fn roundtrip_decode_single(value: f64) -> f64 {
    let mut encoder = PopulationEncoder::new();
    let encoded = encoder
        .encode(&tabular_sample(vec![value]), &population_profile(1))
        .expect("encode");

    let voxels = encoded
        .voxels_of(&PopulationEncoder::target_area())
        .expect("encoded neurons present");
    let motor = count_output(voxels.to_vec());

    let mut decoder = ClassDecoder::new();
    let profile = DecoderBindingProfile {
        cortical_area_id: "iris_opu".to_string(),
        class_count: 1,
        bins: BINS,
        mask_width: None,
        mask_height: None,
        cortical_name: None,
    };
    match decoder.decode(motor, &profile).expect("decode") {
        TypedPrediction::Class { scores, .. } => scores[0],
        other => panic!("expected a class prediction, got {other:?}"),
    }
}

#[test]
fn encoder_is_monotonic_in_value() {
    let low = roundtrip_decode_single(0.05);
    let high = roundtrip_decode_single(0.95);
    assert!(
        high > low,
        "higher value should decode to a higher activation (low={low}, high={high})"
    );
}

#[test]
fn encoder_rejects_feature_count_mismatch() {
    let mut encoder = PopulationEncoder::new();
    let result = encoder.encode(&tabular_sample(vec![0.1, 0.2]), &population_profile(4));
    assert!(result.is_err());
}

#[test]
fn encoder_rejects_out_of_range_feature() {
    let mut encoder = PopulationEncoder::new();
    let result = encoder.encode(&tabular_sample(vec![1.5]), &population_profile(1));
    assert!(result.is_err());
}

#[test]
fn decoder_argmaxes_strongest_class_channel() {
    // Produce genuine coder neurons for three per-class activations, highest on class 1.
    let channels = NonZeroU16::new(3).unwrap();
    let layout =
        PercentageLayout::new(channels, ValueCount::One, false, Placement::Linear, BINS).unwrap();
    let mut voxels = Vec::new();
    for (channel, value) in [0.1_f32, 0.9, 0.2].into_iter().enumerate() {
        layout
            .encode(channel as u16, &[value], |voxel| {
                voxels.push(voxel);
                Ok(())
            })
            .unwrap();
    }
    let motor = count_output(voxels);

    let mut decoder = ClassDecoder::new();
    let profile = DecoderBindingProfile {
        cortical_area_id: "iris_opu".to_string(),
        class_count: 3,
        bins: BINS,
        mask_width: None,
        mask_height: None,
        cortical_name: None,
    };
    let prediction = decoder.decode(motor, &profile).expect("decode");
    match prediction {
        TypedPrediction::Class { readout, scores } => {
            assert_eq!(
                readout,
                ClassReadout::Class(1),
                "class 1 had the strongest activation"
            );
            assert_eq!(scores.len(), 3);
            assert!(scores[1] > scores[0] && scores[1] > scores[2]);
        }
        other => panic!("expected a class prediction, got {other:?}"),
    }
}
