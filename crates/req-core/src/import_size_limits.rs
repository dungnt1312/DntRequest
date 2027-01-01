//! Limits for files somebody else wrote. A few hundred bytes of YAML can stand for billions of
//! values (anchors that repeat anchors), so a file is walked once without keeping anything, and only
//! then read.

use crate::imported_collection::ImportedItem;
use anyhow::{Result, bail, ensure};
use serde::de::{DeserializeSeed, Deserializer, EnumAccess, Error, MapAccess, SeqAccess, VariantAccess, Visitor};
use serde_json::Value;
use std::cell::Cell;
use std::fmt;

/// An API description of 20 MB has less than a million.
const MAX_VALUES: usize = 3_000_000;
/// Text after anchors are written out.
const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;
/// Requests and folders of one import; each becomes a file.
const MAX_ITEMS: usize = 20_000;
const MAX_OPEN_BRACKETS: usize = 2_000;
const TOO_MANY: &str = "the file stands for more values than an import may have";

struct Counter<'c> {
    values: &'c Cell<usize>,
    text: &'c Cell<usize>,
}

impl Counter<'_> {
    fn count<E: Error>(&self, bytes: usize) -> Result<(), E> {
        self.values.set(self.values.get() + 1);
        self.text.set(self.text.get() + bytes);
        if self.is_over() { Err(E::custom(TOO_MANY)) } else { Ok(()) }
    }

    fn is_over(&self) -> bool {
        self.values.get() > MAX_VALUES || self.text.get() > MAX_TEXT_BYTES
    }

    fn again(&self) -> Self {
        Self { values: self.values, text: self.text }
    }
}

impl<'de> DeserializeSeed<'de> for Counter<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Counter<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any value")
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<(), E> {
        self.count(0)
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<(), E> {
        self.count(0)
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<(), E> {
        self.count(0)
    }

    fn visit_i128<E: Error>(self, _: i128) -> Result<(), E> {
        self.count(0)
    }

    fn visit_u128<E: Error>(self, _: u128) -> Result<(), E> {
        self.count(0)
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<(), E> {
        self.count(0)
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<(), E> {
        self.count(text.len())
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        self.count(0)
    }

    fn visit_none<E: Error>(self) -> Result<(), E> {
        self.count(0)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        self.count(0)?;
        while list.next_element_seed(self.again())?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        self.count(0)?;
        while map.next_key_seed(self.again())?.is_some() {
            map.next_value_seed(self.again())?;
        }
        Ok(())
    }

    /// `!tag value`
    fn visit_enum<A: EnumAccess<'de>>(self, tagged: A) -> Result<(), A::Error> {
        let ((), value) = tagged.variant_seed(self.again())?;
        value.newtype_variant_seed(self)
    }
}

/// Fails for a text that stands for too much. Any other fault is left to the reader that comes after,
/// which says where it is.
pub(crate) fn ensure_modest<'de, D: Deserializer<'de>>(document: D) -> Result<()> {
    let (values, text) = (Cell::new(0), Cell::new(0));
    let counter = Counter { values: &values, text: &text };
    let walked = counter.again().deserialize(document);
    if walked.is_err() && counter.is_over() {
        bail!(TOO_MANY);
    }
    Ok(())
}

/// The YAML library refuses deep nesting only after a scan whose time grows with the square of the
/// depth. Brackets inside texts count as well, which no real file has this many of without their ends.
pub(crate) fn ensure_shallow(text: &str) -> Result<()> {
    let mut depth = 0usize;
    for byte in text.bytes() {
        match byte {
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        ensure!(depth <= MAX_OPEN_BRACKETS, "the file is nested too deeply");
    }
    Ok(())
}

/// How much memory a value takes, roughly, in values.
pub(crate) fn weight(value: &Value) -> usize {
    1 + match value {
        Value::String(text) => text.len() / 32,
        Value::Array(list) => list.iter().map(weight).sum(),
        Value::Object(fields) => fields.values().map(weight).sum(),
        _ => 0,
    }
}

pub(crate) fn ensure_item_count(count: usize) -> Result<()> {
    ensure!(count <= MAX_ITEMS, "the import would make {count} requests and folders; at most {MAX_ITEMS} are possible");
    Ok(())
}

pub(crate) fn count_items(items: &[ImportedItem]) -> usize {
    items.iter().map(|item| 1 + if let ImportedItem::Folder { items, .. } = item { count_items(items) } else { 0 }).sum()
}

pub(crate) fn count_postman_items(items: &Value) -> usize {
    items.as_array().into_iter().flatten().map(|item| 1 + count_postman_items(&item["item"])).sum()
}
