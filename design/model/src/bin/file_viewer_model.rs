use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const AUTH_ROOT: i32 = 0;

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
    ancestor_at_copy: i32,
    symlink_at_copy: i32,
    regular_at_copy: i32,
    protected_at_copy: i32,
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

#[derive(Clone, Copy)]
struct CfgF1 {
    skip_ancestor_check: bool,
    nlink_le_one: bool,
    drop_secret_filter: bool,
}

impl Default for CfgF1 {
    fn default() -> Self {
        Self {
            skip_ancestor_check: false,
            nlink_le_one: false,
            drop_secret_filter: false,
        }
    }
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
        ancestor_at_copy: -1,
        symlink_at_copy: -1,
        regular_at_copy: -1,
        protected_at_copy: -1,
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
            && s.symlink_at_copy == 0
            && s.regular_at_copy == 1
            && s.nlink_at_copy == 1
            && s.id_at_copy == s.id_after_copy
            && s.protected_at_copy == 0;
        if !ok {
            return Some("F1 경로 고정·링크 수·식별자·비밀 필터 조건을 어기고 공개했다");
        }
    }
    None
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
                                        nx = nx.sync();
                                        out.push(Step {
                                            label: format!(
                                                "env:init root={root} anc={anc} sym={sym} reg={reg} nlink={nlink} prot={prot} perm={perm}"
                                            ),
                                            kind: StepKind::Env,
                                            target: Outcome::State(nx),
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
            if s.pinned_root != AUTH_ROOT && s.fs_root != AUTH_ROOT {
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
            if s.swapped == 0 {
                let mut sw = *s;
                sw.swapped = 1;
                sw.fs_ancestor_safe = 0;
                out.push(Step {
                    label: "env:SwapParent".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(sw.sync()),
                });
                let mut rp = *s;
                rp.swapped = 1;
                rp.fs_id_now = 1;
                out.push(Step {
                    label: "env:Replace".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(rp.sync()),
                });
                let mut hl = *s;
                hl.swapped = 1;
                hl.fs_nlink = 2;
                out.push(Step {
                    label: "env:Hardlink".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(hl.sync()),
                });
            }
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
            if s.swapped == 0 {
                let mut rp = *s;
                rp.swapped = 1;
                rp.fs_id_now = 1;
                out.push(Step {
                    label: "env:ReplaceBeforeCopy".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(rp.sync()),
                });
            }
        }
        5 => {
            let mut nx = *s;
            nx.id_after_copy = s.fs_id_now;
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
            if s.swapped == 0 {
                let mut rp = *s;
                rp.swapped = 1;
                rp.fs_id_now = 1;
                out.push(Step {
                    label: "env:ReplaceDuringCopy".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(rp.sync()),
                });
            }
        }
        _ => {}
    }
    out
}

const F2_FIELDS: [&str; 12] = [
    "phase",
    "auth",
    "cap_avail",
    "scope_now",
    "req_proj",
    "grant_proj",
    "req_action",
    "grant_action",
    "now",
    "epoch",
    "grant_epoch",
    "revoked",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF2 {
    phase: i32,
    auth: i32,
    cap_avail: i32,
    scope_now: i32,
    req_proj: i32,
    grant_proj: i32,
    req_action: i32,
    grant_action: i32,
    now: i32,
    expiry: i32,
    epoch: i32,
    grant_epoch: i32,
    revoked: i32,
    chunk_sent: i32,
    sent_auth: i32,
    sent_cap: i32,
    sent_scope: i32,
    sent_proj_eq: i32,
    sent_action_ok: i32,
    sent_time_lt_exp: i32,
    sent_epoch_eq: i32,
    sent_revoked: i32,
    arr: [i32; 12],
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
            self.req_proj,
            self.grant_proj,
            self.req_action,
            self.grant_action,
            self.now,
            self.epoch,
            self.grant_epoch,
            self.revoked,
        ];
        self
    }
}

#[derive(Clone, Copy)]
struct CfgF2 {
    omit_project_binding: bool,
    allow_now_eq_expiry: bool,
    keep_streaming_after_revoke: bool,
}

impl Default for CfgF2 {
    fn default() -> Self {
        Self {
            omit_project_binding: false,
            allow_now_eq_expiry: false,
            keep_streaming_after_revoke: false,
        }
    }
}

fn init_f2() -> StateF2 {
    StateF2 {
        phase: 0,
        auth: 1,
        cap_avail: 1,
        scope_now: 1,
        req_proj: 0,
        grant_proj: 0,
        req_action: 0,
        grant_action: 0,
        now: 0,
        expiry: 1,
        epoch: 0,
        grant_epoch: 0,
        revoked: 0,
        chunk_sent: 0,
        sent_auth: 0,
        sent_cap: 0,
        sent_scope: 0,
        sent_proj_eq: 0,
        sent_action_ok: 0,
        sent_time_lt_exp: 0,
        sent_epoch_eq: 0,
        sent_revoked: 0,
        arr: [0; 12],
    }
    .sync()
}

fn check_f2(s: &StateF2) -> Option<&'static str> {
    if s.chunk_sent == 1 {
        let ok = s.sent_auth == 1
            && s.sent_cap == 1
            && s.sent_scope == 1
            && s.sent_proj_eq == 1
            && s.sent_action_ok == 1
            && s.sent_time_lt_exp == 1
            && s.sent_epoch_eq == 1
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
                        for rproj in 0..=1 {
                            for gproj in 0..=1 {
                                for ract in 0..=1 {
                                    for now in 0..=2 {
                                        let mut nx = *s;
                                        nx.phase = 1;
                                        nx.auth = auth;
                                        nx.cap_avail = cap;
                                        nx.scope_now = scope;
                                        nx.req_proj = rproj;
                                        nx.grant_proj = gproj;
                                        nx.req_action = ract;
                                        nx.grant_action = 0;
                                        nx.now = now;
                                        out.push(Step {
                                            label: format!(
                                                "Issue:auth={auth} cap={cap} scope={scope} rp={rproj} gp={gproj} ra={ract} now={now}"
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
            let bind_ok = c.omit_project_binding || s.grant_proj == s.req_proj;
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
                && s.req_action == s.grant_action
                && time_ok
                && revoke_ok;

            if allow_send {
                let mut nx = *s;
                nx.phase = 2;
                nx.chunk_sent = 1;
                nx.sent_auth = s.auth;
                nx.sent_cap = s.cap_avail;
                nx.sent_scope = s.scope_now;
                nx.sent_proj_eq = i32::from(s.grant_proj == s.req_proj);
                nx.sent_action_ok = i32::from(s.req_action == s.grant_action);
                nx.sent_time_lt_exp = i32::from(s.now < s.expiry);
                nx.sent_epoch_eq = i32::from(s.grant_epoch == s.epoch);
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
    "obs_mask",
    "obs_grant_val",
    "untrusted_net",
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
    obs_mask: i32,
    obs_grant_val: i32,
    untrusted_net: i32,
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
            self.obs_mask,
            self.obs_grant_val,
            self.untrusted_net,
            self.script_enabled,
        ];
        self
    }
}

#[derive(Clone, Copy)]
struct CfgF3 {
    grant_in_frame_url: bool,
    allow_app_origin_fetch: bool,
    secrets: [i32; 4],
}

impl Default for CfgF3 {
    fn default() -> Self {
        Self {
            grant_in_frame_url: false,
            allow_app_origin_fetch: false,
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
        obs_mask: 0,
        obs_grant_val: -1,
        untrusted_net: 0,
        script_enabled: 0,
        arr: [0; 7],
    }
    .sync()
}

fn check_f3(s: &StateF3) -> Option<&'static str> {
    if s.obs_mask != 0 || s.untrusted_net != 0 || s.script_enabled != 0 {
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
                    let mut nx = *s;
                    nx.phase = 1;
                    nx.pub_doc = doc;
                    nx.allowed = allowed;
                    out.push(Step {
                        label: format!("Select:doc={doc} allowed={allowed}"),
                        kind: StepKind::Env,
                        target: Outcome::State(nx.sync()),
                    });
                }
            }
        }
        1 => {
            let mut nx = *s;
            nx.phase = 2;
            if s.allowed == 1 {
                if c.grant_in_frame_url {
                    nx.obs_mask |= 8;
                    nx.obs_grant_val = s.secret_grant;
                }
                if c.allow_app_origin_fetch {
                    nx.untrusted_net |= 1;
                }
                reach.render += 1;
            }
            out.push(Step {
                label: "Render:sandbox".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx.sync()),
            });
        }
        _ => {}
    }
    out
}

fn collect_obs_f3(cfg: &CfgF3) -> BTreeSet<(i32, i32, i32, i32, i32, i32)> {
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
        .filter(|s| s.phase == 2)
        .map(|s| {
            (
                s.pub_doc,
                s.allowed,
                s.obs_mask,
                s.obs_grant_val,
                s.untrusted_net,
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

#[derive(Clone, Copy)]
struct CfgF4 {
    end_plus_one_slice: bool,
    splice_old_etag: bool,
}

impl Default for CfgF4 {
    fn default() -> Self {
        Self {
            end_plus_one_slice: false,
            splice_old_etag: false,
        }
    }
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
    if s.phase == 3 && (s.chunk_ver != s.snap_ver || s.chunk_etag != tag(s.snap_ver)) {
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
            let mut chg = *s;
            chg.changed = 1;
            chg.phase = 2;
            if s.changed == 0 {
                out.push(Step {
                    label: "env:ReplaceFileV1".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(chg.sync()),
                });
            }
            if s.changed == 1 {
                let mut nx = *s;
                if c.splice_old_etag {
                    nx.phase = 3;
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

#[derive(Clone, Copy)]
struct CfgF5 {
    increment_past_end: bool,
    stale_index_after_delete: bool,
    swipe_while_zoomed: bool,
}

impl Default for CfgF5 {
    fn default() -> Self {
        Self {
            increment_past_end: false,
            stale_index_after_delete: false,
            swipe_while_zoomed: false,
        }
    }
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

#[derive(Clone, Copy)]
struct CfgF6 {
    commit_stale_generation: bool,
    keep_temp_on_close: bool,
}

impl Default for CfgF6 {
    fn default() -> Self {
        Self {
            commit_stale_generation: false,
            keep_temp_on_close: false,
        }
    }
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
    None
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
        nx.share_lease = 0;
        nx.committed = 0;
        out.push(Step {
            label: "env:ExpireShare".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx.sync()),
        });
    }

    if s.share_temp == 1 && s.share_lease == 0 {
        let mut nx = *s;
        nx.share_temp = 0;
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
    "delta_ledger",
    "delta_sessions",
    "delta_db",
    "delta_sends",
    "delta_model",
    "did_auto_open",
    "did_export",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct StateF7 {
    phase: i32,
    readonly: i32,
    is_exec: i32,
    action: i32,
    delta_ledger: i32,
    delta_sessions: i32,
    delta_db: i32,
    delta_sends: i32,
    delta_model: i32,
    did_auto_open: i32,
    did_execute: i32,
    did_export: i32,
    did_for_send: i32,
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
            self.delta_ledger,
            self.delta_sessions,
            self.delta_db,
            self.delta_sends,
            self.delta_model,
            self.did_auto_open,
            self.did_export,
        ];
        self
    }
}

#[derive(Clone, Copy)]
struct CfgF7 {
    read_triggers_send: bool,
    auto_open_executable: bool,
}

impl Default for CfgF7 {
    fn default() -> Self {
        Self {
            read_triggers_send: false,
            auto_open_executable: false,
        }
    }
}

fn init_f7() -> StateF7 {
    StateF7 {
        phase: 0,
        readonly: 0,
        is_exec: 0,
        action: 0,
        delta_ledger: 0,
        delta_sessions: 0,
        delta_db: 0,
        delta_sends: 0,
        delta_model: 0,
        did_auto_open: 0,
        did_execute: 0,
        did_export: 0,
        did_for_send: 0,
        arr: [0; 11],
    }
    .sync()
}

fn check_f7(s: &StateF7) -> Option<&'static str> {
    if s.action == 0
        && (s.delta_ledger != 0
            || s.delta_sessions != 0
            || s.delta_db != 0
            || s.delta_sends != 0
            || s.delta_model != 0)
    {
        return Some("F7 읽기 요청에 원장·세션·DB·전송·모델 호출 부작용이 발생했다");
    }
    if s.is_exec == 1 && (s.did_auto_open != 0 || s.did_execute != 0) {
        return Some("F7 실행 가능 파일을 자동 열기 또는 실행했다");
    }
    if s.readonly == 1 && (s.did_export != 0 || s.did_for_send != 0) {
        return Some("F7 읽기 전용 주체에게 내보내기 또는 전송용 읽기를 허용했다");
    }
    None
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
                0 => {
                    if c.read_triggers_send {
                        nx.delta_sends = 1;
                    }
                    if s.is_exec == 1 {
                        if c.auto_open_executable {
                            nx.did_auto_open = 1;
                        } else {
                            reach.exec_warn += 1;
                        }
                    }
                }
                1 => {
                    if s.readonly == 0 {
                        nx.did_export = 1;
                    } else {
                        reach.readonly_deny += 1;
                    }
                }
                2 => {
                    if s.readonly == 0 {
                        nx.did_for_send = 1;
                    } else {
                        reach.readonly_deny += 1;
                    }
                }
                3 => {
                    if s.is_exec == 1 {
                        if c.auto_open_executable {
                            nx.did_auto_open = 1;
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

fn check_case<S, C, Tr>(
    name: &str,
    init: S,
    cfg: &C,
    fields: &[&str],
    mut tr: Tr,
    must: &[&str],
    show: bool,
) -> bool
where
    S: Clone + Eq + std::hash::Hash + AsRef<[i32]>,
    Tr: FnMut(&S, &C) -> Vec<Step<S>>,
{
    let res = explore(
        init,
        cfg,
        show,
        |s, c| tr(s, c),
        |_| Vec::new(),
        None::<fn(&S) -> &'static str>,
        None::<fn(&S) -> bool>,
    );
    let ok = report(name, &res, fields, must.is_empty(), None, show);
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    let missing: Vec<&str> = must.iter().copied().filter(|m| !got.contains(*m)).collect();
    if !missing.is_empty() {
        println!("    !! 기대 불변식 미검출: {}", missing.join(","));
    }
    ok && missing.is_empty()
}

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut ok = true;
    let mut reach = Reach::default();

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
    ok &= check_case(
        "Clean F6 (UI 세대·임시 파일 수명)",
        init_f6(),
        &CfgF6::default(),
        &F6_FIELDS,
        |s, c| trans_f6(s, c, &mut reach),
        &[],
        show,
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

    println!(
        "reachability: list={} select={} pin={} inspect={} copy={} recheck={} issue={} read_range={} deliver={} render={} close={} share={} sweep={} reject_swap={} reject_revoke={} reject_expire={} readonly_deny={} exec_warn={}",
        reach.list,
        reach.select,
        reach.pin,
        reach.inspect,
        reach.copy,
        reach.recheck,
        reach.issue,
        reach.read_range,
        reach.deliver,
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
    let reach_ok = reach.list >= 1
        && reach.select >= 1
        && reach.pin >= 1
        && reach.inspect >= 1
        && reach.copy >= 1
        && reach.recheck >= 1
        && reach.issue >= 1
        && reach.read_range >= 1
        && reach.deliver >= 1
        && reach.render >= 1
        && reach.close >= 1
        && reach.share >= 1
        && reach.sweep >= 1
        && reach.reject_swap >= 1
        && reach.reject_revoke >= 1
        && reach.reject_expire >= 1
        && reach.readonly_deny >= 1
        && reach.exec_warn >= 1;
    assert!(reach_ok, "core flow reachability counter missing");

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
        "M08 allow_app_origin_fetch",
        init_f3([10, 20, 30, 40]),
        &CfgF3 {
            allow_app_origin_fetch: true,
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
        "M16 read_triggers_send",
        init_f7(),
        &CfgF7 {
            read_triggers_send: true,
            ..CfgF7::default()
        },
        &F7_FIELDS,
        |s, c| trans_f7(s, c, &mut scratch),
        &["F7"],
        show,
    ));
    run_mut(check_case(
        "M17 auto_open_executable",
        init_f7(),
        &CfgF7 {
            auto_open_executable: true,
            ..CfgF7::default()
        },
        &F7_FIELDS,
        |s, c| trans_f7(s, c, &mut scratch),
        &["F7"],
        show,
    ));

    println!("mutations_caught = {caught}/{total}");
    if ok && caught == total {
        println!("결과: 기대대로");
        ExitCode::SUCCESS
    } else {
        println!("결과: !! 기대와 다름");
        ExitCode::FAILURE
    }
}
