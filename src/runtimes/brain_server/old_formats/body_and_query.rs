//! Reads a payload of which some fields are in the json body, and others in the URL query

use core::fmt;
use core::marker::PhantomData;
use crate::feagi_interop::transport::rest::server::server_basis::UrlEncodedString;
use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, Error, MapAccess, Visitor};

/// None if either can't be read, the payload lacks a field, or both have the same one
pub(super) fn decode<Payload: DeserializeOwned>(body: &[u8], query: UrlEncodedString<'_>) -> Option<Payload> {
    let mut body = serde_json::Deserializer::from_slice(body);
    let payload = Payload::deserialize(BodyAndQuery {
        body: &mut body,
        query: query.0,
    })
    .ok()?;
    body.end().ok()?;
    Some(payload)
}

struct BodyAndQuery<'q, Body> {
    body: Body,
    query: &'q str,
}

impl<'de, Body: Deserializer<'de>> Deserializer<'de> for BodyAndQuery<'_, Body> {
    type Error = Body::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        let query = self.query;
        self.body.deserialize_map(QueryFirst { visitor, query })
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct newtype_struct seq
        tuple tuple_struct map struct enum identifier ignored_any
    }
}

/// Shows a visitor the fields of the query, then those of the body
struct QueryFirst<'q, V> {
    visitor: V,
    query: &'q str,
}

impl<'de, V: Visitor<'de>> Visitor<'de> for QueryFirst<'_, V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.visitor.expecting(formatter)
    }

    fn visit_map<Fields: MapAccess<'de>>(self, body: Fields) -> Result<Self::Value, Fields::Error> {
        self.visitor.visit_map(QueryThenBody {
            query: self.query.split('&').filter(|field| !field.is_empty()),
            value: None,
            body,
        })
    }
}

struct QueryThenBody<Query, Fields> {
    query: Query,
    /// Of the field of the query whose name was read last
    value: Option<String>,
    body: Fields,
}

impl<'de, 'q, Query: Iterator<Item = &'q str>, Fields: MapAccess<'de>> MapAccess<'de> for QueryThenBody<Query, Fields> {
    type Error = Fields::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error> {
        let Some(field) = self.query.next() else {
            return self.body.next_key_seed(seed);
        };
        let (name, value) = field.split_once('=').unwrap_or((field, ""));
        self.value = Some(decoded(value)?);
        seed.deserialize(QueryText::new(decoded(name)?)).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Self::Error> {
        match self.value.take() {
            Some(value) => seed.deserialize(QueryText::new(value)),
            None => self.body.next_value_seed(seed),
        }
    }
}

/// A name or a value of the query. A field that is a number, or true or false, is read as one. If a payload is flattened the kind of its
/// fields isn't known, so there they are all texts
struct QueryText<E> {
    text: String,
    error: PhantomData<E>,
}

impl<E> QueryText<E> {
    fn new(text: String) -> Self {
        Self { text, error: PhantomData }
    }
}

/// Reads the text as what the field is
macro_rules! parse_text {
    ($($deserialize:ident $visit:ident)*) => {
        $(fn $deserialize<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, E> {
            visitor.$visit(self.text.parse().map_err(E::custom)?)
        })*
    };
}

impl<'de, E: Error> Deserializer<'de> for QueryText<E> {
    type Error = E;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, E> {
        visitor.visit_string(self.text)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, E> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, E> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(self, _name: &'static str, _variants: &'static [&'static str], visitor: V) -> Result<V::Value, E> {
        visitor.visit_enum(serde::de::value::StringDeserializer::new(self.text))
    }

    parse_text! {
        deserialize_bool visit_bool
        deserialize_i8 visit_i8 deserialize_i16 visit_i16 deserialize_i32 visit_i32 deserialize_i64 visit_i64
        deserialize_u8 visit_u8 deserialize_u16 visit_u16 deserialize_u32 visit_u32 deserialize_u64 visit_u64
        deserialize_f32 visit_f32 deserialize_f64 visit_f64
    }

    serde::forward_to_deserialize_any! {
        i128 u128 char str string bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

fn decoded<E: Error>(text: &str) -> Result<String, E> {
    let characters = UrlEncodedString(text).chars();
    characters
        .map(|character| character.map(|character| character.into_char()).map_err(E::custom))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize, Debug, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct Place {
        region: String,
        x: i32,
        share: Option<f32>,
        is_new: Option<bool>,
        mode: Option<Mode>,
    }

    #[derive(serde::Deserialize, Debug, PartialEq)]
    #[serde(rename_all = "snake_case")]
    enum Mode {
        RewireAll,
    }

    #[test]
    fn a_field_is_read_the_same_from_either_place() {
        let read = |query, body: &str| decode::<Place>(body.as_bytes(), UrlEncodedString(query));
        let expected = Place {
            region: "a b".into(),
            x: -5,
            share: Some(0.5),
            is_new: Some(true),
            mode: Some(Mode::RewireAll),
        };
        let all_in_query = "region=a%20b&x=-5&share=0.5&is_new=true&mode=rewire_all";
        assert_eq!(read(all_in_query, "{}").as_ref(), Some(&expected));
        let rest = r#"{"x": -5, "share": 0.5, "is_new": true, "mode": "rewire_all"}"#;
        assert_eq!(read("region=a+b", rest).as_ref(), Some(&expected));
        // Not of the kind of the field, not a field, twice, left out, and a body that isn't an object or goes on
        for (query, body) in [
            ("x=five", r#"{"region": "a"}"#),
            ("x=1.5", r#"{"region": "a"}"#),
            ("x=1&is_new=1", r#"{"region": "a"}"#),
            ("x=1&y=2", r#"{"region": "a"}"#),
            ("x=1", r#"{"region": "a", "x": 1}"#),
            ("x=1&x=1", r#"{"region": "a"}"#),
            ("x=1", "{}"),
            ("x=1", "[]"),
            ("x=1", r#"{"region": "a"} {}"#),
        ] {
            assert_eq!(read(query, body), None, "{query} {body}");
        }
    }
}
