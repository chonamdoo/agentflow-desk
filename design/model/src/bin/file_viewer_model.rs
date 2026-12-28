use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const AUTH_ROOT: i32 = 0;
const APP_ORIGIN: i32 = 2;
const SANDBOX_ORIGIN: i32 = 1;
const ACTION_READ: i32 = 0;
const ACTION_EXPORT: i32 = 1;
const ACTION_FOR_SEND: i32 = 2;
const ACTION_OPEN: i32 = 3;

const F1_FIELDS: [&str; 14] = [
    "phase",
    "listed",
    "published",
    "pinned_root",
    "fs_root",
    "fs_ancestor_safe",
    "fs_is_symlink",
    "fs_is_regular",
    "fs_nlink",
    "fs_id_now",
    "fs_protected",
    "fs_permitted",
    "id_at_copy",
    "nlink_at_copy",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF1 {
    phase: i32,
    listed: i32,
    published: i32,
    pinned_root: i32,
    fs_root: i32,
    fs_ancestor_safe: i32,
    fs_is_symlink: i32,
    fs_is_regular: i32,
    fs_nlink: i32,
    fs_id_now: i32,
    fs_protected: i32,
    fs_permitted: i32,
    id_at_copy: i32,
    id_after_copy: i32,
    nlink_at_copy: i32,
    nlink_at_recheck: i32,
    ancestor_at_copy: i32,
    ancestor_at_recheck: i32,
    symlink_at_copy: i32,
    symlink_at_recheck: i32,
    regular_at_copy: i32,
    regular_at_recheck: i32,
    protected_at_copy: i32,
    protected_at_recheck: i32,
    swapped: i32,
    arr: [i32; 14],
}

impl AsRef<[i32]> for StateF1 {
    fn as_ref(&self) -> &[i32] {
        &self.arr
    }
}

impl StateF1 {
    fn sync(mut self) -> Self {
        self.arr = [
            self.phase,
            self.listed,
            self.published,
            self.pinned_root,
            self.fs_root,
            self.fs_ancestor_safe,
            self.fs_is_symlink,
            self.fs_is_regular,
            self.fs_nlink,
            self.fs_id_now,
            self.fs_protected,
            self.fs_permitted,
            self.id_at_copy,
            self.nlink_at_copy,
        ];
        self
    }
}

#[derive(Clone, Copy, Default)]
struct CfgF1 {
    skip_ancestor_check: bool,
    nlink_le_one: bool,
    drop_secret_filter: bool,
}

fn init_f1() -> StateF1 {
    StateF1 {
        phase: 0,
        listed: 0,
        published: 0,
        pinned_root: -1,
        fs_root: AUTH_ROOT,
        fs_ancestor_safe: 1,
        fs_is_symlink: 0,
        fs_is_regular: 1,
        fs_nlink: 1,
        fs_id_now: 0,
        fs_protected: 0,
        fs_permitted: 1,
        id_at_copy: -1,
        id_after_copy: -1,
        nlink_at_copy: -1,
        nlink_at_recheck: -1,
        ancestor_at_copy: -1,
        ancestor_at_recheck: -1,
        symlink_at_copy: -1,
        symlink_at_recheck: -1,
        regular_at_copy: -1,
        regular_at_recheck: -1,
        protected_at_copy: -1,
        protected_at_recheck: -1,
        swapped: 0,
        arr: [0; 14],
    }
    .sync()
}

fn check_f1(s: &StateF1) -> Option<&'static str> {
    if s.listed == 1 && !(s.fs_permitted == 1 && s.fs_protected == 0) {
        return Some("F1 보호되었거나 비허용 항목이 목록에 노출되었다");
    }
    if s.published == 1 {
        let ok = s.pinned_root == AUTH_ROOT
            && s.ancestor_at_copy == 1
            && s.ancestor_at_recheck == 1
            && s.symlink_at_copy == 0
            && s.symlink_at_recheck == 0
            && s.regular_at_copy == 1
            && s.regular_at_recheck == 1
            && s.nlink_at_copy == 1
            && s.nlink_at_recheck == 1
            && s.id_at_copy == s.id_after_copy
            && s.protected_at_copy == 0
            && s.protected_at_recheck == 0;
        if !ok {
            return Some("F1 경로 고정·링크 수·식별자·비밀 필터 조건을 어기고 공개했다");
        }
    }
    None
}

fn push_fs_races(s: &StateF1, stage: &str, out: &mut Vec<Step<StateF1>>) {
    if s.swapped == 0 {
        let mut sw = *s;
        sw.swapped = 1;
        sw.fs_ancestor_safe = 0;
        out.push(Step {
            label: format!("env:SwapParent_{stage}"),
            kind: StepKind::Env,
            target: Outcome::State(sw.sync()),
        });
        let mut rp = *s;
        rp.swapped = 1;
        rp.fs_id_now = 1;
        out.push(Step {
            label: format!("env:Replace_{stage}"),
            kind: StepKind::Env,
            target: Outcome::State(rp.sync()),
        });
        let mut hl = *s;
        hl.swapped = 1;
        hl.fs_nlink = 2;
        out.push(Step {
            label: format!("env:Hardlink_{stage}"),
            kind: StepKind::Env,
            target: Outcome::State(hl.sync()),
        });
    }
}

fn trans_f1(s: &StateF1, c: &CfgF1, reach: &mut Reach) -> Vec<Step<StateF1>> {
    let mut out = Vec::new();
    if let Some(msg) = check_f1(s) {
        out.push(Step {
            label: "oracle:F1".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }

    match s.phase {
        0 => {
            for root in 0..=1 {
                for anc in 0..=1 {
                    for sym in 0..=1 {
                        for reg in 0..=1 {
                            for nlink in 0..=2 {
                                for prot in 0..=1 {
                                    for perm in 0..=1 {
                                        let mut nx = *s;
                                        nx.phase = 1;
                                        nx.fs_root = root;
                                        nx.fs_ancestor_safe = anc;
                                        nx.fs_is_symlink = sym;
                                        nx.fs_is_regular = reg;
                                        nx.fs_nlink = nlink;
                                        nx.fs_protected = prot;
                                        nx.fs_permitted = perm;
                                        out.push(Step {
                                            label: format!(
                                                "env:init root={root} anc={anc} sym={sym} reg={reg} nlink={nlink} prot={prot} perm={perm}"
                                            ),
                                            kind: StepKind::Env,
                                            target: Outcome::State(nx.sync()),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        1 => {
            let allow_list = s.fs_permitted == 1 && (c.drop_secret_filter || s.fs_protected == 0);
            let mut nx = *s;
            if allow_list {
                nx.listed = 1;
                nx.phase = 2;
                reach.list += 1;
                out.push(Step {
                    label: "List:allow".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            } else {
                nx.phase = 7;
                out.push(Step {
                    label: "List:deny".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            }
        }
        2 => {
            let mut nx = *s;
            nx.pinned_root = s.fs_root;
            if s.fs_root != AUTH_ROOT {
                nx.phase = 7;
                out.push(Step {
                    label: "Pin:reject_root".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            } else if !c.skip_ancestor_check && s.fs_ancestor_safe == 0 {
                nx.phase = 7;
                reach.reject_swap += 1;
                out.push(Step {
                    label: "Pin:reject_ancestor".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            } else {
                nx.phase = 3;
                reach.pin += 1;
                out.push(Step {
                    label: "Pin:ok".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            }
        }
        3 => {
            push_fs_races(s, "Inspect", &mut out);
            let nlink_ok = if c.nlink_le_one {
                s.fs_nlink <= 1
            } else {
                s.fs_nlink == 1
            };
            let prot_ok = c.drop_secret_filter || s.fs_protected == 0;
            let anc_ok = c.skip_ancestor_check || s.fs_ancestor_safe == 1;
            let mut nx = *s;
            if s.fs_is_symlink == 0 && s.fs_is_regular == 1 && nlink_ok && prot_ok && anc_ok {
                nx.phase = 4;
                reach.inspect += 1;
                out.push(Step {
                    label: "Inspect:ok".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            } else {
                nx.phase = 7;
                out.push(Step {
                    label: "Inspect:reject".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            }
        }
        4 => {
            push_fs_races(s, "Copy", &mut out);
            let mut nx = *s;
            nx.phase = 5;
            nx.id_at_copy = s.fs_id_now;
            nx.nlink_at_copy = s.fs_nlink;
            nx.ancestor_at_copy = s.fs_ancestor_safe;
            nx.symlink_at_copy = s.fs_is_symlink;
            nx.regular_at_copy = s.fs_is_regular;
            nx.protected_at_copy = s.fs_protected;
            reach.copy += 1;
            out.push(Step {
                label: "Copy:snapshot".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
        5 => {
            push_fs_races(s, "Recheck", &mut out);
            let mut nx = *s;
            nx.id_after_copy = s.fs_id_now;
            nx.nlink_at_recheck = s.fs_nlink;
            nx.ancestor_at_recheck = s.fs_ancestor_safe;
            nx.symlink_at_recheck = s.fs_is_symlink;
            nx.regular_at_recheck = s.fs_is_regular;
            nx.protected_at_recheck = s.fs_protected;
            let anc_ok = c.skip_ancestor_check || s.fs_ancestor_safe == 1;
            let nlink_ok = if c.nlink_le_one {
                s.fs_nlink <= 1
            } else {
                s.fs_nlink == 1
            };
            let id_ok = s.id_at_copy == s.fs_id_now;
            let prot_ok = c.drop_secret_filter || s.fs_protected == 0;
            if s.pinned_root == AUTH_ROOT
                && anc_ok
                && s.fs_is_symlink == 0
                && s.fs_is_regular == 1
                && nlink_ok
                && id_ok
                && prot_ok
            {
                nx.phase = 6;
                nx.published = 1;
                reach.recheck += 1;
                out.push(Step {
                    label: "Recheck:publish".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            } else {
                nx.phase = 7;
                out.push(Step {
                    label: "Recheck:discard".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            }
        }
        _ => {}
    }
    out
}

const F2_FIELDS: [&str; 14] = [
    "phase",
    "auth",
    "cap_avail",
    "scope_now",
    "grant_principal",
    "req_principal",
    "grant_proj",
    "req_proj",
    "grant_item",
    "req_item",
    "grant_ver",
    "req_ver",
    "now",
    "revoked",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF2 {
    phase: i32,
    auth: i32,
    cap_avail: i32,
    scope_now: i32,
    grant_principal: i32,
    req_principal: i32,
    grant_proj: i32,
    req_proj: i32,
    grant_item: i32,
    req_item: i32,
    grant_ver: i32,
    req_ver: i32,
    grant_action_mask: i32,
    req_action: i32,
    now: i32,
    expiry: i32,
    epoch: i32,
    grant_epoch: i32,
    revoked: i32,
    chunk_sent: i32,
    sent_auth: i32,
    sent_cap: i32,
    sent_scope: i32,
    sent_grant_principal: i32,
    sent_req_principal: i32,
    sent_grant_proj: i32,
    sent_req_proj: i32,
    sent_grant_item: i32,
    sent_req_item: i32,
    sent_grant_ver: i32,
    sent_req_ver: i32,
    sent_grant_action_mask: i32,
    sent_req_action: i32,
    sent_now: i32,
    sent_expiry: i32,
    sent_grant_epoch: i32,
    sent_epoch: i32,
    sent_revoked: i32,
    arr: [i32; 14],
}

impl AsRef<[i32]> for StateF2 {
    fn as_ref(&self) -> &[i32] {
        &self.arr
    }
}

impl StateF2 {
    fn sync(mut self) -> Self {
        self.arr = [
            self.phase,
            self.auth,
            self.cap_avail,
            self.scope_now,
            self.grant_principal,
            self.req_principal,
            self.grant_proj,
            self.req_proj,
            self.grant_item,
            self.req_item,
            self.grant_ver,
            self.req_ver,
            self.now,
            self.revoked,
        ];
        self
    }
}

#[derive(Clone, Copy, Default)]
struct CfgF2 {
    omit_project_binding: bool,
    allow_now_eq_expiry: bool,
    keep_streaming_after_revoke: bool,
}

fn init_f2() -> StateF2 {
    StateF2 {
        phase: 0,
        auth: 1,
        cap_avail: 1,
        scope_now: 1,
        grant_principal: 0,
        req_principal: 0,
        grant_proj: 0,
        req_proj: 0,
        grant_item: 0,
        req_item: 0,
        grant_ver: 0,
        req_ver: 0,
        grant_action_mask: 1 << ACTION_READ,
        req_action: ACTION_READ,
        now: 0,
        expiry: 1,
        epoch: 0,
        grant_epoch: 0,
        revoked: 0,
        chunk_sent: 0,
        sent_auth: 0,
        sent_cap: 0,
        sent_scope: 0,
        sent_grant_principal: -1,
        sent_req_principal: -1,
        sent_grant_proj: -1,
        sent_req_proj: -1,
        sent_grant_item: -1,
        sent_req_item: -1,
        sent_grant_ver: -1,
        sent_req_ver: -1,
        sent_grant_action_mask: 0,
        sent_req_action: -1,
        sent_now: -1,
        sent_expiry: -1,
        sent_grant_epoch: -1,
        sent_epoch: -1,
        sent_revoked: 0,
        arr: [0; 14],
    }
    .sync()
}

fn check_f2(s: &StateF2) -> Option<&'static str> {
    if s.chunk_sent == 1 {
        let action_bit = 1 << s.sent_req_action;
        let ok = s.sent_auth == 1
            && s.sent_cap == 1
            && s.sent_scope == 1
            && s.sent_grant_principal == s.sent_req_principal
            && s.sent_grant_proj == s.sent_req_proj
            && s.sent_grant_item == s.sent_req_item
            && s.sent_grant_ver == s.sent_req_ver
            && (s.sent_grant_action_mask & action_bit) != 0
            && s.sent_now < s.sent_expiry
            && s.sent_grant_epoch == s.sent_epoch
            && s.sent_revoked == 0;
        if !ok {
            return Some("F2 권한 범위·만료·철회 조건을 위반한 청크 전송이 발생했다");
        }
    }
    None
}

fn trans_f2(s: &StateF2, c: &CfgF2, reach: &mut Reach) -> Vec<Step<StateF2>> {
    let mut out = Vec::new();
    if let Some(msg) = check_f2(s) {
        out.push(Step {
            label: "oracle:F2".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }

    match s.phase {
        0 => {
            for auth in 0..=1 {
                for cap in 0..=1 {
                    for scope in 0..=1 {
                        for rp in 0..=1 {
                            for gp in 0..=1 {
                                for rj in 0..=1 {
                                    for gj in 0..=1 {
                                        for ri in 0..=1 {
                                            for gi in 0..=1 {
                                                for rv in 0..=1 {
                                                    for gv in 0..=1 {
                                                        for ract in 0..=1 {
                                                            let mut nx = *s;
                                                            nx.phase = 1;
                                                            nx.auth = auth;
                                                            nx.cap_avail = cap;
                                                            nx.scope_now = scope;
                                                            nx.req_principal = rp;
                                                            nx.grant_principal = gp;
                                                            nx.req_proj = rj;
                                                            nx.grant_proj = gj;
                                                            nx.req_item = ri;
                                                            nx.grant_item = gi;
                                                            nx.req_ver = rv;
                                                            nx.grant_ver = gv;
                                                            nx.req_action = ract;
                                                            nx.grant_action_mask = 1 << ACTION_READ;
                                                            out.push(Step {
                                                                label: format!(
                                                                    "Issue:a={auth} c={cap} s={scope} p={rp}/{gp} j={rj}/{gj} i={ri}/{gi} v={rv}/{gv} act={ract}"
                                                                ),
                                                                kind: StepKind::Env,
                                                                target: Outcome::State(nx.sync()),
                                                            });
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        1 | 2 => {
            if s.now < 2 {
                let mut nx = *s;
                nx.now = s.now + 1;
                out.push(Step {
                    label: "env:Expire".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(nx.sync()),
                });
            }
            if s.revoked == 0 {
                let mut nx = *s;
                nx.revoked = 1;
                nx.epoch = 1;
                out.push(Step {
                    label: "env:Revoke".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(nx.sync()),
                });
            }
            let bind_ok = s.grant_principal == s.req_principal
                && (c.omit_project_binding || s.grant_proj == s.req_proj)
                && s.grant_item == s.req_item
                && s.grant_ver == s.req_ver;
            let action_ok = (s.grant_action_mask & (1 << s.req_action)) != 0;
            let time_ok = if c.allow_now_eq_expiry {
                s.now <= s.expiry
            } else {
                s.now < s.expiry
            };
            let revoke_ok = if s.phase == 2 && c.keep_streaming_after_revoke {
                true
            } else {
                s.revoked == 0 && s.grant_epoch == s.epoch
            };
            let allow_send = s.auth == 1
                && s.cap_avail == 1
                && s.scope_now == 1
                && bind_ok
                && action_ok
                && time_ok
                && revoke_ok;

            if allow_send {
                let mut nx = *s;
                nx.phase = 2;
                nx.chunk_sent = 1;
                nx.sent_auth = s.auth;
                nx.sent_cap = s.cap_avail;
                nx.sent_scope = s.scope_now;
                nx.sent_grant_principal = s.grant_principal;
                nx.sent_req_principal = s.req_principal;
                nx.sent_grant_proj = s.grant_proj;
                nx.sent_req_proj = s.req_proj;
                nx.sent_grant_item = s.grant_item;
                nx.sent_req_item = s.req_item;
                nx.sent_grant_ver = s.grant_ver;
                nx.sent_req_ver = s.req_ver;
                nx.sent_grant_action_mask = s.grant_action_mask;
                nx.sent_req_action = s.req_action;
                nx.sent_now = s.now;
                nx.sent_expiry = s.expiry;
                nx.sent_grant_epoch = s.grant_epoch;
                nx.sent_epoch = s.epoch;
                nx.sent_revoked = s.revoked;
                if s.phase == 1 {
                    reach.issue += 1;
                } else {
                    reach.read_range += 1;
                }
                out.push(Step {
                    label: "SendChunk".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            } else {
                let mut nx = *s;
                nx.phase = 3;
                if s.revoked == 1 {
                    reach.reject_revoke += 1;
                }
                if s.now >= s.expiry {
                    reach.reject_expire += 1;
                }
                out.push(Step {
                    label: "RejectChunk".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            }
        }
        _ => {}
    }
    out
}

const F3_FIELDS: [&str; 7] = [
    "phase",
    "pub_doc",
    "allowed",
    "rendered_url_token_val",
    "fetch_target",
    "fetched_origin",
    "script_enabled",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF3 {
    phase: i32,
    pub_doc: i32,
    allowed: i32,
    secret_install: i32,
    secret_bearer: i32,
    secret_cookie: i32,
    secret_grant: i32,
    rendered_url_token_val: i32,
    fetch_target: i32,
    fetched_origin: i32,
    script_enabled: i32,
    arr: [i32; 7],
}

impl AsRef<[i32]> for StateF3 {
    fn as_ref(&self) -> &[i32] {
        &self.arr
    }
}

impl StateF3 {
    fn sync(mut self) -> Self {
        self.arr = [
            self.phase,
            self.pub_doc,
            self.allowed,
            self.rendered_url_token_val,
            self.fetch_target,
            self.fetched_origin,
            self.script_enabled,
        ];
        self
    }
}

#[derive(Clone, Copy)]
struct CfgF3 {
    grant_in_frame_url: bool,
    skip_origin_check_on_fetch: bool,
    secrets: [i32; 4],
}

impl Default for CfgF3 {
    fn default() -> Self {
        Self {
            grant_in_frame_url: false,
            skip_origin_check_on_fetch: false,
            secrets: [10, 20, 30, 40],
        }
    }
}

fn init_f3(secrets: [i32; 4]) -> StateF3 {
    StateF3 {
        phase: 0,
        pub_doc: 0,
        allowed: 0,
        secret_install: secrets[0],
        secret_bearer: secrets[1],
        secret_cookie: secrets[2],
        secret_grant: secrets[3],
        rendered_url_token_val: -1,
        fetch_target: 0,
        fetched_origin: 0,
        script_enabled: 0,
        arr: [0; 7],
    }
    .sync()
}

fn check_f3(s: &StateF3) -> Option<&'static str> {
    if s.rendered_url_token_val != -1 || s.fetched_origin == APP_ORIGIN || s.script_enabled != 0 {
        return Some("F3 인증값·비신뢰 네트워크·스크립트가 샌드박스 경계를 넘었다");
    }
    None
}

fn trans_f3(s: &StateF3, c: &CfgF3, reach: &mut Reach) -> Vec<Step<StateF3>> {
    let mut out = Vec::new();
    if let Some(msg) = check_f3(s) {
        out.push(Step {
            label: "oracle:F3".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }
    match s.phase {
        0 => {
            for doc in 0..=1 {
                for allowed in 0..=1 {
                    for target in [SANDBOX_ORIGIN, APP_ORIGIN] {
                        let mut nx = *s;
                        nx.phase = 1;
                        nx.pub_doc = doc;
                        nx.allowed = allowed;
                        nx.fetch_target = target;
                        out.push(Step {
                            label: format!("Select:doc={doc} allowed={allowed} target={target}"),
                            kind: StepKind::Env,
                            target: Outcome::State(nx.sync()),
                        });
                    }
                }
            }
        }
        1 => {
            let mut nx = *s;
            nx.phase = 2;
            if s.allowed == 1 {
                if c.grant_in_frame_url {
                    nx.rendered_url_token_val = s.secret_grant;
                }
                reach.render += 1;
            }
            out.push(Step {
                label: "Render:sandbox".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
        2 => {
            let mut nx = *s;
            nx.phase = 3;
            if s.allowed == 1 {
                let origin_allowed = c.skip_origin_check_on_fetch || s.fetch_target != APP_ORIGIN;
                if origin_allowed {
                    nx.fetched_origin = s.fetch_target;
                    out.push(Step {
                        label: format!("Fetch:origin={}", s.fetch_target),
                        kind: StepKind::Prog,
                        target: Outcome::State(nx.sync()),
                    });
                } else {
                    nx.fetched_origin = 0;
                    out.push(Step {
                        label: "Fetch:blocked_app_origin".to_string(),
                        kind: StepKind::Prog,
                        target: Outcome::State(nx.sync()),
                    });
                }
            } else {
                out.push(Step {
                    label: "Fetch:denied".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            }
        }
        _ => {}
    }
    out
}

fn collect_obs_f3(cfg: &CfgF3) -> BTreeSet<(i32, i32, i32, i32, i32)> {
    let mut reach = Reach::default();
    let res = explore(
        init_f3(cfg.secrets),
        cfg,
        false,
        |s, c| trans_f3(s, c, &mut reach),
        |_| Vec::new(),
        None::<fn(&StateF3) -> &'static str>,
        None::<fn(&StateF3) -> bool>,
    );
    res.state_table
        .into_iter()
        .filter(|s| s.phase >= 2)
        .map(|s| {
            (
                s.pub_doc,
                s.allowed,
                s.rendered_url_token_val,
                s.fetched_origin,
                s.script_enabled,
            )
        })
        .collect()
}

const F4_FIELDS: [&str; 10] = [
    "phase",
    "file_len",
    "req_start",
    "req_end",
    "resp_status",
    "resp_len",
    "resp_etag",
    "snap_ver",
    "chunk_ver",
    "changed",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF4 {
    phase: i32,
    file_len: i32,
    req_start: i32,
    req_end: i32,
    resp_status: i32,
    resp_start: i32,
    resp_end: i32,
    resp_len: i32,
    resp_etag: i32,
    resp_bytes: [i32; 5],
    snap_ver: i32,
    chunk_ver: i32,
    chunk_etag: i32,
    second_chunk_sent: i32,
    changed: i32,
    arr: [i32; 10],
}

impl AsRef<[i32]> for StateF4 {
    fn as_ref(&self) -> &[i32] {
        &self.arr
    }
}

impl StateF4 {
    fn sync(mut self) -> Self {
        self.arr = [
            self.phase,
            self.file_len,
            self.req_start,
            self.req_end,
            self.resp_status,
            self.resp_len,
            self.resp_etag,
            self.snap_ver,
            self.chunk_ver,
            self.changed,
        ];
        self
    }
}

#[derive(Clone, Copy, Default)]
struct CfgF4 {
    end_plus_one_slice: bool,
    splice_old_etag: bool,
}

fn ref_byte(ver: i32, idx: i32) -> i32 {
    if ver == 0 { 10 + idx } else { 20 + idx }
}

fn tag(ver: i32) -> i32 {
    100 + ver
}

fn init_f4() -> StateF4 {
    StateF4 {
        phase: 0,
        file_len: 0,
        req_start: 0,
        req_end: 0,
        resp_status: 0,
        resp_start: -1,
        resp_end: -1,
        resp_len: 0,
        resp_etag: 0,
        resp_bytes: [0; 5],
        snap_ver: 0,
        chunk_ver: 0,
        chunk_etag: 100,
        second_chunk_sent: 0,
        changed: 0,
        arr: [0; 10],
    }
    .sync()
}

fn check_f4(s: &StateF4) -> Option<&'static str> {
    if s.resp_status == 206 {
        let valid_bounds =
            0 <= s.resp_start && s.resp_start <= s.resp_end && s.resp_end < s.file_len;
        let valid_len = s.resp_len == s.resp_end - s.resp_start + 1;
        let valid_etag = s.resp_etag == tag(s.snap_ver);
        let mut valid_bytes = valid_bounds && valid_len && s.resp_len <= 4;
        if valid_bytes {
            for k in 0..s.resp_len {
                if s.resp_bytes[k as usize] != ref_byte(s.snap_ver, s.resp_start + k) {
                    valid_bytes = false;
                }
            }
        }
        if !(valid_bounds && valid_len && valid_etag && valid_bytes) {
            return Some("F4 206 응답 범위·길이·바이트·ETag 불변식을 위반했다");
        }
    }
    if (s.phase == 3 || s.second_chunk_sent == 1)
        && (s.chunk_ver != s.snap_ver || s.chunk_etag != tag(s.snap_ver))
    {
        return Some("F4 한 재생 세대에 다른 버전 또는 이전 ETag 조각이 섞였다");
    }
    None
}

fn trans_f4(s: &StateF4, c: &CfgF4, reach: &mut Reach) -> Vec<Step<StateF4>> {
    let mut out = Vec::new();
    if let Some(msg) = check_f4(s) {
        out.push(Step {
            label: "oracle:F4".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }
    match s.phase {
        0 => {
            for n in 0..=4 {
                for start in 0..=4 {
                    for end in 0..=4 {
                        let mut nx = *s;
                        nx.phase = 1;
                        nx.file_len = n;
                        nx.req_start = start;
                        nx.req_end = end;
                        nx.snap_ver = 0;
                        out.push(Step {
                            label: format!("ReadRange:N={n} {start}-{end}"),
                            kind: StepKind::Env,
                            target: Outcome::State(nx.sync()),
                        });
                    }
                }
            }
        }
        1 => {
            if s.file_len == 0 || s.req_start >= s.file_len || s.req_start > s.req_end {
                let mut nx = *s;
                nx.phase = 4;
                nx.resp_status = 416;
                out.push(Step {
                    label: "Deliver:416".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            } else {
                let clamped_end = s.req_end.min(s.file_len - 1);
                let slice_end = if c.end_plus_one_slice {
                    (clamped_end + 1).min(4)
                } else {
                    clamped_end
                };
                let len = slice_end - s.req_start + 1;
                let mut bytes = [0; 5];
                for k in 0..len {
                    bytes[k as usize] = ref_byte(s.snap_ver, s.req_start + k);
                }
                let mut nx = *s;
                nx.phase = 2;
                nx.resp_status = 206;
                nx.resp_start = s.req_start;
                nx.resp_end = clamped_end;
                nx.resp_len = len;
                nx.resp_etag = tag(s.snap_ver);
                nx.resp_bytes = bytes;
                nx.chunk_ver = s.snap_ver;
                nx.chunk_etag = tag(s.snap_ver);
                reach.deliver += 1;
                out.push(Step {
                    label: "Deliver:206".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx.sync()),
                });
            }
        }
        2 => {
            if s.changed == 0 && s.second_chunk_sent == 0 {
                let mut chg = *s;
                chg.changed = 1;
                out.push(Step {
                    label: "env:ReplaceFileV1".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(chg.sync()),
                });

                let next_start = s.resp_end + 1;
                let (c2_start, c2_end) = if next_start < s.file_len {
                    (next_start, s.file_len - 1)
                } else {
                    (s.resp_start, s.resp_end)
                };
                let c2_len = c2_end - c2_start + 1;
                let mut bytes = [0; 5];
                for k in 0..c2_len {
                    bytes[k as usize] = ref_byte(s.snap_ver, c2_start + k);
                }
                let mut c2 = *s;
                c2.phase = 4;
                c2.second_chunk_sent = 1;
                c2.resp_status = 206;
                c2.resp_start = c2_start;
                c2.resp_end = c2_end;
                c2.resp_len = c2_len;
                c2.resp_etag = tag(s.snap_ver);
                c2.resp_bytes = bytes;
                c2.chunk_ver = s.snap_ver;
                c2.chunk_etag = tag(s.snap_ver);
                reach.second_chunk_clean += 1;
                out.push(Step {
                    label: "Deliver:206_chunk2_same_ver".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(c2.sync()),
                });
            }
            if s.changed == 1 {
                let mut nx = *s;
                if c.splice_old_etag {
                    nx.phase = 3;
                    nx.second_chunk_sent = 1;
                    nx.chunk_ver = 1;
                    nx.chunk_etag = tag(0);
                    out.push(Step {
                        label: "Deliver:splice_v1_old_etag".to_string(),
                        kind: StepKind::Prog,
                        target: Outcome::State(nx.sync()),
                    });
                } else {
                    nx.phase = 4;
                    nx.resp_status = 409;
                    out.push(Step {
                        label: "Deliver:409_version_changed".to_string(),
                        kind: StepKind::Prog,
                        target: Outcome::State(nx.sync()),
                    });
                }
            }
        }
        _ => {}
    }
    out
}

const F5_FIELDS: [&str; 9] = [
    "n", "id0", "id1", "id2", "index", "selected", "counter", "zoom", "pan_viol",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF5 {
    phase: i32,
    n: i32,
    ids: [i32; 3],
    index: i32,
    selected: i32,
    counter: i32,
    zoom: i32,
    prev_index: i32,
    was_zoomed_pan: i32,
    arr: [i32; 9],
}

impl AsRef<[i32]> for StateF5 {
    fn as_ref(&self) -> &[i32] {
        &self.arr
    }
}

impl StateF5 {
    fn sync(mut self) -> Self {
        self.arr = [
            self.n,
            self.ids[0],
            self.ids[1],
            self.ids[2],
            self.index,
            self.selected,
            self.counter,
            self.zoom,
            self.was_zoomed_pan,
        ];
        self
    }
}

#[derive(Clone, Copy, Default)]
struct CfgF5 {
    increment_past_end: bool,
    stale_index_after_delete: bool,
    swipe_while_zoomed: bool,
}

fn init_f5() -> StateF5 {
    StateF5 {
        phase: 0,
        n: 0,
        ids: [0; 3],
        index: -1,
        selected: 0,
        counter: 0,
        zoom: 1,
        prev_index: -1,
        was_zoomed_pan: 0,
        arr: [0; 9],
    }
    .sync()
}

fn check_f5(s: &StateF5) -> Option<&'static str> {
    if s.phase == 0 {
        return None;
    }
    if s.n > 0 {
        let idx_ok = s.index >= 0 && s.index < s.n;
        let sel_ok = idx_ok && s.selected == s.ids[s.index as usize];
        let cnt_ok = idx_ok && s.counter == s.index + 1;
        let zoom_ok = s.zoom >= 1 && s.zoom <= 8;
        if !(idx_ok && sel_ok && cnt_ok && zoom_ok) {
            return Some("F5 갤러리 인덱스·선택 ID·순번·배율 경계를 위반했다");
        }
    } else if !(s.index == -1 && s.selected == 0 && s.counter == 0) {
        return Some("F5 빈 갤러리인데 선택 상태가 남았다");
    }
    if s.was_zoomed_pan == 1 && s.index != s.prev_index {
        return Some("F5 확대 중 이동(Pan)에서 항목 인덱스가 바뀌었다");
    }
    None
}

fn trans_f5(s: &StateF5, c: &CfgF5, reach: &mut Reach) -> Vec<Step<StateF5>> {
    let mut out = Vec::new();
    if let Some(msg) = check_f5(s) {
        out.push(Step {
            label: "oracle:F5".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }
    if s.phase == 0 {
        for n in 0..=3 {
            let mut ids = [0; 3];
            for (k, slot) in ids.iter_mut().enumerate().take(n as usize) {
                *slot = k as i32 + 1;
            }
            let (index, selected, counter) = if n > 0 { (0, ids[0], 1) } else { (-1, 0, 0) };
            let nx = StateF5 {
                phase: 1,
                n,
                ids,
                index,
                selected,
                counter,
                zoom: 1,
                prev_index: index,
                was_zoomed_pan: 0,
                arr: [0; 9],
            }
            .sync();
            out.push(Step {
                label: format!("Open:N={n}"),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
        return out;
    }

    let mut nx_next = *s;
    nx_next.was_zoomed_pan = 0;
    nx_next.prev_index = s.index;
    if s.n > 0 {
        if s.index + 1 < s.n {
            nx_next.index += 1;
            nx_next.selected = s.ids[nx_next.index as usize];
            nx_next.counter = nx_next.index + 1;
            reach.select += 1;
            out.push(Step {
                label: "Next".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx_next.sync()),
            });
        } else if c.increment_past_end {
            nx_next.index += 1;
            nx_next.counter = nx_next.index + 1;
            out.push(Step {
                label: "Next:past_end".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx_next.sync()),
            });
        }
    }

    if s.n > 0 && s.index > 0 {
        let mut nx_prev = *s;
        nx_prev.was_zoomed_pan = 0;
        nx_prev.prev_index = s.index;
        nx_prev.index -= 1;
        nx_prev.selected = s.ids[nx_prev.index as usize];
        nx_prev.counter = nx_prev.index + 1;
        out.push(Step {
            label: "Prev".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx_prev.sync()),
        });
    }

    for z in [1, 2, 8] {
        if z != s.zoom {
            let mut nx_z = *s;
            nx_z.zoom = z;
            nx_z.was_zoomed_pan = 0;
            nx_z.prev_index = s.index;
            out.push(Step {
                label: format!("Pinch:{z}"),
                kind: StepKind::Env,
                target: Outcome::State(nx_z.sync()),
            });
        }
    }

    if s.zoom > 1 {
        let mut nx_pan = *s;
        nx_pan.was_zoomed_pan = 1;
        nx_pan.prev_index = s.index;
        if c.swipe_while_zoomed && s.n > 1 {
            nx_pan.index = if s.index + 1 < s.n {
                s.index + 1
            } else {
                s.index - 1
            };
            nx_pan.selected = s.ids[nx_pan.index as usize];
            nx_pan.counter = nx_pan.index + 1;
        }
        out.push(Step {
            label: "Pan:zoomed".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx_pan.sync()),
        });
        let mut nx_fit = *s;
        nx_fit.zoom = 1;
        nx_fit.was_zoomed_pan = 0;
        nx_fit.prev_index = s.index;
        out.push(Step {
            label: "Fit".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx_fit.sync()),
        });
    }

    if s.n > 0 {
        for pos in 0..s.n {
            let mut nx_del = *s;
            nx_del.was_zoomed_pan = 0;
            nx_del.prev_index = s.index;
            let new_n = s.n - 1;
            let mut new_ids = [0; 3];
            let mut dst = 0usize;
            for src in 0..(s.n as usize) {
                if src != pos as usize {
                    new_ids[dst] = s.ids[src];
                    dst += 1;
                }
            }
            nx_del.n = new_n;
            nx_del.ids = new_ids;
            if !c.stale_index_after_delete {
                if new_n == 0 {
                    nx_del.index = -1;
                    nx_del.selected = 0;
                    nx_del.counter = 0;
                } else {
                    let ni = if pos < s.index {
                        s.index - 1
                    } else if s.index >= new_n {
                        new_n - 1
                    } else {
                        s.index
                    };
                    nx_del.index = ni;
                    nx_del.selected = new_ids[ni as usize];
                    nx_del.counter = ni + 1;
                }
            }
            out.push(Step {
                label: format!("Delete:{pos}"),
                kind: StepKind::Env,
                target: Outcome::State(nx_del.sync()),
            });
        }
    }
    out
}

const F6_FIELDS: [&str; 12] = [
    "phase",
    "gen",
    "item",
    "ver",
    "resp_pending",
    "resp_gen",
    "active_player",
    "client_grant",
    "viewer_temp",
    "share_temp",
    "share_lease",
    "committed_gen",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF6 {
    phase: i32,
    ui_gen: i32,
    item: i32,
    ver: i32,
    resp_pending: i32,
    resp_gen: i32,
    resp_item: i32,
    resp_ver: i32,
    active_player: i32,
    client_grant: i32,
    viewer_temp: i32,
    share_temp: i32,
    share_lease: i32,
    share_now: i32,
    share_expiry: i32,
    committed: i32,
    committed_gen: i32,
    committed_item: i32,
    committed_ver: i32,
    committed_phase: i32,
    arr: [i32; 12],
}

impl AsRef<[i32]> for StateF6 {
    fn as_ref(&self) -> &[i32] {
        &self.arr
    }
}

impl StateF6 {
    fn sync(mut self) -> Self {
        self.arr = [
            self.phase,
            self.ui_gen,
            self.item,
            self.ver,
            self.resp_pending,
            self.resp_gen,
            self.active_player,
            self.client_grant,
            self.viewer_temp,
            self.share_temp,
            self.share_lease,
            self.committed_gen,
        ];
        self
    }
}

#[derive(Clone, Copy, Default)]
struct CfgF6 {
    commit_stale_generation: bool,
    keep_temp_on_close: bool,
    omit_share_sweep: bool,
}

fn init_f6() -> StateF6 {
    StateF6 {
        phase: 0,
        ui_gen: 0,
        item: 0,
        ver: 0,
        resp_pending: 0,
        resp_gen: 0,
        resp_item: 0,
        resp_ver: 0,
        active_player: 0,
        client_grant: 0,
        viewer_temp: 0,
        share_temp: 0,
        share_lease: 0,
        share_now: 0,
        share_expiry: 1,
        committed: 0,
        committed_gen: -1,
        committed_item: -1,
        committed_ver: -1,
        committed_phase: -1,
        arr: [0; 12],
    }
    .sync()
}

fn check_f6(s: &StateF6) -> Option<&'static str> {
    if s.committed == 1 {
        let ok = s.committed_gen == s.ui_gen
            && s.committed_item == s.item
            && s.committed_ver == s.ver
            && s.committed_phase != 0;
        if !ok {
            return Some("F6 낡은 세대 또는 닫힌 뷰어에 응답이 반영되었다");
        }
    }
    if s.phase == 0 && (s.active_player != 0 || s.client_grant != 0 || s.viewer_temp != 0) {
        return Some("F6 닫힘 상태인데 재생기·권한·임시 파일이 남았다");
    }
    if s.share_temp == 1 && s.share_lease == 1 && s.share_now >= s.share_expiry {
        return Some("F6 만료된 공유 임시 파일이 유효 임대 상태로 남았다");
    }
    None
}

fn sinks_f6(s: &StateF6) -> Vec<&'static str> {
    if s.share_temp == 1 && s.share_lease == 0 {
        vec!["F6"]
    } else {
        Vec::new()
    }
}

fn trans_f6(s: &StateF6, c: &CfgF6, reach: &mut Reach) -> Vec<Step<StateF6>> {
    let mut out = Vec::new();
    if let Some(msg) = check_f6(s) {
        out.push(Step {
            label: "oracle:F6".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }

    if s.phase == 0 && s.ui_gen < 2 {
        let mut nx = *s;
        nx.phase = 1;
        nx.ui_gen = s.ui_gen + 1;
        nx.item = 0;
        nx.ver = 0;
        nx.resp_pending = 1;
        nx.resp_gen = nx.ui_gen;
        nx.resp_item = nx.item;
        nx.resp_ver = nx.ver;
        nx.client_grant = 1;
        nx.viewer_temp = 1;
        nx.active_player = 1;
        nx.committed = 0;
        out.push(Step {
            label: "Open:request".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.phase == 1 && s.ui_gen < 2 {
        let mut nx = *s;
        nx.ui_gen = s.ui_gen + 1;
        nx.item = 1;
        nx.ver = 1;
        nx.committed = 0;
        out.push(Step {
            label: "SwitchItem".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.resp_pending == 1 {
        let mut nx = *s;
        nx.resp_pending = 0;
        let match_ok =
            s.resp_gen == s.ui_gen && s.resp_item == s.item && s.resp_ver == s.ver && s.phase != 0;
        if match_ok || c.commit_stale_generation {
            nx.phase = if s.phase == 0 { 0 } else { 2 };
            nx.committed = 1;
            nx.committed_gen = s.resp_gen;
            nx.committed_item = s.resp_item;
            nx.committed_ver = s.resp_ver;
            nx.committed_phase = s.phase;
            out.push(Step {
                label: "CommitUI".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        } else {
            nx.committed = 0;
            out.push(Step {
                label: "DiscardStaleUI".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
    }

    if s.phase == 2 && s.share_temp == 0 {
        let mut nx = *s;
        nx.share_temp = 1;
        nx.share_lease = 1;
        nx.share_now = 0;
        nx.share_expiry = 1;
        nx.committed = 0;
        reach.share += 1;
        out.push(Step {
            label: "Share:create".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.share_temp == 1 && s.share_lease == 1 {
        let mut nx = *s;
        nx.share_now = 1;
        nx.share_lease = 0;
        nx.committed = 0;
        out.push(Step {
            label: "env:ExpireShare".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if !c.omit_share_sweep && s.share_temp == 1 && s.share_lease == 0 {
        let mut nx = *s;
        nx.share_temp = 0;
        nx.share_now = 0;
        nx.committed = 0;
        reach.sweep += 1;
        out.push(Step {
            label: "Sweep:delete_share".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.phase != 0 {
        let mut nx = *s;
        nx.phase = 0;
        nx.active_player = 0;
        nx.client_grant = 0;
        if !c.keep_temp_on_close {
            nx.viewer_temp = 0;
        }
        nx.committed = 0;
        reach.close += 1;
        out.push(Step {
            label: "Close".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx.sync()),
        });
    }
    out
}

const F7_FIELDS: [&str; 11] = [
    "phase",
    "readonly",
    "is_exec",
    "action",
    "ledger_writes",
    "session_writes",
    "db_writes",
    "sends_count",
    "model_calls",
    "auto_opened_exec",
    "exported_file",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF7 {
    phase: i32,
    readonly: i32,
    is_exec: i32,
    action: i32,
    warning_ack: i32,
    ledger_writes: i32,
    session_writes: i32,
    db_writes: i32,
    sends_count: i32,
    model_calls: i32,
    auto_opened_exec: i32,
    executed_exec: i32,
    exported_file: i32,
    read_for_send: i32,
    arr: [i32; 11],
}

impl AsRef<[i32]> for StateF7 {
    fn as_ref(&self) -> &[i32] {
        &self.arr
    }
}

impl StateF7 {
    fn sync(mut self) -> Self {
        self.arr = [
            self.phase,
            self.readonly,
            self.is_exec,
            self.action,
            self.ledger_writes,
            self.session_writes,
            self.db_writes,
            self.sends_count,
            self.model_calls,
            self.auto_opened_exec,
            self.exported_file,
        ];
        self
    }
}

#[derive(Clone, Copy, Default)]
struct CfgF7 {
    write_ledger_on_read: bool,
    open_without_warning_guard: bool,
}

fn init_f7() -> StateF7 {
    StateF7 {
        phase: 0,
        readonly: 0,
        is_exec: 0,
        action: ACTION_READ,
        warning_ack: 0,
        ledger_writes: 0,
        session_writes: 0,
        db_writes: 0,
        sends_count: 0,
        model_calls: 0,
        auto_opened_exec: 0,
        executed_exec: 0,
        exported_file: 0,
        read_for_send: 0,
        arr: [0; 11],
    }
    .sync()
}

fn check_f7(s: &StateF7) -> Option<&'static str> {
    if s.action == ACTION_READ
        && (s.ledger_writes != 0
            || s.session_writes != 0
            || s.db_writes != 0
            || s.sends_count != 0
            || s.model_calls != 0)
    {
        return Some("F7 읽기 요청에 원장·세션·DB·전송·모델 호출 부작용이 발생했다");
    }
    if s.is_exec == 1 && (s.auto_opened_exec != 0 || s.executed_exec != 0) {
        return Some("F7 실행 가능 파일을 자동 열기 또는 실행했다");
    }
    if s.readonly == 1 && (s.exported_file != 0 || s.read_for_send != 0) {
        return Some("F7 읽기 전용 주체에게 내보내기 또는 전송용 읽기를 허용했다");
    }
    None
}

fn append_ledger_entry(s: &mut StateF7) {
    s.ledger_writes += 1;
}

fn open_file_directly(s: &mut StateF7) {
    if s.is_exec == 1 {
        s.auto_opened_exec = 1;
    }
}

fn trans_f7(s: &StateF7, c: &CfgF7, reach: &mut Reach) -> Vec<Step<StateF7>> {
    let mut out = Vec::new();
    if let Some(msg) = check_f7(s) {
        out.push(Step {
            label: "oracle:F7".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }
    match s.phase {
        0 => {
            for ro in 0..=1 {
                for exec in 0..=1 {
                    for action in 0..=4 {
                        let mut nx = *s;
                        nx.phase = 1;
                        nx.readonly = ro;
                        nx.is_exec = exec;
                        nx.action = action;
                        out.push(Step {
                            label: format!("Req:ro={ro} exec={exec} action={action}"),
                            kind: StepKind::Env,
                            target: Outcome::State(nx.sync()),
                        });
                    }
                }
            }
        }
        1 => {
            let mut nx = *s;
            nx.phase = 2;
            match s.action {
                ACTION_READ => {
                    if c.write_ledger_on_read {
                        append_ledger_entry(&mut nx);
                    }
                    if s.is_exec == 1 {
                        reach.exec_warn += 1;
                    }
                }
                ACTION_EXPORT => {
                    if s.readonly == 0 {
                        nx.exported_file = 1;
                    } else {
                        reach.readonly_deny += 1;
                    }
                }
                ACTION_FOR_SEND => {
                    if s.readonly == 0 {
                        nx.read_for_send = 1;
                    } else {
                        reach.readonly_deny += 1;
                    }
                }
                ACTION_OPEN => {
                    if s.is_exec == 1 {
                        if c.open_without_warning_guard || s.warning_ack == 1 {
                            open_file_directly(&mut nx);
                        } else {
                            reach.exec_warn += 1;
                        }
                    }
                }
                _ => {
                    if s.is_exec == 1 {
                        reach.exec_warn += 1;
                    }
                }
            }
            out.push(Step {
                label: "Handle".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
        _ => {}
    }
    out
}

const COUPLED_FIELDS: [&str; 16] = [
    "fs_phase",
    "fs_anc_safe",
    "fs_nlink",
    "fs_id_now",
    "fs_ver_now",
    "grant_active",
    "grant_proj",
    "grant_revoked",
    "now",
    "stream_active",
    "ui_phase",
    "ui_proj",
    "ui_gen",
    "req_project",
    "req_gen",
    "share_temp",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateCoupled {
    fs_phase: i32,
    fs_root: i32,
    fs_anc_safe: i32,
    fs_nlink: i32,
    fs_id_now: i32,
    fs_ver_now: i32,
    id_at_pin: i32,
    ver_at_pin: i32,
    anc_at_pin: i32,
    nlink_at_pin: i32,
    req_project: i32,
    req_gen: i32,
    grant_active: i32,
    grant_proj: i32,
    grant_gen: i32,
    grant_epoch: i32,
    grant_revoked: i32,
    grant_expiry: i32,
    now: i32,
    epoch: i32,
    stream_active: i32,
    chunks_sent: i32,
    ui_phase: i32,
    ui_proj: i32,
    ui_gen: i32,
    ui_ver: i32,
    pending_resp: i32,
    resp_gen: i32,
    resp_proj: i32,
    resp_ver: i32,
    viewer_temp: i32,
    share_temp: i32,
    share_lease: i32,
    committed: i32,
    committed_gen: i32,
    committed_proj: i32,
    committed_ver: i32,
    committed_phase: i32,
    sent_grant_proj: i32,
    sent_ui_proj: i32,
    sent_now: i32,
    sent_expiry: i32,
    sent_gepoch: i32,
    sent_epoch: i32,
    sent_revoked: i32,
    sent_ver: i32,
    sent_disk_ver: i32,
    swapped: i32,
    replaced: i32,
    arr: [i32; 16],
}

impl AsRef<[i32]> for StateCoupled {
    fn as_ref(&self) -> &[i32] {
        &self.arr
    }
}

impl StateCoupled {
    fn sync(mut self) -> Self {
        self.arr = [
            self.fs_phase,
            self.fs_anc_safe,
            self.fs_nlink,
            self.fs_id_now,
            self.fs_ver_now,
            self.grant_active,
            self.grant_proj,
            self.grant_revoked,
            self.now,
            self.stream_active,
            self.ui_phase,
            self.ui_proj,
            self.ui_gen,
            self.req_project,
            self.req_gen,
            self.share_temp,
        ];
        self
    }
}

fn init_coupled() -> StateCoupled {
    StateCoupled {
        fs_phase: 0,
        fs_root: AUTH_ROOT,
        fs_anc_safe: 1,
        fs_nlink: 1,
        fs_id_now: 0,
        fs_ver_now: 0,
        id_at_pin: -1,
        ver_at_pin: -1,
        anc_at_pin: -1,
        nlink_at_pin: -1,
        req_project: -1,
        req_gen: -1,
        grant_active: 0,
        grant_proj: 0,
        grant_gen: -1,
        grant_epoch: 0,
        grant_revoked: 0,
        grant_expiry: 1,
        now: 0,
        epoch: 0,
        stream_active: 0,
        chunks_sent: 0,
        ui_phase: 0,
        ui_proj: 0,
        ui_gen: 0,
        ui_ver: 0,
        pending_resp: 0,
        resp_gen: 0,
        resp_proj: 0,
        resp_ver: 0,
        viewer_temp: 0,
        share_temp: 0,
        share_lease: 0,
        committed: 0,
        committed_gen: -1,
        committed_proj: -1,
        committed_ver: -1,
        committed_phase: -1,
        sent_grant_proj: -1,
        sent_ui_proj: -1,
        sent_now: -1,
        sent_expiry: -1,
        sent_gepoch: -1,
        sent_epoch: -1,
        sent_revoked: 0,
        sent_ver: -1,
        sent_disk_ver: -1,
        swapped: 0,
        replaced: 0,
        arr: [0; 16],
    }
    .sync()
}

fn check_coupled(s: &StateCoupled) -> Option<&'static str> {
    if s.stream_active == 1 {
        let f1_ok =
            s.fs_root == AUTH_ROOT && s.anc_at_pin == 1 && s.nlink_at_pin == 1 && s.id_at_pin >= 0;
        if !f1_ok {
            return Some("F1 결합 모델에서 경로 고정 조건을 어기고 스트림을 열었다");
        }
    }
    if s.grant_active == 1 && (s.grant_proj != s.req_project || s.grant_gen != s.req_gen) {
        return Some("F2 결합 모델에서 요청 시점 프로젝트·세대와 다른 권한이 발급되었다");
    }
    if s.pending_resp == 1 && (s.resp_proj != s.req_project || s.resp_gen != s.req_gen) {
        return Some("F6 결합 모델에서 응답의 프로젝트·세대가 요청 시점과 다르다");
    }
    if s.chunks_sent > 0 {
        let f2_ok = s.sent_grant_proj == s.sent_ui_proj
            && s.sent_now < s.sent_expiry
            && s.sent_gepoch == s.sent_epoch
            && s.sent_revoked == 0;
        if !f2_ok {
            return Some("F2 결합 모델에서 프로젝트·만료·철회 조건을 어긴 청크가 전송되었다");
        }
        if s.sent_ver != s.sent_disk_ver {
            return Some("F4 결합 모델에서 버전 불일치 청크가 전송되었다");
        }
    }
    if s.committed == 1 {
        let f6_ok = s.committed_gen == s.ui_gen
            && s.committed_proj == s.ui_proj
            && s.committed_gen == s.req_gen
            && s.committed_proj == s.req_project
            && s.committed_ver == s.ui_ver
            && s.committed_phase != 0;
        if !f6_ok {
            return Some("F6 결합 모델에서 낡은 세대 또는 닫힌 뷰어에 응답이 반영되었다");
        }
    }
    if s.ui_phase == 0 && (s.stream_active != 0 || s.grant_active != 0 || s.viewer_temp != 0) {
        return Some("F6 결합 모델에서 닫힘 상태인데 스트림·권한·임시 파일이 남았다");
    }
    None
}

fn sinks_coupled(s: &StateCoupled) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if s.stream_active == 1
        && (s.grant_revoked == 1
            || s.grant_epoch != s.epoch
            || s.now >= s.grant_expiry
            || s.grant_proj != s.ui_proj
            || s.ver_at_pin != s.fs_ver_now
            || s.ui_phase == 0)
    {
        bad.push("F2");
    }
    if s.share_temp == 1 && s.share_lease == 0 {
        bad.push("F6");
    }
    bad
}

fn trans_coupled(s: &StateCoupled, _c: &(), reach: &mut CoupledReach) -> Vec<Step<StateCoupled>> {
    let mut out = Vec::new();
    if let Some(msg) = check_coupled(s) {
        out.push(Step {
            label: "oracle:Coupled".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }

    if s.fs_phase == 0 && s.ui_phase == 0 {
        let mut nx = *s;
        nx.fs_phase = 1;
        nx.ui_phase = 1;
        nx.ui_gen = s.ui_gen + 1;
        nx.ui_ver = s.fs_ver_now;
        nx.req_project = s.ui_proj;
        nx.req_gen = nx.ui_gen;
        nx.viewer_temp = 1;
        reach.list += 1;
        out.push(Step {
            label: "Coupled:List".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.fs_phase == 1 && s.ui_phase != 0 {
        if s.fs_root == AUTH_ROOT && s.fs_anc_safe == 1 && s.fs_nlink == 1 {
            let mut nx = *s;
            nx.fs_phase = 2;
            nx.id_at_pin = s.fs_id_now;
            nx.ver_at_pin = s.fs_ver_now;
            nx.anc_at_pin = s.fs_anc_safe;
            nx.nlink_at_pin = s.fs_nlink;
            reach.pin += 1;
            out.push(Step {
                label: "Coupled:Pin".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        } else {
            let mut nx = *s;
            nx.fs_phase = 4;
            nx.ui_phase = 0;
            nx.viewer_temp = 0;
            nx.committed = 0;
            out.push(Step {
                label: "Coupled:PinReject".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
    }

    if s.fs_phase == 2 && s.ui_phase != 0 {
        let ok = s.id_at_pin == s.fs_id_now
            && s.ver_at_pin == s.fs_ver_now
            && s.fs_anc_safe == 1
            && s.fs_nlink == 1
            && s.now < s.grant_expiry
            && s.req_project == s.ui_proj
            && s.req_gen == s.ui_gen;
        if ok {
            let mut nx = *s;
            nx.fs_phase = 3;
            nx.grant_active = 1;
            nx.grant_proj = s.req_project;
            nx.grant_gen = s.req_gen;
            nx.grant_epoch = s.epoch;
            nx.grant_revoked = 0;
            nx.stream_active = 1;
            nx.pending_resp = 1;
            nx.resp_gen = s.req_gen;
            nx.resp_proj = s.req_project;
            nx.resp_ver = s.ver_at_pin;
            nx.ui_ver = s.ver_at_pin;
            reach.issue += 1;
            out.push(Step {
                label: "Coupled:Issue".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        } else {
            let mut nx = *s;
            nx.fs_phase = 4;
            nx.grant_active = 0;
            nx.grant_revoked = 1;
            nx.stream_active = 0;
            out.push(Step {
                label: "Coupled:IssueReject".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
    }

    if s.stream_active == 1 {
        let stream_ok = s.grant_active == 1
            && s.grant_revoked == 0
            && s.grant_epoch == s.epoch
            && s.now < s.grant_expiry
            && s.grant_proj == s.ui_proj
            && s.ver_at_pin == s.fs_ver_now
            && s.ui_phase != 0;
        if stream_ok && s.chunks_sent < 2 {
            let mut nx = *s;
            nx.chunks_sent += 1;
            nx.sent_grant_proj = s.grant_proj;
            nx.sent_ui_proj = s.ui_proj;
            nx.sent_now = s.now;
            nx.sent_expiry = s.grant_expiry;
            nx.sent_gepoch = s.grant_epoch;
            nx.sent_epoch = s.epoch;
            nx.sent_revoked = s.grant_revoked;
            nx.sent_ver = s.ver_at_pin;
            nx.sent_disk_ver = s.fs_ver_now;
            reach.stream += 1;
            out.push(Step {
                label: "Coupled:Stream".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
        if !stream_ok {
            let mut nx = *s;
            nx.stream_active = 0;
            nx.grant_active = 0;
            reach.stop_stream += 1;
            out.push(Step {
                label: "Coupled:StopStream".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
    }

    if s.pending_resp == 1 {
        let mut nx = *s;
        nx.pending_resp = 0;
        let match_ok = s.ui_phase != 0
            && s.resp_gen == s.ui_gen
            && s.resp_proj == s.ui_proj
            && s.resp_ver == s.ui_ver;
        if match_ok {
            nx.ui_phase = 2;
            nx.committed = 1;
            nx.committed_gen = s.resp_gen;
            nx.committed_proj = s.resp_proj;
            nx.committed_ver = s.resp_ver;
            nx.committed_phase = s.ui_phase;
            out.push(Step {
                label: "Coupled:CommitUI".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        } else {
            nx.committed = 0;
            out.push(Step {
                label: "Coupled:DiscardStaleUI".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
    }

    if s.grant_active == 1 && s.grant_revoked == 0 && s.epoch < 1 {
        let mut nx = *s;
        nx.grant_revoked = 1;
        nx.epoch = s.epoch + 1;
        reach.revoke += 1;
        out.push(Step {
            label: "Coupled:Revoke".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.replaced == 0 && s.fs_phase >= 1 && s.fs_phase <= 3 {
        let mut nx = *s;
        nx.replaced = 1;
        nx.fs_id_now = 1;
        nx.fs_ver_now = 1;
        reach.replace += 1;
        out.push(Step {
            label: "Coupled:Replace".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.swapped == 0 && s.fs_phase >= 1 && s.fs_phase <= 2 {
        let mut nx = *s;
        nx.swapped = 1;
        nx.fs_anc_safe = 0;
        out.push(Step {
            label: "Coupled:SwapParent".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.ui_phase != 0 && s.ui_proj == 0 && s.ui_gen < 2 {
        let mut nx = *s;
        nx.ui_proj = 1;
        nx.ui_gen = s.ui_gen + 1;
        nx.committed = 0;
        reach.switch_proj += 1;
        out.push(Step {
            label: "Coupled:SwitchProject".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.ui_phase == 2 && s.share_temp == 0 && s.share_lease == 0 {
        let mut nx = *s;
        nx.share_temp = 1;
        nx.share_lease = 1;
        reach.share += 1;
        out.push(Step {
            label: "Coupled:CreateShare".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.share_temp == 1 && s.share_lease == 1 {
        let mut nx = *s;
        nx.share_lease = 0;
        out.push(Step {
            label: "Coupled:ExpireShare".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.share_temp == 1 && s.share_lease == 0 {
        let mut nx = *s;
        nx.share_temp = 0;
        reach.sweep += 1;
        out.push(Step {
            label: "Coupled:Sweep".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.now < 1 && s.fs_phase >= 2 {
        let mut nx = *s;
        nx.now = s.now + 1;
        out.push(Step {
            label: "Coupled:AdvanceTime".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.ui_phase != 0 {
        let mut nx = *s;
        nx.ui_phase = 0;
        nx.stream_active = 0;
        nx.grant_active = 0;
        nx.viewer_temp = 0;
        nx.committed = 0;
        reach.close += 1;
        out.push(Step {
            label: "Coupled:Close".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx.sync()),
        });
    }

    out
}

#[derive(Default)]
struct Reach {
    list: usize,
    select: usize,
    pin: usize,
    inspect: usize,
    copy: usize,
    recheck: usize,
    issue: usize,
    read_range: usize,
    deliver: usize,
    second_chunk_clean: usize,
    render: usize,
    close: usize,
    share: usize,
    sweep: usize,
    reject_swap: usize,
    reject_revoke: usize,
    reject_expire: usize,
    readonly_deny: usize,
    exec_warn: usize,
}

#[derive(Default)]
struct CoupledReach {
    list: usize,
    pin: usize,
    issue: usize,
    stream: usize,
    stop_stream: usize,
    revoke: usize,
    replace: usize,
    switch_proj: usize,
    close: usize,
    share: usize,
    sweep: usize,
}

struct CaseMeta<'a> {
    name: &'a str,
    fields: &'a [&'a str],
    must: &'a [&'a str],
    show: bool,
}

fn check_case<S, C, Tr>(
    name: &str,
    init: S,
    cfg: &C,
    fields: &[&str],
    tr: Tr,
    must: &[&str],
    show: bool,
) -> bool
where
    S: Clone + Eq + std::hash::Hash + AsRef<[i32]>,
    Tr: FnMut(&S, &C) -> Vec<Step<S>>,
{
    let meta = CaseMeta {
        name,
        fields,
        must,
        show,
    };
    check_case_with_sinks(meta, init, cfg, tr, |_| Vec::new())
}

fn check_case_with_sinks<S, C, Tr, Sk>(
    meta: CaseMeta<'_>,
    init: S,
    cfg: &C,
    mut tr: Tr,
    sinks: Sk,
) -> bool
where
    S: Clone + Eq + std::hash::Hash + AsRef<[i32]>,
    Tr: FnMut(&S, &C) -> Vec<Step<S>>,
    Sk: FnMut(&S) -> Vec<&'static str>,
{
    let res = explore(
        init,
        cfg,
        meta.show,
        |s, c| tr(s, c),
        sinks,
        None::<fn(&S) -> &'static str>,
        None::<fn(&S) -> bool>,
    );
    let ok = report(
        meta.name,
        &res,
        meta.fields,
        meta.must.is_empty(),
        None,
        meta.show,
    );
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    let missing: Vec<&str> = meta
        .must
        .iter()
        .copied()
        .filter(|m| !got.contains(*m))
        .collect();
    if !missing.is_empty() {
        println!("    !! 기대 불변식 미검출: {}", missing.join(","));
    }
    ok && missing.is_empty()
}

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut ok = true;
    let mut reach = Reach::default();
    let mut c_reach = CoupledReach::default();

    println!("== file_viewer_model: F1~F7 전수 상태 탐색 및 단일 결함 변이 검사 ==");

    ok &= check_case(
        "Clean F1 (경로 고정·비밀 필터)",
        init_f1(),
        &CfgF1::default(),
        &F1_FIELDS,
        |s, c| trans_f1(s, c, &mut reach),
        &[],
        show,
    );
    ok &= check_case(
        "Clean F2 (권한 범위·만료·철회)",
        init_f2(),
        &CfgF2::default(),
        &F2_FIELDS,
        |s, c| trans_f2(s, c, &mut reach),
        &[],
        show,
    );
    ok &= check_case(
        "Clean F3 (샌드박스 격리)",
        init_f3([10, 20, 30, 40]),
        &CfgF3::default(),
        &F3_FIELDS,
        |s, c| trans_f3(s, c, &mut reach),
        &[],
        show,
    );
    let obs_a = collect_obs_f3(&CfgF3 {
        secrets: [10, 20, 30, 40],
        ..CfgF3::default()
    });
    let obs_b = collect_obs_f3(&CfgF3 {
        secrets: [11, 21, 31, 41],
        ..CfgF3::default()
    });
    let ni_clean = obs_a == obs_b && !obs_a.is_empty();
    println!(
        "Clean F3 Non-Interference (A vs B 관측열 동일): {}",
        if ni_clean { "PASS" } else { "FAIL" }
    );
    ok &= ni_clean;

    ok &= check_case(
        "Clean F4 (바이트 범위·버전 일관성)",
        init_f4(),
        &CfgF4::default(),
        &F4_FIELDS,
        |s, c| trans_f4(s, c, &mut reach),
        &[],
        show,
    );
    ok &= check_case(
        "Clean F5 (갤러리 탐색·배율 경계)",
        init_f5(),
        &CfgF5::default(),
        &F5_FIELDS,
        |s, c| trans_f5(s, c, &mut reach),
        &[],
        show,
    );
    ok &= check_case_with_sinks(
        CaseMeta {
            name: "Clean F6 (UI 세대·임시 파일 수명)",
            fields: &F6_FIELDS,
            must: &[],
            show,
        },
        init_f6(),
        &CfgF6::default(),
        |s, c| trans_f6(s, c, &mut reach),
        sinks_f6,
    );
    ok &= check_case(
        "Clean F7 (읽기 전용·실행 파일 안전)",
        init_f7(),
        &CfgF7::default(),
        &F7_FIELDS,
        |s, c| trans_f7(s, c, &mut reach),
        &[],
        show,
    );
    ok &= check_case_with_sinks(
        CaseMeta {
            name: "Clean Coupled (통합 전이·수명)",
            fields: &COUPLED_FIELDS,
            must: &[],
            show,
        },
        init_coupled(),
        &(),
        |s, c| trans_coupled(s, c, &mut c_reach),
        sinks_coupled,
    );

    println!(
        "reachability: list={} select={} pin={} inspect={} copy={} recheck={} issue={} read_range={} deliver={} second_chunk_clean={} render={} close={} share={} sweep={} reject_swap={} reject_revoke={} reject_expire={} readonly_deny={} exec_warn={}",
        reach.list,
        reach.select,
        reach.pin,
        reach.inspect,
        reach.copy,
        reach.recheck,
        reach.issue,
        reach.read_range,
        reach.deliver,
        reach.second_chunk_clean,
        reach.render,
        reach.close,
        reach.share,
        reach.sweep,
        reach.reject_swap,
        reach.reject_revoke,
        reach.reject_expire,
        reach.readonly_deny,
        reach.exec_warn
    );
    println!(
        "coupled_reachability: list={} pin={} issue={} stream={} stop_stream={} revoke={} replace={} switch_proj={} close={} share={} sweep={}",
        c_reach.list,
        c_reach.pin,
        c_reach.issue,
        c_reach.stream,
        c_reach.stop_stream,
        c_reach.revoke,
        c_reach.replace,
        c_reach.switch_proj,
        c_reach.close,
        c_reach.share,
        c_reach.sweep
    );
    let reach_ok = reach.list >= 1
        && reach.select >= 1
        && reach.pin >= 1
        && reach.inspect >= 1
        && reach.copy >= 1
        && reach.recheck >= 1
        && reach.issue >= 1
        && reach.read_range >= 1
        && reach.deliver >= 1
        && reach.second_chunk_clean >= 1
        && reach.render >= 1
        && reach.close >= 1
        && reach.share >= 1
        && reach.sweep >= 1
        && reach.reject_swap >= 1
        && reach.reject_revoke >= 1
        && reach.reject_expire >= 1
        && reach.readonly_deny >= 1
        && reach.exec_warn >= 1;
    let coupled_reach_ok = c_reach.list >= 1
        && c_reach.pin >= 1
        && c_reach.issue >= 1
        && c_reach.stream >= 1
        && c_reach.stop_stream >= 1
        && c_reach.revoke >= 1
        && c_reach.replace >= 1
        && c_reach.switch_proj >= 1
        && c_reach.close >= 1
        && c_reach.share >= 1
        && c_reach.sweep >= 1;
    assert!(reach_ok, "core flow reachability counter missing");
    assert!(coupled_reach_ok, "coupled reachability counter missing");

    println!("-- 단일 결함 변이 검사 (17개 모두 기대 불변식이 잡아야 한다)");
    let mut caught = 0usize;
    let total = 17usize;
    let mut scratch = Reach::default();

    let mut run_mut = |passed: bool| {
        if passed {
            caught += 1;
        }
        ok &= passed;
    };

    run_mut(check_case(
        "M01 skip_ancestor_check",
        init_f1(),
        &CfgF1 {
            skip_ancestor_check: true,
            ..CfgF1::default()
        },
        &F1_FIELDS,
        |s, c| trans_f1(s, c, &mut scratch),
        &["F1"],
        show,
    ));
    run_mut(check_case(
        "M02 nlink_le_one",
        init_f1(),
        &CfgF1 {
            nlink_le_one: true,
            ..CfgF1::default()
        },
        &F1_FIELDS,
        |s, c| trans_f1(s, c, &mut scratch),
        &["F1"],
        show,
    ));
    run_mut(check_case(
        "M03 drop_secret_filter",
        init_f1(),
        &CfgF1 {
            drop_secret_filter: true,
            ..CfgF1::default()
        },
        &F1_FIELDS,
        |s, c| trans_f1(s, c, &mut scratch),
        &["F1"],
        show,
    ));
    run_mut(check_case(
        "M04 omit_project_binding",
        init_f2(),
        &CfgF2 {
            omit_project_binding: true,
            ..CfgF2::default()
        },
        &F2_FIELDS,
        |s, c| trans_f2(s, c, &mut scratch),
        &["F2"],
        show,
    ));
    run_mut(check_case(
        "M05 allow_now_eq_expiry",
        init_f2(),
        &CfgF2 {
            allow_now_eq_expiry: true,
            ..CfgF2::default()
        },
        &F2_FIELDS,
        |s, c| trans_f2(s, c, &mut scratch),
        &["F2"],
        show,
    ));
    run_mut(check_case(
        "M06 keep_streaming_after_revoke",
        init_f2(),
        &CfgF2 {
            keep_streaming_after_revoke: true,
            ..CfgF2::default()
        },
        &F2_FIELDS,
        |s, c| trans_f2(s, c, &mut scratch),
        &["F2"],
        show,
    ));
    let mut_m07_a = collect_obs_f3(&CfgF3 {
        grant_in_frame_url: true,
        secrets: [10, 20, 30, 40],
        ..CfgF3::default()
    });
    let mut_m07_b = collect_obs_f3(&CfgF3 {
        grant_in_frame_url: true,
        secrets: [11, 21, 31, 41],
        ..CfgF3::default()
    });
    let m07_inv = check_case(
        "M07 grant_in_frame_url",
        init_f3([10, 20, 30, 40]),
        &CfgF3 {
            grant_in_frame_url: true,
            ..CfgF3::default()
        },
        &F3_FIELDS,
        |s, c| trans_f3(s, c, &mut scratch),
        &["F3"],
        show,
    );
    let m07_ni = mut_m07_a != mut_m07_b;
    println!(
        "    M07 Non-Interference violation detected: {}",
        if m07_ni { "YES" } else { "NO" }
    );
    run_mut(m07_inv && m07_ni);

    run_mut(check_case(
        "M08 skip_origin_check_on_fetch",
        init_f3([10, 20, 30, 40]),
        &CfgF3 {
            skip_origin_check_on_fetch: true,
            ..CfgF3::default()
        },
        &F3_FIELDS,
        |s, c| trans_f3(s, c, &mut scratch),
        &["F3"],
        show,
    ));
    run_mut(check_case(
        "M09 end_plus_one_slice",
        init_f4(),
        &CfgF4 {
            end_plus_one_slice: true,
            ..CfgF4::default()
        },
        &F4_FIELDS,
        |s, c| trans_f4(s, c, &mut scratch),
        &["F4"],
        show,
    ));
    run_mut(check_case(
        "M10 splice_old_etag",
        init_f4(),
        &CfgF4 {
            splice_old_etag: true,
            ..CfgF4::default()
        },
        &F4_FIELDS,
        |s, c| trans_f4(s, c, &mut scratch),
        &["F4"],
        show,
    ));
    run_mut(check_case(
        "M11 increment_past_end",
        init_f5(),
        &CfgF5 {
            increment_past_end: true,
            ..CfgF5::default()
        },
        &F5_FIELDS,
        |s, c| trans_f5(s, c, &mut scratch),
        &["F5"],
        show,
    ));
    run_mut(check_case(
        "M12 stale_index_after_delete",
        init_f5(),
        &CfgF5 {
            stale_index_after_delete: true,
            ..CfgF5::default()
        },
        &F5_FIELDS,
        |s, c| trans_f5(s, c, &mut scratch),
        &["F5"],
        show,
    ));
    run_mut(check_case(
        "M13 swipe_while_zoomed",
        init_f5(),
        &CfgF5 {
            swipe_while_zoomed: true,
            ..CfgF5::default()
        },
        &F5_FIELDS,
        |s, c| trans_f5(s, c, &mut scratch),
        &["F5"],
        show,
    ));
    run_mut(check_case(
        "M14 commit_stale_generation",
        init_f6(),
        &CfgF6 {
            commit_stale_generation: true,
            ..CfgF6::default()
        },
        &F6_FIELDS,
        |s, c| trans_f6(s, c, &mut scratch),
        &["F6"],
        show,
    ));
    run_mut(check_case(
        "M15 keep_temp_on_close",
        init_f6(),
        &CfgF6 {
            keep_temp_on_close: true,
            ..CfgF6::default()
        },
        &F6_FIELDS,
        |s, c| trans_f6(s, c, &mut scratch),
        &["F6"],
        show,
    ));
    run_mut(check_case(
        "M16 write_ledger_on_read",
        init_f7(),
        &CfgF7 {
            write_ledger_on_read: true,
            ..CfgF7::default()
        },
        &F7_FIELDS,
        |s, c| trans_f7(s, c, &mut scratch),
        &["F7"],
        show,
    ));
    run_mut(check_case(
        "M17 open_without_warning_guard",
        init_f7(),
        &CfgF7 {
            open_without_warning_guard: true,
            ..CfgF7::default()
        },
        &F7_FIELDS,
        |s, c| trans_f7(s, c, &mut scratch),
        &["F7"],
        show,
    ));

    let sink_probe_ok = check_case_with_sinks(
        CaseMeta {
            name: "ProbeF6 omit_share_sweep (sinks)",
            fields: &F6_FIELDS,
            must: &["F6"],
            show,
        },
        init_f6(),
        &CfgF6 {
            omit_share_sweep: true,
            ..CfgF6::default()
        },
        |s, c| trans_f6(s, c, &mut scratch),
        sinks_f6,
    );
    ok &= sink_probe_ok;

    println!("mutations_caught = {caught}/{total}");
    if ok && caught == total {
        println!("결과: 기대대로");
        ExitCode::SUCCESS
    } else {
        println!("결과: !! 기대와 다름");
        ExitCode::FAILURE
    }
}
