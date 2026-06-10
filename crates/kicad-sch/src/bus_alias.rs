//! `BUS_ALIAS` (`eeschema/bus_alias.h`).

/// `BUS_ALIAS` — a named shorthand for a set of bus members.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BusAlias {
    /// `m_name` (stored trimmed of surrounding whitespace).
    pub name: String,
    /// `m_members` (each stored trimmed; empty members dropped).
    pub members: Vec<String>,
}

impl BusAlias {
    /// `BUS_ALIAS::SetName` (`bus_alias.h:45`) — strips both ends.
    pub fn set_name(&mut self, name: &str) {
        self.name = name.trim().to_owned();
    }

    /// `BUS_ALIAS::AddMember` (`bus_alias.h:62`) — trims; empty members are
    /// not added.
    pub fn add_member(&mut self, member: &str) {
        let trimmed = member.trim();

        if !trimmed.is_empty() {
            self.members.push(trimmed.to_owned());
        }
    }

    /// `BUS_ALIAS::SetMembers` (`bus_alias.h:48`).
    pub fn set_members<'a>(&mut self, members: impl IntoIterator<Item = &'a str>) {
        self.members.clear();

        for member in members {
            self.add_member(member);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whitespace handling mirrored from `bus_alias.h` (see also
    /// `qa/tests/eeschema/test_bus_alias_whitespace.cpp`).
    #[test]
    fn whitespace_is_trimmed() {
        let mut alias = BusAlias::default();
        alias.set_name("  MEM  ");
        assert_eq!(alias.name, "MEM");

        alias.set_members(["  A0 ", "A1", "   ", ""]);
        assert_eq!(alias.members, vec!["A0".to_owned(), "A1".to_owned()]);

        alias.add_member(" A2\t");
        assert_eq!(alias.members.last().unwrap(), "A2");
        alias.add_member("  ");
        assert_eq!(alias.members.len(), 3);
    }
}
