use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeMap;

pub type Set<D> = Box<dyn FnOnce(&mut D) + Send>;

pub trait Parts: Clone + Default + PartialEq + Sample + Send + 'static {
    const NAMES: &'static [&'static str];
    fn read(&mut self, name: &str, value: Value) -> Option<Result<Option<Set<Self>>, String>>;
    fn copy(&mut self, name: &str, from: &Self);
}

pub trait Sample { fn sample() -> Self; }

macro_rules! samples { ($($t:ty = $v:expr),* $(,)?) => { $(impl Sample for $t { fn sample() -> Self { $v } })* } }
samples!(bool = true, u8 = 7, u16 = 42, u32 = 42, u64 = 42, usize = 3, i8 = -7, i16 = -42, i32 = -42, i64 = -42, f32 = 0.5, f64 = 0.5, String = "Sample text".into(), Value = serde_json::json!({ "sample": true }));

impl<T: Sample> Sample for Option<T> { fn sample() -> Self { Some(T::sample()) } }
impl<T: Sample> Sample for Vec<T> { fn sample() -> Self { (0..3).map(|_| T::sample()).collect() } }
impl<T: Sample> Sample for BTreeMap<String, T> { fn sample() -> Self { ["first", "second"].map(|k| (k.into(), T::sample())).into() } }
impl<A: Sample, B: Sample> Sample for (A, B) { fn sample() -> Self { (A::sample(), B::sample()) } }

pub fn part<D: 'static, T: DeserializeOwned + Clone + PartialEq + Send + 'static>(name: &str, value: Value, known: &mut D, field: fn(&mut D) -> &mut T) -> Result<Option<Set<D>>, String> {
    let read: T = serde_json::from_value(value).map_err(|e| format!("{name}: {e}"))?;
    let known = field(known);
    if *known == read { return Ok(None) }
    known.clone_from(&read);
    Ok(Some(Box::new(move |d| *field(d) = read)))
}

#[doc(hidden)]
#[macro_export]
macro_rules! called { ($field:ident) => { stringify!($field) }; ($field:ident $called:literal) => { $called } }

#[macro_export]
macro_rules! data {
    () => {};
    (pub parts $name:ident { $($field:ident $(= $called:literal)?: $t:ty $(=> $ready:path)?),* $(,)? } $($rest:tt)*) => {
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name { $(pub $field: $t),* }
        impl $crate::Sample for $name { fn sample() -> Self { Self { $($field: $crate::Sample::sample()),* } } }
        impl $crate::Parts for $name {
            const NAMES: &'static [&'static str] = &[$($crate::called!($field $($called)?)),*];
            fn read(&mut self, name: &str, value: $crate::Value) -> Option<Result<Option<$crate::Set<Self>>, String>> {
                match name { $($crate::called!($field $($called)?) => { $(let value = $ready(value);)? Some($crate::part(name, value, self, |d: &mut Self| &mut d.$field)) })* _ => None }
            }
            fn copy(&mut self, name: &str, from: &Self) { match name { $($crate::called!($field $($called)?) => self.$field.clone_from(&from.$field),)* _ => {} } }
        }
        $crate::data!($($rest)*);
    };
    (pub struct $name:ident { $($(#[$note:meta])* $field:ident: $t:ty),* $(,)? } $($rest:tt)*) => {
        #[derive(Clone, Debug, Default, PartialEq, $crate::serde::Deserialize, $crate::serde::Serialize)]
        #[serde(crate = "source::serde", default, rename_all = "camelCase")]
        pub struct $name { $($(#[$note])* pub $field: $t),* }
        impl $crate::Sample for $name { fn sample() -> Self { Self { $($field: $crate::Sample::sample()),* } } }
        $crate::data!($($rest)*);
    };
    (pub enum $name:ident { $first:ident $(, $more:ident)* $(,)? } $($rest:tt)*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, $crate::serde::Deserialize, $crate::serde::Serialize)]
        #[serde(crate = "source::serde", rename_all = "camelCase")]
        pub enum $name { #[default] $first $(, $more)* }
        impl $crate::Sample for $name { fn sample() -> Self { Self::$first } }
        $crate::data!($($rest)*);
    };
}
