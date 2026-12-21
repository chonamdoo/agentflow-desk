use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const N: usize = 16;
type PState = [i32; N];

const MODE: usize = 0;
const ENTRY: usize = 1;
const KIND: usize = 2;
const OP: usize = 3;
const ORIG_EXP: usize = 4;
const LOAD_EXP: usize = 5;
const UNKNOWN_KEY: usize = 6;
const ACTUAL: usize = 7;
const PHASE: usize = 8;
const EVAL: usize = 9;
const EFFECT: usize = 10;
const HANDOFF: usize = 11;
const ADVANCED: usize = 12;
const SKIPPED: usize = 13;
const OUTPUT_WRITTEN: usize = 14;
const FILE_EFFECT: usize = 15;

const FIELDS: [&str; N] = [
    "mode",
    "entry",
    "kind",
    "op",
    "orig_exp",
    "load_exp",
    "unknown_key",
    "actual",
    "phase",
    "eval",
    "effect",
    "handoff",
    "advanced",
    "skipped",
    "output_written",
    "file_effect",
];

const PROPS: [&str; 10] = ["P1", "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P9", "P10"];

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Mode {
    Authoring = 0,
    Runtime = 1,
    DirectEval = 2,
    RuntimeNumStr = 3,
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Op {
    Equals = 0,
    NotEquals = 1,
    Gt = 2,
    Gte = 3,
    Lt = 4,
    Lte = 5,
    Exists = 6,
    NonEmpty = 7,
}

const ALL_OPS: [Op; 8] = [
    Op::Equals,
    Op::NotEquals,
    Op::Gt,
    Op::Gte,
    Op::Lt,
    Op::Lte,
    Op::Exists,
    Op::NonEmpty,
];

impl Op {
    fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Equals,
            1 => Self::NotEquals,
            2 => Self::Gt,
            3 => Self::Gte,
            4 => Self::Lt,
            5 => Self::Lte,
            6 => Self::Exists,
            7 => Self::NonEmpty,
            _ => unreachable!(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Equals => "equals",
            Self::NotEquals => "not_equals",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::Exists => "exists",
            Self::NonEmpty => "non_empty",
        }
    }

    fn is_eq(self) -> bool {
        matches!(self, Self::Equals | Self::NotEquals)
    }

    fn is_num(self) -> bool {
        matches!(self, Self::Gt | Self::Gte | Self::Lt | Self::Lte)
    }

    fn is_unary(self) -> bool {
        matches!(self, Self::Exists | Self::NonEmpty)
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Expected {
    Absent = 0,
    ExplicitNull = 1,
    Number = 2,
    NonFiniteOrNaN = 3,
    String = 4,
    Bool = 5,
    Array = 6,
    Object = 7,
}

const ALL_EXPECTED: [Expected; 8] = [
    Expected::Absent,
    Expected::ExplicitNull,
    Expected::Number,
    Expected::NonFiniteOrNaN,
    Expected::String,
    Expected::Bool,
    Expected::Array,
    Expected::Object,
];

impl Expected {
    fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Absent,
            1 => Self::ExplicitNull,
            2 => Self::Number,
            3 => Self::NonFiniteOrNaN,
            4 => Self::String,
            5 => Self::Bool,
            6 => Self::Array,
            7 => Self::Object,
            _ => unreachable!(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::ExplicitNull => "null",
            Self::Number => "number",
            Self::NonFiniteOrNaN => "non_finite",
            Self::String => "string",
            Self::Bool => "bool",
            Self::Array => "array",
            Self::Object => "object",
        }
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Entry {
    Create = 0,
    Patch = 1,
    DryRun = 2,
    Start = 3,
    Resume = 4,
}

const ALL_ENTRIES: [Entry; 5] = [
    Entry::Create,
    Entry::Patch,
    Entry::DryRun,
    Entry::Start,
    Entry::Resume,
];

impl Entry {
    fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Create,
            1 => Self::Patch,
            2 => Self::DryRun,
            3 => Self::Start,
            4 => Self::Resume,
            _ => unreachable!(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Patch => "patch",
            Self::DryRun => "dry_run",
            Self::Start => "start",
            Self::Resume => "resume",
        }
    }

    fn is_authoring(self) -> bool {
        matches!(self, Self::Create | Self::Patch)
    }

    fn is_load(self) -> bool {
        matches!(self, Self::DryRun | Self::Start | Self::Resume)
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum StepType {
    Check = 0,
    DecideRule = 1,
}

const ALL_STEP_TYPES: [StepType; 2] = [StepType::Check, StepType::DecideRule];

impl StepType {
    fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Check,
            1 => Self::DecideRule,
            _ => unreachable!(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::DecideRule => "decide_rule",
        }
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum RuntimeVal {
    MissingKey = 0,
    ExplicitNull = 1,
    NumNegOne = 2,
    NumZero = 3,
    NumOne = 4,
    StrX = 5,
    StrSpace = 6,
    BoolFalse = 7,
    BoolTrue = 8,
    EmptyString = 9,
    EmptyArray = 10,
    EmptyObject = 11,
    ArrZero = 12,
    ObjKZero = 13,
    StrZero = 14,
}

const ALL_ACTUAL_14: [RuntimeVal; 14] = [
    RuntimeVal::MissingKey,
    RuntimeVal::ExplicitNull,
    RuntimeVal::NumNegOne,
    RuntimeVal::NumZero,
    RuntimeVal::NumOne,
    RuntimeVal::StrX,
    RuntimeVal::StrSpace,
    RuntimeVal::BoolFalse,
    RuntimeVal::BoolTrue,
    RuntimeVal::EmptyString,
    RuntimeVal::EmptyArray,
    RuntimeVal::EmptyObject,
    RuntimeVal::ArrZero,
    RuntimeVal::ObjKZero,
];

const EQ_EXPECTED_10: [RuntimeVal; 10] = [
    RuntimeVal::ExplicitNull,
    RuntimeVal::NumZero,
    RuntimeVal::StrX,
    RuntimeVal::BoolFalse,
    RuntimeVal::EmptyArray,
    RuntimeVal::EmptyObject,
    RuntimeVal::EmptyString,
    RuntimeVal::BoolTrue,
    RuntimeVal::ArrZero,
    RuntimeVal::ObjKZero,
];

impl RuntimeVal {
    fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::MissingKey,
            1 => Self::ExplicitNull,
            2 => Self::NumNegOne,
            3 => Self::NumZero,
            4 => Self::NumOne,
            5 => Self::StrX,
            6 => Self::StrSpace,
            7 => Self::BoolFalse,
            8 => Self::BoolTrue,
            9 => Self::EmptyString,
            10 => Self::EmptyArray,
            11 => Self::EmptyObject,
            12 => Self::ArrZero,
            13 => Self::ObjKZero,
            14 => Self::StrZero,
            _ => unreachable!(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::MissingKey => "missing",
            Self::ExplicitNull => "null",
            Self::NumNegOne => "-1",
            Self::NumZero => "0",
            Self::NumOne => "1",
            Self::StrX => "\"x\"",
            Self::StrSpace => "\" \"",
            Self::BoolFalse => "false",
            Self::BoolTrue => "true",
            Self::EmptyString => "\"\"",
            Self::EmptyArray => "[]",
            Self::EmptyObject => "{}",
            Self::ArrZero => "[0]",
            Self::ObjKZero => "{\"k\":0}",
            Self::StrZero => "\"0\"",
        }
    }

    fn as_num(self) -> Option<i32> {
        match self {
            Self::NumNegOne => Some(-1),
            Self::NumZero => Some(0),
            Self::NumOne => Some(1),
            _ => None,
        }
    }

    fn as_num_coerced(self, null_as_zero: bool, allow_string: bool) -> Option<i32> {
        match self {
            Self::NumNegOne => Some(-1),
            Self::NumZero => Some(0),
            Self::NumOne => Some(1),
            Self::ExplicitNull if null_as_zero => Some(0),
            Self::StrZero if allow_string => Some(0),
            _ => None,
        }
    }

    fn is_non_empty(self) -> bool {
        matches!(
            self,
            Self::StrX | Self::StrZero | Self::ArrZero | Self::ObjKZero
        )
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Evaluation {
    None = 0,
    True = 1,
    False = 2,
    InputError = 3,
}

impl Evaluation {
    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::True => "true",
            Self::False => "false",
            Self::InputError => "input_error",
        }
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Effect {
    None = 0,
    DefinitionRejected = 1,
    DefinitionSaved = 2,
    Planned = 3,
    CheckPassed = 4,
    CheckFailed = 5,
    Then = 6,
    Else = 7,
    PredicateFailed = 8,
}

impl Effect {
    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::DefinitionRejected => "definition_rejected",
            Self::DefinitionSaved => "definition_saved",
            Self::Planned => "planned",
            Self::CheckPassed => "check_passed",
            Self::CheckFailed => "check_failed",
            Self::Then => "then",
            Self::Else => "else",
            Self::PredicateFailed => "predicate_failed",
        }
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Phase {
    Root = 0,
    Input = 1,
    Loaded = 2,
    Validated = 3,
    Evaluated = 4,
    Done = 5,
}

#[derive(Clone, Copy)]
struct Cfg {
    mode: Mode,
    entry_filter: Option<Entry>,
    m1_no_eq_expected_required: bool,
    m2_no_key_allowlist: bool,
    m3_coerce_absent_to_null_on_load: bool,
    m4a_not_equals_missing_expected_true: bool,
    m4b_not_equals_missing_actual_true: bool,
    m5_error_as_false: bool,
    m6a_numeric_null_as_zero: bool,
    m6b_numeric_allow_string: bool,
    m7_unary_allow_expected: bool,
    m8_unary_missing_key_error: bool,
}

impl Cfg {
    const fn baseline(mode: Mode) -> Self {
        Self {
            mode,
            entry_filter: None,
            m1_no_eq_expected_required: false,
            m2_no_key_allowlist: false,
            m3_coerce_absent_to_null_on_load: false,
            m4a_not_equals_missing_expected_true: false,
            m4b_not_equals_missing_actual_true: false,
            m5_error_as_false: false,
            m6a_numeric_null_as_zero: false,
            m6b_numeric_allow_string: false,
            m7_unary_allow_expected: false,
            m8_unary_missing_key_error: false,
        }
    }
}

fn truth_valid_def(op: Op, exp: Expected, unknown_key: bool) -> bool {
    if unknown_key {
        return false;
    }
    match op {
        Op::Equals | Op::NotEquals => !matches!(exp, Expected::Absent | Expected::NonFiniteOrNaN),
        Op::Gt | Op::Gte | Op::Lt | Op::Lte => exp == Expected::Number,
        Op::Exists | Op::NonEmpty => exp == Expected::Absent,
    }
}

fn truth_eval_authoring(op: Op, orig_exp: Expected, actual: RuntimeVal) -> Evaluation {
    match op {
        Op::Equals => {
            if matches!(orig_exp, Expected::Absent | Expected::NonFiniteOrNaN)
                || actual == RuntimeVal::MissingKey
            {
                Evaluation::InputError
            } else if orig_exp == Expected::ExplicitNull {
                if actual == RuntimeVal::ExplicitNull {
                    Evaluation::True
                } else {
                    Evaluation::False
                }
            } else if orig_exp == Expected::String && actual == RuntimeVal::StrX {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
        Op::NotEquals => {
            if matches!(orig_exp, Expected::Absent | Expected::NonFiniteOrNaN)
                || actual == RuntimeVal::MissingKey
            {
                Evaluation::InputError
            } else if orig_exp == Expected::ExplicitNull {
                if actual == RuntimeVal::ExplicitNull {
                    Evaluation::False
                } else {
                    Evaluation::True
                }
            } else if orig_exp == Expected::String && actual == RuntimeVal::StrX {
                Evaluation::False
            } else {
                Evaluation::True
            }
        }
        Op::Gt | Op::Gte | Op::Lt | Op::Lte => {
            if orig_exp != Expected::Number {
                return Evaluation::InputError;
            }
            let Some(a) = actual.as_num() else {
                return Evaluation::InputError;
            };
            let cmp = match op {
                Op::Gt => a > 0,
                Op::Gte => a >= 0,
                Op::Lt => a < 0,
                Op::Lte => a <= 0,
                _ => unreachable!(),
            };
            if cmp {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
        Op::Exists => {
            if orig_exp != Expected::Absent {
                return Evaluation::InputError;
            }
            if matches!(actual, RuntimeVal::MissingKey | RuntimeVal::ExplicitNull) {
                Evaluation::False
            } else {
                Evaluation::True
            }
        }
        Op::NonEmpty => {
            if orig_exp != Expected::Absent {
                return Evaluation::InputError;
            }
            if actual.is_non_empty() {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
    }
}

fn truth_eval_runtime(op: Op, exp: RuntimeVal, actual: RuntimeVal) -> Evaluation {
    match op {
        Op::Equals => {
            if actual == RuntimeVal::MissingKey || exp == RuntimeVal::MissingKey {
                Evaluation::InputError
            } else if actual == exp {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
        Op::NotEquals => {
            if actual == RuntimeVal::MissingKey || exp == RuntimeVal::MissingKey {
                Evaluation::InputError
            } else if actual != exp {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
        Op::Gt | Op::Gte | Op::Lt | Op::Lte => {
            let (Some(a), Some(e)) = (actual.as_num(), exp.as_num()) else {
                return Evaluation::InputError;
            };
            let cmp = match op {
                Op::Gt => a > e,
                Op::Gte => a >= e,
                Op::Lt => a < e,
                Op::Lte => a <= e,
                _ => unreachable!(),
            };
            if cmp {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
        Op::Exists => {
            if exp != RuntimeVal::MissingKey {
                return Evaluation::InputError;
            }
            if matches!(actual, RuntimeVal::MissingKey | RuntimeVal::ExplicitNull) {
                Evaluation::False
            } else {
                Evaluation::True
            }
        }
        Op::NonEmpty => {
            if exp != RuntimeVal::MissingKey {
                return Evaluation::InputError;
            }
            if actual.is_non_empty() {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
    }
}

fn impl_load_expected(op: Op, orig: Expected, entry: Entry, cfg: &Cfg) -> Expected {
    if cfg.m3_coerce_absent_to_null_on_load
        && entry.is_load()
        && op.is_eq()
        && orig == Expected::Absent
    {
        Expected::ExplicitNull
    } else {
        orig
    }
}

fn impl_validate_def(op: Op, loaded: Expected, unknown_key: bool, cfg: &Cfg) -> bool {
    if unknown_key && !cfg.m2_no_key_allowlist {
        return false;
    }
    match op {
        Op::Equals => {
            if loaded == Expected::NonFiniteOrNaN {
                return false;
            }
            if loaded == Expected::Absent {
                return cfg.m1_no_eq_expected_required;
            }
            true
        }
        Op::NotEquals => {
            if loaded == Expected::NonFiniteOrNaN {
                return false;
            }
            if loaded == Expected::Absent {
                return cfg.m1_no_eq_expected_required || cfg.m4a_not_equals_missing_expected_true;
            }
            true
        }
        Op::Gt | Op::Gte | Op::Lt | Op::Lte => {
            loaded == Expected::Number
                || (cfg.m6b_numeric_allow_string && loaded == Expected::String)
        }
        Op::Exists | Op::NonEmpty => {
            loaded == Expected::Absent
                || (cfg.m7_unary_allow_expected && loaded != Expected::NonFiniteOrNaN)
        }
    }
}

fn impl_eval_authoring(op: Op, loaded: Expected, actual: RuntimeVal, cfg: &Cfg) -> Evaluation {
    let raw = match op {
        Op::Equals => {
            if loaded == Expected::NonFiniteOrNaN {
                Evaluation::InputError
            } else if loaded == Expected::Absent {
                if cfg.m1_no_eq_expected_required {
                    Evaluation::False
                } else {
                    Evaluation::InputError
                }
            } else if actual == RuntimeVal::MissingKey {
                Evaluation::InputError
            } else if loaded == Expected::ExplicitNull {
                if actual == RuntimeVal::ExplicitNull {
                    Evaluation::True
                } else {
                    Evaluation::False
                }
            } else if loaded == Expected::String && actual == RuntimeVal::StrX {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
        Op::NotEquals => {
            if loaded == Expected::NonFiniteOrNaN {
                Evaluation::InputError
            } else if loaded == Expected::Absent {
                if cfg.m4a_not_equals_missing_expected_true {
                    Evaluation::True
                } else {
                    Evaluation::InputError
                }
            } else if actual == RuntimeVal::MissingKey {
                if cfg.m4b_not_equals_missing_actual_true {
                    Evaluation::True
                } else {
                    Evaluation::InputError
                }
            } else if loaded == Expected::ExplicitNull {
                if actual == RuntimeVal::ExplicitNull {
                    Evaluation::False
                } else {
                    Evaluation::True
                }
            } else if loaded == Expected::String && actual == RuntimeVal::StrX {
                Evaluation::False
            } else {
                Evaluation::True
            }
        }
        Op::Gt | Op::Gte | Op::Lt | Op::Lte => {
            let exp_num = match loaded {
                Expected::Number => Some(0),
                Expected::String if cfg.m6b_numeric_allow_string => Some(0),
                _ => None,
            };
            let act_num =
                actual.as_num_coerced(cfg.m6a_numeric_null_as_zero, cfg.m6b_numeric_allow_string);
            match (act_num, exp_num) {
                (Some(a), Some(e)) => {
                    let cmp = match op {
                        Op::Gt => a > e,
                        Op::Gte => a >= e,
                        Op::Lt => a < e,
                        Op::Lte => a <= e,
                        _ => unreachable!(),
                    };
                    if cmp {
                        Evaluation::True
                    } else {
                        Evaluation::False
                    }
                }
                _ => Evaluation::InputError,
            }
        }
        Op::Exists => {
            if loaded != Expected::Absent && !cfg.m7_unary_allow_expected {
                return Evaluation::InputError;
            }
            if matches!(actual, RuntimeVal::MissingKey | RuntimeVal::ExplicitNull) {
                Evaluation::False
            } else {
                Evaluation::True
            }
        }
        Op::NonEmpty => {
            if loaded != Expected::Absent && !cfg.m7_unary_allow_expected {
                return Evaluation::InputError;
            }
            if actual.is_non_empty() {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
    };
    if raw == Evaluation::InputError && cfg.m5_error_as_false {
        Evaluation::False
    } else {
        raw
    }
}

fn impl_eval_runtime(op: Op, exp: RuntimeVal, actual: RuntimeVal, cfg: &Cfg) -> Evaluation {
    let raw = match op {
        Op::Equals => {
            if actual == RuntimeVal::MissingKey || exp == RuntimeVal::MissingKey {
                Evaluation::InputError
            } else if actual == exp {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
        Op::NotEquals => {
            if exp == RuntimeVal::MissingKey {
                if cfg.m4a_not_equals_missing_expected_true {
                    Evaluation::True
                } else {
                    Evaluation::InputError
                }
            } else if actual == RuntimeVal::MissingKey {
                if cfg.m4b_not_equals_missing_actual_true {
                    Evaluation::True
                } else {
                    Evaluation::InputError
                }
            } else if actual != exp {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
        Op::Gt | Op::Gte | Op::Lt | Op::Lte => {
            let a =
                actual.as_num_coerced(cfg.m6a_numeric_null_as_zero, cfg.m6b_numeric_allow_string);
            let e = exp.as_num_coerced(cfg.m6a_numeric_null_as_zero, cfg.m6b_numeric_allow_string);
            match (a, e) {
                (Some(av), Some(ev)) => {
                    let cmp = match op {
                        Op::Gt => av > ev,
                        Op::Gte => av >= ev,
                        Op::Lt => av < ev,
                        Op::Lte => av <= ev,
                        _ => unreachable!(),
                    };
                    if cmp {
                        Evaluation::True
                    } else {
                        Evaluation::False
                    }
                }
                _ => Evaluation::InputError,
            }
        }
        Op::Exists => {
            if exp != RuntimeVal::MissingKey && !cfg.m7_unary_allow_expected {
                return Evaluation::InputError;
            }
            if actual == RuntimeVal::MissingKey && cfg.m8_unary_missing_key_error {
                return Evaluation::InputError;
            }
            if matches!(actual, RuntimeVal::MissingKey | RuntimeVal::ExplicitNull) {
                Evaluation::False
            } else {
                Evaluation::True
            }
        }
        Op::NonEmpty => {
            if exp != RuntimeVal::MissingKey && !cfg.m7_unary_allow_expected {
                return Evaluation::InputError;
            }
            if actual == RuntimeVal::MissingKey && cfg.m8_unary_missing_key_error {
                return Evaluation::InputError;
            }
            if actual.is_non_empty() {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }
    };
    if raw == Evaluation::InputError && cfg.m5_error_as_false {
        Evaluation::False
    } else {
        raw
    }
}

fn apply_step(kind: StepType, eval: Evaluation) -> (Effect, i32, i32, i32, i32) {
    match (kind, eval) {
        (StepType::Check, Evaluation::True) => (Effect::CheckPassed, 1, 0, 1, 1),
        (StepType::Check, Evaluation::False) => (Effect::CheckFailed, 0, 0, 1, 0),
        (StepType::Check, Evaluation::InputError) => (Effect::PredicateFailed, 0, 0, 0, 0),
        (StepType::DecideRule, Evaluation::True) => (Effect::Then, 1, 1, 1, 0),
        (StepType::DecideRule, Evaluation::False) => (Effect::Else, 1, 0, 1, 1),
        (StepType::DecideRule, Evaluation::InputError) => (Effect::PredicateFailed, 0, 0, 0, 0),
        (_, Evaluation::None) => unreachable!(),
    }
}

fn rep_actual_for_authoring(op: Op) -> RuntimeVal {
    match op {
        Op::NotEquals => RuntimeVal::StrX,
        Op::Gt | Op::Gte | Op::Lt | Op::Lte => RuntimeVal::NumZero,
        _ => RuntimeVal::ExplicitNull,
    }
}

fn runtime_expected_for_op(op: Op) -> &'static [RuntimeVal] {
    if op.is_eq() {
        &EQ_EXPECTED_10
    } else if op.is_num() {
        &[RuntimeVal::NumZero]
    } else {
        &[RuntimeVal::MissingKey]
    }
}

fn push_viol(steps: &mut Vec<Step<PState>>, msg: String) {
    steps.push(Step {
        label: "viol".to_string(),
        kind: StepKind::Env,
        target: Outcome::ViolOwned(msg),
    });
}

fn transitions(s: &PState, cfg: &Cfg) -> Vec<Step<PState>> {
    let mut out = Vec::new();
    let mode = s[MODE];
    let phase = s[PHASE];

    if phase == Phase::Root as i32 {
        match cfg.mode {
            Mode::Authoring => {
                for entry in ALL_ENTRIES {
                    if let Some(only) = cfg.entry_filter
                        && entry != only
                    {
                        continue;
                    }
                    for kind in ALL_STEP_TYPES {
                        for op in ALL_OPS {
                            for orig_exp in ALL_EXPECTED {
                                for unknown_key in [0, 1] {
                                    let actual = rep_actual_for_authoring(op);
                                    let ns = [
                                        Mode::Authoring as i32,
                                        entry as i32,
                                        kind as i32,
                                        op as i32,
                                        orig_exp as i32,
                                        orig_exp as i32,
                                        unknown_key,
                                        actual as i32,
                                        Phase::Input as i32,
                                        Evaluation::None as i32,
                                        Effect::None as i32,
                                        0,
                                        0,
                                        0,
                                        0,
                                        0,
                                    ];
                                    out.push(Step {
                                        label: format!(
                                            "init entry={} kind={} op={} exp={} unknown={unknown_key}",
                                            entry.name(),
                                            kind.name(),
                                            op.name(),
                                            orig_exp.name(),
                                        ),
                                        kind: StepKind::Prog,
                                        target: Outcome::State(ns),
                                    });
                                }
                            }
                        }
                    }
                }
            }
            Mode::Runtime => {
                for kind in ALL_STEP_TYPES {
                    for op in ALL_OPS {
                        for &exp in runtime_expected_for_op(op) {
                            for actual in ALL_ACTUAL_14 {
                                let ns = [
                                    Mode::Runtime as i32,
                                    Entry::Start as i32,
                                    kind as i32,
                                    op as i32,
                                    exp as i32,
                                    exp as i32,
                                    0,
                                    actual as i32,
                                    Phase::Input as i32,
                                    Evaluation::None as i32,
                                    Effect::None as i32,
                                    0,
                                    0,
                                    0,
                                    0,
                                    0,
                                ];
                                out.push(Step {
                                    label: format!(
                                        "rt kind={} op={} exp={} actual={}",
                                        kind.name(),
                                        op.name(),
                                        exp.name(),
                                        actual.name(),
                                    ),
                                    kind: StepKind::Prog,
                                    target: Outcome::State(ns),
                                });
                            }
                        }
                    }
                }
            }
            Mode::DirectEval => {
                for kind in ALL_STEP_TYPES {
                    for (op, exp, actual) in [
                        (Op::NotEquals, Expected::Absent, RuntimeVal::StrX),
                        (Op::Equals, Expected::Absent, RuntimeVal::ExplicitNull),
                        (Op::Gt, Expected::ExplicitNull, RuntimeVal::NumOne),
                        (Op::Exists, Expected::ExplicitNull, RuntimeVal::StrX),
                    ] {
                        let ns = [
                            Mode::DirectEval as i32,
                            Entry::Start as i32,
                            kind as i32,
                            op as i32,
                            exp as i32,
                            exp as i32,
                            0,
                            actual as i32,
                            Phase::Input as i32,
                            Evaluation::None as i32,
                            Effect::None as i32,
                            0,
                            0,
                            0,
                            0,
                            0,
                        ];
                        out.push(Step {
                            label: format!(
                                "direct kind={} op={} exp={} actual={}",
                                kind.name(),
                                op.name(),
                                exp.name(),
                                actual.name(),
                            ),
                            kind: StepKind::Prog,
                            target: Outcome::State(ns),
                        });
                    }
                }
            }
            Mode::RuntimeNumStr => {
                for kind in ALL_STEP_TYPES {
                    for op in [Op::Gt, Op::Gte, Op::Lt, Op::Lte] {
                        let ns = [
                            Mode::RuntimeNumStr as i32,
                            Entry::Start as i32,
                            kind as i32,
                            op as i32,
                            RuntimeVal::NumZero as i32,
                            RuntimeVal::NumZero as i32,
                            0,
                            RuntimeVal::StrZero as i32,
                            Phase::Input as i32,
                            Evaluation::None as i32,
                            Effect::None as i32,
                            0,
                            0,
                            0,
                            0,
                            0,
                        ];
                        out.push(Step {
                            label: format!(
                                "numstr kind={} op={} exp=0 actual=\"0\"",
                                kind.name(),
                                op.name(),
                            ),
                            kind: StepKind::Prog,
                            target: Outcome::State(ns),
                        });
                    }
                }
            }
        }
        return out;
    }

    if phase == Phase::Done as i32 {
        return out;
    }

    if mode == Mode::Authoring as i32 {
        let entry = Entry::from_i32(s[ENTRY]);
        let kind = StepType::from_i32(s[KIND]);
        let op = Op::from_i32(s[OP]);
        let orig_exp = Expected::from_i32(s[ORIG_EXP]);
        let load_exp = Expected::from_i32(s[LOAD_EXP]);
        let unknown_key = s[UNKNOWN_KEY] != 0;
        let actual = RuntimeVal::from_i32(s[ACTUAL]);

        if phase == Phase::Input as i32 {
            let loaded = impl_load_expected(op, orig_exp, entry, cfg);
            let mut ns = *s;
            ns[LOAD_EXP] = loaded as i32;
            ns[PHASE] = Phase::Loaded as i32;
            out.push(Step {
                label: format!(
                    "load entry={} op={} orig={} loaded={}",
                    entry.name(),
                    op.name(),
                    orig_exp.name(),
                    loaded.name()
                ),
                kind: StepKind::Prog,
                target: Outcome::State(ns),
            });
            if entry.is_load() && loaded != orig_exp {
                push_viol(
                    &mut out,
                    format!(
                        "P3 조회 후 expected 변질: entry={} op={} orig={} loaded={}",
                        entry.name(),
                        op.name(),
                        orig_exp.name(),
                        loaded.name(),
                    ),
                );
            }
            return out;
        }

        if phase == Phase::Loaded as i32 {
            let accepted = impl_validate_def(op, load_exp, unknown_key, cfg);
            let expected_valid = truth_valid_def(op, orig_exp, unknown_key);
            let mut ns = *s;
            if !accepted {
                ns[PHASE] = Phase::Done as i32;
                ns[EFFECT] = Effect::DefinitionRejected as i32;
                out.push(Step {
                    label: format!(
                        "reject entry={} op={} loaded={} unknown={}",
                        entry.name(),
                        op.name(),
                        load_exp.name(),
                        u8::from(unknown_key)
                    ),
                    kind: StepKind::Prog,
                    target: Outcome::State(ns),
                });
                if entry.is_authoring() && expected_valid {
                    push_viol(
                        &mut out,
                        format!(
                            "P1 유효 작성 정의 거절: entry={} op={} orig={}",
                            entry.name(),
                            op.name(),
                            orig_exp.name(),
                        ),
                    );
                }
                if entry.is_load() && expected_valid {
                    push_viol(
                        &mut out,
                        format!(
                            "P4 유효 저장 정의 거절: entry={} op={} orig={}",
                            entry.name(),
                            op.name(),
                            orig_exp.name(),
                        ),
                    );
                }
                if ns[HANDOFF] != 0 {
                    push_viol(
                        &mut out,
                        format!(
                            "P4 거절 시 인계 소비 발생: entry={} op={} orig={}",
                            entry.name(),
                            op.name(),
                            orig_exp.name(),
                        ),
                    );
                }
                return out;
            }

            if entry.is_authoring() {
                ns[PHASE] = Phase::Done as i32;
                ns[EFFECT] = Effect::DefinitionSaved as i32;
            } else if entry == Entry::DryRun {
                ns[PHASE] = Phase::Done as i32;
                ns[EFFECT] = Effect::Planned as i32;
            } else {
                ns[PHASE] = Phase::Validated as i32;
                ns[HANDOFF] = i32::from(entry == Entry::Resume);
            }
            out.push(Step {
                label: format!(
                    "accept entry={} op={} loaded={} unknown={}",
                    entry.name(),
                    op.name(),
                    load_exp.name(),
                    u8::from(unknown_key)
                ),
                kind: StepKind::Prog,
                target: Outcome::State(ns),
            });
            if entry.is_authoring() && !expected_valid {
                push_viol(
                    &mut out,
                    format!(
                        "P1 잘못된 작성 정의 승인: entry={} op={} orig={} unknown={}",
                        entry.name(),
                        op.name(),
                        orig_exp.name(),
                        u8::from(unknown_key),
                    ),
                );
            }
            if unknown_key {
                push_viol(
                    &mut out,
                    format!(
                        "P2 알 수 없는 키 승인: entry={} op={} orig={}",
                        entry.name(),
                        op.name(),
                        orig_exp.name(),
                    ),
                );
            }
            if entry.is_load() && !expected_valid {
                push_viol(
                    &mut out,
                    format!(
                        "P4 잘못된 저장 정의 통과: entry={} op={} orig={} loaded={} handoff={}",
                        entry.name(),
                        op.name(),
                        orig_exp.name(),
                        load_exp.name(),
                        ns[HANDOFF],
                    ),
                );
            }
            return out;
        }

        if phase == Phase::Validated as i32 {
            let eval = impl_eval_authoring(op, load_exp, actual, cfg);
            let mut ns = *s;
            ns[EVAL] = eval as i32;
            ns[PHASE] = Phase::Evaluated as i32;
            out.push(Step {
                label: format!(
                    "eval op={} loaded={} actual={} result={}",
                    op.name(),
                    load_exp.name(),
                    actual.name(),
                    eval.name()
                ),
                kind: StepKind::Prog,
                target: Outcome::State(ns),
            });
            if op.is_num()
                && (orig_exp != Expected::Number || actual.as_num().is_none())
                && eval != Evaluation::InputError
            {
                push_viol(
                    &mut out,
                    format!(
                        "P6 숫자 비교 비유한 입력 평가: op={} orig={} actual={} eval={}",
                        op.name(),
                        orig_exp.name(),
                        actual.name(),
                        eval.name(),
                    ),
                );
            }
            return out;
        }

        if phase == Phase::Evaluated as i32 {
            let eval = match s[EVAL] {
                1 => Evaluation::True,
                2 => Evaluation::False,
                3 => Evaluation::InputError,
                _ => unreachable!(),
            };
            let expected_eval = truth_eval_authoring(op, orig_exp, actual);
            let (effect, advanced, skipped, output_written, file_effect) = apply_step(kind, eval);
            let mut ns = *s;
            ns[EFFECT] = effect as i32;
            ns[ADVANCED] = advanced;
            ns[SKIPPED] = skipped;
            ns[OUTPUT_WRITTEN] = output_written;
            ns[FILE_EFFECT] = file_effect;
            ns[PHASE] = Phase::Done as i32;
            out.push(Step {
                label: format!(
                    "step kind={} eval={} effect={}",
                    kind.name(),
                    eval.name(),
                    effect.name()
                ),
                kind: StepKind::Prog,
                target: Outcome::State(ns),
            });
            if expected_eval == Evaluation::InputError {
                if matches!(effect, Effect::CheckPassed | Effect::Then | Effect::Else)
                    || skipped != 0
                    || file_effect != 0
                {
                    push_viol(
                        &mut out,
                        format!(
                            "P8 입력 오류에서 진행·분기 발생: kind={} op={} effect={}",
                            kind.name(),
                            op.name(),
                            effect.name(),
                        ),
                    );
                }
                if advanced != 0 || output_written != 0 || skipped != 0 || file_effect != 0 {
                    push_viol(
                        &mut out,
                        format!(
                            "P9 입력 오류 단계 상태 변경: kind={} op={} advanced={advanced} output={output_written}",
                            kind.name(),
                            op.name(),
                        ),
                    );
                }
                if effect != Effect::PredicateFailed {
                    push_viol(
                        &mut out,
                        format!(
                            "P10 입력 오류와 거짓 결과 미구분: kind={} op={} effect={}",
                            kind.name(),
                            op.name(),
                            effect.name(),
                        ),
                    );
                }
            }
            return out;
        }
        return out;
    }

    let kind = StepType::from_i32(s[KIND]);
    let op = Op::from_i32(s[OP]);
    let exp = if mode == Mode::DirectEval as i32 {
        match Expected::from_i32(s[ORIG_EXP]) {
            Expected::Absent => RuntimeVal::MissingKey,
            Expected::ExplicitNull => RuntimeVal::ExplicitNull,
            _ => unreachable!(),
        }
    } else {
        RuntimeVal::from_i32(s[ORIG_EXP])
    };
    let actual = RuntimeVal::from_i32(s[ACTUAL]);

    if phase == Phase::Input as i32 {
        let eval = impl_eval_runtime(op, exp, actual, cfg);
        let expected_eval = truth_eval_runtime(op, exp, actual);
        let mut ns = *s;
        ns[EVAL] = eval as i32;
        ns[PHASE] = Phase::Evaluated as i32;
        out.push(Step {
            label: format!(
                "eval op={} exp={} actual={} result={}",
                op.name(),
                exp.name(),
                actual.name(),
                eval.name()
            ),
            kind: StepKind::Prog,
            target: Outcome::State(ns),
        });
        if op.is_eq() && actual == RuntimeVal::MissingKey && eval != Evaluation::InputError {
            push_viol(
                &mut out,
                format!(
                    "P5 동등 비교 실제 키 누락 평가: op={} exp={} eval={}",
                    op.name(),
                    exp.name(),
                    eval.name(),
                ),
            );
        }
        if op.is_num()
            && (actual.as_num().is_none() || exp.as_num().is_none())
            && eval != Evaluation::InputError
        {
            push_viol(
                &mut out,
                format!(
                    "P6 숫자 비교 비숫자 평가: op={} exp={} actual={} eval={}",
                    op.name(),
                    exp.name(),
                    actual.name(),
                    eval.name(),
                ),
            );
        }
        if op.is_unary()
            && matches!(actual, RuntimeVal::MissingKey | RuntimeVal::ExplicitNull)
            && eval != Evaluation::False
        {
            push_viol(
                &mut out,
                format!(
                    "P7 단항 연산자 누락·null 비거짓: op={} actual={} eval={}",
                    op.name(),
                    actual.name(),
                    eval.name(),
                ),
            );
        }
        if mode == Mode::DirectEval as i32
            && expected_eval == Evaluation::InputError
            && eval != Evaluation::InputError
        {
            push_viol(
                &mut out,
                format!(
                    "P4 직접 평가에서 잘못된 정의 통과: op={} exp={} actual={} eval={}",
                    op.name(),
                    exp.name(),
                    actual.name(),
                    eval.name(),
                ),
            );
        }
        return out;
    }

    if phase == Phase::Evaluated as i32 {
        let eval = match s[EVAL] {
            1 => Evaluation::True,
            2 => Evaluation::False,
            3 => Evaluation::InputError,
            _ => unreachable!(),
        };
        let expected_eval = truth_eval_runtime(op, exp, actual);
        let (effect, advanced, skipped, output_written, file_effect) = apply_step(kind, eval);
        let mut ns = *s;
        ns[EFFECT] = effect as i32;
        ns[ADVANCED] = advanced;
        ns[SKIPPED] = skipped;
        ns[OUTPUT_WRITTEN] = output_written;
        ns[FILE_EFFECT] = file_effect;
        ns[PHASE] = Phase::Done as i32;
        out.push(Step {
            label: format!(
                "step kind={} eval={} effect={}",
                kind.name(),
                eval.name(),
                effect.name()
            ),
            kind: StepKind::Prog,
            target: Outcome::State(ns),
        });
        if expected_eval == Evaluation::InputError {
            if matches!(effect, Effect::CheckPassed | Effect::Then | Effect::Else)
                || skipped != 0
                || file_effect != 0
            {
                push_viol(
                    &mut out,
                    format!(
                        "P8 입력 오류에서 진행·분기 발생: kind={} op={} exp={} actual={} effect={}",
                        kind.name(),
                        op.name(),
                        exp.name(),
                        actual.name(),
                        effect.name(),
                    ),
                );
            }
            if advanced != 0 || output_written != 0 || skipped != 0 || file_effect != 0 {
                push_viol(
                    &mut out,
                    format!(
                        "P9 입력 오류 단계 상태 변경: kind={} op={} advanced={advanced} output={output_written}",
                        kind.name(),
                        op.name(),
                    ),
                );
            }
            if effect != Effect::PredicateFailed {
                push_viol(
                    &mut out,
                    format!(
                        "P10 입력 오류와 거짓 결과 미구분: kind={} op={} effect={}",
                        kind.name(),
                        op.name(),
                        effect.name(),
                    ),
                );
            }
        }
        return out;
    }

    out
}

fn no_sinks(_: &PState) -> Vec<&'static str> {
    Vec::new()
}

fn no_cyc(_: &PState) -> &'static str {
    "C"
}

fn is_done(s: &PState) -> bool {
    s[PHASE] == Phase::Done as i32
}

fn init_state() -> PState {
    [0; N]
}

fn run_case(
    name: &str,
    cfg: &Cfg,
    expect_clean: bool,
    required_props: &[&str],
    trace_mode: bool,
) -> (bool, Vec<String>, af_design_model::ExploreResult<PState>) {
    let res = explore(
        init_state(),
        cfg,
        trace_mode,
        transitions,
        no_sinks,
        Some(no_cyc),
        Some(is_done),
    );
    let ok_clean = report(
        name,
        &res,
        &FIELDS,
        expect_clean,
        if trace_mode || !expect_clean {
            Some(&PROPS)
        } else {
            None
        },
        trace_mode,
    );
    let got = found(&res);
    let got_set: BTreeSet<&str> = got.iter().map(String::as_str).collect();
    let req_ok = required_props.iter().all(|p| got_set.contains(p));
    if !expect_clean && !req_ok {
        println!(
            "    !! 필수 기대 성질 누락 (필수: {:?}, 실제: {:?})",
            required_props, got
        );
    }
    (ok_clean && req_ok, got, res)
}

#[derive(Clone, Copy)]
enum RawOp {
    Missing,
    NonString,
    Str(&'static str),
}

#[derive(Clone, Copy)]
struct StructuralInput<'a> {
    name: &'static str,
    is_object: bool,
    state_key: Option<&'a str>,
    op: RawOp,
    unknown_key: bool,
    expected: Expected,
}

fn validate_structural(input: &StructuralInput<'_>, cfg: &Cfg) -> bool {
    if !input.is_object {
        return false;
    }
    let Some(key) = input.state_key else {
        return false;
    };
    let trimmed = key.trim();
    let char_len = trimmed.chars().count();
    if char_len == 0 || char_len > 128 {
        return false;
    }
    let op = match input.op {
        RawOp::Str("equals") => Op::Equals,
        RawOp::Str("not_equals") => Op::NotEquals,
        RawOp::Str("gt") => Op::Gt,
        RawOp::Str("gte") => Op::Gte,
        RawOp::Str("lt") => Op::Lt,
        RawOp::Str("lte") => Op::Lte,
        RawOp::Str("exists") => Op::Exists,
        RawOp::Str("non_empty") => Op::NonEmpty,
        RawOp::Missing | RawOp::NonString | RawOp::Str(_) => return false,
    };
    impl_validate_def(op, input.expected, input.unknown_key, cfg)
}

fn check_structural_cases() -> bool {
    let baseline = Cfg::baseline(Mode::Authoring);
    let mut m2 = baseline;
    m2.m2_no_key_allowlist = true;
    let key_128 = "k".repeat(128);
    let key_mb_128 = "가".repeat(128);
    let key_129 = "k".repeat(129);
    let invalid_cases = [
        StructuralInput {
            name: "missing_object",
            is_object: false,
            state_key: None,
            op: RawOp::Missing,
            unknown_key: false,
            expected: Expected::Absent,
        },
        StructuralInput {
            name: "missing_state_key",
            is_object: true,
            state_key: None,
            op: RawOp::Str("exists"),
            unknown_key: false,
            expected: Expected::Absent,
        },
        StructuralInput {
            name: "empty_state_key",
            is_object: true,
            state_key: Some(""),
            op: RawOp::Str("exists"),
            unknown_key: false,
            expected: Expected::Absent,
        },
        StructuralInput {
            name: "whitespace_state_key",
            is_object: true,
            state_key: Some("   "),
            op: RawOp::Str("exists"),
            unknown_key: false,
            expected: Expected::Absent,
        },
        StructuralInput {
            name: "state_key_129_chars",
            is_object: true,
            state_key: Some(key_129.as_str()),
            op: RawOp::Str("exists"),
            unknown_key: false,
            expected: Expected::Absent,
        },
        StructuralInput {
            name: "missing_op",
            is_object: true,
            state_key: Some("k"),
            op: RawOp::Missing,
            unknown_key: false,
            expected: Expected::ExplicitNull,
        },
        StructuralInput {
            name: "non_string_op",
            is_object: true,
            state_key: Some("k"),
            op: RawOp::NonString,
            unknown_key: false,
            expected: Expected::ExplicitNull,
        },
        StructuralInput {
            name: "unsupported_op",
            is_object: true,
            state_key: Some("k"),
            op: RawOp::Str("contains"),
            unknown_key: false,
            expected: Expected::ExplicitNull,
        },
        StructuralInput {
            name: "unknown_key_only",
            is_object: true,
            state_key: Some("k"),
            op: RawOp::Str("equals"),
            unknown_key: true,
            expected: Expected::Absent,
        },
        StructuralInput {
            name: "expected_and_typo_key",
            is_object: true,
            state_key: Some("k"),
            op: RawOp::Str("equals"),
            unknown_key: true,
            expected: Expected::ExplicitNull,
        },
    ];
    let valid_cases = [
        StructuralInput {
            name: "valid_equals_null",
            is_object: true,
            state_key: Some("k"),
            op: RawOp::Str("equals"),
            unknown_key: false,
            expected: Expected::ExplicitNull,
        },
        StructuralInput {
            name: "valid_state_key_128_chars",
            is_object: true,
            state_key: Some(key_128.as_str()),
            op: RawOp::Str("exists"),
            unknown_key: false,
            expected: Expected::Absent,
        },
        StructuralInput {
            name: "valid_multibyte_128_chars",
            is_object: true,
            state_key: Some(key_mb_128.as_str()),
            op: RawOp::Str("exists"),
            unknown_key: false,
            expected: Expected::Absent,
        },
    ];
    let mut rejected = 0usize;
    for case in &invalid_cases {
        if !validate_structural(case, &baseline) {
            rejected += 1;
        } else {
            println!("    !! 구조 오류 통과: {}", case.name);
        }
    }
    let mut accepted = 0usize;
    for case in &valid_cases {
        if validate_structural(case, &baseline) {
            accepted += 1;
        } else {
            println!("    !! 정상 구조 거절: {}", case.name);
        }
    }
    let m2_leaks_typo = validate_structural(&invalid_cases[9], &m2);
    if !m2_leaks_typo {
        println!("    !! M2 변이에서 expected_and_typo_key 미검출");
    }
    let ok = rejected == invalid_cases.len() && accepted == valid_cases.len() && m2_leaks_typo;
    println!(
        "구조 오류 거절 검사: {rejected}/{}, 정상 구조 허용 검사: {accepted}/{}",
        invalid_cases.len(),
        valid_cases.len(),
    );
    ok
}

fn check_matrix_counts(
    auth_res: &af_design_model::ExploreResult<PState>,
    rt_res: &af_design_model::ExploreResult<PState>,
) -> bool {
    let baseline_auth = Cfg::baseline(Mode::Authoring);
    let mut base_total = 0usize;
    let mut base_valid = 0usize;
    let mut base_mismatch = 0usize;
    let mut create_patch_total = 0usize;
    let mut create_patch_valid = 0usize;
    let mut load_total = 0usize;
    let mut load_valid = 0usize;
    let mut auth_mismatch = 0usize;

    for op in ALL_OPS {
        for exp in ALL_EXPECTED {
            for unknown_key in [false, true] {
                base_total += 1;
                let expected = truth_valid_def(op, exp, unknown_key);
                let got = impl_validate_def(op, exp, unknown_key, &baseline_auth);
                if got {
                    base_valid += 1;
                }
                if got != expected {
                    base_mismatch += 1;
                }
            }
        }
    }
    for entry in ALL_ENTRIES {
        for _kind in ALL_STEP_TYPES {
            for op in ALL_OPS {
                for exp in ALL_EXPECTED {
                    for unknown_key in [false, true] {
                        let expected = truth_valid_def(op, exp, unknown_key);
                        let loaded = impl_load_expected(op, exp, entry, &baseline_auth);
                        let got = impl_validate_def(op, loaded, unknown_key, &baseline_auth);
                        if got != expected {
                            auth_mismatch += 1;
                        }
                        if entry.is_authoring() {
                            create_patch_total += 1;
                            if got {
                                create_patch_valid += 1;
                            }
                        } else {
                            load_total += 1;
                            if got {
                                load_valid += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut explored_auth_done = 0usize;
    let mut explored_auth_rejected = 0usize;
    for s in &auth_res.state_table {
        if s[PHASE] == Phase::Done as i32 {
            explored_auth_done += 1;
            if s[EFFECT] == Effect::DefinitionRejected as i32 {
                explored_auth_rejected += 1;
            }
        }
    }
    let mut explored_rt_done = 0usize;
    let mut explored_rt_pred_failed = 0usize;
    for s in &rt_res.state_table {
        if s[PHASE] == Phase::Done as i32 {
            explored_rt_done += 1;
            if s[EFFECT] == Effect::PredicateFailed as i32 {
                explored_rt_pred_failed += 1;
            }
        }
    }

    let auth_total = create_patch_total + load_total;
    let auth_valid = create_patch_valid + load_valid;
    let auth_rejected = auth_total - auth_valid;

    let mut rt_total = 0usize;
    let mut rt_input_errors = 0usize;
    let mut rt_mismatch = 0usize;
    let baseline_rt = Cfg::baseline(Mode::Runtime);

    for _kind in ALL_STEP_TYPES {
        for op in ALL_OPS {
            for &exp in runtime_expected_for_op(op) {
                for actual in ALL_ACTUAL_14 {
                    rt_total += 1;
                    let expected = truth_eval_runtime(op, exp, actual);
                    let got = impl_eval_runtime(op, exp, actual, &baseline_rt);
                    if got == Evaluation::InputError {
                        rt_input_errors += 1;
                    }
                    if got != expected {
                        rt_mismatch += 1;
                    }
                }
            }
        }
    }

    println!(
        "작성 기본 행렬: {base_total} (유효 {base_valid}, 거절 {}, 불일치 {base_mismatch})",
        base_total - base_valid,
    );
    println!(
        "작성·조회 조합: {auth_total} (create/patch {create_patch_total}: 유효 {create_patch_valid}·거절 {}, dry_run/start/resume {load_total}: 유효 {load_valid}·거절 {}, 합계 유효 {auth_valid}·거절 {auth_rejected}, 불일치 {auth_mismatch})",
        create_patch_total - create_patch_valid,
        load_total - load_valid,
    );
    println!("실행 조합: {rt_total} (입력 오류 {rt_input_errors}, 기대 결과 불일치 {rt_mismatch})",);

    base_total == 128
        && base_valid == 18
        && base_mismatch == 0
        && auth_total == 1_280
        && auth_valid == 180
        && auth_rejected == 1_100
        && auth_mismatch == 0
        && explored_auth_done == 1_280
        && explored_auth_rejected == 1_100
        && rt_total == 728
        && rt_input_errors == 128
        && rt_mismatch == 0
        && explored_rt_done == 728
        && explored_rt_pred_failed == 128
}

fn check_m3_all_load_entries(trace_mode: bool) -> bool {
    let mut ok = true;
    for (name, entry) in [
        ("M3[dry_run]", Entry::DryRun),
        ("M3[start]", Entry::Start),
        ("M3[resume]", Entry::Resume),
    ] {
        let mut cfg = Cfg::baseline(Mode::Authoring);
        cfg.entry_filter = Some(entry);
        cfg.m3_coerce_absent_to_null_on_load = true;
        let (pass, _, _) = run_case(name, &cfg, false, &["P3", "P4"], trace_mode);
        ok &= pass;
    }
    ok
}

fn main() -> ExitCode {
    let trace_mode = std::env::args().any(|a| a == "--trace");
    println!("워크플로 조건식 진리표·역변이 모델 (#2332, M15)");

    let mut all_ok = true;

    println!("\n[정상 설계]");
    let (ok, _, auth_res) = run_case(
        "design_authoring_entry",
        &Cfg::baseline(Mode::Authoring),
        true,
        &[],
        trace_mode,
    );
    all_ok &= ok;
    let (ok, _, rt_res) = run_case(
        "design_runtime",
        &Cfg::baseline(Mode::Runtime),
        true,
        &[],
        trace_mode,
    );
    all_ok &= ok;
    let (ok, _, _) = run_case(
        "design_direct_eval",
        &Cfg::baseline(Mode::DirectEval),
        true,
        &[],
        trace_mode,
    );
    all_ok &= ok;
    let (ok, _, _) = run_case(
        "design_runtime_numstr",
        &Cfg::baseline(Mode::RuntimeNumStr),
        true,
        &[],
        trace_mode,
    );
    all_ok &= ok;

    println!("\n[행렬·구조 검증]");
    all_ok &= check_matrix_counts(&auth_res, &rt_res);
    all_ok &= check_structural_cases();

    println!("\n[역변이 10/10]");
    let mut mut_detected = 0usize;

    let mut m1 = Cfg::baseline(Mode::Authoring);
    m1.m1_no_eq_expected_required = true;
    let (ok, _, _) = run_case(
        "M1 eq_drop_expected_required",
        &m1,
        false,
        &["P1"],
        trace_mode,
    );
    all_ok &= ok;
    if ok {
        mut_detected += 1;
    }

    let mut m2 = Cfg::baseline(Mode::Authoring);
    m2.m2_no_key_allowlist = true;
    let (ok, _, _) = run_case("M2 drop_key_allowlist", &m2, false, &["P2"], trace_mode);
    all_ok &= ok;
    if ok {
        mut_detected += 1;
    }

    let m3_ok = check_m3_all_load_entries(trace_mode);
    all_ok &= m3_ok;
    if m3_ok {
        mut_detected += 1;
    }

    let mut m4a = Cfg::baseline(Mode::Authoring);
    m4a.m4a_not_equals_missing_expected_true = true;
    let (m4a_auth_ok, _, _) = run_case(
        "M4a not_equals_missing_expected_true",
        &m4a,
        false,
        &["P1", "P4"],
        trace_mode,
    );
    let mut m4a_direct = Cfg::baseline(Mode::DirectEval);
    m4a_direct.m4a_not_equals_missing_expected_true = true;
    let (m4a_dir_ok, _, _) = run_case(
        "M4a[direct] not_equals_missing_exp",
        &m4a_direct,
        false,
        &["P4", "P8"],
        trace_mode,
    );
    all_ok &= m4a_auth_ok && m4a_dir_ok;
    if m4a_auth_ok && m4a_dir_ok {
        mut_detected += 1;
    }

    let mut m4b = Cfg::baseline(Mode::Runtime);
    m4b.m4b_not_equals_missing_actual_true = true;
    let (ok, _, _) = run_case(
        "M4b not_equals_missing_actual_true",
        &m4b,
        false,
        &["P5", "P8"],
        trace_mode,
    );
    all_ok &= ok;
    if ok {
        mut_detected += 1;
    }

    let mut m5 = Cfg::baseline(Mode::Runtime);
    m5.m5_error_as_false = true;
    let (ok, _, _) = run_case("M5 error_as_false", &m5, false, &["P8", "P10"], trace_mode);
    all_ok &= ok;
    if ok {
        mut_detected += 1;
    }

    let mut m6a = Cfg::baseline(Mode::Runtime);
    m6a.m6a_numeric_null_as_zero = true;
    let (ok, _, _) = run_case("M6a numeric_null_as_zero", &m6a, false, &["P6"], trace_mode);
    all_ok &= ok;
    if ok {
        mut_detected += 1;
    }

    let mut m6b = Cfg::baseline(Mode::Authoring);
    m6b.m6b_numeric_allow_string = true;
    let (m6b_auth_ok, _, _) = run_case(
        "M6b numeric_allow_string_expected",
        &m6b,
        false,
        &["P1", "P6"],
        trace_mode,
    );
    let mut m6b_rt = Cfg::baseline(Mode::RuntimeNumStr);
    m6b_rt.m6b_numeric_allow_string = true;
    let (m6b_rt_ok, _, _) = run_case(
        "M6b[runtime] numeric_allow_string_actual",
        &m6b_rt,
        false,
        &["P6", "P8"],
        trace_mode,
    );
    all_ok &= m6b_auth_ok && m6b_rt_ok;
    if m6b_auth_ok && m6b_rt_ok {
        mut_detected += 1;
    }

    let mut m7 = Cfg::baseline(Mode::Authoring);
    m7.m7_unary_allow_expected = true;
    let (ok, _, _) = run_case("M7 unary_allow_expected", &m7, false, &["P1"], trace_mode);
    all_ok &= ok;
    if ok {
        mut_detected += 1;
    }

    let mut m8 = Cfg::baseline(Mode::Runtime);
    m8.m8_unary_missing_key_error = true;
    let (ok, _, _) = run_case(
        "M8 unary_missing_key_error",
        &m8,
        false,
        &["P7"],
        trace_mode,
    );
    all_ok &= ok;
    if ok {
        mut_detected += 1;
    }

    println!("\n역변이 검출: {mut_detected}/10");
    println!(
        "결과: {}",
        if all_ok && mut_detected == 10 {
            "기대대로"
        } else {
            "실패"
        }
    );

    if all_ok && mut_detected == 10 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
