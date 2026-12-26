//! Writes an area as its message does, with one more block inside its `properties`
//!
//! Serde writes a struct with a flattened field as a map, which is refused here. The area message must have no such field

use serde::Serialize;
use serde::ser::{Error, Impossible, SerializeStruct, Serializer};

const PROPERTIES: &str = "properties";
const NOT_AN_AREA: &str = "only an area has properties to add to";

/// Passes a struct on to `serializer`, and `block` with what the struct has in its `properties`
pub(super) struct InProperties<S, Block> {
    pub(super) serializer: S,
    pub(super) block: Block,
}

/// The fields of the struct, on their way
pub(super) struct AreaFields<Fields, Block> {
    fields: Fields,
    block: Block,
}

#[derive(Serialize)]
struct Extended<'a, Held: Serialize + ?Sized, Block: Serialize> {
    #[serde(flatten)]
    held: &'a Held,
    #[serde(flatten)]
    block: &'a Block,
}

impl<Fields: SerializeStruct, Block: Serialize> SerializeStruct for AreaFields<Fields, Block> {
    type Ok = Fields::Ok;
    type Error = Fields::Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, value: &T) -> Result<(), Self::Error> {
        if key == PROPERTIES {
            let extended = Extended {
                held: value,
                block: &self.block,
            };
            return self.fields.serialize_field(key, &extended);
        }
        self.fields.serialize_field(key, value)
    }

    fn skip_field(&mut self, key: &'static str) -> Result<(), Self::Error> {
        self.fields.skip_field(key)
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.fields.end()
    }
}

/// What is no struct has no `properties`
macro_rules! refused {
    ($($method:ident($($argument:ty),*) -> $given:ty;)+) => {
        $(fn $method(self $(, _: $argument)*) -> Result<$given, S::Error> {
            Err(S::Error::custom(NOT_AN_AREA))
        })+
    };
}

impl<S: Serializer, Block: Serialize> Serializer for InProperties<S, Block> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = Impossible<S::Ok, S::Error>;
    type SerializeTuple = Impossible<S::Ok, S::Error>;
    type SerializeTupleStruct = Impossible<S::Ok, S::Error>;
    type SerializeTupleVariant = Impossible<S::Ok, S::Error>;
    type SerializeMap = Impossible<S::Ok, S::Error>;
    type SerializeStruct = AreaFields<S::SerializeStruct, Block>;
    type SerializeStructVariant = Impossible<S::Ok, S::Error>;

    fn serialize_struct(self, name: &'static str, length: usize) -> Result<Self::SerializeStruct, S::Error> {
        let fields = self.serializer.serialize_struct(name, length)?;
        Ok(AreaFields { fields, block: self.block })
    }

    refused! {
        serialize_bool(bool) -> S::Ok;
        serialize_i8(i8) -> S::Ok;
        serialize_i16(i16) -> S::Ok;
        serialize_i32(i32) -> S::Ok;
        serialize_i64(i64) -> S::Ok;
        serialize_u8(u8) -> S::Ok;
        serialize_u16(u16) -> S::Ok;
        serialize_u32(u32) -> S::Ok;
        serialize_u64(u64) -> S::Ok;
        serialize_f32(f32) -> S::Ok;
        serialize_f64(f64) -> S::Ok;
        serialize_char(char) -> S::Ok;
        serialize_str(&str) -> S::Ok;
        serialize_bytes(&[u8]) -> S::Ok;
        serialize_none() -> S::Ok;
        serialize_unit() -> S::Ok;
        serialize_unit_struct(&'static str) -> S::Ok;
        serialize_unit_variant(&'static str, u32, &'static str) -> S::Ok;
        serialize_seq(Option<usize>) -> Self::SerializeSeq;
        serialize_tuple(usize) -> Self::SerializeTuple;
        serialize_tuple_struct(&'static str, usize) -> Self::SerializeTupleStruct;
        serialize_tuple_variant(&'static str, u32, &'static str, usize) -> Self::SerializeTupleVariant;
        serialize_map(Option<usize>) -> Self::SerializeMap;
        serialize_struct_variant(&'static str, u32, &'static str, usize) -> Self::SerializeStructVariant;
    }

    fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<S::Ok, S::Error> {
        Err(S::Error::custom(NOT_AN_AREA))
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, _: &T) -> Result<S::Ok, S::Error> {
        Err(S::Error::custom(NOT_AN_AREA))
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(self, _: &'static str, _: u32, _: &'static str, _: &T) -> Result<S::Ok, S::Error> {
        Err(S::Error::custom(NOT_AN_AREA))
    }
}
