// SPDX-License-Identifier: GPL-3.0-or-later
//! What a YAML text amounts to with its aliases written out.
//!
//! An alias (`*name`) repeats a whole part of the text, aliases in it
//! included: 100 kB can stand for more values than fit in memory. The parser
//! only limits how many aliases it follows, so this counts what they stand
//! for, without building it.

use serde::de::{
    DeserializeSeed, Deserializer, EnumAccess, Error, IgnoredAny, MapAccess, SeqAccess,
    VariantAccess, Visitor,
};
use std::fmt;

/// An error when `yaml` isn't valid or amounts to more than `max` bytes. A
/// value counts one byte and its text, so a text without aliases amounts to
/// about its own length.
pub fn check(yaml: &str, max: usize) -> Result<(), serde_norway::Error> {
    let mut left = max;
    Count(&mut left).deserialize(serde_norway::Deserializer::from_str(yaml))
}

/// Takes what it visits off the bytes left.
struct Count<'a>(&'a mut usize);

impl Count<'_> {
    fn take<E: Error>(&mut self, text: usize) -> Result<(), E> {
        *self.0 = self
            .0
            .checked_sub(text + 1)
            .ok_or_else(|| E::custom("too large with its aliases written out"))?;
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for Count<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, value: D) -> Result<(), D::Error> {
        value.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Count<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any YAML value")
    }

    fn visit_unit<E: Error>(mut self) -> Result<(), E> {
        self.take(0)
    }

    fn visit_bool<E: Error>(mut self, _: bool) -> Result<(), E> {
        self.take(0)
    }

    fn visit_i64<E: Error>(mut self, _: i64) -> Result<(), E> {
        self.take(0)
    }

    fn visit_u64<E: Error>(mut self, _: u64) -> Result<(), E> {
        self.take(0)
    }

    fn visit_f64<E: Error>(mut self, _: f64) -> Result<(), E> {
        self.take(0)
    }

    fn visit_str<E: Error>(mut self, s: &str) -> Result<(), E> {
        self.take(s.len())
    }

    fn visit_seq<A: SeqAccess<'de>>(mut self, mut items: A) -> Result<(), A::Error> {
        self.take(0)?;
        while items.next_element_seed(Count(self.0))?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut entries: A) -> Result<(), A::Error> {
        self.take(0)?;
        while entries.next_key_seed(Count(self.0))?.is_some() {
            entries.next_value_seed(Count(self.0))?;
        }
        Ok(())
    }

    /// A value with a tag (`!name value`).
    fn visit_enum<A: EnumAccess<'de>>(self, tagged: A) -> Result<(), A::Error> {
        let (_, value) = tagged.variant::<IgnoredAny>()?;
        value.newtype_variant_seed(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_value_counts() {
        let all = "{a: 1, b: -1, c: 1.5, d: true, e: null, f: text, g: [x, [y]], h: !tag {i: j}}";
        let size = 1 + 8 * 2 + 5 + 5 + (1 + 2 + 1 + 2) + (1 + 2 + 2);
        assert!(check(all, size).is_ok());
        assert!(check(all, size - 1).is_err());
    }

    #[test]
    fn an_alias_counts_every_time_and_with_the_aliases_in_it() {
        assert!(check("[&a [1, 1], *a, *a]", 10).is_ok());
        assert!(check("[&a [1, 1], *a, *a]", 9).is_err());

        // 100 x 100 x 100 values: too few aliases for the parser's own limit.
        let list = |item: &str| vec![item; 100].join(", ");
        let nested = format!(
            "- &a [{}]\n- &b [{}]\n- [{}]",
            list("ha"),
            list("*a"),
            list("*b")
        );
        let err = check(&nested, 1024 * 1024).unwrap_err().to_string();
        assert!(err.contains("aliases"), "{err}");
        assert!(check("&a [1, *a]", 1024 * 1024).is_err(), "contains itself");
    }

    #[test]
    fn what_the_parser_refuses_is_refused() {
        for yaml in ["", "[1", "a: 1\n--- \nb: 2\n", "a: *nowhere"] {
            assert!(check(yaml, 1024).is_err(), "{yaml:?}");
        }
    }
}
