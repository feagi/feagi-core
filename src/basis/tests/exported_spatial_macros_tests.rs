use crate::basis::collections::spatial::spatial_indexer::{SpatialIndexerOfEnum, SpatialIndexerOfGeneric};
use crate::basis::collections::spatial::writer::{SpatialIndexWriterEnum, SpatialIndexerWriterDecrementing, SpatialIndexerWriterIncrementing};
use crate::basis::collections::spatial::SpatialIndexerError;

crate::basis::create_wrapped_unsigned_integer_spatial_dimensions!(
    num_dimensions: 3;
    marker: pub TestMarker;
    linear: pub TestLinear;
    count: pub TestCount;
    coordinate: pub TestCoord;
    dimension: pub TestDims;
    indexer: pub TestIndexer;
);

type Incrementing = TestIndexer<u16, SpatialIndexerWriterIncrementing>;
type Decrementing = TestIndexer<u16, SpatialIndexerWriterDecrementing>;

fn dims(x: usize, y: usize, z: usize) -> TestDims<u16> {
    TestDims::new(TestDims::<u16>::new_from_usizes_unchecked([x, y, z]).unwrap_to_array()).unwrap()
}

fn coord(x: usize, y: usize, z: usize) -> TestCoord<u16> {
    TestCoord::new_from_usizes_unchecked([x, y, z])
}

#[test]
fn dimensions_reject_zero_axis_and_bound_coordinates() {
    assert!(matches!(
        TestDims::<u16>::new(TestDims::<u16>::new_from_usizes_unchecked([4, 0, 2]).unwrap_to_array()),
        Err(SpatialIndexerError::DimensionAxisCannotBeZero)
    ));

    let dims = dims(4, 3, 2);
    assert_eq!(dims.number_contained_elements(), TestCount::new(24));
    assert!(dims.contains_coordinate(coord(3, 2, 1)));
    assert!(!dims.contains_coordinate(coord(4, 0, 0)));
}

#[test]
fn incrementing_indexer_maps_x_fastest() {
    let indexer = Incrementing::new_specific_spatial_indexer(dims(4, 3, 2));
    assert_eq!(indexer.get_element_count(), TestCount::new(24));
    assert_eq!(indexer.get_allocated_count(), TestCount::new(24));

    let linear = indexer.coordinate_to_linear_index(coord(2, 1, 1)).unwrap();
    assert_eq!(linear, TestLinear::new(2 + 1 * 4 + 1 * 12));
    assert_eq!(indexer.linear_index_to_coordinate(linear).unwrap(), coord(2, 1, 1));

    assert_eq!(indexer.linear_index_to_coordinate(TestLinear::new(1)).unwrap(), coord(1, 0, 0));
    assert_eq!(indexer.linear_index_to_coordinate(TestLinear::new(4)).unwrap(), coord(0, 1, 0));
}

#[test]
fn decrementing_indexer_maps_z_fastest() {
    let indexer = Decrementing::new_specific_spatial_indexer(dims(4, 3, 2));

    let linear = indexer.coordinate_to_linear_index(coord(2, 1, 1)).unwrap();
    assert_eq!(linear, TestLinear::new(2 * 6 + 1 * 2 + 1));
    assert_eq!(indexer.linear_index_to_coordinate(linear).unwrap(), coord(2, 1, 1));

    assert_eq!(indexer.linear_index_to_coordinate(TestLinear::new(1)).unwrap(), coord(0, 0, 1));
    assert_eq!(indexer.linear_index_to_coordinate(TestLinear::new(2)).unwrap(), coord(0, 1, 0));
}

#[test]
fn every_linear_index_round_trips_in_every_order() {
    let dims = dims(4, 3, 2);
    let incrementing = Incrementing::new_specific_spatial_indexer(dims);
    let decrementing = Decrementing::new_specific_spatial_indexer(dims);

    for linear in 0..24u16 {
        let linear = TestLinear::new(linear);
        let c = incrementing.linear_index_to_coordinate(linear).unwrap();
        assert!(dims.contains_coordinate(c));
        assert_eq!(incrementing.coordinate_to_linear_index(c).unwrap(), linear);

        let c = decrementing.linear_index_to_coordinate(linear).unwrap();
        assert!(dims.contains_coordinate(c));
        assert_eq!(decrementing.coordinate_to_linear_index(c).unwrap(), linear);
    }
}

#[test]
fn checked_conversions_reject_out_of_bounds() {
    let indexer = Incrementing::new_specific_spatial_indexer(dims(4, 3, 2));
    assert!(matches!(
        indexer.coordinate_to_linear_index(coord(4, 0, 0)),
        Err(SpatialIndexerError::CoordinateOutOfBounds)
    ));
    assert!(matches!(
        indexer.linear_index_to_coordinate(TestLinear::new(24)),
        Err(SpatialIndexerError::LinearIndexOutOfBounds)
    ));
}

#[test]
fn indexer_kinds_convert_between_each_other() {
    let specific = Decrementing::new_specific_spatial_indexer(dims(4, 3, 2));
    let as_enum = specific.clone().to_specific_indexer_enum();
    assert_eq!(as_enum.get_writer_enum(), SpatialIndexWriterEnum::Decrementing);

    let generic = as_enum.into_generic_spatial_indexer();
    assert_eq!(generic.get_stride(), specific.get_stride());

    let back = Decrementing::try_from_generic_spatial_indexer(generic.clone()).unwrap();
    assert_eq!(back.get_stride(), specific.get_stride());
    assert!(matches!(
        Incrementing::try_from_generic_spatial_indexer(generic),
        Err(SpatialIndexerError::NonmatchingOrder { .. })
    ));
}

#[test]
fn spatial_values_serialize_as_bare_arrays() {
    assert_eq!(serde_json::to_string(&coord(1, 2, 3)).unwrap(), "[1,2,3]");
    let dims_json = serde_json::to_string(&dims(4, 3, 2)).unwrap();
    assert_eq!(dims_json, "[4,3,2]");
    assert_eq!(serde_json::from_str::<TestDims<u16>>(&dims_json).unwrap(), dims(4, 3, 2));
    assert!(serde_json::from_str::<TestDims<u16>>("[4,0,2]").is_err());
    assert!(serde_json::from_str::<TestCoord<u16>>("[1,2]").is_err());
}

#[test]
fn indexers_serialize_as_order_and_dimensions() {
    let specific = Decrementing::new_specific_spatial_indexer(dims(4, 3, 2));
    let json = serde_json::to_string(&specific).unwrap();
    assert_eq!(json, r#"{"order":1,"dimensions":[4,3,2]}"#);

    let back: Decrementing = serde_json::from_str(&json).unwrap();
    assert_eq!(back.get_stride(), specific.get_stride());

    let generic: TestIndexer<u16, SpatialIndexerOfGeneric> = serde_json::from_str(&json).unwrap();
    assert_eq!(serde_json::to_string(&generic).unwrap(), json);

    let as_enum: TestIndexer<u16, SpatialIndexerOfEnum> = serde_json::from_str(&json).unwrap();
    assert_eq!(as_enum.get_writer_enum(), SpatialIndexWriterEnum::Decrementing);
    assert_eq!(serde_json::to_string(&as_enum).unwrap(), json);

    assert!(serde_json::from_str::<Incrementing>(&json).is_err());
    assert!(serde_json::from_str::<Decrementing>(r#"{"order":1,"dimensions":[4,0,2]}"#).is_err());
    assert!(serde_json::from_str::<Decrementing>(r#"{"order":9,"dimensions":[4,3,2]}"#).is_err());
}
