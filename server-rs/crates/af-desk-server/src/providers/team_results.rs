use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MemberResult {
    Pending,
    Processing,
    Settled,
    Stopped,
}

#[derive(Default)]
pub(crate) struct TeamResultLedger {
    members: BTreeMap<String, MemberResult>,
}

impl TeamResultLedger {
    pub(crate) fn started(&mut self, id: &str) {
        self.members
            .entry(id.to_string())
            .or_insert(MemberResult::Pending);
    }

    pub(crate) fn finished(&mut self, id: &str) {
        match self.members.get_mut(id) {
            Some(result @ MemberResult::Pending) => *result = MemberResult::Processing,
            Some(MemberResult::Stopped) => {
                self.members.remove(id);
            }
            Some(MemberResult::Processing | MemberResult::Settled) | None => {}
        }
    }

    pub(crate) fn stopped(&mut self, id: &str) {
        match self.members.get_mut(id) {
            Some(result @ MemberResult::Pending) => *result = MemberResult::Stopped,
            Some(MemberResult::Processing) => {
                self.members.remove(id);
            }
            Some(MemberResult::Settled | MemberResult::Stopped) | None => {}
        }
    }

    pub(crate) fn settled(&mut self, id: &str) {
        if let Some(result @ (MemberResult::Pending | MemberResult::Processing)) =
            self.members.get_mut(id)
        {
            *result = MemberResult::Settled;
        }
    }

    pub(crate) fn follow_up_answered(&mut self) {
        for result in self.members.values_mut() {
            if *result == MemberResult::Processing {
                *result = MemberResult::Settled;
            }
        }
    }

    pub(crate) fn has_missing(&self) -> bool {
        self.members
            .values()
            .any(|result| matches!(result, MemberResult::Pending | MemberResult::Processing))
    }
}
