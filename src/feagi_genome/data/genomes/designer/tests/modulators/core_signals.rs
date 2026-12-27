//! The core areas that stand for a signal, in the engine whose bursts the test runs itself

use super::*;
use crate::feagi_genome::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CoreSignal};

/// A reward given in neighbouring bursts must count each time, so none of the six may rest after it fired
#[test]
fn a_new_core_signal_fires_in_neighbouring_bursts() {
    let name = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder = GenomeBuilder::<F>::init_void(
        name("Signals"),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let power = CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(());
    let power = builder
        .add_cortical_area_with_spawning_request(name("Power"), Default::default(), root, power)
        .unwrap();
    let signals = CoreSignal::ALL.map(|signal| {
        let request = CSTFoundationSignal::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(signal);
        let area = builder
            .add_cortical_area_with_spawning_request(name(&format!("{signal:?}")), Default::default(), root, request)
            .unwrap();
        // Power shares its output among the six, and each still gets more than its threshold
        connect(&mut builder, power, area, FEED * CoreSignal::ALL.len() as f32);
        area
    });
    let mut rig = Rig::new(builder.export_as_storage_genome_lite());
    // Power fires in burst 0, and reaches the six from burst 1 on
    let fired: Vec<Vec<CorticalIdentifier>> = (0..6).map(|_| rig.burst()).collect();
    for (signal, area) in CoreSignal::ALL.into_iter().zip(signals) {
        let bursts: Vec<usize> = (0..fired.len()).filter(|burst| fired[*burst].contains(&area)).collect();
        assert_eq!(bursts, [1, 2, 3, 4, 5], "{signal:?}");
    }
}
