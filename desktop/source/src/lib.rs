extern crate self as source;

mod data;
mod link;

pub use data::{Parts, Sample, Set, part};
pub use link::{Fake, Link, Order, Reply, Source, Update, pretend, pretends, still};
pub use serde;
pub use serde_json;
pub use serde_json::{Value, from_value, json};

pub struct Live<D> { pub data: D, pub up: bool, pub trouble: Option<String> }

impl<D: Default> Default for Live<D> { fn default() -> Self { Self { data: D::default(), up: false, trouble: None } } }

impl<D> Live<D> {
    pub fn take(&mut self, update: Update<D>) {
        match update {
            Update::Up => self.up = true,
            Update::Down => self.up = false,
            Update::Set(all) => { self.trouble = None; for set in all { set(&mut self.data) } }
            Update::Bad(why) => self.trouble = Some(why),
        }
    }
}
