use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Explicit update semantics for MCP write inputs:
/// - `Absent`: field was omitted, leave the backend value unchanged.
/// - `Null`: field was explicitly `null`, clear it where the backend supports clearing.
/// - `Value(T)`: set the backend field to this value.
///
/// With `#[serde(default, skip_serializing_if = "Patch::is_absent")]` on a
/// struct field, absent fields disappear from serialized request bodies while
/// explicit nulls serialize as JSON `null`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Patch<T> {
    #[default]
    Absent,
    Null,
    Value(T),
}

impl<T> Patch<T> {
    pub fn absent() -> Self {
        Patch::Absent
    }

    pub fn null() -> Self {
        Patch::Null
    }

    pub fn value(value: T) -> Self {
        Patch::Value(value)
    }

    pub fn is_absent(&self) -> bool {
        matches!(self, Patch::Absent)
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Patch::Null)
    }

    pub fn value_ref(&self) -> Option<&T> {
        match self {
            Patch::Value(value) => Some(value),
            _ => None,
        }
    }

    pub fn into_value(self) -> Option<T> {
        match self {
            Patch::Value(value) => Some(value),
            _ => None,
        }
    }

    /// Convert a `Patch<Option<T>>`-like value when only the inner option is needed.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Patch<U> {
        match self {
            Patch::Absent => Patch::Absent,
            Patch::Null => Patch::Null,
            Patch::Value(value) => Patch::Value(f(value)),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Patch<T> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // Absent keys are handled by `#[serde(default)]`; when present, JSON null
        // becomes `Null` and any other value becomes `Value`.
        Option::<T>::deserialize(deserializer).map(|value| match value {
            Some(value) => Patch::Value(value),
            None => Patch::Null,
        })
    }
}

impl<T: Serialize> Serialize for Patch<T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            // Callers should pair this with `skip_serializing_if = "Patch::is_absent"`.
            // If serialized standalone, an absent patch is represented as null.
            Patch::Absent | Patch::Null => serializer.serialize_none(),
            Patch::Value(value) => value.serialize(serializer),
        }
    }
}

impl<T: JsonSchema> JsonSchema for Patch<T> {
    fn schema_name() -> Cow<'static, str> {
        Cow::Owned(format!("Nullable{}", T::schema_name()))
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        // Optional/nullable field: value or explicit null.
        Option::<T>::json_schema(generator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct Update {
        required_abs: String,
        #[serde(default, skip_serializing_if = "Patch::is_absent")]
        name: Patch<String>,
        #[serde(default, skip_serializing_if = "Patch::is_absent")]
        notes: Patch<String>,
        #[serde(default, skip_serializing_if = "Patch::is_absent")]
        price: Patch<i64>,
    }

    fn base() -> Update {
        Update {
            required_abs: "fixed".to_string(),
            name: Patch::Absent,
            notes: Patch::Absent,
            price: Patch::Absent,
        }
    }

    #[test]
    fn absent_fields_are_omitted_from_serialized_output() {
        let json = serde_json::to_value(base()).unwrap();
        assert_eq!(json, serde_json::json!({ "required_abs": "fixed" }));
    }

    #[test]
    fn null_serializes_as_null_and_value_serializes_as_value() {
        let update = Update {
            name: Patch::Null,
            notes: Patch::Value("cleared or set".to_string()),
            price: Patch::Value(42),
            ..base()
        };
        let json = serde_json::to_value(update).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "required_abs": "fixed",
                "name": null,
                "notes": "cleared or set",
                "price": 42
            })
        );
    }

    #[test]
    fn deserializes_absent_null_and_value_distinctly() {
        let absent: Update =
            serde_json::from_value(serde_json::json!({"required_abs": "x"})).unwrap();
        assert_eq!(absent.name, Patch::Absent);
        assert_eq!(absent.notes, Patch::Absent);
        assert_eq!(absent.price, Patch::Absent);

        let nulls: Update =
            serde_json::from_value(serde_json::json!({"required_abs": "x", "name": null})).unwrap();
        assert_eq!(nulls.name, Patch::Null);
        assert_eq!(nulls.notes, Patch::Absent);

        let values: Update = serde_json::from_value(serde_json::json!({
            "required_abs": "x",
            "notes": "hello",
            "price": 7
        }))
        .unwrap();
        assert_eq!(values.notes, Patch::Value("hello".to_string()));
        assert_eq!(values.price, Patch::Value(7));
        assert_eq!(values.name, Patch::Absent);
    }

    #[test]
    fn helpers_and_map_preserve_semantics() {
        assert!(Patch::<i64>::default().is_absent());
        assert!(Patch::<i64>::null().is_null());
        let mapped = Patch::Value(2).map(|v| v * 3);
        assert_eq!(mapped.value_ref(), Some(&6));
        assert_eq!(mapped.into_value(), Some(6));
        assert_eq!(Patch::<i64>::Null.into_value(), None);
        assert_eq!(Patch::<i64>::Absent.into_value(), None);
    }
}
