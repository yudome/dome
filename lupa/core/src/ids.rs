use std::fmt;

macro_rules! id_type {
    ($name:ident, $repr:ty) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub $repr);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

id_type!(AgentId, u16);
id_type!(ElementId, u32);
id_type!(SeatId, u16);

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_display_and_hash() {
        let agent = AgentId(7);
        let element = ElementId(70000);
        let seat = SeatId(2);
        assert_eq!(agent.to_string(), "7");
        assert_eq!(element.to_string(), "70000");
        assert_eq!(seat.to_string(), "2");
        assert_eq!(std::mem::size_of::<AgentId>(), 2);
        assert_eq!(std::mem::size_of::<ElementId>(), 4);
        assert_eq!(std::mem::size_of::<SeatId>(), 2);

        let mut seen = HashSet::new();
        assert!(seen.insert(agent));
        assert!(!seen.insert(AgentId(7)));
        assert!(seen.insert(AgentId(8)));
        assert!(AgentId(1) < AgentId(2));
    }
}
