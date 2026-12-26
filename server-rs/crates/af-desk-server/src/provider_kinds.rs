/// Whether a turn runs with session-level or bot-level isolation flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsolationScope {
    Session,
    Bot,
    AfWorker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountProviderKind<'a> {
    Absent,
    Known(&'a str),
    Unreadable,
}
