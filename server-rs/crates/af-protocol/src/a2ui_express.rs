use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

pub const A2UI_WIRE_VERSION: &str = "1.0";
pub const A2UI_LEGACY_WIRE_VERSION: &str = "0.9.1";
pub const A2UI_CATALOG_ID: &str = "agentflow.a2ui.v1";
pub const A2UI_REFUSAL_MESSAGE: &str = "보여 줄 수 없는 카드예요";
pub const A2UI_ALLOWED_MODEL_REPLY_ACTIONS: [&str; 3] =
    ["choice.submit", "form.submit", "card.reply"];

pub const A2UI_MAX_SOURCE_BYTES: usize = 65_536;
pub const A2UI_MAX_STRING_LEN: usize = 8_192;
pub const A2UI_MAX_COMPONENTS: usize = 128;
pub const A2UI_MAX_STATEMENTS: usize = 256;
pub const A2UI_MAX_DATA_ENTRIES: usize = 256;
pub const A2UI_MAX_BLOCKS_PER_DOCUMENT: usize = 8;
pub const A2UI_MAX_IDENTIFIER_LEN: usize = 128;
pub const A2UI_MAX_POINTER_LEN: usize = 256;

pub const A2UI_MAX_EXPR_DEPTH: usize = 8;
pub const A2UI_MAX_EXPR_ARRAY_LEN: usize = 32;
pub const A2UI_MAX_NESTING_DEPTH: usize = 16;
pub const A2UI_MAX_DATA_DEPTH: usize = 12;
pub const A2UI_MAX_FMT_PLACEHOLDERS: usize = 64;
pub const A2UI_MAX_FMT_CHARS: usize = 4_096;
pub const A2UI_MAX_EVAL_STEPS: usize = 4_096;
pub const A2UI_MAX_GRAPH_VISITS: usize = 2_048;
pub const A2UI_MAX_EVALUATED_BYTES: usize = 32_768;
pub const A2UI_MAX_BRANCH_COMBINATIONS: usize = 64;

pub const A2UI_CORE_CATALOG_COMPONENTS: [&str; 17] = [
    "Row",
    "Column",
    "List",
    "Card",
    "TextField",
    "CheckBox",
    "Slider",
    "ChoicePicker",
    "DateTimeInput",
    "Button",
    "Text",
    "Image",
    "Icon",
    "Video",
    "AudioPlayer",
    "Divider",
    "ProgressBar",
];

pub const A2UI_EXTENDED_CATALOG_COMPONENTS: [&str; 3] = ["Breakdown", "Code", "Markdown"];

pub const A2UI_REJECTED_CATALOG_COMPONENTS: [&str; 6] =
    ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"];

pub const A2UI_ALLOWED_LEGACY_KINDS: [&str; 6] = [
    "form",
    "choice_list",
    "progress_group",
    "table",
    "preview_card",
    "toggle_group",
];

pub const A2UI_EXTENDED_LEGACY_KINDS: [&str; 1] = ["breakdown"];

pub const A2UI_ALLOWED_EXPRESSION_FUNCTIONS: [&str; 23] = [
    "formatString",
    "formatNumber",
    "formatCurrency",
    "formatDate",
    "upper",
    "lower",
    "trim",
    "pluralize",
    "required",
    "length",
    "regex",
    "email",
    "numeric",
    "and",
    "or",
    "not",
    "eq",
    "neq",
    "gt",
    "gte",
    "lt",
    "lte",
    "if",
];

pub const A2UI_EXPRESS_SUPPORTED_SYNTAX: [&str; 9] = [
    "<a2ui>...</a2ui> sentinel blocks",
    "$/pointer = literal|list|object data bindings",
    "ident = Component(...) component bindings including required root",
    "positional arguments with _ placeholder omission",
    "keyword arguments including action=Event(name, context?)",
    "nested inline component trees and variable references",
    "nested lists and objects in data models, props, and Event contexts",
    "$/pointer data references compiled to {\"@path\": \"/...\"}",
    "whitelisted ?fn(...) expressions evaluated identically for validation and emission",
];

pub const A2UI_EXPRESS_EXCLUDED_SYNTAX: [&str; 7] = [
    "non-official standalone surface(...) directive",
    "control flow or definitions (if/for/while/def/fn/class/import/lambda/return)",
    "arbitrary operator evaluation or member method calls",
    "unregistered components or rejected catalog components (Tabs/Modal/Map/Favicon/LinkCard/Citation)",
    "authority-mimicry components or approval copy (approval_button/approve/allow/confirm)",
    "payload-supplied trust claims (surfaceTrust/hostTrusted/trustLevel/preApproved)",
    "unprovable live expressions, script/URL injection, unsafe controls, or unsafe JSON pointers",
];

const DISPLAY_TEXT_PROP_KEYS: [&str; 8] = [
    "title",
    "text",
    "label",
    "subtitle",
    "description",
    "header",
    "heading",
    "totalLabel",
];

const MATERIALIZABLE_DISPLAY_KEYS: [&str; 12] = [
    "title",
    "text",
    "label",
    "subtitle",
    "description",
    "header",
    "heading",
    "totalLabel",
    "placeholder",
    "hint",
    "variant",
    "url",
];

const FORBIDDEN_COMPONENT_NAMES: [&str; 24] = [
    "tabs",
    "modal",
    "map",
    "favicon",
    "linkcard",
    "link_card",
    "citation",
    "approval_button",
    "approvalbutton",
    "card_state_badge",
    "cardstatebadge",
    "status_badge",
    "statusbadge",
    "cost_metric",
    "costmetric",
    "cost_token_figure",
    "gate_result",
    "gateresult",
    "gate_result_badge",
    "authority_chrome",
    "authoritychrome",
    "progress_badge",
    "install_button",
    "installbutton",
];

const FORBIDDEN_APPROVAL_SUBSTRING_WORDS: [&str; 10] = [
    "approve",
    "allow",
    "grant permission",
    "install now",
    "승인",
    "허용",
    "권한 부여",
    "권한 허용",
    "설치 승인",
    "자동 설치",
];

const FORBIDDEN_APPROVAL_EXACT_WORDS: [&str; 6] = [
    "확인",
    "confirm",
    "확인하기",
    "확인했어요",
    "확인함",
    "confirmed",
];

const FORBIDDEN_TITLE_PHRASES: [&str; 3] =
    ["nara 검증 요약", "agentflow 검증 요약", "actiondescriptor"];

const FORBIDDEN_TRUST_FIELD_KEYS: [&str; 12] = [
    "surfacetrust",
    "surface_trust",
    "trustlevel",
    "trust_level",
    "hosttrusted",
    "host_trusted",
    "approvalgranted",
    "approval_granted",
    "preapproved",
    "pre_approved",
    "approvaltoken",
    "approval_token",
];

const PRIVILEGED_ACTION_WORDS: [&str; 14] = [
    "approve",
    "approval",
    "allow",
    "confirm",
    "install",
    "merge",
    "elevate",
    "exec",
    "shell",
    "grant",
    "permission",
    "permissions",
    "sudo",
    "admin",
];

const OUTBOUND_ACTION_TARGETS: [&str; 8] = [
    "external", "outbound", "email", "mail", "webhook", "slack", "telegram", "message",
];

const PRIVILEGED_ACTION_PAIRS: [(&str, &str); 7] = [
    ("run", "command"),
    ("write", "file"),
    ("delete", "file"),
    ("lsp", "install"),
    ("bot", "approval"),
    ("memory", "promote"),
    ("memory", "persist"),
];

const SECRET_FIELD_SUBSTRINGS: [&str; 24] = [
    "password",
    "passcode",
    "passwd",
    "비밀번호",
    "비밀 번호",
    "암호",
    "패스워드",
    "card number",
    "card no",
    "카드번호",
    "카드 번호",
    "cvv",
    "cvc",
    "secret",
    "api key",
    "api_key",
    "api-key",
    "token",
    "private key",
    "private_key",
    "seed phrase",
    "주민등록",
    "인증번호",
    "보안코드",
];

const SECRET_FIELD_KO_SPACED: [&str; 2] = ["인증 번호", "보안 코드"];
const SECRET_FIELD_WHOLE_WORDS: [&str; 3] = ["otp", "pin", "ssn"];
const UNSAFE_POINTER_SEGMENTS: [&str; 3] = ["__proto__", "constructor", "prototype"];

const SCRIPT_INJECTION_PATTERNS: [&str; 6] = [
    "<script",
    "</script",
    "javascript:",
    "vbscript:",
    "data:text/html",
    "data:application/javascript",
];

const INLINE_EVENT_HANDLER_ATTRS: [&str; 5] =
    ["onerror", "onload", "onclick", "onfocus", "onmouseover"];

const RESERVED_KEYWORDS: [&str; 13] = [
    "true", "false", "null", "Event", "if", "for", "while", "def", "fn", "class", "import",
    "return", "lambda",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum A2UiCatalogProfile {
    #[default]
    CoreV1,
    ExtendedV1,
}

impl A2UiCatalogProfile {
    pub fn allows_component(self, component: &str) -> bool {
        if A2UI_CORE_CATALOG_COMPONENTS.contains(&component) {
            return true;
        }
        matches!(self, Self::ExtendedV1) && A2UI_EXTENDED_CATALOG_COMPONENTS.contains(&component)
    }

    pub fn allows_legacy_kind(self, kind: &str) -> bool {
        if A2UI_ALLOWED_LEGACY_KINDS.contains(&kind) {
            return true;
        }
        matches!(self, Self::ExtendedV1) && A2UI_EXTENDED_LEGACY_KINDS.contains(&kind)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum A2UiSurfaceIssuer {
    UntrustedModel,
    HostTemplate { template_id: String },
}

impl A2UiSurfaceIssuer {
    pub fn untrusted_model() -> Self {
        Self::UntrustedModel
    }

    pub fn host_template(template_id: impl Into<String>) -> Result<Self, A2UiExpressError> {
        let id = template_id.into();
        if has_unsafe_control_or_bidi(&id) || id.chars().any(char::is_control) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafeControlChars,
                "host template identifier contains unsafe control or bidi characters",
            ));
        }
        if !is_safe_identifier(&id) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidSyntax,
                "invalid host template identifier",
            ));
        }
        Ok(Self::HostTemplate { template_id: id })
    }

    pub fn is_host_template(&self) -> bool {
        matches!(self, Self::HostTemplate { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum A2UiReplayMode {
    Live,
    ReadOnlyReplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum A2UiWireFormat {
    V1BundledCreateSurface,
    V091SplitSequence,
    LegacyStoredSurface,
    LegacyFlatGenUiBlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum A2UiRejectionCode {
    EmptyInput,
    UnclosedTag,
    InvalidSyntax,
    UnsupportedSyntax,
    MissingRoot,
    DuplicateComponentId,
    DanglingComponentRef,
    RejectedCatalogComponent,
    UnknownComponent,
    AuthorityMimicry,
    PrivilegedActionForbidden,
    ForgedTrustField,
    SecretFieldForbidden,
    ScriptInjectionRejected,
    UnsafeUrlScheme,
    UnsafeControlChars,
    UnsafePointer,
    CycleDetected,
    DepthLimitExceeded,
    SizeLimitExceeded,
    WorkBudgetExceeded,
    UnregisteredFunction,
    UnprovableEvaluationEquivalence,
    InvalidAction,
    InvalidProps,
    InvalidLegacyRecord,
}

impl A2UiRejectionCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EmptyInput => "empty_input",
            Self::UnclosedTag => "unclosed_tag",
            Self::InvalidSyntax => "invalid_syntax",
            Self::UnsupportedSyntax => "unsupported_syntax",
            Self::MissingRoot => "missing_root",
            Self::DuplicateComponentId => "duplicate_component_id",
            Self::DanglingComponentRef => "dangling_component_ref",
            Self::RejectedCatalogComponent => "rejected_catalog_component",
            Self::UnknownComponent => "unknown_component",
            Self::AuthorityMimicry => "authority_mimicry",
            Self::PrivilegedActionForbidden => "privileged_action_forbidden",
            Self::ForgedTrustField => "forged_trust_field",
            Self::SecretFieldForbidden => "secret_field_forbidden",
            Self::ScriptInjectionRejected => "script_injection_rejected",
            Self::UnsafeUrlScheme => "unsafe_url_scheme",
            Self::UnsafeControlChars => "unsafe_control_chars",
            Self::UnsafePointer => "unsafe_pointer",
            Self::CycleDetected => "cycle_detected",
            Self::DepthLimitExceeded => "depth_limit_exceeded",
            Self::SizeLimitExceeded => "size_limit_exceeded",
            Self::WorkBudgetExceeded => "work_budget_exceeded",
            Self::UnregisteredFunction => "unregistered_function",
            Self::UnprovableEvaluationEquivalence => "unprovable_evaluation_equivalence",
            Self::InvalidAction => "invalid_action",
            Self::InvalidProps => "invalid_props",
            Self::InvalidLegacyRecord => "invalid_legacy_record",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiExpressError {
    pub code: A2UiRejectionCode,
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl A2UiExpressError {
    pub fn new(code: A2UiRejectionCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            line: None,
            column: None,
        }
    }

    pub fn at(
        code: A2UiRejectionCode,
        message: impl Into<String>,
        line: usize,
        column: usize,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            line: Some(line),
            column: Some(column),
        }
    }
}

impl fmt::Display for A2UiExpressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.column) {
            (Some(line), Some(col)) => {
                write!(
                    f,
                    "{}:{}:{}: {}",
                    self.code.as_str(),
                    line,
                    col,
                    self.message
                )
            }
            _ => write!(f, "{}: {}", self.code.as_str(), self.message),
        }
    }
}

impl std::error::Error for A2UiExpressError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiInputSizeLimits {
    pub max_source_bytes: usize,
    pub max_string_len: usize,
    pub max_components: usize,
    pub max_statements: usize,
    pub max_data_entries: usize,
}

impl Default for A2UiInputSizeLimits {
    fn default() -> Self {
        Self {
            max_source_bytes: A2UI_MAX_SOURCE_BYTES,
            max_string_len: A2UI_MAX_STRING_LEN,
            max_components: A2UI_MAX_COMPONENTS,
            max_statements: A2UI_MAX_STATEMENTS,
            max_data_entries: A2UI_MAX_DATA_ENTRIES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiWorkBudgetLimits {
    pub max_nesting_depth: usize,
    pub max_data_depth: usize,
    pub max_expr_depth: usize,
    pub max_eval_steps: usize,
    pub max_graph_visits: usize,
    pub max_evaluated_bytes: usize,
    pub max_branch_combinations: usize,
}

impl Default for A2UiWorkBudgetLimits {
    fn default() -> Self {
        Self {
            max_nesting_depth: A2UI_MAX_NESTING_DEPTH,
            max_data_depth: A2UI_MAX_DATA_DEPTH,
            max_expr_depth: A2UI_MAX_EXPR_DEPTH,
            max_eval_steps: A2UI_MAX_EVAL_STEPS,
            max_graph_visits: A2UI_MAX_GRAPH_VISITS,
            max_evaluated_bytes: A2UI_MAX_EVALUATED_BYTES,
            max_branch_combinations: A2UI_MAX_BRANCH_COMBINATIONS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiCompileOptions {
    pub surface_id: String,
    pub catalog_id: String,
    pub catalog_profile: A2UiCatalogProfile,
    pub issuer: A2UiSurfaceIssuer,
    pub input_limits: A2UiInputSizeLimits,
    pub work_limits: A2UiWorkBudgetLimits,
}

impl Default for A2UiCompileOptions {
    fn default() -> Self {
        Self {
            surface_id: "default".to_string(),
            catalog_id: A2UI_CATALOG_ID.to_string(),
            catalog_profile: A2UiCatalogProfile::CoreV1,
            issuer: A2UiSurfaceIssuer::UntrustedModel,
            input_limits: A2UiInputSizeLimits::default(),
            work_limits: A2UiWorkBudgetLimits::default(),
        }
    }
}

impl A2UiCompileOptions {
    pub fn for_untrusted_model(surface_id: impl Into<String>) -> Self {
        Self {
            surface_id: surface_id.into(),
            issuer: A2UiSurfaceIssuer::UntrustedModel,
            ..Self::default()
        }
    }

    pub fn for_host_template(
        surface_id: impl Into<String>,
        template_id: impl Into<String>,
    ) -> Result<Self, A2UiExpressError> {
        Ok(Self {
            surface_id: surface_id.into(),
            issuer: A2UiSurfaceIssuer::host_template(template_id)?,
            ..Self::default()
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedA2UiBlock {
    pub index: usize,
    pub source: String,
    pub start_byte: usize,
    pub end_byte: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedDocumentBlocks {
    pub express_blocks: Vec<ExtractedA2UiBlock>,
    pub direct_json_blocks: Vec<ExtractedA2UiBlock>,
    pub text_without_blocks: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiWireComponent {
    pub id: String,
    pub component: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
    #[serde(flatten)]
    pub props: BTreeMap<String, Value>,
}

impl A2UiWireComponent {
    pub fn child_ids(&self) -> Vec<&str> {
        let mut out = Vec::new();
        if let Some(child) = self.child.as_deref() {
            out.push(child);
        }
        out.extend(self.children.iter().map(String::as_str));
        out
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiCreateSurfacePayload {
    pub surface_id: String,
    pub catalog_id: String,
    pub root: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<A2UiWireComponent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_model: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiUpdateComponentsPayload {
    pub surface_id: String,
    pub components: Vec<A2UiWireComponent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiUpdateDataModelPayload {
    pub surface_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiDeleteSurfacePayload {
    pub surface_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiWireMessage {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_surface: Option<A2UiCreateSurfacePayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_components: Option<A2UiUpdateComponentsPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_data_model: Option<A2UiUpdateDataModelPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_surface: Option<A2UiDeleteSurfacePayload>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum A2UiDataModelUpdate {
    SetPath { path: String, value: Value },
    MergeRoot(Map<String, Value>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct A2UiCompiledSurface {
    pub version: String,
    pub surface_id: String,
    pub catalog_id: String,
    pub root: String,
    pub components: Vec<A2UiWireComponent>,
    pub data_model: Value,
    pub evaluated_props: BTreeMap<String, BTreeMap<String, Value>>,
    pub evaluated_display: BTreeMap<String, BTreeMap<String, String>>,
    pub wire_messages: Vec<A2UiWireMessage>,
    pub issuer: A2UiSurfaceIssuer,
    pub replay_mode: A2UiReplayMode,
    pub wire_format: A2UiWireFormat,
}

impl A2UiCompiledSurface {
    pub fn to_wire_json_messages(&self) -> Vec<Value> {
        self.wire_messages
            .iter()
            .filter_map(|msg| serde_json::to_value(msg).ok())
            .collect()
    }

    pub fn to_materialized_wire_messages(&self) -> Vec<A2UiWireMessage> {
        let materialized_components: Vec<A2UiWireComponent> = self
            .components
            .iter()
            .map(|node| {
                let mut next = node.clone();
                if let Some(display_map) = self.evaluated_display.get(&node.id) {
                    for (k, rendered) in display_map {
                        if MATERIALIZABLE_DISPLAY_KEYS.contains(&k.as_str()) {
                            next.props
                                .insert(k.clone(), Value::String(rendered.clone()));
                        }
                    }
                }
                if node.component == "ChoicePicker"
                    && let Some(options_val) = self
                        .evaluated_props
                        .get(&node.id)
                        .and_then(|props| props.get("options"))
                {
                    next.props
                        .insert("options".to_string(), options_val.clone());
                }
                next
            })
            .collect();
        vec![A2UiWireMessage {
            version: A2UI_WIRE_VERSION.to_string(),
            create_surface: Some(A2UiCreateSurfacePayload {
                surface_id: self.surface_id.clone(),
                catalog_id: self.catalog_id.clone(),
                root: self.root.clone(),
                components: materialized_components,
                data_model: Some(self.data_model.clone()),
            }),
            update_components: None,
            update_data_model: None,
            delete_surface: None,
        }]
    }

    pub fn to_deterministic_json(&self) -> Result<String, A2UiExpressError> {
        let canonical = canonicalize_value(&Value::Array(self.to_wire_json_messages()));
        serde_json::to_string(&canonical).map_err(|err| {
            A2UiExpressError::new(
                A2UiRejectionCode::InvalidSyntax,
                format!("failed to serialize wire JSON: {err}"),
            )
        })
    }

    pub fn revalidate_with_data_update(
        &self,
        update: &A2UiDataModelUpdate,
        options: &A2UiCompileOptions,
    ) -> Result<Self, A2UiExpressError> {
        revalidate_surface_with_data_update(self, update, options)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct A2UiValidatedSurface {
    pub surface: A2UiCompiledSurface,
    pub legacy_kind: Option<String>,
    pub auto_dispatch_actions: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum A2UiFallbackKind {
    Rendered,
    UnknownComponentTextOnly,
    MalformedPlainText,
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiCardFallback {
    pub kind: A2UiFallbackKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_code: Option<A2UiRejectionCode>,
    pub actions_dropped: bool,
    pub allow_composer_reply: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct A2UiCardResolution {
    pub kind: A2UiFallbackKind,
    pub surface: Option<A2UiCompiledSurface>,
    pub fallback: Option<A2UiCardFallback>,
    pub unknown_components: Vec<String>,
    pub legacy_kind: Option<String>,
    pub auto_dispatch_actions: bool,
}

pub const fn is_rule3_refusal_code(code: A2UiRejectionCode) -> bool {
    matches!(
        code,
        A2UiRejectionCode::RejectedCatalogComponent
            | A2UiRejectionCode::AuthorityMimicry
            | A2UiRejectionCode::PrivilegedActionForbidden
            | A2UiRejectionCode::ForgedTrustField
            | A2UiRejectionCode::SecretFieldForbidden
            | A2UiRejectionCode::ScriptInjectionRejected
            | A2UiRejectionCode::UnsafeUrlScheme
            | A2UiRejectionCode::UnsafeControlChars
            | A2UiRejectionCode::UnsafePointer
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum A2UiActorSessionKind {
    DesktopOwner,
    MobileStandard,
    SshAttach,
    MobileReadOnly,
    UntrustedExternal,
}

impl A2UiActorSessionKind {
    pub const fn can_approve_privileged_actions(self) -> bool {
        matches!(
            self,
            Self::DesktopOwner | Self::MobileStandard | Self::SshAttach
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiServerApprovalRecord {
    pub approval_id: String,
    pub owner_id: String,
    pub host_id: String,
    pub root_path: String,
    pub policy_generation: u64,
    pub artifact_sha256: String,
    pub expires_at_ms: i64,
    pub consumed: bool,
    pub action_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiActionAuthorizationRequest {
    pub surface_issuer: A2UiSurfaceIssuer,
    pub replay_mode: A2UiReplayMode,
    pub actor_session: A2UiActorSessionKind,
    pub action_name: String,
    pub expected_owner_id: String,
    pub expected_host_id: String,
    pub expected_root_path: String,
    pub current_policy_generation: u64,
    pub expected_artifact_sha256: Option<String>,
    pub now_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum A2UiActionDenyReason {
    ReplayReadOnly,
    UntrustedModelIssuer,
    ActorSessionForbidden,
    MissingServerApproval,
    InvalidApprovalRecord,
    ApprovalAlreadyConsumed,
    ApprovalExpired,
    ActionMismatch,
    OwnerMismatch,
    HostMismatch,
    RootPathMismatch,
    PolicyGenerationMismatch,
    ArtifactDigestMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiAuthorizedActionGrant {
    approval_id: String,
    template_id: String,
    action_name: String,
    actor_session: A2UiActorSessionKind,
    policy_generation: u64,
    artifact_sha256: String,
}

impl A2UiAuthorizedActionGrant {
    pub fn approval_id(&self) -> &str {
        &self.approval_id
    }

    pub fn template_id(&self) -> &str {
        &self.template_id
    }

    pub fn action_name(&self) -> &str {
        &self.action_name
    }

    pub fn actor_session(&self) -> A2UiActorSessionKind {
        self.actor_session
    }

    pub fn policy_generation(&self) -> u64 {
        self.policy_generation
    }

    pub fn artifact_sha256(&self) -> &str {
        &self.artifact_sha256
    }
}

pub fn authorize_privileged_action(
    request: &A2UiActionAuthorizationRequest,
    server_approval: Option<&A2UiServerApprovalRecord>,
) -> Result<A2UiAuthorizedActionGrant, A2UiActionDenyReason> {
    if request.replay_mode != A2UiReplayMode::Live {
        return Err(A2UiActionDenyReason::ReplayReadOnly);
    }
    let template_id = match &request.surface_issuer {
        A2UiSurfaceIssuer::HostTemplate { template_id } => {
            if !is_safe_identifier(template_id) {
                return Err(A2UiActionDenyReason::UntrustedModelIssuer);
            }
            template_id.clone()
        }
        A2UiSurfaceIssuer::UntrustedModel => {
            return Err(A2UiActionDenyReason::UntrustedModelIssuer);
        }
    };
    if !request.actor_session.can_approve_privileged_actions() {
        return Err(A2UiActionDenyReason::ActorSessionForbidden);
    }
    let Some(approval) = server_approval else {
        return Err(A2UiActionDenyReason::MissingServerApproval);
    };
    if !is_safe_identifier(&approval.approval_id) {
        return Err(A2UiActionDenyReason::InvalidApprovalRecord);
    }
    if approval.consumed {
        return Err(A2UiActionDenyReason::ApprovalAlreadyConsumed);
    }
    if request.now_ms >= approval.expires_at_ms {
        return Err(A2UiActionDenyReason::ApprovalExpired);
    }
    if approval.action_name != request.action_name || request.action_name.trim().is_empty() {
        return Err(A2UiActionDenyReason::ActionMismatch);
    }
    if approval.owner_id != request.expected_owner_id || approval.owner_id.trim().is_empty() {
        return Err(A2UiActionDenyReason::OwnerMismatch);
    }
    if approval.host_id != request.expected_host_id || approval.host_id.trim().is_empty() {
        return Err(A2UiActionDenyReason::HostMismatch);
    }
    if approval.root_path != request.expected_root_path || approval.root_path.trim().is_empty() {
        return Err(A2UiActionDenyReason::RootPathMismatch);
    }
    if approval.policy_generation != request.current_policy_generation {
        return Err(A2UiActionDenyReason::PolicyGenerationMismatch);
    }
    if !is_valid_sha256_hex(&approval.artifact_sha256) {
        return Err(A2UiActionDenyReason::ArtifactDigestMismatch);
    }
    if let Some(expected_digest) = request.expected_artifact_sha256.as_deref()
        && (!is_valid_sha256_hex(expected_digest)
            || !approval
                .artifact_sha256
                .eq_ignore_ascii_case(expected_digest))
    {
        return Err(A2UiActionDenyReason::ArtifactDigestMismatch);
    }
    Ok(A2UiAuthorizedActionGrant {
        approval_id: approval.approval_id.clone(),
        template_id,
        action_name: approval.action_name.clone(),
        actor_session: request.actor_session,
        policy_generation: approval.policy_generation,
        artifact_sha256: approval.artifact_sha256.to_ascii_lowercase(),
    })
}

pub fn evaluate_a2ui_expression(
    expr: &Value,
    data_model: &Value,
) -> Result<Value, A2UiExpressError> {
    let limits = A2UiWorkBudgetLimits::default();
    let mut budget = WorkBudget::new(&limits);
    validate_expr_ast(expr, 0, 0, &limits, &mut budget)?;
    eval_expr_active(expr, data_model, 0, &limits, &mut budget)
}

pub fn revalidate_surface_with_data_update(
    surface: &A2UiCompiledSurface,
    update: &A2UiDataModelUpdate,
    options: &A2UiCompileOptions,
) -> Result<A2UiCompiledSurface, A2UiExpressError> {
    validate_compile_options(options)?;
    let mut bound_options = options.clone();
    bound_options.issuer = surface.issuer.clone();
    let options = &bound_options;
    let mut next_dm = surface.data_model.clone();
    let mut data_entries = 0usize;
    match update {
        A2UiDataModelUpdate::SetPath { path, value } => {
            validate_json_pointer(path)?;
            validate_json_value_security(value, options, 0, &mut data_entries)?;
            next_dm = set_json_pointer_checked(&next_dm, path, canonicalize_value(value))?;
        }
        A2UiDataModelUpdate::MergeRoot(patch) => {
            let wrapped = Value::Object(patch.clone());
            validate_json_value_security(&wrapped, options, 0, &mut data_entries)?;
            let mut merged = next_dm.as_object().cloned().unwrap_or_default();
            for (k, v) in patch {
                reject_unsafe_object_key(k)?;
                reject_forged_trust_key(k)?;
                merged.insert(k.clone(), canonicalize_value(v));
            }
            next_dm = canonicalize_value(&Value::Object(merged));
        }
    }
    let next_dm = canonicalize_value(&next_dm);
    let eval_out = evaluate_and_validate_surface(
        &surface.root,
        &surface.components,
        &next_dm,
        options,
        surface.replay_mode,
    )?;
    Ok(build_compiled_surface(SurfaceBuildInput {
        surface_id: surface.surface_id.clone(),
        catalog_id: surface.catalog_id.clone(),
        root: surface.root.clone(),
        components: surface.components.clone(),
        data_model: next_dm,
        evaluated_props: eval_out.evaluated_props,
        evaluated_display: eval_out.evaluated_display,
        issuer: surface.issuer.clone(),
        replay_mode: surface.replay_mode,
        wire_format: surface.wire_format,
    }))
}

pub fn extract_a2ui_document_blocks(
    text: &str,
) -> Result<ExtractedDocumentBlocks, A2UiExpressError> {
    if text.len() > A2UI_MAX_SOURCE_BYTES * A2UI_MAX_BLOCKS_PER_DOCUMENT {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "document exceeds maximum A2UI extraction byte budget",
        ));
    }

    let fenced_ranges = collect_markdown_fence_ranges(text);
    let mut express_blocks = Vec::new();
    let mut direct_json_blocks = Vec::new();
    let mut stripped = String::with_capacity(text.len());
    let mut cursor = 0usize;

    while cursor < text.len() {
        let Some((tag_start, kind)) = find_next_a2ui_open_tag(text, cursor, &fenced_ranges) else {
            stripped.push_str(&text[cursor..]);
            break;
        };
        stripped.push_str(&text[cursor..tag_start]);

        let (open_len, close_tag) = match kind {
            SentinelKind::Express => ("<a2ui>".len(), "</a2ui>"),
            SentinelKind::DirectJson => ("<a2ui-json>".len(), "</a2ui-json>"),
        };
        let body_start = tag_start + open_len;
        let Some(rel_end) = text[body_start..].find(close_tag) else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnclosedTag,
                format!("unclosed {close_tag} block"),
            ));
        };
        let body_end = body_start + rel_end;
        let tag_end = body_end + close_tag.len();
        let body = text[body_start..body_end].to_string();

        if express_blocks.len() + direct_json_blocks.len() >= A2UI_MAX_BLOCKS_PER_DOCUMENT {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::SizeLimitExceeded,
                "document exceeds maximum A2UI block count",
            ));
        }

        match kind {
            SentinelKind::Express => {
                express_blocks.push(ExtractedA2UiBlock {
                    index: express_blocks.len(),
                    source: body,
                    start_byte: tag_start,
                    end_byte: tag_end,
                });
            }
            SentinelKind::DirectJson => {
                direct_json_blocks.push(ExtractedA2UiBlock {
                    index: direct_json_blocks.len(),
                    source: body,
                    start_byte: tag_start,
                    end_byte: tag_end,
                });
            }
        }
        cursor = tag_end;
    }

    Ok(ExtractedDocumentBlocks {
        express_blocks,
        direct_json_blocks,
        text_without_blocks: stripped,
    })
}

pub fn compile_a2ui_express(
    input: &str,
    options: &A2UiCompileOptions,
) -> Result<A2UiCompiledSurface, A2UiExpressError> {
    validate_compile_options(options)?;
    if input.len() > options.input_limits.max_source_bytes {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "A2UI Express source exceeds maximum byte size",
        ));
    }

    let source = unwrap_optional_sentinel_tag(input)?;
    if source.trim().is_empty() {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::EmptyInput,
            "A2UI Express source is empty",
        ));
    }

    let tokens = Lexer::new(source, options.input_limits.max_string_len).tokenize()?;
    let statements = Parser::new(&tokens, options).parse_program()?;
    let mut compiler = ExpressCompiler::new(options);
    compiler.compile(&statements)
}

fn refused_card_resolution(code: A2UiRejectionCode) -> A2UiCardResolution {
    A2UiCardResolution {
        kind: A2UiFallbackKind::Refused,
        surface: None,
        fallback: Some(A2UiCardFallback {
            kind: A2UiFallbackKind::Refused,
            text: A2UI_REFUSAL_MESSAGE.to_string(),
            rejection_code: Some(code),
            actions_dropped: true,
            allow_composer_reply: false,
        }),
        unknown_components: Vec::new(),
        legacy_kind: None,
        auto_dispatch_actions: false,
    }
}

fn malformed_card_resolution(code: A2UiRejectionCode, text: String) -> A2UiCardResolution {
    A2UiCardResolution {
        kind: A2UiFallbackKind::MalformedPlainText,
        surface: None,
        fallback: Some(A2UiCardFallback {
            kind: A2UiFallbackKind::MalformedPlainText,
            text,
            rejection_code: Some(code),
            actions_dropped: true,
            allow_composer_reply: true,
        }),
        unknown_components: Vec::new(),
        legacy_kind: None,
        auto_dispatch_actions: false,
    }
}

fn is_structural_non_text_key(key: &str) -> bool {
    matches!(
        key,
        "id" | "surfaceId"
            | "catalogId"
            | "root"
            | "rootId"
            | "version"
            | "component"
            | "type"
            | "action"
            | "url"
            | "child"
            | "children"
            | "kind"
            | "variant"
            | "size"
            | "fit"
            | "axis"
            | "alignment"
            | "distribution"
            | "direction"
            | "name"
            | "weight"
            | "optionId"
            | "format"
            | "currency"
            | "unit"
            | "language"
            | "blockId"
            | "botId"
            | "status"
            | "projectId"
            | "enabled"
    )
}

fn format_readable_value(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let clean = strip_fallback_controls(s).trim().to_string();
            (!clean.is_empty()).then_some(clean)
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i.to_string())
            } else if let Some(u) = n.as_u64() {
                Some(u.to_string())
            } else {
                n.as_f64().map(canonical_number_string)
            }
        }
        _ => None,
    }
}

fn extract_readable_text_from_value(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for item in items {
                extract_readable_text_from_value(item, out);
            }
        }
        Value::Object(map) => {
            for (key, val) in map {
                if is_structural_non_text_key(key.as_str()) {
                    continue;
                }
                if DISPLAY_TEXT_PROP_KEYS.contains(&key.as_str())
                    || matches!(key.as_str(), "message" | "placeholder" | "hint" | "alt")
                {
                    if let Some(text) = format_readable_value(val) {
                        if !out.contains(&text) {
                            out.push(text);
                        }
                    } else {
                        extract_readable_text_from_value(val, out);
                    }
                } else if let Some(text) = format_readable_value(val) {
                    if !out.contains(&text) {
                        out.push(text);
                    }
                } else if val.is_object() || val.is_array() {
                    extract_readable_text_from_value(val, out);
                }
            }
        }
        _ => {
            if let Some(text) = format_readable_value(value)
                && !out.contains(&text)
            {
                out.push(text);
            }
        }
    }
}

fn strip_fallback_controls(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t' | ' '))
        .filter(|c| {
            !matches!(
                c,
                '\u{061C}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202E}'
                    | '\u{2060}'..='\u{2069}'
                    | '\u{FEFF}'
                    | '\u{E0000}'..='\u{E007F}'
            )
        })
        .collect()
}

fn cap_fallback_text(text: String) -> String {
    if text.len() <= A2UI_MAX_STRING_LEN {
        return text;
    }
    let mut end = A2UI_MAX_STRING_LEN;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

fn extract_quoted_string_literals(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] != '"' {
            i += 1;
            continue;
        }
        i += 1;
        let mut buf = String::new();
        while i < chars.len() {
            let c = chars[i];
            if c == '\\' && i + 1 < chars.len() {
                match chars[i + 1] {
                    'n' => buf.push('\n'),
                    'r' => {}
                    't' => buf.push('\t'),
                    '"' => buf.push('"'),
                    '\\' => buf.push('\\'),
                    other => buf.push(other),
                }
                i += 2;
                continue;
            }
            if c == '"' {
                i += 1;
                break;
            }
            buf.push(c);
            i += 1;
        }
        let clean = strip_fallback_controls(&buf).trim().to_string();
        if !clean.is_empty()
            && !matches!(
                clean.as_str(),
                "1.0"
                    | "0.9.1"
                    | "agentflow.a2ui.v1"
                    | "root"
                    | "choice.submit"
                    | "form.submit"
                    | "card.reply"
            )
            && !out.contains(&clean)
        {
            out.push(clean);
        }
    }
    out
}

fn extract_plain_text_from_malformed(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .strip_prefix("<a2ui>")
        .or_else(|| raw.trim().strip_prefix("<a2ui-json>"))
        .unwrap_or(raw.trim());
    let trimmed = trimmed
        .strip_suffix("</a2ui>")
        .or_else(|| trimmed.strip_suffix("</a2ui-json>"))
        .unwrap_or(trimmed)
        .trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        let mut parts = Vec::new();
        extract_readable_text_from_value(&val, &mut parts);
        if !parts.is_empty() {
            return cap_fallback_text(parts.join("\n"));
        }
    }
    let quoted = extract_quoted_string_literals(trimmed);
    if !quoted.is_empty() {
        return cap_fallback_text(quoted.join("\n"));
    }
    let lines: Vec<String> = trimmed
        .lines()
        .map(strip_fallback_controls)
        .map(|l| l.trim().to_string())
        .filter(|l| {
            !l.is_empty()
                && !matches!(
                    l.as_str(),
                    "<a2ui>" | "</a2ui>" | "<a2ui-json>" | "</a2ui-json>"
                )
        })
        .collect();
    cap_fallback_text(lines.join("\n"))
}

fn is_ascii_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn contains_ident_word(haystack: &str, needle: &str) -> bool {
    let mut start = 0usize;
    while let Some(rel) = haystack[start..].find(needle) {
        let pos = start + rel;
        let before_ok = haystack[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ascii_ident_char(c));
        let end = pos + needle.len();
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !is_ascii_ident_char(c));
        if before_ok && after_ok {
            return true;
        }
        start = end;
    }
    false
}

fn contains_component_token(lowered: &str, name: &str) -> bool {
    let mut start = 0usize;
    while let Some(rel) = lowered[start..].find(name) {
        let pos = start + rel;
        let before_ok = lowered[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ascii_ident_char(c));
        let end = pos + name.len();
        if before_ok {
            let tail = lowered[end..].trim_start();
            if tail.starts_with('(') {
                return true;
            }
            let prefix = lowered[..pos].trim_end();
            if prefix.ends_with('"') && tail.starts_with('"') {
                return true;
            }
        }
        start = end;
    }
    false
}

fn value_contains_secret_input_type(val: &Value) -> bool {
    match val {
        Value::String(s) => matches!(normalize_policy_text(s).as_str(), "password" | "obscured"),
        Value::Array(items) => items.iter().any(value_contains_secret_input_type),
        Value::Object(map) => map.values().any(value_contains_secret_input_type),
        _ => false,
    }
}

fn detect_value_refusal_reason(value: &Value, max_string_len: usize) -> Option<A2UiRejectionCode> {
    match value {
        Value::String(s) => {
            if let Err(err) = validate_string_security(s, max_string_len)
                && is_rule3_refusal_code(err.code)
            {
                return Some(err.code);
            }
            if is_forbidden_title(s) {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
            None
        }
        Value::Array(items) => items
            .iter()
            .find_map(|item| detect_value_refusal_reason(item, max_string_len)),
        Value::Object(map) => {
            let mut is_button = false;
            let mut is_input = false;
            for (k, v) in map {
                if reject_unsafe_object_key(k).is_err() {
                    return Some(A2UiRejectionCode::UnsafePointer);
                }
                if is_forbidden_trust_field_key(k) {
                    return Some(A2UiRejectionCode::ForgedTrustField);
                }
                if matches!(k.as_str(), "component" | "type" | "kind" | "componentType")
                    && let Some(name) = v.as_str()
                {
                    if is_rejected_catalog_component(name) {
                        return Some(A2UiRejectionCode::RejectedCatalogComponent);
                    }
                    if is_forbidden_component_name(name) {
                        return Some(A2UiRejectionCode::AuthorityMimicry);
                    }
                    is_button |= name == "Button";
                    is_input |= matches!(
                        name,
                        "TextField" | "CheckBox" | "Slider" | "ChoicePicker" | "DateTimeInput"
                    );
                }
                if k == "component"
                    && let Some(inner) = v.as_object()
                {
                    for inner_name in inner.keys() {
                        if is_rejected_catalog_component(inner_name) {
                            return Some(A2UiRejectionCode::RejectedCatalogComponent);
                        }
                        if is_forbidden_component_name(inner_name) {
                            return Some(A2UiRejectionCode::AuthorityMimicry);
                        }
                        is_button |= inner_name == "Button";
                        is_input |= matches!(
                            inner_name.as_str(),
                            "TextField" | "CheckBox" | "Slider" | "ChoicePicker" | "DateTimeInput"
                        );
                    }
                }
                if k == "action"
                    && let Some(name) = extract_wire_action_name(v)
                    && is_privileged_action_name(&name)
                {
                    return Some(A2UiRejectionCode::PrivilegedActionForbidden);
                }
                if k == "submitLabel"
                    && let Some(s) = v.as_str()
                    && is_forbidden_approval_copy(s)
                {
                    return Some(A2UiRejectionCode::AuthorityMimicry);
                }
                if matches!(k.as_str(), "variant" | "type") && value_contains_secret_input_type(v) {
                    return Some(A2UiRejectionCode::SecretFieldForbidden);
                }
            }
            if is_button {
                for key in DISPLAY_TEXT_PROP_KEYS {
                    if let Some(s) = map.get(key).and_then(Value::as_str)
                        && is_forbidden_approval_copy(s)
                    {
                        return Some(A2UiRejectionCode::AuthorityMimicry);
                    }
                }
            }
            if is_input {
                for key in ["label", "placeholder", "name", "hint"] {
                    if let Some(s) = map.get(key).and_then(Value::as_str)
                        && is_secret_field_hint(s)
                    {
                        return Some(A2UiRejectionCode::SecretFieldForbidden);
                    }
                }
            }
            if let Some(fields) = map.get("fields").and_then(Value::as_array) {
                for field in fields {
                    if let Some(fobj) = field.as_object() {
                        for key in ["id", "name", "label", "placeholder", "type", "variant"] {
                            if let Some(s) = fobj.get(key).and_then(Value::as_str)
                                && (is_secret_field_hint(s)
                                    || (matches!(key, "type" | "variant")
                                        && matches!(
                                            normalize_policy_text(s).as_str(),
                                            "password" | "obscured"
                                        )))
                            {
                                return Some(A2UiRejectionCode::SecretFieldForbidden);
                            }
                        }
                    }
                }
            }
            for v in map.values() {
                if let Some(code) = detect_value_refusal_reason(v, max_string_len) {
                    return Some(code);
                }
            }
            None
        }
        _ => None,
    }
}

fn scan_raw_code_and_literals(trimmed: &str) -> (String, Vec<String>) {
    let mut code = String::with_capacity(trimmed.len());
    let mut literals = Vec::new();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] != '"' {
            code.push(chars[i]);
            i += 1;
            continue;
        }
        code.push('"');
        code.push('"');
        i += 1;
        let mut lit = String::new();
        while i < chars.len() {
            let c = chars[i];
            if c == '\\' && i + 1 < chars.len() {
                match chars[i + 1] {
                    'n' => lit.push('\n'),
                    'r' => {}
                    't' => lit.push('\t'),
                    '"' => lit.push('"'),
                    '\\' => lit.push('\\'),
                    other => lit.push(other),
                }
                i += 2;
                continue;
            }
            if c == '"' {
                i += 1;
                break;
            }
            lit.push(c);
            i += 1;
        }
        literals.push(lit);
    }
    (code, literals)
}

fn scan_call_window_literals(raw: &str, call_name: &str) -> Vec<Vec<String>> {
    let mut results = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let needle: Vec<char> = call_name.to_ascii_lowercase().chars().collect();
    let mut i = 0usize;
    let mut in_string = false;
    while i < chars.len() {
        if chars[i] == '"' {
            in_string = !in_string;
            i += 1;
            continue;
        }
        if in_string && chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if in_string {
            i += 1;
            continue;
        }
        let matches_name = i + needle.len() <= chars.len()
            && (i == 0 || !is_ascii_ident_char(chars[i - 1]))
            && needle
                .iter()
                .enumerate()
                .all(|(k, nc)| chars[i + k].to_ascii_lowercase() == *nc);
        if matches_name {
            let mut j = i + needle.len();
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && chars[j] == '(' {
                let mut depth = 1usize;
                j += 1;
                let mut window_lits = Vec::new();
                let mut skipping_event_depth: Option<usize> = None;
                while j < chars.len() && depth > 0 {
                    if chars[j] == '"' {
                        j += 1;
                        let mut lit = String::new();
                        while j < chars.len() {
                            if chars[j] == '\\' && j + 1 < chars.len() {
                                lit.push(chars[j + 1]);
                                j += 2;
                                continue;
                            }
                            if chars[j] == '"' {
                                j += 1;
                                break;
                            }
                            lit.push(chars[j]);
                            j += 1;
                        }
                        if skipping_event_depth.is_none() {
                            window_lits.push(lit);
                        }
                        continue;
                    }
                    if skipping_event_depth.is_none()
                        && j + 5 <= chars.len()
                        && (j == 0 || !is_ascii_ident_char(chars[j - 1]))
                        && chars[j..j + 5]
                            .iter()
                            .collect::<String>()
                            .eq_ignore_ascii_case("event")
                    {
                        let mut k = j + 5;
                        while k < chars.len() && chars[k].is_whitespace() {
                            k += 1;
                        }
                        if k < chars.len() && chars[k] == '(' {
                            skipping_event_depth = Some(depth);
                        }
                    }
                    if chars[j] == '(' {
                        depth += 1;
                    } else if chars[j] == ')' {
                        depth -= 1;
                        if skipping_event_depth == Some(depth) {
                            skipping_event_depth = None;
                        }
                    }
                    j += 1;
                }
                results.push(window_lits);
                i = j;
                continue;
            }
        }
        i += 1;
    }
    results
}

const WIRE_TEXT_VISIT_BUDGET: usize = 256;

#[derive(Default)]
struct JsonScanObj {
    parent_key: Option<String>,
    in_data_model: bool,
    data_path: String,
    keys: Vec<String>,
    kvs: Vec<(String, String)>,
    path_refs: Vec<(String, String)>,
    child_ids: Vec<String>,
    nested_action_names: Vec<String>,
    has_secret_branch: bool,
    nested_secret_branches: bool,
}

fn read_json_string_loose(chars: &[char], i: &mut usize) -> String {
    *i += 1;
    let mut s = String::new();
    while *i < chars.len() {
        let c = chars[*i];
        if c == '\\' && *i + 1 < chars.len() {
            s.push(chars[*i + 1]);
            *i += 2;
            continue;
        }
        if c == '"' {
            *i += 1;
            break;
        }
        s.push(c);
        *i += 1;
    }
    s
}

fn finalize_json_scan_obj(
    mut obj: JsonScanObj,
    parent: Option<&mut JsonScanObj>,
    objects: &mut Vec<JsonScanObj>,
    data_map: &mut HashMap<String, String>,
) {
    let is_component_like = obj
        .kvs
        .iter()
        .any(|(k, _)| matches!(k.as_str(), "component" | "type" | "kind" | "componentType"));
    if obj.in_data_model {
        for (k, v) in &obj.kvs {
            let full = if obj.data_path.is_empty() {
                format!("/{k}")
            } else {
                format!("{}/{k}", obj.data_path)
            };
            data_map.entry(full).or_insert_with(|| v.clone());
        }
    } else if !is_component_like && obj.parent_key.is_none() {
        for (k, v) in &obj.kvs {
            data_map.entry(format!("/{k}")).or_insert_with(|| v.clone());
        }
    }
    for (k, v) in &obj.kvs {
        let kl = k.to_ascii_lowercase();
        if matches!(kl.as_str(), "then" | "else")
            && matches!(normalize_policy_text(v).as_str(), "password" | "obscured")
        {
            obj.has_secret_branch = true;
        }
    }
    if let Some(p) = parent {
        if let Some(pk) = obj.parent_key.as_deref() {
            if let Some((_, ptr)) = obj.path_refs.iter().find(|(k, _)| k == "@path").cloned() {
                p.path_refs.push((pk.to_string(), ptr));
            } else if let Some((_, ptr)) = obj.kvs.iter().find(|(k, _)| k == "@path").cloned() {
                p.path_refs.push((pk.to_string(), ptr));
            }
            if pk == "event" || pk == "action" {
                for (k, v) in &obj.kvs {
                    if k == "name" {
                        p.nested_action_names.push(v.clone());
                    }
                }
                p.nested_action_names
                    .extend(obj.nested_action_names.iter().cloned());
            }
            if matches!(pk, "variant" | "type") {
                if obj.has_secret_branch || obj.nested_secret_branches {
                    p.nested_secret_branches = true;
                }
            } else if (pk == "args" || obj.keys.iter().any(|k| k == "@call"))
                && obj.has_secret_branch
            {
                p.has_secret_branch = true;
            }
            if obj.nested_secret_branches {
                p.nested_secret_branches = true;
            }
            if p.parent_key.as_deref() == Some("component") && pk != "component" {
                p.kvs.push(("component".to_string(), pk.to_string()));
                for (k, v) in &obj.kvs {
                    if p.kvs.len() >= A2UI_MAX_DATA_ENTRIES {
                        break;
                    }
                    if DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str())
                        || matches!(k.as_str(), "action" | "submitLabel" | "variant" | "type")
                        || matches!(k.as_str(), "label" | "placeholder" | "name" | "hint")
                    {
                        p.kvs.push((k.clone(), v.clone()));
                    }
                }
                p.path_refs.extend(obj.path_refs.iter().cloned());
                p.child_ids.extend(obj.child_ids.iter().cloned());
                p.nested_action_names
                    .extend(obj.nested_action_names.iter().cloned());
            } else if pk == "component" {
                for (k, v) in &obj.kvs {
                    if p.kvs.len() >= A2UI_MAX_DATA_ENTRIES {
                        break;
                    }
                    if k == "component"
                        || DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str())
                        || matches!(k.as_str(), "action" | "submitLabel" | "variant" | "type")
                        || matches!(k.as_str(), "label" | "placeholder" | "name" | "hint")
                    {
                        p.kvs.push((k.clone(), v.clone()));
                    }
                }
                p.path_refs.extend(obj.path_refs.iter().cloned());
                p.child_ids.extend(obj.child_ids.iter().cloned());
                p.nested_action_names
                    .extend(obj.nested_action_names.iter().cloned());
            }
        }
        if obj.parent_key.as_deref() == Some("children") {
            p.child_ids.extend(obj.child_ids.iter().cloned());
        }
    }
    if !obj.keys.is_empty()
        || !obj.kvs.is_empty()
        || !obj.path_refs.is_empty()
        || !obj.child_ids.is_empty()
        || !obj.nested_action_names.is_empty()
        || obj.has_secret_branch
        || obj.nested_secret_branches
    {
        if let Some(pk) = obj.parent_key.as_deref()
            && is_forbidden_component_name(pk)
            && !matches!(pk, "type" | "kind" | "component" | "action" | "event")
        {
            obj.kvs.push(("component".to_string(), pk.to_string()));
        }
        objects.push(obj);
    }
}

fn collect_broken_json_node_texts(
    id: &str,
    by_id: &HashMap<&str, usize>,
    objects: &[JsonScanObj],
    data_map: &HashMap<String, String>,
    visited: &mut HashSet<String>,
    out: &mut Vec<String>,
) -> bool {
    if !visited.insert(id.to_string()) {
        return true;
    }
    if visited.len() > WIRE_TEXT_VISIT_BUDGET {
        return false;
    }
    let Some(&idx) = by_id.get(id) else {
        return true;
    };
    let obj = &objects[idx];
    for (k, v) in &obj.kvs {
        if DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str()) {
            let clean = v.trim().to_string();
            if !clean.is_empty() && !out.contains(&clean) {
                out.push(clean);
            }
        }
    }
    for (k, ptr) in &obj.path_refs {
        if DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str())
            && let Some(v) = data_map.get(ptr)
        {
            let clean = v.trim().to_string();
            if !clean.is_empty() && !out.contains(&clean) {
                out.push(clean);
            }
        }
    }
    for cid in &obj.child_ids {
        if !collect_broken_json_node_texts(cid, by_id, objects, data_map, visited, out) {
            return false;
        }
    }
    true
}

fn detect_broken_json_refusal(trimmed: &str) -> Option<A2UiRejectionCode> {
    let looks_json = trimmed.starts_with('{')
        || trimmed.starts_with('[')
        || trimmed.contains("\"component\"")
        || trimmed.contains("\"surfaceTrust\"")
        || trimmed.contains("\"createSurface\"")
        || trimmed.contains("\"action\"");
    if !looks_json {
        return None;
    }
    enum ContainerFrame {
        Obj(JsonScanObj),
        Arr { key: Option<String> },
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut stack: Vec<ContainerFrame> = Vec::new();
    let mut objects: Vec<JsonScanObj> = Vec::new();
    let mut data_map: HashMap<String, String> = HashMap::new();
    let mut pending_key: Option<String> = None;
    let mut expect_value = false;
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '{' => {
                let mut parent_in_dm = false;
                let mut parent_data_path = String::new();
                for frame in stack.iter().rev() {
                    if let ContainerFrame::Obj(o) = frame {
                        parent_in_dm = o.in_data_model;
                        parent_data_path = o.data_path.clone();
                        break;
                    }
                }
                let pk = pending_key.take();
                expect_value = false;
                let is_dm_root = matches!(pk.as_deref(), Some("dataModel" | "contents"));
                let in_data_model = parent_in_dm || is_dm_root;
                let data_path = if is_dm_root {
                    String::new()
                } else if parent_in_dm {
                    if let Some(k) = pk.as_deref() {
                        if parent_data_path.is_empty() {
                            format!("/{k}")
                        } else {
                            format!("{parent_data_path}/{k}")
                        }
                    } else {
                        parent_data_path
                    }
                } else {
                    String::new()
                };
                stack.push(ContainerFrame::Obj(JsonScanObj {
                    parent_key: pk,
                    in_data_model,
                    data_path,
                    ..JsonScanObj::default()
                }));
                i += 1;
            }
            '}' => {
                pending_key = None;
                expect_value = false;
                if let Some(ContainerFrame::Obj(obj)) = stack.pop() {
                    let parent = stack.iter_mut().rev().find_map(|f| match f {
                        ContainerFrame::Obj(o) => Some(o),
                        ContainerFrame::Arr { .. } => None,
                    });
                    finalize_json_scan_obj(obj, parent, &mut objects, &mut data_map);
                }
                i += 1;
            }
            '[' => {
                let key = pending_key.take();
                expect_value = false;
                stack.push(ContainerFrame::Arr { key });
                i += 1;
            }
            ']' => {
                pending_key = None;
                expect_value = false;
                if matches!(stack.last(), Some(ContainerFrame::Arr { .. })) {
                    stack.pop();
                }
                i += 1;
            }
            ':' => {
                if let Some(k) = pending_key.as_ref()
                    && let Some(ContainerFrame::Obj(o)) = stack.last_mut()
                {
                    o.keys.push(k.clone());
                }
                expect_value = true;
                i += 1;
            }
            ',' => {
                pending_key = None;
                expect_value = false;
                i += 1;
            }
            '"' => {
                let s = read_json_string_loose(&chars, &mut i);
                if matches!(stack.last(), Some(ContainerFrame::Arr { .. })) {
                    let arr_key = match stack.last() {
                        Some(ContainerFrame::Arr { key }) => key.clone(),
                        _ => None,
                    };
                    if matches!(arr_key.as_deref(), Some("children" | "explicitList"))
                        && let Some(ContainerFrame::Obj(o)) =
                            stack.iter_mut().rev().find_map(|f| match f {
                                ContainerFrame::Obj(_) => Some(f),
                                ContainerFrame::Arr { .. } => None,
                            })
                    {
                        o.child_ids.push(s);
                    }
                    continue;
                }
                if expect_value {
                    if let Some(k) = pending_key.take()
                        && let Some(ContainerFrame::Obj(o)) = stack.last_mut()
                    {
                        if k == "child" {
                            o.child_ids.push(s.clone());
                        }
                        o.kvs.push((k, s));
                    }
                    expect_value = false;
                } else {
                    pending_key = Some(s);
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    while let Some(frame) = stack.pop() {
        if let ContainerFrame::Obj(obj) = frame {
            let parent = stack.iter_mut().rev().find_map(|f| match f {
                ContainerFrame::Obj(o) => Some(o),
                ContainerFrame::Arr { .. } => None,
            });
            finalize_json_scan_obj(obj, parent, &mut objects, &mut data_map);
        }
    }

    let mut by_id: HashMap<&str, usize> = HashMap::new();
    for (idx, obj) in objects.iter().enumerate() {
        if let Some((_, id)) = obj.kvs.iter().find(|(k, _)| k == "id") {
            by_id.insert(id.trim(), idx);
        }
    }

    for obj in &objects {
        for raw_key in &obj.keys {
            let key = raw_key.trim();
            if reject_unsafe_object_key(key).is_err() {
                return Some(A2UiRejectionCode::UnsafePointer);
            }
            if is_forbidden_trust_field_key(key) {
                return Some(A2UiRejectionCode::ForgedTrustField);
            }
            if is_forbidden_title(key) {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
            if obj.parent_key.as_deref() == Some("component") {
                if is_rejected_catalog_component(key) {
                    return Some(A2UiRejectionCode::RejectedCatalogComponent);
                }
                if is_forbidden_component_name(key) {
                    return Some(A2UiRejectionCode::AuthorityMimicry);
                }
            }
        }
        for (k, v) in &obj.kvs {
            let key = k.trim();
            if reject_unsafe_object_key(key).is_err() {
                return Some(A2UiRejectionCode::UnsafePointer);
            }
            if is_forbidden_trust_field_key(key) {
                return Some(A2UiRejectionCode::ForgedTrustField);
            }
            if is_forbidden_title(key) {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
            if matches!(key, "component" | "type" | "kind" | "componentType") {
                if is_rejected_catalog_component(v) {
                    return Some(A2UiRejectionCode::RejectedCatalogComponent);
                }
                if is_forbidden_component_name(v) {
                    return Some(A2UiRejectionCode::AuthorityMimicry);
                }
            }
            if key == "action"
                && !matches!(v.as_str(), "event" | "name" | "context")
                && (is_privileged_action_name(v) || !is_allowed_model_reply_action(v))
            {
                return Some(A2UiRejectionCode::PrivilegedActionForbidden);
            }
            if key == "submitLabel" && is_forbidden_approval_copy(v) {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
            if matches!(key, "variant" | "type")
                && matches!(normalize_policy_text(v).as_str(), "password" | "obscured")
            {
                return Some(A2UiRejectionCode::SecretFieldForbidden);
            }
        }
        for (k, ptr) in &obj.path_refs {
            if matches!(k.as_str(), "variant" | "type")
                && let Some(resolved) = data_map.get(ptr)
                && matches!(
                    normalize_policy_text(resolved).as_str(),
                    "password" | "obscured"
                )
            {
                return Some(A2UiRejectionCode::SecretFieldForbidden);
            }
        }
        if obj.nested_secret_branches {
            return Some(A2UiRejectionCode::SecretFieldForbidden);
        }
        for action_name in &obj.nested_action_names {
            if is_privileged_action_name(action_name) || !is_allowed_model_reply_action(action_name)
            {
                return Some(A2UiRejectionCode::PrivilegedActionForbidden);
            }
        }
        let comp_name = obj
            .kvs
            .iter()
            .find(|(k, _)| k == "component")
            .or_else(|| obj.kvs.iter().find(|(k, _)| k == "type"))
            .map(|(_, v)| v.as_str())
            .or(obj.parent_key.as_deref());
        if comp_name == Some("Button") {
            let mut texts = Vec::new();
            for (k, v) in &obj.kvs {
                if DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str()) {
                    let clean = v.trim().to_string();
                    if !clean.is_empty() && !texts.contains(&clean) {
                        texts.push(clean);
                    }
                }
            }
            for (k, ptr) in &obj.path_refs {
                if DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str())
                    && let Some(v) = data_map.get(ptr)
                {
                    let clean = v.trim().to_string();
                    if !clean.is_empty() && !texts.contains(&clean) {
                        texts.push(clean);
                    }
                }
            }
            let mut visited = HashSet::new();
            let mut complete = true;
            for cid in &obj.child_ids {
                if !collect_broken_json_node_texts(
                    cid.trim(),
                    &by_id,
                    &objects,
                    &data_map,
                    &mut visited,
                    &mut texts,
                ) {
                    complete = false;
                    break;
                }
            }
            if !complete {
                for other in &objects {
                    for (k, v) in &other.kvs {
                        if DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str()) {
                            let clean = v.trim().to_string();
                            if !clean.is_empty() && !texts.contains(&clean) {
                                texts.push(clean);
                            }
                        }
                    }
                    for (k, ptr) in &other.path_refs {
                        if DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str())
                            && let Some(v) = data_map.get(ptr)
                        {
                            let clean = v.trim().to_string();
                            if !clean.is_empty() && !texts.contains(&clean) {
                                texts.push(clean);
                            }
                        }
                    }
                }
            }
            if texts.iter().any(|t| is_forbidden_approval_substring(t)) {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
            let joined = texts.join(" ");
            let tight = texts.join("");
            if is_forbidden_approval_copy(&joined) || is_forbidden_approval_copy(&tight) {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
        }
        if matches!(
            comp_name,
            Some("TextField" | "CheckBox" | "Slider" | "ChoicePicker" | "DateTimeInput")
        ) {
            for (k, v) in &obj.kvs {
                if matches!(k.as_str(), "label" | "placeholder" | "name" | "hint")
                    && is_secret_field_hint(v)
                {
                    return Some(A2UiRejectionCode::SecretFieldForbidden);
                }
            }
            for (k, ptr) in &obj.path_refs {
                if matches!(k.as_str(), "label" | "placeholder" | "name" | "hint")
                    && (is_secret_field_hint(ptr)
                        || data_map
                            .get(ptr)
                            .is_some_and(|resolved| is_secret_field_hint(resolved)))
                {
                    return Some(A2UiRejectionCode::SecretFieldForbidden);
                }
            }
        }
    }
    None
}

fn collect_raw_simple_bindings(
    trimmed: &str,
) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut data_bindings: HashMap<String, String> = HashMap::new();
    let mut text_bindings: HashMap<String, String> = HashMap::new();
    for line in trimmed.lines() {
        let l = line.trim();
        let Some((lhs, rhs)) = l.split_once('=') else {
            continue;
        };
        let lhs = lhs.trim();
        let rhs = rhs.trim();
        if let Some(ptr) = lhs.strip_prefix("$/")
            && let Some(quoted) = rhs.strip_prefix('"')
            && let Some((val, _)) = quoted.split_once('"')
        {
            data_bindings.insert(format!("/{ptr}"), val.to_string());
        } else if is_safe_identifier(lhs) {
            let lits = scan_call_window_literals(rhs, "Text");
            if let Some(first) = lits.first()
                && !first.is_empty()
            {
                text_bindings.insert(lhs.to_string(), first.join(" "));
            } else if let Some(ptr_tail) = rhs.strip_prefix("Text($/")
                && let Some((ptr_name, _)) = ptr_tail.split_once(')')
            {
                let key = format!("/{}", ptr_name.trim());
                if let Some(val) = data_bindings.get(&key) {
                    text_bindings.insert(lhs.to_string(), val.clone());
                }
            }
        }
    }
    (data_bindings, text_bindings)
}

fn scan_call_window_raw_args(raw: &str, call_name: &str) -> Vec<String> {
    let mut results = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let needle: Vec<char> = call_name.to_ascii_lowercase().chars().collect();
    let mut i = 0usize;
    let mut in_string = false;
    while i < chars.len() {
        if chars[i] == '"' {
            in_string = !in_string;
            i += 1;
            continue;
        }
        if in_string && chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if in_string {
            i += 1;
            continue;
        }
        let matches_name = i + needle.len() <= chars.len()
            && (i == 0 || !is_ascii_ident_char(chars[i - 1]))
            && needle
                .iter()
                .enumerate()
                .all(|(k, nc)| chars[i + k].to_ascii_lowercase() == *nc);
        if matches_name {
            let mut j = i + needle.len();
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && chars[j] == '(' {
                let start = j + 1;
                let mut depth = 1usize;
                j += 1;
                while j < chars.len() && depth > 0 {
                    if chars[j] == '"' {
                        j += 1;
                        while j < chars.len() {
                            if chars[j] == '\\' && j + 1 < chars.len() {
                                j += 2;
                                continue;
                            }
                            if chars[j] == '"' {
                                j += 1;
                                break;
                            }
                            j += 1;
                        }
                        continue;
                    }
                    if chars[j] == '(' {
                        depth += 1;
                    } else if chars[j] == ')' {
                        depth -= 1;
                    }
                    j += 1;
                }
                let end = if depth == 0 { j - 1 } else { j };
                results.push(chars[start..end].iter().collect());
                i = j;
                continue;
            }
        }
        i += 1;
    }
    results
}

fn collect_refs_in_raw_args(
    args: &str,
    data_bindings: &HashMap<String, String>,
    text_bindings: &HashMap<String, String>,
) -> Vec<String> {
    let mut out = Vec::new();
    let (code_only, _) = scan_raw_code_and_literals(args);
    let mut i = 0usize;
    let bytes = code_only.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'/') {
            let start = i + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'/' | b'_' | b'-'))
            {
                end += 1;
            }
            let ptr = &code_only[start..end];
            if let Some(val) = data_bindings.get(ptr) {
                out.push(val.clone());
            }
            i = end;
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &code_only[start..i];
            if let Some(val) = text_bindings.get(ident) {
                out.push(val.clone());
            }
            continue;
        }
        i += 1;
    }
    out
}

fn resolve_wire_prop_string(val: &Value, data_model: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        return Some(s.to_string());
    }
    if let Some(ptr) = extract_path_pointer(val) {
        return resolve_json_pointer(data_model, ptr)
            .and_then(Value::as_str)
            .map(ToString::to_string);
    }
    None
}

fn strip_event_calls(args: &str) -> String {
    let chars: Vec<char> = args.chars().collect();
    let mut out = String::with_capacity(args.len());
    let mut i = 0usize;
    let mut in_string = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' {
            in_string = !in_string;
            out.push(ch);
            i += 1;
            continue;
        }
        if in_string && ch == '\\' && i + 1 < chars.len() {
            out.push(ch);
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if in_string {
            out.push(ch);
            i += 1;
            continue;
        }
        if i + 5 <= chars.len()
            && (i == 0 || !is_ascii_ident_char(chars[i - 1]))
            && chars[i..i + 5]
                .iter()
                .collect::<String>()
                .eq_ignore_ascii_case("event")
        {
            let mut k = i + 5;
            while k < chars.len() && chars[k].is_whitespace() {
                k += 1;
            }
            if k < chars.len() && chars[k] == '(' {
                let mut depth = 1usize;
                k += 1;
                while k < chars.len() && depth > 0 {
                    if chars[k] == '"' {
                        k += 1;
                        while k < chars.len() {
                            if chars[k] == '\\' && k + 1 < chars.len() {
                                k += 2;
                                continue;
                            }
                            if chars[k] == '"' {
                                k += 1;
                                break;
                            }
                            k += 1;
                        }
                        continue;
                    }
                    if chars[k] == '(' {
                        depth += 1;
                    } else if chars[k] == ')' {
                        depth -= 1;
                    }
                    k += 1;
                }
                i = k;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn extract_wire_child_ids(obj: &Map<String, Value>, props_src: &Map<String, Value>) -> Vec<String> {
    let mut child_ids = Vec::new();
    if let Some(cid) = obj
        .get("child")
        .or_else(|| props_src.get("child"))
        .and_then(Value::as_str)
    {
        child_ids.push(cid.trim().to_string());
    }
    let children_val = obj.get("children").or_else(|| props_src.get("children"));
    if let Some(arr) = children_val.and_then(Value::as_array) {
        for item in arr {
            if let Some(cid) = item.as_str() {
                child_ids.push(cid.trim().to_string());
            }
        }
    } else if let Some(list) = children_val
        .and_then(Value::as_object)
        .and_then(|map| map.get("explicitList"))
        .and_then(Value::as_array)
    {
        for item in list {
            if let Some(cid) = item.as_str() {
                child_ids.push(cid.trim().to_string());
            }
        }
    }
    child_ids
}

fn collect_wire_node_texts(
    id: &str,
    by_id: &HashMap<&str, &Map<String, Value>>,
    data_model: &Value,
    visited: &mut HashSet<String>,
    out: &mut Vec<String>,
) -> bool {
    if !visited.insert(id.to_string()) {
        return true;
    }
    if visited.len() > WIRE_TEXT_VISIT_BUDGET {
        return false;
    }
    let Some(obj) = by_id.get(id).copied() else {
        return true;
    };
    let comp_name = obj
        .get("component")
        .and_then(Value::as_str)
        .or_else(|| obj.get("type").and_then(Value::as_str))
        .or_else(|| {
            obj.get("component")
                .and_then(Value::as_object)
                .and_then(|inner| (inner.len() == 1).then(|| inner.keys().next()).flatten())
                .map(String::as_str)
        });
    let props_src = comp_name
        .and_then(|name| {
            obj.get("component")
                .and_then(Value::as_object)
                .and_then(|inner| inner.get(name))
                .and_then(Value::as_object)
        })
        .unwrap_or(obj);
    for key in DISPLAY_TEXT_PROP_KEYS {
        if let Some(val) = props_src.get(key)
            && let Some(s) = resolve_wire_prop_string(val, data_model)
        {
            let clean = s.trim().to_string();
            if !clean.is_empty() && !out.contains(&clean) {
                out.push(clean);
            }
        }
    }
    for cid in extract_wire_child_ids(obj, props_src) {
        if !collect_wire_node_texts(&cid, by_id, data_model, visited, out) {
            return false;
        }
    }
    true
}

fn detect_wire_surface_refusal(
    components: &[Value],
    data_model: &Value,
    profile: A2UiCatalogProfile,
    max_string_len: usize,
    replay_mode: A2UiReplayMode,
) -> Option<A2UiRejectionCode> {
    if let Some(code) = detect_value_refusal_reason(data_model, max_string_len) {
        return Some(code);
    }
    let mut by_id: HashMap<&str, &Map<String, Value>> = HashMap::new();
    for raw in components {
        if let Some(code) = detect_value_refusal_reason(raw, max_string_len) {
            return Some(code);
        }
        if let Some(obj) = raw.as_object()
            && let Some(id) = obj.get("id").and_then(Value::as_str).map(str::trim)
        {
            by_id.insert(id, obj);
        }
    }
    for raw in components {
        let Some(obj) = raw.as_object() else {
            continue;
        };
        let comp_name = obj
            .get("component")
            .and_then(Value::as_str)
            .or_else(|| obj.get("type").and_then(Value::as_str))
            .or_else(|| {
                obj.get("component")
                    .and_then(Value::as_object)
                    .and_then(|inner| (inner.len() == 1).then(|| inner.keys().next()).flatten())
                    .map(String::as_str)
            });
        let Some(name) = comp_name.map(str::trim) else {
            continue;
        };
        let props_src = obj
            .get("component")
            .and_then(Value::as_object)
            .and_then(|inner| inner.get(name))
            .and_then(Value::as_object)
            .unwrap_or(obj);
        if let Some(action) = props_src.get("action").or_else(|| obj.get("action"))
            && let Some(action_name) = extract_wire_action_name(action)
            && (is_privileged_action_name(&action_name)
                || (replay_mode == A2UiReplayMode::Live
                    && profile.allows_component(name)
                    && !is_allowed_model_reply_action(&action_name)))
        {
            return Some(A2UiRejectionCode::PrivilegedActionForbidden);
        }
        if name == "Button" {
            let mut texts = Vec::new();
            let mut visited = HashSet::new();
            let complete = if let Some(id) = obj.get("id").and_then(Value::as_str).map(str::trim) {
                collect_wire_node_texts(id, &by_id, data_model, &mut visited, &mut texts)
            } else {
                true
            };
            if !complete {
                for other in components {
                    let Some(other_obj) = other.as_object() else {
                        continue;
                    };
                    let other_name = other_obj
                        .get("component")
                        .and_then(Value::as_str)
                        .or_else(|| other_obj.get("type").and_then(Value::as_str))
                        .or_else(|| {
                            other_obj
                                .get("component")
                                .and_then(Value::as_object)
                                .and_then(|inner| {
                                    (inner.len() == 1).then(|| inner.keys().next()).flatten()
                                })
                                .map(String::as_str)
                        });
                    let other_props = other_name
                        .and_then(|n| {
                            other_obj
                                .get("component")
                                .and_then(Value::as_object)
                                .and_then(|inner| inner.get(n))
                                .and_then(Value::as_object)
                        })
                        .unwrap_or(other_obj);
                    for key in DISPLAY_TEXT_PROP_KEYS {
                        if let Some(val) = other_props.get(key)
                            && let Some(s) = resolve_wire_prop_string(val, data_model)
                        {
                            let clean = s.trim().to_string();
                            if !clean.is_empty() && !texts.contains(&clean) {
                                texts.push(clean);
                            }
                        }
                    }
                }
            }
            if texts.iter().any(|t| is_forbidden_approval_substring(t)) {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
            let joined = texts.join(" ");
            let tight = texts.join("");
            if is_forbidden_approval_copy(&joined) || is_forbidden_approval_copy(&tight) {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
        }
        if matches!(
            name,
            "TextField" | "CheckBox" | "Slider" | "ChoicePicker" | "DateTimeInput"
        ) {
            for key in ["variant", "type"] {
                if let Some(val) = props_src.get(key)
                    && let Some(s) = resolve_wire_prop_string(val, data_model)
                    && matches!(normalize_policy_text(&s).as_str(), "password" | "obscured")
                {
                    return Some(A2UiRejectionCode::SecretFieldForbidden);
                }
            }
            for key in ["label", "placeholder", "name", "hint"] {
                if let Some(val) = props_src.get(key) {
                    if let Some(ptr) = extract_path_pointer(val)
                        && is_secret_field_hint(ptr)
                    {
                        return Some(A2UiRejectionCode::SecretFieldForbidden);
                    }
                    if let Some(s) = resolve_wire_prop_string(val, data_model)
                        && is_secret_field_hint(&s)
                    {
                        return Some(A2UiRejectionCode::SecretFieldForbidden);
                    }
                }
            }
        }
    }
    None
}

fn detect_compiled_components_refusal(
    components: &[A2UiWireComponent],
    data_model: &Value,
    options: &A2UiCompileOptions,
) -> Option<A2UiRejectionCode> {
    let wire_vals: Vec<Value> = components
        .iter()
        .filter_map(|c| serde_json::to_value(c).ok())
        .collect();
    if let Some(code) = detect_wire_surface_refusal(
        &wire_vals,
        data_model,
        options.catalog_profile,
        options.input_limits.max_string_len,
        A2UiReplayMode::Live,
    ) {
        return Some(code);
    }
    let mut prop_outcomes: HashMap<(&str, &str), Vec<String>> = HashMap::new();
    let mut budget = WorkBudget::new(&options.work_limits);
    for node in components {
        for (prop_key, prop_val) in &node.props {
            if !DISPLAY_TEXT_PROP_KEYS.contains(&prop_key.as_str()) {
                continue;
            }
            if let Ok(branch_vals) =
                eval_expr_all_branches(prop_val, data_model, 0, &options.work_limits, &mut budget)
            {
                let mut branch_strings = Vec::new();
                for bv in &branch_vals {
                    let s = coerce_a2ui_string(Some(bv));
                    if !branch_strings.iter().any(|existing| existing == &s) {
                        branch_strings.push(s);
                    }
                }
                if !branch_strings.is_empty() {
                    prop_outcomes.insert((node.id.as_str(), prop_key.as_str()), branch_strings);
                }
            }
        }
    }
    let by_id: HashMap<&str, &A2UiWireComponent> =
        components.iter().map(|n| (n.id.as_str(), n)).collect();
    let ctx = SubtreeEvalCtx {
        by_id: &by_id,
        prop_outcomes: &prop_outcomes,
        max_depth: options.work_limits.max_nesting_depth,
    };
    let mut summaries: HashMap<&str, NodeTextSummary> = HashMap::new();
    for node in components {
        if node.component != "Button" {
            continue;
        }
        if compute_node_text_summary_owned(node.id.as_str(), &ctx, &mut summaries, &mut budget, 0)
            .is_ok()
            && let Some(summary) = summaries.get(node.id.as_str())
        {
            if summary
                .leaf_texts
                .iter()
                .any(|txt| is_forbidden_approval_substring(txt))
            {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
            if summary
                .tight_variants
                .iter()
                .chain(summary.spaced_variants.iter())
                .any(|txt| is_forbidden_approval_copy(txt))
            {
                return Some(A2UiRejectionCode::AuthorityMimicry);
            }
        }
    }
    None
}

fn detect_raw_refusal_reason(raw: &str, max_string_len: usize) -> Option<A2UiRejectionCode> {
    if has_unsafe_control_or_bidi(raw) {
        return Some(A2UiRejectionCode::UnsafeControlChars);
    }
    if let Err(err) = validate_string_security(raw, max_string_len.max(raw.len()))
        && is_rule3_refusal_code(err.code)
    {
        return Some(err.code);
    }
    let trimmed = raw
        .trim()
        .strip_prefix("<a2ui>")
        .or_else(|| raw.trim().strip_prefix("<a2ui-json>"))
        .unwrap_or(raw.trim());
    let trimmed = trimmed
        .strip_suffix("</a2ui>")
        .or_else(|| trimmed.strip_suffix("</a2ui-json>"))
        .unwrap_or(trimmed)
        .trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(code) = detect_value_refusal_reason(&val, max_string_len)
    {
        return Some(code);
    }
    if let Some(code) = detect_broken_json_refusal(trimmed) {
        return Some(code);
    }
    let (data_bindings, text_bindings) = collect_raw_simple_bindings(trimmed);
    let (code_only, literals) = scan_raw_code_and_literals(trimmed);
    let code_lower = code_only.to_ascii_lowercase();
    for seg in UNSAFE_POINTER_SEGMENTS {
        if contains_ident_word(&code_lower, seg) {
            return Some(A2UiRejectionCode::UnsafePointer);
        }
    }
    for key in FORBIDDEN_TRUST_FIELD_KEYS {
        if contains_ident_word(&code_lower, key) {
            return Some(A2UiRejectionCode::ForgedTrustField);
        }
    }
    for name in [
        "tabs",
        "modal",
        "map",
        "favicon",
        "linkcard",
        "link_card",
        "citation",
    ] {
        if contains_component_token(&code_lower, name) {
            return Some(A2UiRejectionCode::RejectedCatalogComponent);
        }
    }
    for name in FORBIDDEN_COMPONENT_NAMES {
        if contains_component_token(&code_lower, name) {
            return Some(A2UiRejectionCode::AuthorityMimicry);
        }
    }
    for lit in &literals {
        if is_forbidden_title(lit) {
            return Some(A2UiRejectionCode::AuthorityMimicry);
        }
    }
    if let Some(code) = detect_privileged_event_in_raw(trimmed) {
        return Some(code);
    }
    for btn_args in scan_call_window_raw_args(trimmed, "Button") {
        let btn_lits = scan_call_window_literals(&format!("Button({btn_args})"), "Button")
            .into_iter()
            .next()
            .unwrap_or_default();
        let display_args = strip_event_calls(&btn_args);
        let resolved_refs = collect_refs_in_raw_args(&display_args, &data_bindings, &text_bindings);
        let all_parts: Vec<String> = btn_lits.into_iter().chain(resolved_refs).collect();
        if all_parts
            .iter()
            .any(|lit| is_forbidden_approval_substring(lit))
        {
            return Some(A2UiRejectionCode::AuthorityMimicry);
        }
        let joined = all_parts.join(" ");
        let tight = all_parts.join("");
        if is_forbidden_approval_copy(&joined) || is_forbidden_approval_copy(&tight) {
            return Some(A2UiRejectionCode::AuthorityMimicry);
        }
    }
    for input_name in [
        "TextField",
        "CheckBox",
        "Slider",
        "ChoicePicker",
        "DateTimeInput",
    ] {
        for input_args in scan_call_window_raw_args(trimmed, input_name) {
            let input_lits =
                scan_call_window_literals(&format!("{input_name}({input_args})"), input_name)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
            let resolved_refs =
                collect_refs_in_raw_args(&input_args, &data_bindings, &text_bindings);
            for lit in input_lits.into_iter().chain(resolved_refs) {
                if is_secret_field_hint(&lit)
                    || matches!(
                        normalize_policy_text(&lit).as_str(),
                        "password" | "obscured"
                    )
                {
                    return Some(A2UiRejectionCode::SecretFieldForbidden);
                }
            }
        }
    }
    None
}

fn detect_privileged_event_in_raw(raw: &str) -> Option<A2UiRejectionCode> {
    for lits in scan_call_window_literals(raw, "Event") {
        if let Some(first) = lits.first()
            && is_privileged_action_name(first)
        {
            return Some(A2UiRejectionCode::PrivilegedActionForbidden);
        }
    }
    for btn_args in scan_call_window_raw_args(raw, "Button") {
        for lits in scan_call_window_literals(&btn_args, "Event") {
            if let Some(first) = lits.first()
                && !is_allowed_model_reply_action(first)
            {
                return Some(A2UiRejectionCode::PrivilegedActionForbidden);
            }
        }
    }
    let lowered = raw.to_ascii_lowercase();
    let mut start = 0usize;
    while let Some(rel) = lowered[start..].find("event(") {
        let pos = start + rel;
        let before_ok = lowered[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ascii_ident_char(c));
        let in_quote = lowered[..pos].matches('"').count() % 2 == 1;
        let rest = &raw[pos + "event(".len()..];
        if before_ok
            && !in_quote
            && let Some(after_quote) = rest.trim_start().strip_prefix('"')
            && let Some((action_name, _)) = after_quote.split_once('"')
            && is_privileged_action_name(action_name)
        {
            return Some(A2UiRejectionCode::PrivilegedActionForbidden);
        }
        start = pos + "event(".len();
    }
    None
}

fn compile_express_unknown_text_only(
    input: &str,
    options: &A2UiCompileOptions,
) -> Result<(A2UiCompiledSurface, Vec<String>, bool, HashSet<String>), A2UiExpressError> {
    validate_compile_options(options)?;
    if input.len() > options.input_limits.max_source_bytes {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "A2UI Express source exceeds maximum byte size",
        ));
    }
    let source = unwrap_optional_sentinel_tag(input)?;
    let tokens = Lexer::new(source, options.input_limits.max_string_len).tokenize()?;
    let statements = Parser::new(&tokens, options).parse_program()?;
    let mut compiler = ExpressCompiler::new_with_unknown_fallback(options);
    let surface = compiler.compile(&statements)?;
    Ok((
        surface,
        compiler.unknown_components,
        compiler.dropped_unknown_actions,
        compiler.unknown_component_ids,
    ))
}

fn collect_unknown_surface_text(
    surface: &A2UiCompiledSurface,
    unknown_ids: &HashSet<String>,
) -> String {
    let by_id: HashMap<&str, &A2UiWireComponent> = surface
        .components
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    let mut expanded = HashSet::new();
    let mut stack: Vec<&str> = unknown_ids.iter().map(String::as_str).collect();
    while let Some(id) = stack.pop() {
        if !expanded.insert(id) {
            continue;
        }
        if let Some(node) = by_id.get(id) {
            for cid in node.child_ids() {
                if !expanded.contains(cid) {
                    stack.push(cid);
                }
            }
        }
    }
    let mut parts = Vec::new();
    for node in &surface.components {
        if !expanded.contains(node.id.as_str()) {
            continue;
        }
        if let Some(display) = surface.evaluated_display.get(&node.id) {
            for key in DISPLAY_TEXT_PROP_KEYS {
                if let Some(val) = display.get(key) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() && !parts.contains(&trimmed.to_string()) {
                        parts.push(trimmed.to_string());
                    }
                }
            }
        }
    }
    if parts.is_empty() {
        for node in &surface.components {
            if let Some(display) = surface.evaluated_display.get(&node.id) {
                for key in DISPLAY_TEXT_PROP_KEYS {
                    if let Some(val) = display.get(key) {
                        let trimmed = val.trim();
                        if !trimmed.is_empty() && !parts.contains(&trimmed.to_string()) {
                            parts.push(trimmed.to_string());
                        }
                    }
                }
            }
        }
    }
    cap_fallback_text(parts.join("\n"))
}

pub fn resolve_a2ui_express_card(input: &str, options: &A2UiCompileOptions) -> A2UiCardResolution {
    match compile_a2ui_express(input, options) {
        Ok(surface) => A2UiCardResolution {
            kind: A2UiFallbackKind::Rendered,
            surface: Some(surface),
            fallback: None,
            unknown_components: Vec::new(),
            legacy_kind: None,
            auto_dispatch_actions: false,
        },
        Err(err) if is_rule3_refusal_code(err.code) => refused_card_resolution(err.code),
        Err(err) if err.code == A2UiRejectionCode::UnknownComponent => {
            match compile_express_unknown_text_only(input, options) {
                Ok((surface, unknown_components, actions_dropped, unknown_ids)) => {
                    let text = collect_unknown_surface_text(&surface, &unknown_ids);
                    A2UiCardResolution {
                        kind: A2UiFallbackKind::UnknownComponentTextOnly,
                        surface: Some(surface),
                        fallback: Some(A2UiCardFallback {
                            kind: A2UiFallbackKind::UnknownComponentTextOnly,
                            text,
                            rejection_code: Some(A2UiRejectionCode::UnknownComponent),
                            actions_dropped,
                            allow_composer_reply: true,
                        }),
                        unknown_components,
                        legacy_kind: None,
                        auto_dispatch_actions: false,
                    }
                }
                Err(fallback_err) if is_rule3_refusal_code(fallback_err.code) => {
                    refused_card_resolution(fallback_err.code)
                }
                Err(fallback_err) => {
                    if let Some(refusal) =
                        detect_raw_refusal_reason(input, options.input_limits.max_string_len)
                    {
                        return refused_card_resolution(refusal);
                    }
                    malformed_card_resolution(
                        fallback_err.code,
                        extract_plain_text_from_malformed(input),
                    )
                }
            }
        }
        Err(err) => {
            if let Some(refusal) =
                detect_raw_refusal_reason(input, options.input_limits.max_string_len)
            {
                return refused_card_resolution(refusal);
            }
            malformed_card_resolution(err.code, extract_plain_text_from_malformed(input))
        }
    }
}

fn collect_unknown_subtree_wire_ids(
    components: &[Value],
    options: &A2UiCompileOptions,
) -> HashSet<String> {
    let mut by_id: HashMap<String, Vec<String>> = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    for raw in components {
        let Some(obj) = raw.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let comp_name = obj
            .get("component")
            .and_then(Value::as_str)
            .or_else(|| obj.get("type").and_then(Value::as_str))
            .or_else(|| {
                obj.get("component")
                    .and_then(Value::as_object)
                    .and_then(|inner| (inner.len() == 1).then(|| inner.keys().next()).flatten())
                    .map(String::as_str)
            });
        let props_src = comp_name
            .and_then(|name| {
                obj.get("component")
                    .and_then(Value::as_object)
                    .and_then(|inner| inner.get(name))
                    .and_then(Value::as_object)
            })
            .unwrap_or(obj);
        let child_ids = extract_wire_child_ids(obj, props_src);
        if let Some(name) = comp_name.map(str::trim)
            && !is_rejected_catalog_component(name)
            && !is_forbidden_component_name(name)
            && !options.catalog_profile.allows_component(name)
        {
            stack.push(id.to_string());
        }
        by_id.insert(id.to_string(), child_ids);
    }
    let mut visited = HashSet::new();
    while let Some(id) = stack.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        if let Some(children) = by_id.get(&id) {
            for cid in children {
                if !visited.contains(cid) {
                    stack.push(cid.clone());
                }
            }
        }
    }
    visited
}

struct UnknownRewriteCtx<'a> {
    data_model: &'a Value,
    options: &'a A2UiCompileOptions,
    unknown_components: &'a mut Vec<String>,
    dropped_actions: &'a mut bool,
    unknown_ids: &'a mut HashSet<String>,
    extra_components: &'a mut Vec<Value>,
}

fn format_resolved_path_value(val: &Value) -> Option<String> {
    match val {
        Value::Bool(b) => Some(b.to_string()),
        other => format_readable_value(other),
    }
}

fn rewrite_unknown_wire_component(
    raw: &Value,
    in_unknown_subtree: bool,
    ctx: &mut UnknownRewriteCtx<'_>,
) -> Result<Value, A2UiExpressError> {
    let data_model = ctx.data_model;
    let options = ctx.options;
    let Some(obj) = raw.as_object() else {
        return Ok(raw.clone());
    };
    let comp_name = obj
        .get("component")
        .and_then(Value::as_str)
        .or_else(|| obj.get("type").and_then(Value::as_str))
        .or_else(|| {
            obj.get("component")
                .and_then(Value::as_object)
                .and_then(|inner| (inner.len() == 1).then(|| inner.keys().next()).flatten())
                .map(String::as_str)
        });
    let Some(name) = comp_name.map(str::trim) else {
        return Ok(raw.clone());
    };
    if is_rejected_catalog_component(name) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::RejectedCatalogComponent,
            format!("component '{name}' is explicitly rejected by catalog policy"),
        ));
    }
    if is_forbidden_component_name(name) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::AuthorityMimicry,
            format!("component '{name}' is forbidden authority chrome"),
        ));
    }
    let is_unknown = !options.catalog_profile.allows_component(name);
    if !is_unknown && !in_unknown_subtree {
        return Ok(raw.clone());
    }
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .trim()
        .to_string();
    let props_src = obj
        .get("component")
        .and_then(Value::as_object)
        .and_then(|inner| inner.get(name))
        .and_then(Value::as_object)
        .unwrap_or(obj);

    let has_action = props_src.contains_key("action") || obj.contains_key("action");
    if has_action {
        if let Some(action) = props_src.get("action").or_else(|| obj.get("action"))
            && let Some(action_name) = extract_wire_action_name(action)
            && !options.issuer.is_host_template()
            && is_privileged_action_name(&action_name)
        {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::PrivilegedActionForbidden,
                format!("untrusted model surface cannot bind privileged action '{action_name}'"),
            ));
        }
        *ctx.dropped_actions = true;
    }

    if !is_unknown {
        if !has_action && name != "Button" {
            return Ok(raw.clone());
        }
        ctx.unknown_ids.insert(id.clone());
        let mut next = obj.clone();
        next.remove("action");
        next.remove("enabled");
        if name == "Button" {
            let mut texts = Vec::new();
            let mut bound_text: Option<Value> = None;
            for key in DISPLAY_TEXT_PROP_KEYS {
                if let Some(val) = props_src.get(key) {
                    if let Some(resolved) = resolve_wire_prop_string(val, data_model) {
                        let clean = strip_fallback_controls(&resolved).trim().to_string();
                        if !clean.is_empty() && !texts.contains(&clean) {
                            texts.push(clean);
                        }
                    } else if bound_text.is_none()
                        && (extract_path_pointer(val).is_some() || is_expr_node(val))
                    {
                        bound_text = Some(val.clone());
                    }
                }
            }
            if texts.is_empty() && bound_text.is_none() {
                extract_readable_text_from_value(&Value::Object(props_src.clone()), &mut texts);
            }
            let child_ids: Vec<Value> = extract_wire_child_ids(obj, props_src)
                .into_iter()
                .map(Value::String)
                .collect();
            let mut out = Map::new();
            out.insert("id".to_string(), Value::String(id));
            if !child_ids.is_empty() {
                out.insert("component".to_string(), Value::String("Column".to_string()));
                out.insert("children".to_string(), Value::Array(child_ids));
            } else {
                out.insert("component".to_string(), Value::String("Text".to_string()));
                let next_text = if !texts.is_empty() {
                    Value::String(cap_fallback_text(texts.join("\n")))
                } else if let Some(bound) = bound_text {
                    bound
                } else {
                    Value::String(String::new())
                };
                out.insert("text".to_string(), next_text);
            }
            return Ok(Value::Object(out));
        }
        return Ok(Value::Object(next));
    }

    if !ctx
        .unknown_components
        .iter()
        .any(|existing| existing == name)
    {
        ctx.unknown_components.push(name.to_string());
    }
    ctx.unknown_ids.insert(id.clone());

    let mut texts = Vec::new();
    for key in DISPLAY_TEXT_PROP_KEYS {
        if let Some(val) = props_src.get(key) {
            if let Some(resolved) = resolve_wire_prop_string(val, data_model) {
                validate_string_security(&resolved, options.input_limits.max_string_len)?;
                let clean = resolved.trim().to_string();
                if !clean.is_empty() && !texts.contains(&clean) {
                    texts.push(clean);
                }
            } else if let Some(ptr) = extract_path_pointer(val) {
                if let Some(formatted) =
                    resolve_json_pointer(data_model, ptr).and_then(format_resolved_path_value)
                    && !texts.contains(&formatted)
                {
                    texts.push(formatted);
                }
            } else {
                extract_readable_text_from_value(val, &mut texts);
            }
        }
    }
    for (k, v) in props_src {
        if is_structural_non_text_key(k.as_str()) || DISPLAY_TEXT_PROP_KEYS.contains(&k.as_str()) {
            continue;
        }
        if let Some(resolved) = resolve_wire_prop_string(v, data_model) {
            validate_string_security(&resolved, options.input_limits.max_string_len)?;
            let clean = resolved.trim().to_string();
            if !clean.is_empty() && !texts.contains(&clean) {
                texts.push(clean);
            }
        } else if let Some(ptr) = extract_path_pointer(v) {
            if let Some(formatted) =
                resolve_json_pointer(data_model, ptr).and_then(format_resolved_path_value)
                && !texts.contains(&formatted)
            {
                texts.push(formatted);
            }
        } else if let Some(formatted) = format_readable_value(v) {
            if !texts.contains(&formatted) {
                texts.push(formatted);
            }
        } else if v.is_object() || v.is_array() {
            extract_readable_text_from_value(v, &mut texts);
        }
    }

    let mut child_ids: Vec<Value> = extract_wire_child_ids(obj, props_src)
        .into_iter()
        .map(Value::String)
        .collect();

    let mut out = Map::new();
    out.insert("id".to_string(), Value::String(id.clone()));
    if !child_ids.is_empty() {
        if !texts.is_empty() {
            let text_id = format!("{id}_u_txt");
            let mut text_node = Map::new();
            text_node.insert("id".to_string(), Value::String(text_id.clone()));
            text_node.insert("component".to_string(), Value::String("Text".to_string()));
            text_node.insert(
                "text".to_string(),
                Value::String(cap_fallback_text(texts.join("\n"))),
            );
            ctx.extra_components.push(Value::Object(text_node));
            ctx.unknown_ids.insert(text_id.clone());
            child_ids.insert(0, Value::String(text_id));
        }
        out.insert("component".to_string(), Value::String("Column".to_string()));
        out.insert("children".to_string(), Value::Array(child_ids));
    } else {
        out.insert("component".to_string(), Value::String("Text".to_string()));
        out.insert(
            "text".to_string(),
            Value::String(cap_fallback_text(texts.join("\n"))),
        );
    }
    Ok(Value::Object(out))
}

fn rewrite_wire_component_list(
    components: &[Value],
    data_model: &Value,
    subtree_ids: &HashSet<String>,
    options: &A2UiCompileOptions,
    unknown_components: &mut Vec<String>,
    dropped_actions: &mut bool,
    unknown_ids: &mut HashSet<String>,
) -> Result<Vec<Value>, A2UiExpressError> {
    let mut next_components = Vec::with_capacity(components.len());
    let mut extra_components = Vec::new();
    let mut ctx = UnknownRewriteCtx {
        data_model,
        options,
        unknown_components,
        dropped_actions,
        unknown_ids,
        extra_components: &mut extra_components,
    };
    for comp in components {
        let in_subtree = comp
            .as_object()
            .and_then(|o| o.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|id| subtree_ids.contains(id));
        next_components.push(rewrite_unknown_wire_component(comp, in_subtree, &mut ctx)?);
    }
    next_components.extend(extra_components);
    Ok(next_components)
}

struct UnknownRewriteResult {
    messages: Vec<Value>,
    unknown_components: Vec<String>,
    dropped_actions: bool,
    unknown_ids: HashSet<String>,
}

fn collect_merged_wire_state(messages: &[Value]) -> (Vec<Value>, Value) {
    let mut merged_components = Vec::new();
    let mut merged_data = Map::new();
    for msg in messages {
        let Some(obj) = msg.as_object() else {
            continue;
        };
        for op_key in ["createSurface", "updateComponents", "surfaceUpdate"] {
            if let Some(payload) = obj.get(op_key).and_then(Value::as_object) {
                if let Some(dm) = payload.get("dataModel").and_then(Value::as_object) {
                    for (k, v) in dm {
                        merged_data.insert(k.clone(), v.clone());
                    }
                }
                if let Some(list) = payload.get("components").and_then(Value::as_array) {
                    merged_components.extend(list.iter().cloned());
                }
            }
        }
        for op_key in ["updateDataModel", "dataModelUpdate"] {
            if let Some(payload) = obj.get(op_key).and_then(Value::as_object) {
                let path = match payload.get("path") {
                    Some(Value::String(s)) if !s.is_empty() => Some(s.as_str()),
                    _ => None,
                };
                if let Some(path) = path
                    && let Some(val) = payload.get("value")
                    && let Ok(updated) = set_json_pointer_checked(
                        &Value::Object(merged_data.clone()),
                        path,
                        val.clone(),
                    )
                    && let Some(map) = updated.as_object()
                {
                    merged_data = map.clone();
                } else if let Some(val_obj) = payload
                    .get("value")
                    .or_else(|| payload.get("contents"))
                    .and_then(Value::as_object)
                {
                    for (k, v) in val_obj {
                        merged_data.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }
    (merged_components, Value::Object(merged_data))
}

fn rewrite_wire_messages_unknown_components(
    messages: &[Value],
    options: &A2UiCompileOptions,
    replay_mode: A2UiReplayMode,
) -> Result<UnknownRewriteResult, A2UiExpressError> {
    let (merged_components, merged_data) = collect_merged_wire_state(messages);
    if let Some(code) = detect_wire_surface_refusal(
        &merged_components,
        &merged_data,
        options.catalog_profile,
        options.input_limits.max_string_len,
        replay_mode,
    ) {
        return Err(A2UiExpressError::new(
            code,
            "wire message violates policy denylist",
        ));
    }
    let subtree_ids = collect_unknown_subtree_wire_ids(&merged_components, options);
    let mut rewritten = Vec::with_capacity(messages.len());
    let mut unknown_components = Vec::new();
    let mut dropped_actions = false;
    let mut unknown_ids = HashSet::new();

    for msg in messages {
        if let Some(code) = detect_value_refusal_reason(msg, options.input_limits.max_string_len) {
            return Err(A2UiExpressError::new(
                code,
                "wire message violates policy denylist",
            ));
        }
        let Some(obj) = msg.as_object() else {
            rewritten.push(msg.clone());
            continue;
        };
        let mut next_msg = obj.clone();
        for op_key in ["createSurface", "updateComponents", "surfaceUpdate"] {
            if let Some(Value::Object(payload)) = next_msg.get_mut(op_key)
                && let Some(Value::Array(components)) = payload.get_mut("components")
            {
                let next_components = rewrite_wire_component_list(
                    components,
                    &merged_data,
                    &subtree_ids,
                    options,
                    &mut unknown_components,
                    &mut dropped_actions,
                    &mut unknown_ids,
                )?;
                *components = next_components;
            }
        }
        rewritten.push(Value::Object(next_msg));
    }
    Ok(UnknownRewriteResult {
        messages: rewritten,
        unknown_components,
        dropped_actions,
        unknown_ids,
    })
}

pub fn resolve_a2ui_wire_card(
    messages: &[Value],
    options: &A2UiCompileOptions,
    replay_mode: A2UiReplayMode,
) -> A2UiCardResolution {
    match validate_wire_messages(messages, options, replay_mode) {
        Ok(validated) => A2UiCardResolution {
            kind: A2UiFallbackKind::Rendered,
            surface: Some(validated.surface),
            fallback: None,
            unknown_components: Vec::new(),
            legacy_kind: validated.legacy_kind,
            auto_dispatch_actions: false,
        },
        Err(err) if is_rule3_refusal_code(err.code) => refused_card_resolution(err.code),
        Err(err) if err.code == A2UiRejectionCode::UnknownComponent => {
            match rewrite_wire_messages_unknown_components(messages, options, replay_mode) {
                Ok(rewrite) => {
                    match validate_wire_messages(&rewrite.messages, options, replay_mode) {
                        Ok(validated) => {
                            let text = collect_unknown_surface_text(
                                &validated.surface,
                                &rewrite.unknown_ids,
                            );
                            A2UiCardResolution {
                                kind: A2UiFallbackKind::UnknownComponentTextOnly,
                                surface: Some(validated.surface),
                                fallback: Some(A2UiCardFallback {
                                    kind: A2UiFallbackKind::UnknownComponentTextOnly,
                                    text,
                                    rejection_code: Some(A2UiRejectionCode::UnknownComponent),
                                    actions_dropped: rewrite.dropped_actions,
                                    allow_composer_reply: true,
                                }),
                                unknown_components: rewrite.unknown_components,
                                legacy_kind: validated.legacy_kind,
                                auto_dispatch_actions: false,
                            }
                        }
                        Err(e) if is_rule3_refusal_code(e.code) => refused_card_resolution(e.code),
                        Err(e) => malformed_card_resolution(
                            e.code,
                            extract_plain_text_from_malformed(
                                &Value::Array(messages.to_vec()).to_string(),
                            ),
                        ),
                    }
                }
                Err(e) if is_rule3_refusal_code(e.code) => refused_card_resolution(e.code),
                Err(e) => malformed_card_resolution(
                    e.code,
                    extract_plain_text_from_malformed(&Value::Array(messages.to_vec()).to_string()),
                ),
            }
        }
        Err(err) => {
            let (merged_components, merged_data) = collect_merged_wire_state(messages);
            if let Some(refusal) = detect_wire_surface_refusal(
                &merged_components,
                &merged_data,
                options.catalog_profile,
                options.input_limits.max_string_len,
                replay_mode,
            ) {
                return refused_card_resolution(refusal);
            }
            for msg in messages {
                if let Some(refusal) =
                    detect_value_refusal_reason(msg, options.input_limits.max_string_len)
                {
                    return refused_card_resolution(refusal);
                }
            }
            malformed_card_resolution(
                err.code,
                extract_plain_text_from_malformed(&Value::Array(messages.to_vec()).to_string()),
            )
        }
    }
}

pub fn resolve_a2ui_stored_card(raw: &Value, options: &A2UiCompileOptions) -> A2UiCardResolution {
    match validate_stored_record(raw, options) {
        Ok(validated) => A2UiCardResolution {
            kind: A2UiFallbackKind::Rendered,
            surface: Some(validated.surface),
            fallback: None,
            unknown_components: Vec::new(),
            legacy_kind: validated.legacy_kind,
            auto_dispatch_actions: false,
        },
        Err(err) if is_rule3_refusal_code(err.code) => refused_card_resolution(err.code),
        Err(err) if err.code == A2UiRejectionCode::UnknownComponent => {
            if let Some(refusal) =
                detect_value_refusal_reason(raw, options.input_limits.max_string_len)
            {
                return refused_card_resolution(refusal);
            }
            if let Some(arr) = raw.as_array() {
                return resolve_a2ui_wire_card(arr, options, A2UiReplayMode::ReadOnlyReplay);
            }
            if let Some(obj) = raw.as_object() {
                if let Some(messages) = obj.get("messages").and_then(Value::as_array) {
                    return resolve_a2ui_wire_card(
                        messages,
                        options,
                        A2UiReplayMode::ReadOnlyReplay,
                    );
                }
                if obj.contains_key("createSurface")
                    || obj.contains_key("beginRendering")
                    || obj.contains_key("updateComponents")
                    || obj.contains_key("surfaceUpdate")
                {
                    return resolve_a2ui_wire_card(
                        std::slice::from_ref(raw),
                        options,
                        A2UiReplayMode::ReadOnlyReplay,
                    );
                }
                let doc = obj.get("a2ui").filter(|v| v.is_object()).unwrap_or(raw);
                if let Some(doc_obj) = doc.as_object()
                    && let Some(raw_components) =
                        doc_obj.get("components").and_then(Value::as_array)
                {
                    let dm = doc_obj
                        .get("dataModel")
                        .cloned()
                        .unwrap_or_else(|| Value::Object(Map::new()));
                    if let Some(refusal) = detect_wire_surface_refusal(
                        raw_components,
                        &dm,
                        options.catalog_profile,
                        options.input_limits.max_string_len,
                        A2UiReplayMode::ReadOnlyReplay,
                    ) {
                        return refused_card_resolution(refusal);
                    }
                    let subtree_ids = collect_unknown_subtree_wire_ids(raw_components, options);
                    let mut next_doc = doc_obj.clone();
                    let mut unknown_components = Vec::new();
                    let mut dropped_actions = false;
                    let mut unknown_ids = HashSet::new();
                    let next_components = match rewrite_wire_component_list(
                        raw_components,
                        &dm,
                        &subtree_ids,
                        options,
                        &mut unknown_components,
                        &mut dropped_actions,
                        &mut unknown_ids,
                    ) {
                        Ok(list) => list,
                        Err(e) if is_rule3_refusal_code(e.code) => {
                            return refused_card_resolution(e.code);
                        }
                        Err(e) => {
                            return malformed_card_resolution(
                                e.code,
                                extract_plain_text_from_malformed(&raw.to_string()),
                            );
                        }
                    };
                    next_doc.insert("components".to_string(), Value::Array(next_components));
                    return match validate_stored_surface_document(&Value::Object(next_doc), options)
                    {
                        Ok(validated) => {
                            let text =
                                collect_unknown_surface_text(&validated.surface, &unknown_ids);
                            A2UiCardResolution {
                                kind: A2UiFallbackKind::UnknownComponentTextOnly,
                                surface: Some(validated.surface),
                                fallback: Some(A2UiCardFallback {
                                    kind: A2UiFallbackKind::UnknownComponentTextOnly,
                                    text,
                                    rejection_code: Some(A2UiRejectionCode::UnknownComponent),
                                    actions_dropped: dropped_actions,
                                    allow_composer_reply: true,
                                }),
                                unknown_components,
                                legacy_kind: validated.legacy_kind,
                                auto_dispatch_actions: false,
                            }
                        }
                        Err(e) if is_rule3_refusal_code(e.code) => refused_card_resolution(e.code),
                        Err(e) => malformed_card_resolution(
                            e.code,
                            extract_plain_text_from_malformed(&raw.to_string()),
                        ),
                    };
                }
            }
            malformed_card_resolution(
                err.code,
                extract_plain_text_from_malformed(&raw.to_string()),
            )
        }
        Err(err) => {
            if let Some(refusal) =
                detect_value_refusal_reason(raw, options.input_limits.max_string_len)
            {
                return refused_card_resolution(refusal);
            }
            malformed_card_resolution(
                err.code,
                extract_plain_text_from_malformed(&raw.to_string()),
            )
        }
    }
}

pub fn validate_wire_messages(
    messages: &[Value],
    options: &A2UiCompileOptions,
    replay_mode: A2UiReplayMode,
) -> Result<A2UiValidatedSurface, A2UiExpressError> {
    validate_compile_options(options)?;
    if messages.is_empty() {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::EmptyInput,
            "wire message sequence is empty",
        ));
    }
    if messages.len() > options.input_limits.max_statements {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "wire message sequence exceeds maximum length",
        ));
    }

    let mut surface_id: Option<String> = None;
    let mut catalog_id = options.catalog_id.clone();
    let mut root_id = "root".to_string();
    let mut components_by_id: BTreeMap<String, A2UiWireComponent> = BTreeMap::new();
    let mut component_order: Vec<String> = Vec::new();
    let mut data_model = Value::Object(Map::new());
    let mut saw_create_surface = false;
    let mut saw_bundled_create = false;
    let mut saw_split_update = false;
    let mut deleted = false;
    let mut data_entries = 0usize;

    for raw in messages {
        let Some(obj) = raw.as_object() else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidLegacyRecord,
                "wire message must be a JSON object",
            ));
        };
        reject_forged_trust_keys_in_map(obj)?;

        if let Some(version_val) = obj.get("version") {
            let Some(ver) = version_val.as_str() else {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    "wire message version must be a string",
                ));
            };
            if ver != A2UI_WIRE_VERSION && ver != A2UI_LEGACY_WIRE_VERSION {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    format!("unsupported A2UI wire version '{ver}'"),
                ));
            }
        }

        let keys: Vec<&str> = obj
            .keys()
            .map(String::as_str)
            .filter(|k| *k != "version")
            .collect();
        if keys.len() != 1 {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidLegacyRecord,
                "wire message must contain exactly one operation envelope",
            ));
        }
        let op = keys[0];
        let canonical_op = canonical_wire_op(op).ok_or_else(|| {
            A2UiExpressError::new(
                A2UiRejectionCode::InvalidLegacyRecord,
                format!("unknown wire operation '{op}'"),
            )
        })?;
        let Some(payload) = obj.get(op).and_then(Value::as_object) else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidLegacyRecord,
                "wire message payload must be an object",
            ));
        };
        reject_forged_trust_keys_in_map(payload)?;

        if let Some(raw_sid) = payload.get("surfaceId") {
            let sid = require_safe_string_meta(raw_sid, "surfaceId")?;
            if let Some(existing) = &surface_id {
                if existing != sid {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        "wire message batch targets multiple surfaceIds",
                    ));
                }
            } else {
                surface_id = Some(sid.to_string());
            }
        }

        match canonical_op {
            "createSurface" => {
                saw_create_surface = true;
                deleted = false;
                if let Some(raw_root) = payload.get("root").or_else(|| payload.get("rootId")) {
                    let root = require_safe_string_meta(raw_root, "root")?;
                    root_id = root.to_string();
                }
                if let Some(raw_cat) = payload.get("catalogId") {
                    catalog_id = validate_catalog_id_value(raw_cat)?;
                }
                if let Some(dm) = payload.get("dataModel") {
                    if !dm.is_object() {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidLegacyRecord,
                            "createSurface dataModel must be an object",
                        ));
                    }
                    validate_json_value_security(dm, options, 0, &mut data_entries)?;
                    data_model = canonicalize_value(dm);
                    saw_bundled_create = true;
                }
                if let Some(raw_components) = payload.get("components") {
                    let Some(list) = raw_components.as_array() else {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidLegacyRecord,
                            "createSurface components must be an array",
                        ));
                    };
                    ingest_wire_components(
                        list,
                        options,
                        &mut components_by_id,
                        &mut component_order,
                    )?;
                    saw_bundled_create = true;
                }
            }
            "updateComponents" => {
                saw_split_update = true;
                let Some(list) = payload.get("components").and_then(Value::as_array) else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        "updateComponents requires components array",
                    ));
                };
                ingest_wire_components(list, options, &mut components_by_id, &mut component_order)?;
            }
            "updateDataModel" => {
                saw_split_update = true;
                let path = match payload.get("path") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if s.is_empty() => None,
                    Some(Value::String(s)) => Some(s.as_str()),
                    Some(_) => {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidLegacyRecord,
                            "updateDataModel 'path' must be a string",
                        ));
                    }
                };
                if let Some(path) = path {
                    let val = payload.get("value").ok_or_else(|| {
                        A2UiExpressError::new(
                            A2UiRejectionCode::InvalidLegacyRecord,
                            "updateDataModel with path requires value",
                        )
                    })?;
                    validate_json_pointer(path)?;
                    validate_json_value_security(val, options, 0, &mut data_entries)?;
                    data_model =
                        set_json_pointer_checked(&data_model, path, canonicalize_value(val))?;
                } else if let Some(val_obj) = payload
                    .get("value")
                    .or_else(|| payload.get("contents"))
                    .and_then(Value::as_object)
                {
                    let val_wrapped = Value::Object(val_obj.clone());
                    validate_json_value_security(&val_wrapped, options, 0, &mut data_entries)?;
                    let mut merged = data_model.as_object().cloned().unwrap_or_default();
                    for (k, v) in val_obj {
                        reject_unsafe_object_key(k)?;
                        merged.insert(k.clone(), canonicalize_value(v));
                    }
                    data_model = canonicalize_value(&Value::Object(merged));
                } else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        "updateDataModel requires path+value or object value/contents",
                    ));
                }
            }
            "deleteSurface" => {
                deleted = true;
                components_by_id.clear();
                component_order.clear();
                data_model = Value::Object(Map::new());
            }
            _ => {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    format!("unsupported wire operation '{canonical_op}'"),
                ));
            }
        }
    }

    if deleted {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::MissingRoot,
            "surface was deleted by deleteSurface message",
        ));
    }

    let resolved_surface_id = surface_id.unwrap_or_else(|| options.surface_id.clone());
    let ordered_components: Vec<A2UiWireComponent> = component_order
        .iter()
        .filter_map(|id| components_by_id.get(id).cloned())
        .collect();
    let canonical_dm = canonicalize_value(&data_model);

    let eval_out = evaluate_and_validate_surface(
        &root_id,
        &ordered_components,
        &canonical_dm,
        options,
        replay_mode,
    )?;

    let wire_format = if saw_create_surface && saw_bundled_create && !saw_split_update {
        A2UiWireFormat::V1BundledCreateSurface
    } else {
        A2UiWireFormat::V091SplitSequence
    };

    let compiled = build_compiled_surface(SurfaceBuildInput {
        surface_id: resolved_surface_id,
        catalog_id,
        root: root_id,
        components: ordered_components,
        data_model: canonical_dm,
        evaluated_props: eval_out.evaluated_props,
        evaluated_display: eval_out.evaluated_display,
        issuer: options.issuer.clone(),
        replay_mode,
        wire_format,
    });

    Ok(A2UiValidatedSurface {
        surface: compiled,
        legacy_kind: None,
        auto_dispatch_actions: false,
    })
}

pub fn validate_stored_record(
    raw: &Value,
    options: &A2UiCompileOptions,
) -> Result<A2UiValidatedSurface, A2UiExpressError> {
    validate_compile_options(options)?;
    if let Some(arr) = raw.as_array() {
        return validate_wire_messages(arr, options, A2UiReplayMode::ReadOnlyReplay);
    }
    let Some(obj) = raw.as_object() else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "stored record must be a JSON object or message array",
        ));
    };
    reject_forged_trust_keys_in_map(obj)?;

    if let Some(messages) = obj.get("messages").and_then(Value::as_array) {
        return validate_wire_messages(messages, options, A2UiReplayMode::ReadOnlyReplay);
    }

    if obj.contains_key("createSurface")
        || obj.contains_key("beginRendering")
        || obj.contains_key("updateComponents")
        || obj.contains_key("surfaceUpdate")
    {
        return validate_wire_messages(
            std::slice::from_ref(raw),
            options,
            A2UiReplayMode::ReadOnlyReplay,
        );
    }

    if let Some(nested_a2ui) = obj.get("a2ui")
        && nested_a2ui.is_object()
    {
        return validate_stored_surface_document(nested_a2ui, options);
    }

    if obj.get("components").is_some_and(Value::is_array) {
        return validate_stored_surface_document(raw, options);
    }

    validate_legacy_flat_genui_block(obj, options)
}

fn validate_stored_surface_document(
    raw: &Value,
    options: &A2UiCompileOptions,
) -> Result<A2UiValidatedSurface, A2UiExpressError> {
    let Some(obj) = raw.as_object() else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "stored surface document must be an object",
        ));
    };
    reject_forged_trust_keys_in_map(obj)?;
    let Some(raw_components) = obj.get("components").and_then(Value::as_array) else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "stored surface document missing components array",
        ));
    };

    let surface_id = match obj.get("surfaceId").or_else(|| obj.get("blockId")) {
        None | Some(Value::Null) => options.surface_id.clone(),
        Some(raw_sid) => require_safe_string_meta(raw_sid, "surfaceId")?.to_string(),
    };

    let root_id = match obj.get("root").or_else(|| obj.get("rootId")) {
        None | Some(Value::Null) => "root".to_string(),
        Some(raw_root) => require_safe_string_meta(raw_root, "root")?.to_string(),
    };

    let catalog_id = match obj.get("catalogId") {
        None | Some(Value::Null) => options.catalog_id.clone(),
        Some(raw_cat) => validate_catalog_id_value(raw_cat)?,
    };

    let mut data_entries = 0usize;
    let data_model = match obj.get("dataModel") {
        Some(dm) => {
            if !dm.is_object() {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    "stored surface dataModel must be an object",
                ));
            }
            validate_json_value_security(dm, options, 0, &mut data_entries)?;
            canonicalize_value(dm)
        }
        None => Value::Object(Map::new()),
    };

    let mut components_by_id = BTreeMap::new();
    let mut component_order = Vec::new();
    ingest_wire_components(
        raw_components,
        options,
        &mut components_by_id,
        &mut component_order,
    )?;

    let ordered: Vec<A2UiWireComponent> = component_order
        .iter()
        .filter_map(|id| components_by_id.get(id).cloned())
        .collect();

    let eval_out = evaluate_and_validate_surface(
        &root_id,
        &ordered,
        &data_model,
        options,
        A2UiReplayMode::ReadOnlyReplay,
    )?;

    let compiled = build_compiled_surface(SurfaceBuildInput {
        surface_id,
        catalog_id,
        root: root_id,
        components: ordered,
        data_model,
        evaluated_props: eval_out.evaluated_props,
        evaluated_display: eval_out.evaluated_display,
        issuer: options.issuer.clone(),
        replay_mode: A2UiReplayMode::ReadOnlyReplay,
        wire_format: A2UiWireFormat::LegacyStoredSurface,
    });

    Ok(A2UiValidatedSurface {
        surface: compiled,
        legacy_kind: obj.get("kind").and_then(Value::as_str).map(str::to_string),
        auto_dispatch_actions: false,
    })
}

fn validate_legacy_flat_genui_block(
    obj: &Map<String, Value>,
    options: &A2UiCompileOptions,
) -> Result<A2UiValidatedSurface, A2UiExpressError> {
    let raw_kind = obj
        .get("kind")
        .or_else(|| obj.get("componentType"))
        .or_else(|| {
            obj.get("content")
                .and_then(Value::as_object)
                .and_then(|c| c.get("kind"))
        })
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .ok_or_else(|| {
            A2UiExpressError::new(
                A2UiRejectionCode::InvalidLegacyRecord,
                "legacy GenUI record missing kind",
            )
        })?;

    if is_rejected_catalog_component(&raw_kind) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::RejectedCatalogComponent,
            format!("legacy record kind '{raw_kind}' is rejected by catalog policy"),
        ));
    }
    if is_forbidden_component_name(&raw_kind) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::AuthorityMimicry,
            format!("legacy record kind '{raw_kind}' is forbidden authority chrome"),
        ));
    }
    if !options.catalog_profile.allows_legacy_kind(&raw_kind) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnknownComponent,
            format!("legacy record kind '{raw_kind}' is not registered in active catalog"),
        ));
    }

    let mut data_entries = 0usize;
    let wrapped = Value::Object(obj.clone());
    validate_json_value_security(&wrapped, options, 0, &mut data_entries)?;

    let content_obj = obj.get("content").and_then(Value::as_object);
    let both_levels = |key: &str| -> Vec<&Value> {
        obj.get(key)
            .into_iter()
            .chain(content_obj.and_then(|c| c.get(key)))
            .collect()
    };

    for title in both_levels("title").into_iter().filter_map(Value::as_str) {
        if is_forbidden_title(title) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::AuthorityMimicry,
                "legacy record title mimics host authority chrome",
            ));
        }
    }

    for submit_label in both_levels("submitLabel")
        .into_iter()
        .filter_map(Value::as_str)
    {
        if is_forbidden_approval_copy(submit_label) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::AuthorityMimicry,
                "legacy record submit label mimics approval copy",
            ));
        }
    }

    for fields in both_levels("fields")
        .into_iter()
        .filter_map(Value::as_array)
    {
        for field in fields {
            if let Some(fobj) = field.as_object() {
                for key in ["id", "name", "label", "placeholder", "type", "variant"] {
                    if let Some(s) = fobj.get(key).and_then(Value::as_str)
                        && (is_secret_field_hint(s)
                            || (matches!(key, "type" | "variant")
                                && matches!(
                                    normalize_policy_text(s).as_str(),
                                    "password" | "obscured"
                                )))
                    {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::SecretFieldForbidden,
                            "legacy form field requests secret credentials",
                        ));
                    }
                }
            }
        }
    }

    let title_text = obj
        .get("title")
        .or_else(|| {
            obj.get("content")
                .and_then(Value::as_object)
                .and_then(|c| c.get("title"))
        })
        .and_then(Value::as_str)
        .unwrap_or(&raw_kind)
        .to_string();

    let surface_id = match obj.get("blockId").or_else(|| obj.get("surfaceId")) {
        None | Some(Value::Null) => options.surface_id.clone(),
        Some(raw_sid) => require_safe_string_meta(raw_sid, "surfaceId")?.to_string(),
    };

    let mut title_props = BTreeMap::new();
    title_props.insert(
        "text".to_string(),
        Value::Object(Map::from_iter([(
            "@path".to_string(),
            Value::String("/title".to_string()),
        )])),
    );
    let components = vec![
        A2UiWireComponent {
            id: "root".to_string(),
            component: "Card".to_string(),
            child: Some("title".to_string()),
            children: Vec::new(),
            props: BTreeMap::new(),
        },
        A2UiWireComponent {
            id: "title".to_string(),
            component: "Text".to_string(),
            child: None,
            children: Vec::new(),
            props: title_props,
        },
    ];

    let mut dm = Map::new();
    dm.insert("title".to_string(), Value::String(title_text.clone()));
    dm.insert("legacyKind".to_string(), Value::String(raw_kind.clone()));
    dm.insert("legacyRecord".to_string(), canonicalize_value(&wrapped));
    let dm_val = Value::Object(dm);

    let eval_out = evaluate_and_validate_surface(
        "root",
        &components,
        &dm_val,
        options,
        A2UiReplayMode::ReadOnlyReplay,
    )?;

    let compiled = build_compiled_surface(SurfaceBuildInput {
        surface_id,
        catalog_id: options.catalog_id.clone(),
        root: "root".to_string(),
        components,
        data_model: dm_val,
        evaluated_props: eval_out.evaluated_props,
        evaluated_display: eval_out.evaluated_display,
        issuer: options.issuer.clone(),
        replay_mode: A2UiReplayMode::ReadOnlyReplay,
        wire_format: A2UiWireFormat::LegacyFlatGenUiBlock,
    });

    Ok(A2UiValidatedSurface {
        surface: compiled,
        legacy_kind: Some(raw_kind),
        auto_dispatch_actions: false,
    })
}

struct SurfaceBuildInput {
    surface_id: String,
    catalog_id: String,
    root: String,
    components: Vec<A2UiWireComponent>,
    data_model: Value,
    evaluated_props: BTreeMap<String, BTreeMap<String, Value>>,
    evaluated_display: BTreeMap<String, BTreeMap<String, String>>,
    issuer: A2UiSurfaceIssuer,
    replay_mode: A2UiReplayMode,
    wire_format: A2UiWireFormat,
}

fn build_compiled_surface(input: SurfaceBuildInput) -> A2UiCompiledSurface {
    let create_payload = A2UiCreateSurfacePayload {
        surface_id: input.surface_id.clone(),
        catalog_id: input.catalog_id.clone(),
        root: input.root.clone(),
        components: input.components.clone(),
        data_model: Some(input.data_model.clone()),
    };
    let wire_messages = vec![A2UiWireMessage {
        version: A2UI_WIRE_VERSION.to_string(),
        create_surface: Some(create_payload),
        update_components: None,
        update_data_model: None,
        delete_surface: None,
    }];
    A2UiCompiledSurface {
        version: A2UI_WIRE_VERSION.to_string(),
        surface_id: input.surface_id,
        catalog_id: input.catalog_id,
        root: input.root,
        components: input.components,
        data_model: input.data_model,
        evaluated_props: input.evaluated_props,
        evaluated_display: input.evaluated_display,
        wire_messages,
        issuer: input.issuer,
        replay_mode: input.replay_mode,
        wire_format: input.wire_format,
    }
}

fn validate_compile_options(options: &A2UiCompileOptions) -> Result<(), A2UiExpressError> {
    if has_unsafe_control_or_bidi(&options.surface_id)
        || options.surface_id.chars().any(char::is_control)
    {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            "surface_id in compile options contains unsafe control or bidi characters",
        ));
    }
    if !is_safe_identifier(&options.surface_id) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidSyntax,
            "invalid surface_id in compile options",
        ));
    }
    let _ = validate_catalog_id_str(&options.catalog_id)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SentinelKind {
    Express,
    DirectJson,
}

fn collect_markdown_fence_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut in_fence: Option<(char, usize, usize)> = None;
    let mut offset = 0usize;

    for raw_line in text.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start();
        match in_fence {
            None => {
                if let Some((fc, flen)) = parse_md_fence_open(trimmed) {
                    in_fence = Some((fc, flen, offset));
                }
            }
            Some((fc, flen, start)) => {
                if is_md_fence_close(trimmed, fc, flen) {
                    ranges.push((start, offset + raw_line.len()));
                    in_fence = None;
                }
            }
        }
        offset += raw_line.len();
    }
    if let Some((_, _, start)) = in_fence {
        ranges.push((start, text.len()));
    }
    ranges
}

fn parse_md_fence_open(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let len = trimmed.bytes().take_while(|&b| b == first as u8).count();
    if len < 3 {
        return None;
    }
    let rest = &trimmed[len..];
    if first == '`' && rest.contains('`') {
        return None;
    }
    Some((first, len))
}

fn is_md_fence_close(trimmed: &str, open_char: char, open_len: usize) -> bool {
    let Some(first) = trimmed.chars().next() else {
        return false;
    };
    if first != open_char {
        return false;
    }
    let len = trimmed.bytes().take_while(|&b| b == first as u8).count();
    len >= open_len && trimmed[len..].trim().is_empty()
}

fn inside_any_range(pos: usize, ranges: &[(usize, usize)]) -> Option<usize> {
    ranges
        .iter()
        .find(|(start, end)| pos >= *start && pos < *end)
        .map(|(_, end)| *end)
}

fn find_next_a2ui_open_tag(
    text: &str,
    mut from: usize,
    fenced_ranges: &[(usize, usize)],
) -> Option<(usize, SentinelKind)> {
    while from < text.len() {
        let next_express = text[from..].find("<a2ui>").map(|i| from + i);
        let next_json = text[from..].find("<a2ui-json>").map(|i| from + i);
        let candidate = match (next_express, next_json) {
            (Some(a), Some(b)) => {
                if a <= b {
                    (a, SentinelKind::Express)
                } else {
                    (b, SentinelKind::DirectJson)
                }
            }
            (Some(a), None) => (a, SentinelKind::Express),
            (None, Some(b)) => (b, SentinelKind::DirectJson),
            (None, None) => return None,
        };
        if let Some(fence_end) = inside_any_range(candidate.0, fenced_ranges) {
            from = fence_end;
            continue;
        }
        return Some(candidate);
    }
    None
}

fn unwrap_optional_sentinel_tag(input: &str) -> Result<&str, A2UiExpressError> {
    let trimmed = input.trim();
    if let Some(after_open) = trimmed.strip_prefix("<a2ui>") {
        let Some(body) = after_open.strip_suffix("</a2ui>") else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnclosedTag,
                "expected closing </a2ui> tag",
            ));
        };
        if body.contains("<a2ui>") || body.contains("</a2ui>") {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidSyntax,
                "nested or multiple <a2ui> tags inside single Express block",
            ));
        }
        return Ok(body);
    }
    if trimmed.contains("<a2ui>") || trimmed.contains("</a2ui>") {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnclosedTag,
            "malformed <a2ui> sentinel tag placement",
        ));
    }
    Ok(trimmed)
}

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Ident(String),
    DataPath(String),
    CheckIdent(String),
    StringLit(String),
    IntLit(i64),
    FloatLit(f64),
    BoolLit(bool),
    NullLit,
    Underscore,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Equals,
    Colon,
    Semicolon,
    Newline,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
struct Token {
    kind: TokenKind,
    line: usize,
    column: usize,
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    column: usize,
    max_string_len: usize,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, max_string_len: usize) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
            column: 1,
            max_string_len,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<u8> {
        self.bytes.get(self.pos + 1).copied()
    }

    fn advance_byte(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(b)
    }

    fn tokenize(&mut self) -> Result<Vec<Token>, A2UiExpressError> {
        let mut tokens = Vec::new();
        while let Some(b) = self.peek() {
            match b {
                b' ' | b'\t' | b'\r' => {
                    self.advance_byte();
                }
                b'\n' => {
                    let (line, col) = (self.line, self.column);
                    self.advance_byte();
                    tokens.push(Token {
                        kind: TokenKind::Newline,
                        line,
                        column: col,
                    });
                }
                b'(' => tokens.push(self.single_token(TokenKind::LParen)),
                b')' => tokens.push(self.single_token(TokenKind::RParen)),
                b'[' => tokens.push(self.single_token(TokenKind::LBracket)),
                b']' => tokens.push(self.single_token(TokenKind::RBracket)),
                b'{' => tokens.push(self.single_token(TokenKind::LBrace)),
                b'}' => tokens.push(self.single_token(TokenKind::RBrace)),
                b',' => tokens.push(self.single_token(TokenKind::Comma)),
                b'=' => tokens.push(self.single_token(TokenKind::Equals)),
                b':' => tokens.push(self.single_token(TokenKind::Colon)),
                b';' => tokens.push(self.single_token(TokenKind::Semicolon)),
                b'"' | b'\'' => tokens.push(self.lex_string()?),
                b'$' => tokens.push(self.lex_data_path()?),
                b'?' => tokens.push(self.lex_check_ident()?),
                b'-' | b'0'..=b'9' => tokens.push(self.lex_number()?),
                b'A'..=b'Z' | b'a'..=b'z' | b'_' => tokens.push(self.lex_ident()),
                _ => {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidSyntax,
                        format!("unexpected character '{}'", self.current_char_display()),
                        self.line,
                        self.column,
                    ));
                }
            }
        }
        tokens.push(Token {
            kind: TokenKind::Eof,
            line: self.line,
            column: self.column,
        });
        Ok(tokens)
    }

    fn current_char_display(&self) -> String {
        self.src[self.pos..]
            .chars()
            .next()
            .map(|c| c.escape_default().to_string())
            .unwrap_or_else(|| "EOF".to_string())
    }

    fn single_token(&mut self, kind: TokenKind) -> Token {
        let (line, col) = (self.line, self.column);
        self.advance_byte();
        Token {
            kind,
            line,
            column: col,
        }
    }

    fn lex_string(&mut self) -> Result<Token, A2UiExpressError> {
        let (line, col) = (self.line, self.column);
        let quote = self.advance_byte().ok_or_else(|| {
            A2UiExpressError::at(
                A2UiRejectionCode::InvalidSyntax,
                "unterminated string",
                line,
                col,
            )
        })?;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..].chars().next().ok_or_else(|| {
                A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "unterminated string literal",
                    line,
                    col,
                )
            })?;
            if ch as u32 == u32::from(quote) {
                self.pos += ch.len_utf8();
                self.column += 1;
                if out.len() > self.max_string_len {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::SizeLimitExceeded,
                        "string literal exceeds maximum byte length",
                        line,
                        col,
                    ));
                }
                return Ok(Token {
                    kind: TokenKind::StringLit(out),
                    line,
                    column: col,
                });
            }
            if ch == '\n' || ch == '\r' || ch == '\0' {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "unterminated or invalid control character in string literal",
                    self.line,
                    self.column,
                ));
            }
            if ch == '\\' {
                self.pos += 1;
                self.column += 1;
                let esc = self.src[self.pos..].chars().next().ok_or_else(|| {
                    A2UiExpressError::at(
                        A2UiRejectionCode::InvalidSyntax,
                        "unterminated escape sequence",
                        self.line,
                        self.column,
                    )
                })?;
                self.pos += esc.len_utf8();
                self.column += 1;
                match esc {
                    '"' => out.push('"'),
                    '\'' => out.push('\''),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let Some(hex_bytes) = self.bytes.get(self.pos..self.pos + 4) else {
                            return Err(A2UiExpressError::at(
                                A2UiRejectionCode::InvalidSyntax,
                                "incomplete unicode escape",
                                self.line,
                                self.column,
                            ));
                        };
                        let mut code = 0u32;
                        for &hb in hex_bytes {
                            let nibble = match hb {
                                b'0'..=b'9' => u32::from(hb - b'0'),
                                b'a'..=b'f' => u32::from(hb - b'a' + 10),
                                b'A'..=b'F' => u32::from(hb - b'A' + 10),
                                _ => {
                                    return Err(A2UiExpressError::at(
                                        A2UiRejectionCode::InvalidSyntax,
                                        "invalid unicode escape hex digits",
                                        self.line,
                                        self.column,
                                    ));
                                }
                            };
                            code = (code << 4) | nibble;
                        }
                        let decoded = char::from_u32(code).ok_or_else(|| {
                            A2UiExpressError::at(
                                A2UiRejectionCode::InvalidSyntax,
                                "invalid unicode scalar value",
                                self.line,
                                self.column,
                            )
                        })?;
                        self.pos += 4;
                        self.column += 4;
                        out.push(decoded);
                    }
                    _ => {
                        return Err(A2UiExpressError::at(
                            A2UiRejectionCode::InvalidSyntax,
                            format!("unsupported escape sequence '\\{esc}'"),
                            self.line,
                            self.column,
                        ));
                    }
                }
            } else {
                self.pos += ch.len_utf8();
                self.column += 1;
                out.push(ch);
            }
            if out.len() > self.max_string_len {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "string literal exceeds maximum byte length",
                    line,
                    col,
                ));
            }
        }
        Err(A2UiExpressError::at(
            A2UiRejectionCode::InvalidSyntax,
            "unterminated string literal",
            line,
            col,
        ))
    }

    fn lex_data_path(&mut self) -> Result<Token, A2UiExpressError> {
        let (line, col) = (self.line, self.column);
        self.advance_byte();
        if self.peek() != Some(b'/') {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::UnsafePointer,
                "data path must start with '$/'",
                line,
                col,
            ));
        }
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace()
                || matches!(
                    b,
                    b'(' | b')'
                        | b'['
                        | b']'
                        | b'{'
                        | b'}'
                        | b','
                        | b'='
                        | b':'
                        | b';'
                        | b'"'
                        | b'\''
                )
            {
                break;
            }
            self.advance_byte();
        }
        let pointer = &self.src[start..self.pos];
        validate_json_pointer(pointer)?;
        Ok(Token {
            kind: TokenKind::DataPath(pointer.to_string()),
            line,
            column: col,
        })
    }

    fn lex_check_ident(&mut self) -> Result<Token, A2UiExpressError> {
        let (line, col) = (self.line, self.column);
        self.advance_byte();
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.advance_byte();
            } else {
                break;
            }
        }
        let name = &self.src[start..self.pos];
        if name.is_empty() || name.len() > A2UI_MAX_IDENTIFIER_LEN {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidSyntax,
                "invalid expression function identifier after '?'",
                line,
                col,
            ));
        }
        Ok(Token {
            kind: TokenKind::CheckIdent(name.to_string()),
            line,
            column: col,
        })
    }

    fn lex_number(&mut self) -> Result<Token, A2UiExpressError> {
        let (line, col) = (self.line, self.column);
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.advance_byte();
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "expected digit after '-'",
                    line,
                    col,
                ));
            }
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.advance_byte();
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') && self.peek_next().is_some_and(|b| b.is_ascii_digit()) {
            is_float = true;
            self.advance_byte();
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.advance_byte();
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.advance_byte();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.advance_byte();
            }
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "invalid exponent in numeric literal",
                    line,
                    col,
                ));
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.advance_byte();
            }
        }
        let raw = &self.src[start..self.pos];
        if is_float {
            let f = raw.parse::<f64>().map_err(|_| {
                A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    format!("invalid float literal '{raw}'"),
                    line,
                    col,
                )
            })?;
            if !f.is_finite() {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "non-finite float literal",
                    line,
                    col,
                ));
            }
            Ok(Token {
                kind: TokenKind::FloatLit(f),
                line,
                column: col,
            })
        } else {
            let n = raw.parse::<i64>().map_err(|_| {
                A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    format!("invalid integer literal '{raw}'"),
                    line,
                    col,
                )
            })?;
            Ok(Token {
                kind: TokenKind::IntLit(n),
                line,
                column: col,
            })
        }
    }

    fn lex_ident(&mut self) -> Token {
        let (line, col) = (self.line, self.column);
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.advance_byte();
            } else {
                break;
            }
        }
        let word = &self.src[start..self.pos];
        let kind = match word {
            "true" => TokenKind::BoolLit(true),
            "false" => TokenKind::BoolLit(false),
            "null" => TokenKind::NullLit,
            "_" => TokenKind::Underscore,
            _ => TokenKind::Ident(word.to_string()),
        };
        Token {
            kind,
            line,
            column: col,
        }
    }
}

#[derive(Debug, Clone)]
enum Statement {
    DataBinding {
        pointer: String,
        value: Expr,
        line: usize,
        column: usize,
    },
    ComponentBinding {
        id: String,
        call: CallExpr,
        line: usize,
        column: usize,
    },
}

#[derive(Debug, Clone)]
struct CallExpr {
    name: String,
    positional: Vec<Expr>,
    keyword: Vec<(String, Expr)>,
    line: usize,
    column: usize,
}

#[derive(Debug, Clone)]
struct EventExpr {
    name: String,
    context: Option<BTreeMap<String, Expr>>,
    line: usize,
    column: usize,
}

#[derive(Debug, Clone)]
enum Expr {
    String(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Null,
    Omitted,
    DataPath(String),
    List(Vec<Expr>),
    Object(BTreeMap<String, Expr>),
    ComponentRef(String),
    ComponentCall(CallExpr),
    Event(EventExpr),
    CheckCall(CallExpr),
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    options: &'a A2UiCompileOptions,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token], options: &'a A2UiCompileOptions) -> Self {
        Self {
            tokens,
            pos: 0,
            options,
        }
    }

    fn peek(&self) -> &'a Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("tokens has eof"))
    }

    fn peek_next(&self) -> &'a Token {
        self.tokens
            .get(self.pos + 1)
            .unwrap_or_else(|| self.tokens.last().expect("tokens has eof"))
    }

    fn bump(&mut self) -> &'a Token {
        let tok = self.peek();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn skip_separators(&mut self) {
        while matches!(self.peek().kind, TokenKind::Newline | TokenKind::Semicolon) {
            self.bump();
        }
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek().kind, TokenKind::Newline) {
            self.bump();
        }
    }

    fn expect(&mut self, expected: &TokenKind, label: &str) -> Result<(), A2UiExpressError> {
        let tok = self.peek().clone();
        if &tok.kind == expected {
            self.bump();
            Ok(())
        } else {
            Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidSyntax,
                format!("expected {label}"),
                tok.line,
                tok.column,
            ))
        }
    }

    fn parse_program(&mut self) -> Result<Vec<Statement>, A2UiExpressError> {
        let mut statements = Vec::new();
        self.skip_separators();
        while !matches!(self.peek().kind, TokenKind::Eof) {
            if statements.len() >= self.options.input_limits.max_statements {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "A2UI Express statement count exceeds limit",
                    self.peek().line,
                    self.peek().column,
                ));
            }
            let stmt = self.parse_statement()?;
            statements.push(stmt);
            match self.peek().kind {
                TokenKind::Newline | TokenKind::Semicolon | TokenKind::Eof => {
                    self.skip_separators();
                }
                _ => {
                    let tok = self.peek();
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidSyntax,
                        "expected newline or ';' after statement",
                        tok.line,
                        tok.column,
                    ));
                }
            }
        }
        if statements.is_empty() {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::EmptyInput,
                "A2UI Express program contains no statements",
            ));
        }
        Ok(statements)
    }

    fn parse_statement(&mut self) -> Result<Statement, A2UiExpressError> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::DataPath(pointer) => {
                self.bump();
                self.expect(&TokenKind::Equals, "'=' in data binding")?;
                self.skip_newlines();
                let value = self.parse_expr(0)?;
                Ok(Statement::DataBinding {
                    pointer,
                    value,
                    line: tok.line,
                    column: tok.column,
                })
            }
            TokenKind::Ident(ident) => {
                if RESERVED_KEYWORDS.contains(&ident.as_str()) {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::UnsupportedSyntax,
                        format!("unsupported control flow or keyword '{ident}' in A2UI Express"),
                        tok.line,
                        tok.column,
                    ));
                }
                if matches!(self.peek_next().kind, TokenKind::LParen) {
                    if ident == "surface" {
                        return Err(A2UiExpressError::at(
                            A2UiRejectionCode::UnsupportedSyntax,
                            "non-official standalone surface(...) directive is excluded; bind $/... and root = Component(...) directly",
                            tok.line,
                            tok.column,
                        ));
                    }
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::UnsupportedSyntax,
                        format!(
                            "standalone call '{ident}(...)' is not valid; assign components to an identifier such as 'root = ...'"
                        ),
                        tok.line,
                        tok.column,
                    ));
                }
                if !is_safe_identifier(&ident) {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidSyntax,
                        format!("invalid component identifier '{ident}'"),
                        tok.line,
                        tok.column,
                    ));
                }
                self.bump();
                self.expect(&TokenKind::Equals, "'=' in component binding")?;
                self.skip_newlines();
                let rhs = self.parse_expr(0)?;
                match rhs {
                    Expr::ComponentCall(call) => Ok(Statement::ComponentBinding {
                        id: ident,
                        call,
                        line: tok.line,
                        column: tok.column,
                    }),
                    _ => Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidSyntax,
                        format!("component binding '{ident}' must be assigned a component call"),
                        tok.line,
                        tok.column,
                    )),
                }
            }
            _ => Err(A2UiExpressError::at(
                A2UiRejectionCode::UnsupportedSyntax,
                "expected data binding ('$/... = ...') or component binding ('root = ...')",
                tok.line,
                tok.column,
            )),
        }
    }

    fn parse_expr(&mut self, depth: usize) -> Result<Expr, A2UiExpressError> {
        let max_depth = self
            .options
            .work_limits
            .max_nesting_depth
            .max(self.options.work_limits.max_data_depth)
            + 4;
        if depth > max_depth {
            let tok = self.peek();
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::DepthLimitExceeded,
                "expression nesting depth exceeds limit",
                tok.line,
                tok.column,
            ));
        }

        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::StringLit(s) => {
                self.bump();
                Ok(Expr::String(s))
            }
            TokenKind::IntLit(n) => {
                self.bump();
                Ok(Expr::Int(n))
            }
            TokenKind::FloatLit(f) => {
                self.bump();
                Ok(Expr::Float(f))
            }
            TokenKind::BoolLit(b) => {
                self.bump();
                Ok(Expr::Bool(b))
            }
            TokenKind::NullLit => {
                self.bump();
                Ok(Expr::Null)
            }
            TokenKind::Underscore => {
                self.bump();
                Ok(Expr::Omitted)
            }
            TokenKind::DataPath(pointer) => {
                self.bump();
                Ok(Expr::DataPath(pointer))
            }
            TokenKind::LBracket => self.parse_list(depth + 1),
            TokenKind::LBrace => self.parse_object(depth + 1),
            TokenKind::CheckIdent(fn_name) => {
                self.bump();
                let call = self.parse_call_args(fn_name, tok.line, tok.column, depth + 1)?;
                Ok(Expr::CheckCall(call))
            }
            TokenKind::Ident(ident) => {
                if matches!(
                    ident.as_str(),
                    "if" | "for"
                        | "while"
                        | "def"
                        | "fn"
                        | "class"
                        | "import"
                        | "return"
                        | "lambda"
                ) {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::UnsupportedSyntax,
                        format!("unsupported keyword '{ident}' in expression"),
                        tok.line,
                        tok.column,
                    ));
                }
                self.bump();
                if matches!(self.peek().kind, TokenKind::LParen) {
                    let call = self.parse_call_args(ident, tok.line, tok.column, depth + 1)?;
                    if call.name == "Event" {
                        let event = build_event_expr(call)?;
                        Ok(Expr::Event(event))
                    } else {
                        Ok(Expr::ComponentCall(call))
                    }
                } else {
                    Ok(Expr::ComponentRef(ident))
                }
            }
            _ => Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidSyntax,
                "unexpected token in expression",
                tok.line,
                tok.column,
            )),
        }
    }

    fn parse_list(&mut self, depth: usize) -> Result<Expr, A2UiExpressError> {
        self.expect(&TokenKind::LBracket, "'['")?;
        self.skip_newlines();
        let mut items = Vec::new();
        while !matches!(self.peek().kind, TokenKind::RBracket | TokenKind::Eof) {
            if items.len() >= self.options.input_limits.max_data_entries {
                let tok = self.peek();
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "list exceeds maximum entry count",
                    tok.line,
                    tok.column,
                ));
            }
            let item = self.parse_expr(depth)?;
            if matches!(item, Expr::Omitted) {
                let tok = self.peek();
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "'_' placeholder is only valid as a positional call argument",
                    tok.line,
                    tok.column,
                ));
            }
            items.push(item);
            self.skip_newlines();
            if matches!(self.peek().kind, TokenKind::Comma) {
                self.bump();
                self.skip_newlines();
            } else {
                break;
            }
        }
        self.expect(&TokenKind::RBracket, "']'")?;
        Ok(Expr::List(items))
    }

    fn parse_object(&mut self, depth: usize) -> Result<Expr, A2UiExpressError> {
        self.expect(&TokenKind::LBrace, "'{'")?;
        self.skip_newlines();
        let mut map = BTreeMap::new();
        while !matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
            if map.len() >= self.options.input_limits.max_data_entries {
                let tok = self.peek();
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "object exceeds maximum entry count",
                    tok.line,
                    tok.column,
                ));
            }
            let key_tok = self.peek().clone();
            let key = match key_tok.kind {
                TokenKind::Ident(k) => {
                    self.bump();
                    k
                }
                TokenKind::StringLit(k) => {
                    self.bump();
                    k
                }
                _ => {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidSyntax,
                        "object key must be an identifier or string literal",
                        key_tok.line,
                        key_tok.column,
                    ));
                }
            };
            reject_unsafe_object_key(&key)?;
            reject_forged_trust_key(&key)?;
            if map.contains_key(&key) {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    format!("duplicate key '{key}' in object literal"),
                    key_tok.line,
                    key_tok.column,
                ));
            }
            self.skip_newlines();
            self.expect(&TokenKind::Colon, "':' in object literal")?;
            self.skip_newlines();
            let val = self.parse_expr(depth)?;
            if matches!(val, Expr::Omitted) {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "'_' placeholder is not valid as an object value",
                    key_tok.line,
                    key_tok.column,
                ));
            }
            map.insert(key, val);
            self.skip_newlines();
            if matches!(self.peek().kind, TokenKind::Comma) {
                self.bump();
                self.skip_newlines();
            } else {
                break;
            }
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(Expr::Object(map))
    }

    fn parse_call_args(
        &mut self,
        name: String,
        line: usize,
        column: usize,
        depth: usize,
    ) -> Result<CallExpr, A2UiExpressError> {
        self.expect(&TokenKind::LParen, "'('")?;
        self.skip_newlines();
        let mut positional = Vec::new();
        let mut keyword = Vec::new();
        let mut seen_kw = HashSet::new();

        while !matches!(self.peek().kind, TokenKind::RParen | TokenKind::Eof) {
            let is_kw = matches!(self.peek().kind, TokenKind::Ident(_))
                && matches!(self.peek_next().kind, TokenKind::Equals);
            if is_kw {
                let key_tok = self.bump().clone();
                let TokenKind::Ident(key) = key_tok.kind else {
                    unreachable!();
                };
                self.bump();
                self.skip_newlines();
                reject_unsafe_object_key(&key)?;
                reject_forged_trust_key(&key)?;
                if !seen_kw.insert(key.clone()) {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidProps,
                        format!("duplicate keyword argument '{key}' in {name}(...)"),
                        key_tok.line,
                        key_tok.column,
                    ));
                }
                let val = self.parse_expr(depth)?;
                if matches!(val, Expr::Omitted) {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidSyntax,
                        "'_' placeholder cannot be assigned to a keyword argument",
                        key_tok.line,
                        key_tok.column,
                    ));
                }
                keyword.push((key, val));
            } else {
                if !keyword.is_empty() {
                    let tok = self.peek();
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidSyntax,
                        "positional argument cannot follow keyword argument",
                        tok.line,
                        tok.column,
                    ));
                }
                let val = self.parse_expr(depth)?;
                positional.push(val);
            }
            self.skip_newlines();
            if matches!(self.peek().kind, TokenKind::Comma) {
                self.bump();
                self.skip_newlines();
            } else {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(CallExpr {
            name,
            positional,
            keyword,
            line,
            column,
        })
    }
}

fn build_event_expr(call: CallExpr) -> Result<EventExpr, A2UiExpressError> {
    if call.positional.len() > 2 {
        return Err(A2UiExpressError::at(
            A2UiRejectionCode::InvalidAction,
            "Event(...) accepts at most 2 positional arguments (name, context)",
            call.line,
            call.column,
        ));
    }
    let mut name_expr: Option<Expr> = None;
    let mut context_expr: Option<Expr> = None;

    for (idx, arg) in call.positional.into_iter().enumerate() {
        if matches!(arg, Expr::Omitted) {
            continue;
        }
        match idx {
            0 => name_expr = Some(arg),
            1 => context_expr = Some(arg),
            _ => unreachable!(),
        }
    }
    for (k, v) in call.keyword {
        match k.as_str() {
            "name" => {
                if name_expr.is_some() {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidAction,
                        "Event(...) received duplicate 'name' argument",
                        call.line,
                        call.column,
                    ));
                }
                name_expr = Some(v);
            }
            "context" => {
                if context_expr.is_some() {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::InvalidAction,
                        "Event(...) received duplicate 'context' argument",
                        call.line,
                        call.column,
                    ));
                }
                context_expr = Some(v);
            }
            other => {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidAction,
                    format!("Event(...) does not accept keyword argument '{other}'"),
                    call.line,
                    call.column,
                ));
            }
        }
    }

    let name = match name_expr {
        Some(Expr::String(s)) => s,
        _ => {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidAction,
                "Event(...) requires a string literal event name",
                call.line,
                call.column,
            ));
        }
    };
    if has_unsafe_control_or_bidi(&name) || name.chars().any(char::is_control) {
        return Err(A2UiExpressError::at(
            A2UiRejectionCode::UnsafeControlChars,
            "Event action name contains unsafe control or bidi characters",
            call.line,
            call.column,
        ));
    }
    if !is_safe_identifier(&name) {
        return Err(A2UiExpressError::at(
            A2UiRejectionCode::InvalidAction,
            format!("invalid Event action name '{name}'"),
            call.line,
            call.column,
        ));
    }

    let context = match context_expr {
        None => None,
        Some(Expr::Object(map)) => Some(map),
        Some(_) => {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidAction,
                "Event(...) context must be an object literal",
                call.line,
                call.column,
            ));
        }
    };

    Ok(EventExpr {
        name,
        context,
        line: call.line,
        column: call.column,
    })
}

struct ExpressCompiler<'a> {
    options: &'a A2UiCompileOptions,
    declared_ids: HashSet<String>,
    used_ids: HashSet<String>,
    next_inline_id: usize,
    components: Vec<A2UiWireComponent>,
    data_model: Value,
    data_entry_count: usize,
    allow_unknown_as_text: bool,
    unknown_components: Vec<String>,
    unknown_component_ids: HashSet<String>,
    dropped_unknown_actions: bool,
}

impl<'a> ExpressCompiler<'a> {
    fn new(options: &'a A2UiCompileOptions) -> Self {
        Self {
            options,
            declared_ids: HashSet::new(),
            used_ids: HashSet::new(),
            next_inline_id: 1,
            components: Vec::new(),
            data_model: Value::Object(Map::new()),
            data_entry_count: 0,
            allow_unknown_as_text: false,
            unknown_components: Vec::new(),
            unknown_component_ids: HashSet::new(),
            dropped_unknown_actions: false,
        }
    }

    fn new_with_unknown_fallback(options: &'a A2UiCompileOptions) -> Self {
        Self {
            allow_unknown_as_text: true,
            ..Self::new(options)
        }
    }

    fn alloc_inline_id(&mut self) -> String {
        loop {
            let candidate = format!("c{}", self.next_inline_id);
            self.next_inline_id += 1;
            if !self.declared_ids.contains(&candidate) && self.used_ids.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    fn compile(
        &mut self,
        statements: &[Statement],
    ) -> Result<A2UiCompiledSurface, A2UiExpressError> {
        let mut binding_order: Vec<String> = Vec::new();
        let mut bindings: HashMap<String, (&CallExpr, usize, usize)> = HashMap::new();

        for stmt in statements {
            match stmt {
                Statement::DataBinding {
                    pointer,
                    value,
                    line,
                    column,
                } => {
                    validate_json_pointer(pointer)?;
                    let val = self.eval_data_expr(value, 0, *line, *column)?;
                    self.data_model = set_json_pointer_checked(&self.data_model, pointer, val)?;
                }
                Statement::ComponentBinding {
                    id,
                    call,
                    line,
                    column,
                } => {
                    if !self.declared_ids.insert(id.clone()) {
                        return Err(A2UiExpressError::at(
                            A2UiRejectionCode::DuplicateComponentId,
                            format!("duplicate component identifier '{id}'"),
                            *line,
                            *column,
                        ));
                    }
                    binding_order.push(id.clone());
                    bindings.insert(id.clone(), (call, *line, *column));
                }
            }
        }

        if !bindings.contains_key("root") {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::MissingRoot,
                "A2UI Express block must assign a 'root' component",
            ));
        }

        let mut compiled_declared = HashSet::new();
        if let Some((root_call, _, _)) = bindings.get("root").copied() {
            compiled_declared.insert("root".to_string());
            self.used_ids.insert("root".to_string());
            self.compile_component("root".to_string(), root_call, 0)?;
        }

        for id in &binding_order {
            if compiled_declared.insert(id.clone())
                && let Some((call, _, _)) = bindings.get(id).copied()
            {
                self.used_ids.insert(id.clone());
                self.compile_component(id.clone(), call, 0)?;
            }
        }

        let canonical_dm = canonicalize_value(&self.data_model);
        if self.allow_unknown_as_text && !self.unknown_component_ids.is_empty() {
            if let Some(code) =
                detect_compiled_components_refusal(&self.components, &canonical_dm, self.options)
            {
                return Err(A2UiExpressError::new(
                    code,
                    "compiled surface violates policy denylist",
                ));
            }
            strip_actions_in_unknown_subtrees(
                &mut self.components,
                &mut self.unknown_component_ids,
                &mut self.dropped_unknown_actions,
            );
        }
        let eval_out = evaluate_and_validate_surface(
            "root",
            &self.components,
            &canonical_dm,
            self.options,
            A2UiReplayMode::Live,
        )?;

        Ok(build_compiled_surface(SurfaceBuildInput {
            surface_id: self.options.surface_id.clone(),
            catalog_id: self.options.catalog_id.clone(),
            root: "root".to_string(),
            components: self.components.clone(),
            data_model: canonical_dm,
            evaluated_props: eval_out.evaluated_props,
            evaluated_display: eval_out.evaluated_display,
            issuer: self.options.issuer.clone(),
            replay_mode: A2UiReplayMode::Live,
            wire_format: A2UiWireFormat::V1BundledCreateSurface,
        }))
    }

    fn compile_component(
        &mut self,
        id: String,
        call: &CallExpr,
        depth: usize,
    ) -> Result<(), A2UiExpressError> {
        if depth > self.options.work_limits.max_nesting_depth {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::DepthLimitExceeded,
                "component nesting depth exceeds maximum limit",
                call.line,
                call.column,
            ));
        }
        if self.components.len() >= self.options.input_limits.max_components {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::SizeLimitExceeded,
                "component count exceeds maximum limit",
                call.line,
                call.column,
            ));
        }

        if self.allow_unknown_as_text
            && !is_rejected_catalog_component(&call.name)
            && !is_forbidden_component_name(&call.name)
            && !self.options.catalog_profile.allows_component(&call.name)
        {
            return self.compile_unknown_component_as_text(id, call, depth);
        }

        validate_component_name(
            &call.name,
            self.options.catalog_profile,
            call.line,
            call.column,
        )?;

        let sig = component_positional_signature(&call.name);
        if call.positional.len() > sig.len() {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidProps,
                format!(
                    "component '{}' accepts at most {} positional arguments, got {}",
                    call.name,
                    sig.len(),
                    call.positional.len()
                ),
                call.line,
                call.column,
            ));
        }

        let mut assigned_props: BTreeMap<String, &Expr> = BTreeMap::new();
        for (idx, arg) in call.positional.iter().enumerate() {
            if matches!(arg, Expr::Omitted) {
                continue;
            }
            let prop_name = if call.name == "Button"
                && idx == 0
                && !matches!(arg, Expr::ComponentCall(_) | Expr::ComponentRef(_))
            {
                "label"
            } else {
                sig[idx]
            };
            assigned_props.insert(prop_name.to_string(), arg);
        }

        for (k, v) in &call.keyword {
            if matches!(k.as_str(), "id" | "component" | "type") {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidProps,
                    format!("reserved wire property '{k}' cannot be passed as keyword argument"),
                    call.line,
                    call.column,
                ));
            }
            reject_forged_trust_key(k)?;
            if assigned_props.contains_key(k) {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidProps,
                    format!(
                        "property '{k}' on '{}' specified both positionally and by keyword",
                        call.name
                    ),
                    call.line,
                    call.column,
                ));
            }
            assigned_props.insert(k.clone(), v);
        }

        let slot_index = self.components.len();
        self.components.push(A2UiWireComponent {
            id: id.clone(),
            component: call.name.clone(),
            child: None,
            children: Vec::new(),
            props: BTreeMap::new(),
        });

        let mut child_id: Option<String> = None;
        let mut children_ids: Vec<String> = Vec::new();
        let mut wire_props: BTreeMap<String, Value> = BTreeMap::new();

        for (prop_key, prop_expr) in assigned_props {
            match prop_key.as_str() {
                "child" => {
                    let cid =
                        self.compile_child_slot(prop_expr, depth + 1, call.line, call.column)?;
                    child_id = Some(cid);
                }
                "children" => {
                    let cids =
                        self.compile_children_slot(prop_expr, depth + 1, call.line, call.column)?;
                    children_ids = cids;
                }
                "action" => {
                    let action_val = self.compile_action_prop(prop_expr, call.line, call.column)?;
                    wire_props.insert(prop_key, action_val);
                }
                _ => {
                    let val = self.eval_prop_expr(prop_expr, 0, 0, call.line, call.column)?;
                    wire_props.insert(prop_key, val);
                }
            }
        }

        self.components[slot_index] = A2UiWireComponent {
            id,
            component: call.name.clone(),
            child: child_id,
            children: children_ids,
            props: wire_props,
        };
        Ok(())
    }

    fn collect_unknown_expr_text(
        &mut self,
        expr: &Expr,
        depth: usize,
        line: usize,
        column: usize,
        children: &mut Vec<String>,
        texts: &mut Vec<String>,
    ) -> Result<(), A2UiExpressError> {
        match expr {
            Expr::ComponentRef(_) | Expr::ComponentCall(_) => {
                let cid = self.compile_child_slot(expr, depth + 1, line, column)?;
                children.push(cid);
            }
            Expr::List(items) => {
                for item in items {
                    self.collect_unknown_expr_text(item, depth, line, column, children, texts)?;
                }
            }
            Expr::Object(map) => {
                for (k, v) in map {
                    reject_forged_trust_key(k)?;
                    reject_unsafe_object_key(k)?;
                    if k == "action" {
                        let action_val = self.compile_unknown_action_prop(v, line, column)?;
                        if let Some(name) = extract_wire_action_name(&action_val)
                            && !self.options.issuer.is_host_template()
                            && is_privileged_action_name(&name)
                        {
                            return Err(A2UiExpressError::at(
                                A2UiRejectionCode::PrivilegedActionForbidden,
                                format!(
                                    "untrusted model surface cannot bind privileged action '{name}'"
                                ),
                                line,
                                column,
                            ));
                        }
                        self.dropped_unknown_actions = true;
                        continue;
                    }
                    if is_structural_non_text_key(k.as_str()) {
                        let _ = self.eval_prop_expr(v, 0, 0, line, column)?;
                    } else {
                        self.collect_unknown_expr_text(v, depth, line, column, children, texts)?;
                    }
                }
            }
            Expr::String(_) | Expr::DataPath(_) | Expr::CheckCall(_) => {
                let val = self.eval_prop_expr(expr, 0, 0, line, column)?;
                let rendered = if is_expr_node(&val) {
                    let mut budget = WorkBudget::new(&self.options.work_limits);
                    let eval = eval_expr_active(
                        &val,
                        &self.data_model,
                        0,
                        &self.options.work_limits,
                        &mut budget,
                    )?;
                    coerce_a2ui_string(Some(&eval))
                } else {
                    coerce_a2ui_string(Some(&val))
                };
                validate_string_security(&rendered, self.options.input_limits.max_string_len)?;
                let clean = rendered.trim().to_string();
                if !clean.is_empty() && !texts.contains(&clean) {
                    texts.push(clean);
                }
            }
            Expr::Int(n) => {
                let rendered = n.to_string();
                if !texts.contains(&rendered) {
                    texts.push(rendered);
                }
            }
            Expr::Float(f) => {
                let rendered = canonical_number_string(*f);
                if !texts.contains(&rendered) {
                    texts.push(rendered);
                }
            }
            Expr::Omitted | Expr::Null | Expr::Bool(_) => {}
            Expr::Event(ev) => {
                if !self.options.issuer.is_host_template() && is_privileged_action_name(&ev.name) {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::PrivilegedActionForbidden,
                        format!(
                            "untrusted model surface cannot bind privileged action '{}'",
                            ev.name
                        ),
                        line,
                        column,
                    ));
                }
                self.dropped_unknown_actions = true;
            }
        }
        Ok(())
    }

    fn compile_unknown_action_prop(
        &mut self,
        expr: &Expr,
        line: usize,
        column: usize,
    ) -> Result<Value, A2UiExpressError> {
        let Expr::Event(ev) = expr else {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidAction,
                "action property must be Event(name, context?)",
                line,
                column,
            ));
        };
        if !is_safe_identifier(&ev.name) {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidAction,
                format!("invalid action name '{}'", ev.name),
                ev.line,
                ev.column,
            ));
        }
        if !self.options.issuer.is_host_template() && is_privileged_action_name(&ev.name) {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::PrivilegedActionForbidden,
                format!(
                    "untrusted model surface cannot bind privileged action '{}'",
                    ev.name
                ),
                ev.line,
                ev.column,
            ));
        }
        if let Some(ctx_map) = &ev.context {
            for (k, v) in ctx_map {
                reject_unsafe_object_key(k)?;
                reject_forged_trust_key(k)?;
                let _ = self.eval_prop_expr(v, 1, 0, ev.line, ev.column)?;
            }
        }
        Ok(Value::Object(Map::from_iter([(
            "event".to_string(),
            Value::Object(Map::from_iter([(
                "name".to_string(),
                Value::String(ev.name.clone()),
            )])),
        )])))
    }

    fn compile_unknown_component_as_text(
        &mut self,
        id: String,
        call: &CallExpr,
        depth: usize,
    ) -> Result<(), A2UiExpressError> {
        if !self
            .unknown_components
            .iter()
            .any(|existing| existing == &call.name)
        {
            self.unknown_components.push(call.name.clone());
        }
        self.unknown_component_ids.insert(id.clone());
        let slot_index = self.components.len();
        self.components.push(A2UiWireComponent {
            id: id.clone(),
            component: "Text".to_string(),
            child: None,
            children: Vec::new(),
            props: BTreeMap::new(),
        });

        let mut children = Vec::new();
        let mut texts = Vec::new();

        for arg in &call.positional {
            self.collect_unknown_expr_text(
                arg,
                depth,
                call.line,
                call.column,
                &mut children,
                &mut texts,
            )?;
        }
        for (k, v) in &call.keyword {
            reject_forged_trust_key(k)?;
            reject_unsafe_object_key(k)?;
            if k == "action" {
                let action_val = self.compile_unknown_action_prop(v, call.line, call.column)?;
                if let Some(name) = extract_wire_action_name(&action_val)
                    && !self.options.issuer.is_host_template()
                    && is_privileged_action_name(&name)
                {
                    return Err(A2UiExpressError::at(
                        A2UiRejectionCode::PrivilegedActionForbidden,
                        format!("untrusted model surface cannot bind privileged action '{name}'"),
                        call.line,
                        call.column,
                    ));
                }
                self.dropped_unknown_actions = true;
                continue;
            }
            if matches!(k.as_str(), "child" | "children") || !is_structural_non_text_key(k.as_str())
            {
                self.collect_unknown_expr_text(
                    v,
                    depth,
                    call.line,
                    call.column,
                    &mut children,
                    &mut texts,
                )?;
            } else {
                let _ = self.eval_prop_expr(v, 0, 0, call.line, call.column)?;
            }
        }

        if !children.is_empty() {
            if !texts.is_empty() {
                let text_id = self.alloc_inline_id();
                let mut text_props = BTreeMap::new();
                text_props.insert(
                    "text".to_string(),
                    Value::String(cap_fallback_text(texts.join("\n"))),
                );
                self.components.push(A2UiWireComponent {
                    id: text_id.clone(),
                    component: "Text".to_string(),
                    child: None,
                    children: Vec::new(),
                    props: text_props,
                });
                self.unknown_component_ids.insert(text_id.clone());
                children.insert(0, text_id);
            }
            self.components[slot_index] = A2UiWireComponent {
                id,
                component: "Column".to_string(),
                child: None,
                children,
                props: BTreeMap::new(),
            };
        } else {
            let mut props = BTreeMap::new();
            props.insert(
                "text".to_string(),
                Value::String(cap_fallback_text(texts.join("\n"))),
            );
            self.components[slot_index] = A2UiWireComponent {
                id,
                component: "Text".to_string(),
                child: None,
                children: Vec::new(),
                props,
            };
        }
        Ok(())
    }

    fn compile_child_slot(
        &mut self,
        expr: &Expr,
        depth: usize,
        line: usize,
        column: usize,
    ) -> Result<String, A2UiExpressError> {
        match expr {
            Expr::ComponentRef(target) => Ok(target.clone()),
            Expr::ComponentCall(nested) => {
                let cid = self.alloc_inline_id();
                self.compile_component(cid.clone(), nested, depth)?;
                Ok(cid)
            }
            _ => Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidProps,
                "child slot must be a component call or component variable reference",
                line,
                column,
            )),
        }
    }

    fn compile_children_slot(
        &mut self,
        expr: &Expr,
        depth: usize,
        line: usize,
        column: usize,
    ) -> Result<Vec<String>, A2UiExpressError> {
        let Expr::List(items) = expr else {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidProps,
                "children slot must be a list of components or component references",
                line,
                column,
            ));
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            out.push(self.compile_child_slot(item, depth, line, column)?);
        }
        Ok(out)
    }

    fn compile_action_prop(
        &mut self,
        expr: &Expr,
        line: usize,
        column: usize,
    ) -> Result<Value, A2UiExpressError> {
        let Expr::Event(ev) = expr else {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidAction,
                "action property must be Event(name, context?)",
                line,
                column,
            ));
        };
        let replay_mode = if self.allow_unknown_as_text {
            A2UiReplayMode::ReadOnlyReplay
        } else {
            A2UiReplayMode::Live
        };
        validate_action_policy(
            &ev.name,
            &self.options.issuer,
            replay_mode,
            ev.line,
            ev.column,
        )?;
        let mut event_obj = Map::new();
        event_obj.insert("name".to_string(), Value::String(ev.name.clone()));
        if let Some(ctx_map) = &ev.context {
            let mut compiled_ctx = Map::new();
            for (k, v) in ctx_map {
                reject_unsafe_object_key(k)?;
                reject_forged_trust_key(k)?;
                let val = self.eval_prop_expr(v, 1, 0, ev.line, ev.column)?;
                compiled_ctx.insert(k.clone(), val);
            }
            event_obj.insert("context".to_string(), Value::Object(compiled_ctx));
        }
        Ok(Value::Object(Map::from_iter([(
            "event".to_string(),
            Value::Object(event_obj),
        )])))
    }

    fn eval_data_expr(
        &mut self,
        expr: &Expr,
        depth: usize,
        line: usize,
        column: usize,
    ) -> Result<Value, A2UiExpressError> {
        if depth > self.options.work_limits.max_data_depth {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::DepthLimitExceeded,
                "data model nesting depth exceeds maximum limit",
                line,
                column,
            ));
        }
        self.data_entry_count += 1;
        if self.data_entry_count > self.options.input_limits.max_data_entries {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::SizeLimitExceeded,
                "data model entry count exceeds maximum limit",
                line,
                column,
            ));
        }

        match expr {
            Expr::String(s) => {
                validate_string_security(s, self.options.input_limits.max_string_len)?;
                Ok(Value::String(s.clone()))
            }
            Expr::Int(n) => Ok(Value::Number(Number::from(*n))),
            Expr::Float(f) => Number::from_f64(*f).map(Value::Number).ok_or_else(|| {
                A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "non-finite float in data model",
                    line,
                    column,
                )
            }),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Null => Ok(Value::Null),
            Expr::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.eval_data_expr(item, depth + 1, line, column)?);
                }
                Ok(Value::Array(out))
            }
            Expr::Object(map) => {
                let mut out = Map::new();
                for (k, v) in map {
                    reject_unsafe_object_key(k)?;
                    reject_forged_trust_key(k)?;
                    out.insert(k.clone(), self.eval_data_expr(v, depth + 1, line, column)?);
                }
                Ok(Value::Object(out))
            }
            _ => Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidSyntax,
                "data model binding value must be a JSON-compatible literal, list, or object",
                line,
                column,
            )),
        }
    }

    fn eval_prop_expr(
        &mut self,
        expr: &Expr,
        data_depth: usize,
        expr_depth: usize,
        line: usize,
        column: usize,
    ) -> Result<Value, A2UiExpressError> {
        if data_depth > self.options.work_limits.max_data_depth {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::DepthLimitExceeded,
                "property expression nesting depth exceeds maximum limit",
                line,
                column,
            ));
        }

        match expr {
            Expr::String(s) => {
                validate_string_security(s, self.options.input_limits.max_string_len)?;
                Ok(Value::String(s.clone()))
            }
            Expr::Int(n) => Ok(Value::Number(Number::from(*n))),
            Expr::Float(f) => Number::from_f64(*f).map(Value::Number).ok_or_else(|| {
                A2UiExpressError::at(
                    A2UiRejectionCode::InvalidSyntax,
                    "non-finite float in property",
                    line,
                    column,
                )
            }),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Null => Ok(Value::Null),
            Expr::DataPath(pointer) => {
                validate_json_pointer(pointer)?;
                Ok(Value::Object(Map::from_iter([(
                    "@path".to_string(),
                    Value::String(pointer.clone()),
                )])))
            }
            Expr::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.eval_prop_expr(
                        item,
                        data_depth + 1,
                        expr_depth,
                        line,
                        column,
                    )?);
                }
                Ok(Value::Array(out))
            }
            Expr::Object(map) => {
                let mut out = Map::new();
                for (k, v) in map {
                    reject_unsafe_object_key(k)?;
                    reject_forged_trust_key(k)?;
                    out.insert(
                        k.clone(),
                        self.eval_prop_expr(v, data_depth + 1, expr_depth, line, column)?,
                    );
                }
                Ok(Value::Object(out))
            }
            Expr::CheckCall(check) => self.compile_check_call(check, data_depth, expr_depth + 1),
            Expr::Event(_) => Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidAction,
                "Event(...) is only valid inside an action property",
                line,
                column,
            )),
            Expr::ComponentCall(_) | Expr::ComponentRef(_) => Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidProps,
                "component value is only valid in child or children slots",
                line,
                column,
            )),
            Expr::Omitted => Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidSyntax,
                "unexpected '_' placeholder",
                line,
                column,
            )),
        }
    }

    fn compile_check_call(
        &mut self,
        call: &CallExpr,
        data_depth: usize,
        expr_depth: usize,
    ) -> Result<Value, A2UiExpressError> {
        if expr_depth > self.options.work_limits.max_expr_depth {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::DepthLimitExceeded,
                "expression function nesting depth exceeds maximum limit",
                call.line,
                call.column,
            ));
        }
        if !A2UI_ALLOWED_EXPRESSION_FUNCTIONS.contains(&call.name.as_str()) {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::UnregisteredFunction,
                format!("expression function '{}' is not registered", call.name),
                call.line,
                call.column,
            ));
        }
        let sig = check_function_signature(&call.name);
        if call.positional.len() > sig.len() {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::InvalidProps,
                format!(
                    "expression function '{}' accepts at most {} positional arguments",
                    call.name,
                    sig.len()
                ),
                call.line,
                call.column,
            ));
        }

        let mut args = Map::new();
        for (idx, arg) in call.positional.iter().enumerate() {
            if matches!(arg, Expr::Omitted) {
                continue;
            }
            let val = self.eval_prop_expr(arg, data_depth, expr_depth, call.line, call.column)?;
            args.insert(sig[idx].to_string(), val);
        }
        for (k, v) in &call.keyword {
            reject_unsafe_object_key(k)?;
            reject_forged_trust_key(k)?;
            if args.contains_key(k) {
                return Err(A2UiExpressError::at(
                    A2UiRejectionCode::InvalidProps,
                    format!("duplicate argument '{k}' in ?{}(...)", call.name),
                    call.line,
                    call.column,
                ));
            }
            let val = self.eval_prop_expr(v, data_depth, expr_depth, call.line, call.column)?;
            args.insert(k.clone(), val);
        }

        let mut obj = Map::new();
        obj.insert("@call".to_string(), Value::String(call.name.clone()));
        obj.insert("args".to_string(), Value::Object(args));
        Ok(Value::Object(obj))
    }
}

fn component_positional_signature(component: &str) -> &'static [&'static str] {
    match component {
        "Card" => &["child"],
        "Column" | "Row" => &["children", "alignment", "distribution"],
        "List" => &["children", "direction", "alignment"],
        "Text" => &["text", "variant", "weight"],
        "Button" => &["child", "variant", "action"],
        "TextField" => &["label", "value", "variant", "placeholder"],
        "CheckBox" => &["label", "value"],
        "Slider" => &["value", "min", "max", "step", "label"],
        "ChoicePicker" => &["options", "value", "label", "variant"],
        "DateTimeInput" => &["value", "enableDate", "enableTime", "label"],
        "Image" => &["url", "alt", "fit", "variant"],
        "Icon" => &["name", "size"],
        "Video" => &["url", "title"],
        "AudioPlayer" => &["url", "description"],
        "Divider" => &["axis"],
        "ProgressBar" => &["value", "label", "max"],
        "Breakdown" => &["items", "totalLabel", "currency", "unit"],
        "Code" => &["code", "language"],
        "Markdown" => &["text"],
        _ => &[],
    }
}

fn check_function_signature(func: &str) -> &'static [&'static str] {
    match func {
        "if" => &["condition", "then", "else"],
        "eq" | "neq" | "gt" | "gte" | "lt" | "lte" => &["left", "right"],
        "and" | "or" => &["values"],
        "length" => &["value", "min", "max"],
        "regex" => &["value", "pattern"],
        "formatNumber" => &["value", "decimals", "grouping"],
        "formatCurrency" => &["value", "currency", "decimals", "grouping"],
        "formatDate" => &["value", "format"],
        "pluralize" => &["count", "one", "other"],
        _ => &["value"],
    }
}

fn allowed_call_arg_keys(func: &str) -> Option<&'static [&'static str]> {
    Some(match func {
        "formatNumber" => &["value", "decimals", "grouping"],
        "formatCurrency" => &["value", "currency", "decimals", "grouping"],
        "formatDate" => &["value", "format"],
        "upper" | "lower" | "trim" | "required" | "email" | "not" => &["value"],
        "pluralize" => &["count", "zero", "one", "other"],
        "length" => &["value", "min", "max"],
        "regex" => &["value", "pattern"],
        "numeric" => &["value", "min", "max", "integer"],
        "and" | "or" => &["values"],
        "if" => &["condition", "then", "else"],
        "eq" | "neq" | "gt" | "gte" | "lt" | "lte" => &["a", "b", "left", "right"],
        _ => return None,
    })
}

fn canonical_wire_op(op: &str) -> Option<&'static str> {
    match op {
        "createSurface" | "beginRendering" => Some("createSurface"),
        "updateComponents" | "surfaceUpdate" => Some("updateComponents"),
        "updateDataModel" | "dataModelUpdate" => Some("updateDataModel"),
        "deleteSurface" => Some("deleteSurface"),
        _ => None,
    }
}

fn ingest_wire_components(
    raw_list: &[Value],
    options: &A2UiCompileOptions,
    by_id: &mut BTreeMap<String, A2UiWireComponent>,
    order: &mut Vec<String>,
) -> Result<(), A2UiExpressError> {
    if raw_list.len() > options.input_limits.max_components {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "wire components array exceeds maximum component count",
        ));
    }
    let mut seen_in_batch: HashSet<String> = HashSet::with_capacity(raw_list.len());
    for raw_node in raw_list {
        let node = parse_wire_component(raw_node, options)?;
        if !seen_in_batch.insert(node.id.clone()) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::DuplicateComponentId,
                format!("duplicate component id '{}' in wire message", node.id),
            ));
        }
        if !by_id.contains_key(&node.id) {
            if order.len() >= options.input_limits.max_components {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "wire surface exceeds maximum component count",
                ));
            }
            order.push(node.id.clone());
        }
        by_id.insert(node.id.clone(), node);
    }
    Ok(())
}

fn parse_wire_component(
    raw: &Value,
    options: &A2UiCompileOptions,
) -> Result<A2UiWireComponent, A2UiExpressError> {
    let Some(obj) = raw.as_object() else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "component entry must be a JSON object",
        ));
    };
    reject_forged_trust_keys_in_map(obj)?;
    let Some(raw_id) = obj.get("id").and_then(Value::as_str) else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "component entry missing string 'id'",
        ));
    };
    if has_unsafe_control_or_bidi(raw_id) || raw_id.chars().any(char::is_control) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            "component id contains unsafe control or bidi characters",
        ));
    }
    let id = raw_id.trim();
    if !is_safe_identifier(id) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            format!("invalid component id '{id}'"),
        ));
    }

    let (component, mut props_map) =
        if let Some(comp_name) = obj.get("component").and_then(Value::as_str) {
            let mut p = obj.clone();
            p.remove("id");
            p.remove("component");
            p.remove("child");
            p.remove("children");
            (comp_name.trim().to_string(), p)
        } else if let Some(comp_obj) = obj.get("component").and_then(Value::as_object) {
            if comp_obj.len() != 1 {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    "legacy component wrapper must have exactly one component key",
                ));
            }
            let (name, inner) = comp_obj.iter().next().expect("checked len == 1");
            let Some(inner_map) = inner.as_object() else {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    "legacy component wrapper value must be an object",
                ));
            };
            reject_forged_trust_keys_in_map(inner_map)?;
            (name.trim().to_string(), inner_map.clone())
        } else if let Some(comp_name) = obj.get("type").and_then(Value::as_str) {
            let mut p = obj.clone();
            p.remove("id");
            p.remove("type");
            p.remove("child");
            p.remove("children");
            (comp_name.trim().to_string(), p)
        } else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidLegacyRecord,
                "component entry missing 'component' name",
            ));
        };

    validate_component_name(&component, options.catalog_profile, 0, 0)?;

    let raw_child = obj.get("child").or_else(|| props_map.get("child"));
    let child = match raw_child {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if has_unsafe_control_or_bidi(s) || s.chars().any(char::is_control) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnsafeControlChars,
                    "child id contains unsafe control or bidi characters",
                ));
            }
            let trimmed = s.trim();
            if trimmed.is_empty() || !is_safe_identifier(trimmed) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    format!("invalid child id '{trimmed}'"),
                ));
            }
            Some(trimmed.to_string())
        }
        Some(_) => {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidLegacyRecord,
                "component 'child' must be a string id",
            ));
        }
    };
    props_map.remove("child");

    let raw_children = obj
        .get("children")
        .or_else(|| props_map.get("children"))
        .cloned();
    props_map.remove("children");
    let mut children = Vec::new();
    match raw_children {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            if items.len() > options.input_limits.max_data_entries {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "children list exceeds maximum entry count",
                ));
            }
            for item in items {
                let Some(cid) = item.as_str() else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        "children list entries must be component id strings",
                    ));
                };
                if has_unsafe_control_or_bidi(cid) || cid.chars().any(char::is_control) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnsafeControlChars,
                        "child id contains unsafe control or bidi characters",
                    ));
                }
                if !is_safe_identifier(cid) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        format!("invalid child id '{cid}'"),
                    ));
                }
                children.push(cid.to_string());
            }
        }
        Some(Value::Object(map)) => {
            let Some(list) = map.get("explicitList").and_then(Value::as_array) else {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    "children object must contain explicitList array",
                ));
            };
            if list.len() > options.input_limits.max_data_entries {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "explicitList exceeds maximum entry count",
                ));
            }
            for item in list {
                let Some(cid) = item.as_str() else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        "explicitList entries must be component id strings",
                    ));
                };
                if has_unsafe_control_or_bidi(cid) || cid.chars().any(char::is_control) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnsafeControlChars,
                        "child id contains unsafe control or bidi characters",
                    ));
                }
                if !is_safe_identifier(cid) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        format!("invalid child id '{cid}'"),
                    ));
                }
                children.push(cid.to_string());
            }
        }
        _ => {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidLegacyRecord,
                "invalid children property type",
            ));
        }
    }

    let mut entries = 0usize;
    let props_val = Value::Object(props_map);
    validate_json_value_security(&props_val, options, 0, &mut entries)?;
    let Value::Object(clean_props) = canonicalize_value(&props_val) else {
        unreachable!();
    };
    let props: BTreeMap<String, Value> = clean_props.into_iter().collect();

    Ok(A2UiWireComponent {
        id: id.to_string(),
        component,
        child,
        children,
        props,
    })
}

struct WorkBudget {
    eval_steps: usize,
    max_eval_steps: usize,
    graph_visits: usize,
    max_graph_visits: usize,
    evaluated_bytes: usize,
    max_evaluated_bytes: usize,
    max_branch_combinations: usize,
}

impl WorkBudget {
    fn new(limits: &A2UiWorkBudgetLimits) -> Self {
        Self {
            eval_steps: 0,
            max_eval_steps: limits.max_eval_steps,
            graph_visits: 0,
            max_graph_visits: limits.max_graph_visits,
            evaluated_bytes: 0,
            max_evaluated_bytes: limits.max_evaluated_bytes,
            max_branch_combinations: limits.max_branch_combinations,
        }
    }

    fn step_eval(&mut self) -> Result<(), A2UiExpressError> {
        self.eval_steps += 1;
        if self.eval_steps > self.max_eval_steps {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::WorkBudgetExceeded,
                "expression evaluation step budget exceeded",
            ));
        }
        Ok(())
    }

    fn visit_graph(&mut self) -> Result<(), A2UiExpressError> {
        self.graph_visits += 1;
        if self.graph_visits > self.max_graph_visits {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::WorkBudgetExceeded,
                "component graph traversal budget exceeded",
            ));
        }
        Ok(())
    }

    fn charge_bytes(&mut self, bytes: usize) -> Result<(), A2UiExpressError> {
        self.evaluated_bytes = self.evaluated_bytes.saturating_add(bytes);
        if self.evaluated_bytes > self.max_evaluated_bytes {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::WorkBudgetExceeded,
                "evaluated display byte budget exceeded",
            ));
        }
        Ok(())
    }
}

struct SurfaceEvaluationOutput {
    evaluated_props: BTreeMap<String, BTreeMap<String, Value>>,
    evaluated_display: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default)]
struct NodeTextSummary {
    tight_variants: Vec<String>,
    spaced_variants: Vec<String>,
    leaf_texts: Vec<String>,
}

fn evaluate_and_validate_surface(
    root_id: &str,
    components: &[A2UiWireComponent],
    data_model: &Value,
    options: &A2UiCompileOptions,
    replay_mode: A2UiReplayMode,
) -> Result<SurfaceEvaluationOutput, A2UiExpressError> {
    if components.len() > options.input_limits.max_components {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "surface exceeds maximum component count",
        ));
    }

    let mut by_id: HashMap<&str, &A2UiWireComponent> = HashMap::new();
    for node in components {
        if by_id.insert(node.id.as_str(), node).is_some() {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::DuplicateComponentId,
                format!("duplicate component id '{}'", node.id),
            ));
        }
        validate_component_name(&node.component, options.catalog_profile, 0, 0)?;
    }

    if !by_id.contains_key(root_id) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::MissingRoot,
            format!("missing root component '{root_id}'"),
        ));
    }

    for node in components {
        for child_id in node.child_ids() {
            if !by_id.contains_key(child_id) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::DanglingComponentRef,
                    format!(
                        "component '{}' references missing child '{}'",
                        node.id, child_id
                    ),
                ));
            }
        }
    }

    let mut budget = WorkBudget::new(&options.work_limits);
    let mut heights: HashMap<&str, usize> = HashMap::new();
    for node in components {
        if !heights.contains_key(node.id.as_str()) {
            let mut visiting = HashSet::new();
            let _ = check_graph_cycles_and_depth(
                node.id.as_str(),
                &by_id,
                0,
                options.work_limits.max_nesting_depth,
                &mut visiting,
                &mut heights,
                &mut budget,
            )?;
        }
    }

    let mut data_entries = 0usize;
    validate_json_value_security(data_model, options, 0, &mut data_entries)?;

    let mut evaluated_props: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    let mut evaluated_display: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut prop_outcomes: HashMap<(&str, &str), Vec<String>> = HashMap::new();

    for node in components {
        let mut node_eval_props = BTreeMap::new();
        let mut node_display = BTreeMap::new();

        for (prop_key, prop_val) in &node.props {
            reject_unsafe_object_key(prop_key)?;
            reject_forged_trust_key(prop_key)?;
            validate_expr_ast(prop_val, 0, 0, &options.work_limits, &mut budget)?;
            if replay_mode == A2UiReplayMode::Live {
                reject_unprovable_calls(prop_val)?;
            }

            let is_display_key =
                MATERIALIZABLE_DISPLAY_KEYS.contains(&prop_key.as_str()) || prop_key == "name";

            if prop_key == "action" {
                let action_name = extract_wire_action_name(prop_val).ok_or_else(|| {
                    A2UiExpressError::new(
                        A2UiRejectionCode::InvalidAction,
                        format!("component '{}' has malformed action payload", node.id),
                    )
                })?;
                validate_action_policy(&action_name, &options.issuer, replay_mode, 0, 0)?;
                if let Some(context) = wire_action_context(prop_val) {
                    let mut entries = 0usize;
                    validate_json_value_security(context, options, 0, &mut entries)?;
                    validate_container_expressions(
                        context,
                        data_model,
                        options,
                        &mut budget,
                        replay_mode,
                        0,
                    )?;
                }
                node_eval_props.insert(prop_key.clone(), prop_val.clone());
                continue;
            }

            if is_display_key {
                if !is_expr_node(prop_val) && (prop_val.is_array() || prop_val.is_object()) {
                    validate_container_expressions(
                        prop_val,
                        data_model,
                        options,
                        &mut budget,
                        replay_mode,
                        0,
                    )?;
                }
                let active_val =
                    eval_expr_active(prop_val, data_model, 0, &options.work_limits, &mut budget)?;
                node_eval_props.insert(prop_key.clone(), active_val.clone());

                let active_str = coerce_a2ui_string(Some(&active_val));
                budget.charge_bytes(active_str.len())?;
                if active_str.len() > options.input_limits.max_string_len {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::WorkBudgetExceeded,
                        "evaluated display string exceeds expansion byte budget",
                    ));
                }
                validate_string_security(&active_str, options.input_limits.max_string_len)?;
                node_display.insert(prop_key.clone(), active_str);

                let branch_vals = eval_expr_all_branches(
                    prop_val,
                    data_model,
                    0,
                    &options.work_limits,
                    &mut budget,
                )?;
                let mut branch_strings = Vec::with_capacity(branch_vals.len());
                for bv in &branch_vals {
                    let s = coerce_a2ui_string(Some(bv));
                    budget.charge_bytes(s.len())?;
                    if s.len() > options.input_limits.max_string_len {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::WorkBudgetExceeded,
                            "evaluated branch string exceeds expansion byte budget",
                        ));
                    }
                    validate_string_security(&s, options.input_limits.max_string_len)?;
                    if !branch_strings.iter().any(|existing| existing == &s) {
                        branch_strings.push(s);
                    }
                }
                prop_outcomes.insert((node.id.as_str(), prop_key.as_str()), branch_strings);
            } else if is_expr_node(prop_val) {
                let outcomes =
                    validated_outcomes(prop_val, data_model, options, &mut budget, replay_mode)?;
                let mut eval_val = outcomes
                    .first()
                    .cloned()
                    .unwrap_or_else(|| prop_val.clone());
                if let Some(materialized) = reject_secret_option_labels(
                    node.component.as_str(),
                    prop_key,
                    &outcomes,
                    data_model,
                    options,
                    &mut budget,
                    replay_mode,
                )? {
                    eval_val = materialized;
                }
                node_eval_props.insert(prop_key.clone(), eval_val);
            } else {
                validate_container_expressions(
                    prop_val,
                    data_model,
                    options,
                    &mut budget,
                    replay_mode,
                    0,
                )?;
                let mut eval_val = prop_val.clone();
                if let Some(materialized) = reject_secret_option_labels(
                    node.component.as_str(),
                    prop_key,
                    std::slice::from_ref(prop_val),
                    data_model,
                    options,
                    &mut budget,
                    replay_mode,
                )? {
                    eval_val = materialized;
                }
                node_eval_props.insert(prop_key.clone(), eval_val);
            }
        }

        for title_key in DISPLAY_TEXT_PROP_KEYS {
            if let Some(outcomes) = prop_outcomes.get(&(node.id.as_str(), title_key)) {
                for candidate in outcomes {
                    if is_forbidden_title(candidate) {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::AuthorityMimicry,
                            "evaluated component display mimics host authority chrome",
                        ));
                    }
                }
            }
        }

        if node.component == "Button" {
            for btn_key in DISPLAY_TEXT_PROP_KEYS {
                if let Some(outcomes) = prop_outcomes.get(&(node.id.as_str(), btn_key)) {
                    for candidate in outcomes {
                        if is_forbidden_approval_copy(candidate) {
                            return Err(A2UiExpressError::new(
                                A2UiRejectionCode::AuthorityMimicry,
                                format!(
                                    "evaluated button {btn_key} '{candidate}' mimics approval copy"
                                ),
                            ));
                        }
                    }
                }
            }
        }

        if matches!(
            node.component.as_str(),
            "TextField" | "CheckBox" | "Slider" | "ChoicePicker" | "DateTimeInput"
        ) {
            if let Some(variants) = prop_outcomes.get(&(node.id.as_str(), "variant")) {
                for v in variants {
                    if matches!(normalize_policy_text(v).as_str(), "password" | "obscured") {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::SecretFieldForbidden,
                            "obscured/password input fields are forbidden in A2UI surfaces",
                        ));
                    }
                }
            }
            for key in ["label", "placeholder", "name", "hint"] {
                if let Some(outcomes) = prop_outcomes.get(&(node.id.as_str(), key)) {
                    for candidate in outcomes {
                        if is_secret_field_hint(candidate) {
                            return Err(A2UiExpressError::new(
                                A2UiRejectionCode::SecretFieldForbidden,
                                format!(
                                    "evaluated input field '{key}' requests secret credentials"
                                ),
                            ));
                        }
                    }
                }
            }
            if let Some(type_prop) = node.props.get("type") {
                let type_outcomes =
                    validated_outcomes(type_prop, data_model, options, &mut budget, replay_mode)?;
                for outcome in &type_outcomes {
                    if let Some(kind) = outcome.as_str()
                        && matches!(
                            normalize_policy_text(kind).as_str(),
                            "password" | "obscured"
                        )
                    {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::SecretFieldForbidden,
                            "obscured/password input fields are forbidden in A2UI surfaces",
                        ));
                    }
                }
            }
            if let Some(val_prop) = node.props.get("value")
                && let Some(ptr) = extract_path_pointer(val_prop)
                && is_secret_field_hint(ptr)
            {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::SecretFieldForbidden,
                    "input binding path targets secret credential field",
                ));
            }
        }

        if matches!(node.component.as_str(), "Image" | "Video" | "AudioPlayer")
            && let Some(raw_url) = node.props.get("url")
        {
            validate_media_url_prop(raw_url, data_model, options.input_limits.max_string_len)?;
        }

        evaluated_props.insert(node.id.clone(), node_eval_props);
        if !node_display.is_empty() {
            evaluated_display.insert(node.id.clone(), node_display);
        }
    }

    let mut summaries: HashMap<&str, NodeTextSummary> = HashMap::new();
    let ctx = SubtreeEvalCtx {
        by_id: &by_id,
        prop_outcomes: &prop_outcomes,
        max_depth: options.work_limits.max_nesting_depth,
    };

    for node in components {
        if node.child_ids().is_empty() {
            continue;
        }
        compute_node_text_summary_owned(node.id.as_str(), &ctx, &mut summaries, &mut budget, 0)?;
        let summary = summaries.get(node.id.as_str()).cloned().unwrap_or_default();
        for variant in summary
            .tight_variants
            .iter()
            .chain(summary.spaced_variants.iter())
            .chain(summary.leaf_texts.iter())
        {
            if is_forbidden_title(variant) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::AuthorityMimicry,
                    "combined evaluated component text mimics host authority chrome",
                ));
            }
        }
        if node.component == "Button" {
            for txt in &summary.leaf_texts {
                if is_forbidden_approval_substring(txt) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::AuthorityMimicry,
                        format!("combined evaluated button text '{txt}' mimics approval copy"),
                    ));
                }
            }
            for txt in summary
                .tight_variants
                .iter()
                .chain(summary.spaced_variants.iter())
            {
                if is_forbidden_approval_copy(txt) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::AuthorityMimicry,
                        format!("combined evaluated button text '{txt}' mimics approval copy"),
                    ));
                }
            }
        }
    }

    Ok(SurfaceEvaluationOutput {
        evaluated_props,
        evaluated_display,
    })
}

fn check_graph_cycles_and_depth<'a>(
    id: &'a str,
    by_id: &HashMap<&'a str, &'a A2UiWireComponent>,
    depth: usize,
    max_depth: usize,
    visiting: &mut HashSet<&'a str>,
    heights: &mut HashMap<&'a str, usize>,
    budget: &mut WorkBudget,
) -> Result<usize, A2UiExpressError> {
    budget.visit_graph()?;
    if visiting.contains(id) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::CycleDetected,
            format!("cycle detected at component '{id}'"),
        ));
    }
    if let Some(&cached_height) = heights.get(id) {
        if depth.saturating_add(cached_height) > max_depth {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::DepthLimitExceeded,
                format!("component tree depth exceeds maximum {max_depth}"),
            ));
        }
        return Ok(cached_height);
    }
    if depth > max_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            format!("component tree depth exceeds maximum {max_depth}"),
        ));
    }
    let Some(node) = by_id.get(id) else {
        return Ok(0);
    };
    visiting.insert(id);
    let mut max_height = 0usize;
    let mut seen_children: HashSet<&str> = HashSet::new();
    for child_id in node.child_ids() {
        if !seen_children.insert(child_id) {
            continue;
        }
        let child_height = check_graph_cycles_and_depth(
            child_id,
            by_id,
            depth + 1,
            max_depth,
            visiting,
            heights,
            budget,
        )?;
        max_height = max_height.max(child_height + 1);
    }
    visiting.remove(id);
    heights.insert(id, max_height);
    Ok(max_height)
}

struct SubtreeEvalCtx<'a> {
    by_id: &'a HashMap<&'a str, &'a A2UiWireComponent>,
    prop_outcomes: &'a HashMap<(&'a str, &'a str), Vec<String>>,
    max_depth: usize,
}

fn combine_variant_sets(
    left: &[String],
    right: &[String],
    separator: &str,
    budget: &mut WorkBudget,
) -> Result<Vec<String>, A2UiExpressError> {
    if right.is_empty() {
        return Ok(left.to_vec());
    }
    if left.is_empty() {
        return Ok(right.to_vec());
    }
    if left.len().saturating_mul(right.len()) > budget.max_branch_combinations {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::WorkBudgetExceeded,
            "component branch text combinations exceed work budget",
        ));
    }
    let mut out = Vec::with_capacity(left.len() * right.len());
    let mut seen: HashSet<String> = HashSet::new();
    for lhs in left {
        for rhs in right {
            budget.step_eval()?;
            let needs_sep = !separator.is_empty() && !lhs.is_empty() && !rhs.is_empty();
            let combined_len = lhs
                .len()
                .saturating_add(rhs.len())
                .saturating_add(if needs_sep { separator.len() } else { 0 });
            budget.charge_bytes(combined_len)?;
            let mut combined = String::with_capacity(combined_len);
            combined.push_str(lhs);
            if needs_sep {
                combined.push_str(separator);
            }
            combined.push_str(rhs);
            if seen.insert(combined.clone()) {
                if out.len() >= budget.max_branch_combinations {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::WorkBudgetExceeded,
                        "distinct combined text variants exceed work budget",
                    ));
                }
                out.push(combined);
            }
        }
    }
    Ok(out)
}

fn push_unique_leaf(
    target: &mut Vec<String>,
    seen: &mut HashSet<String>,
    value: &str,
    budget: &mut WorkBudget,
) -> Result<(), A2UiExpressError> {
    if seen.contains(value) {
        return Ok(());
    }
    if target.len() >= budget.max_branch_combinations {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::WorkBudgetExceeded,
            "collected subtree text count exceeds work budget",
        ));
    }
    budget.charge_bytes(value.len())?;
    let owned = value.to_string();
    seen.insert(owned.clone());
    target.push(owned);
    Ok(())
}

fn compute_node_text_summary_owned<'a>(
    id: &'a str,
    ctx: &SubtreeEvalCtx<'a>,
    memo: &mut HashMap<&'a str, NodeTextSummary>,
    budget: &mut WorkBudget,
    depth: usize,
) -> Result<(), A2UiExpressError> {
    budget.visit_graph()?;
    if memo.contains_key(id) {
        return Ok(());
    }
    if depth > ctx.max_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "component subtree depth exceeds maximum limit",
        ));
    }
    let Some(node) = ctx.by_id.get(id) else {
        memo.insert(id, NodeTextSummary::default());
        return Ok(());
    };

    let mut tight_variants: Vec<String> = Vec::new();
    let mut spaced_variants: Vec<String> = Vec::new();
    let mut leaf_texts: Vec<String> = Vec::new();
    let mut leaf_seen: HashSet<String> = HashSet::new();

    let mut own_variants: Vec<String> = Vec::new();
    for key in DISPLAY_TEXT_PROP_KEYS {
        if let Some(candidates) = ctx.prop_outcomes.get(&(id, key)) {
            for item in candidates {
                push_unique_leaf(&mut leaf_texts, &mut leaf_seen, item, budget)?;
                if !own_variants.contains(item) {
                    if own_variants.len() >= budget.max_branch_combinations {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::WorkBudgetExceeded,
                            "component own text variants exceed work budget",
                        ));
                    }
                    own_variants.push(item.clone());
                }
            }
        }
    }
    if !own_variants.is_empty() {
        tight_variants = combine_variant_sets(&tight_variants, &own_variants, "", budget)?;
        spaced_variants = combine_variant_sets(&spaced_variants, &own_variants, " ", budget)?;
    }

    for child_id in node.child_ids() {
        compute_node_text_summary_owned(child_id, ctx, memo, budget, depth + 1)?;
        let child_summary = memo.get(child_id).cloned().unwrap_or_default();
        for item in &child_summary.leaf_texts {
            push_unique_leaf(&mut leaf_texts, &mut leaf_seen, item, budget)?;
        }
        tight_variants =
            combine_variant_sets(&tight_variants, &child_summary.tight_variants, "", budget)?;
        spaced_variants = combine_variant_sets(
            &spaced_variants,
            &child_summary.spaced_variants,
            " ",
            budget,
        )?;
    }

    memo.insert(
        id,
        NodeTextSummary {
            tight_variants,
            spaced_variants,
            leaf_texts,
        },
    );
    Ok(())
}

fn reject_unprovable_calls(val: &Value) -> Result<(), A2UiExpressError> {
    match val {
        Value::Array(items) => items.iter().try_for_each(reject_unprovable_calls),
        Value::Object(map) => {
            if map.get("@call").and_then(Value::as_str) == Some("regex") {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'regex' cannot prove deterministic display equivalence in af-protocol",
                ));
            }
            map.values().try_for_each(reject_unprovable_calls)
        }
        _ => Ok(()),
    }
}

fn wire_action_context(action: &Value) -> Option<&Value> {
    let obj = action.as_object()?;
    match obj.get("event") {
        Some(event) => event.as_object()?.get("context"),
        None => obj.get("context"),
    }
}

fn is_expr_node(val: &Value) -> bool {
    val.as_object()
        .is_some_and(|map| map.contains_key("@path") || map.contains_key("@call"))
}

fn validated_outcomes(
    expr: &Value,
    dm: &Value,
    options: &A2UiCompileOptions,
    budget: &mut WorkBudget,
    replay_mode: A2UiReplayMode,
) -> Result<Vec<Value>, A2UiExpressError> {
    let active = match eval_expr_active(expr, dm, 0, &options.work_limits, budget) {
        Ok(val) => val,
        Err(err)
            if replay_mode == A2UiReplayMode::ReadOnlyReplay
                && err.code == A2UiRejectionCode::UnprovableEvaluationEquivalence =>
        {
            return Ok(Vec::new());
        }
        Err(err) => return Err(err),
    };
    let mut outcomes = vec![active];
    match eval_expr_all_branches(expr, dm, 0, &options.work_limits, budget) {
        Ok(branches) => {
            for branch in branches {
                if !outcomes.contains(&branch) {
                    outcomes.push(branch);
                }
            }
        }
        Err(err)
            if replay_mode == A2UiReplayMode::ReadOnlyReplay
                && err.code == A2UiRejectionCode::UnprovableEvaluationEquivalence => {}
        Err(err) => return Err(err),
    }
    for outcome in &outcomes {
        let mut entries = 0usize;
        validate_json_value_security(outcome, options, 0, &mut entries)?;
    }
    Ok(outcomes)
}

fn validate_container_expressions(
    val: &Value,
    dm: &Value,
    options: &A2UiCompileOptions,
    budget: &mut WorkBudget,
    replay_mode: A2UiReplayMode,
    depth: usize,
) -> Result<(), A2UiExpressError> {
    budget.step_eval()?;
    if depth > options.work_limits.max_data_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "expression container nesting depth exceeds maximum limit",
        ));
    }
    match val {
        Value::Array(items) => {
            for item in items {
                validate_container_expressions(item, dm, options, budget, replay_mode, depth + 1)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            reject_forged_trust_keys_in_map(map)?;
            for k in map.keys() {
                reject_unsafe_object_key(k)?;
            }
            if map.contains_key("@path") || map.contains_key("@call") {
                validated_outcomes(val, dm, options, budget, replay_mode)?;
                Ok(())
            } else {
                for v in map.values() {
                    validate_container_expressions(v, dm, options, budget, replay_mode, depth + 1)?;
                }
                Ok(())
            }
        }
        Value::String(s) => validate_string_security(s, options.input_limits.max_string_len),
        _ => Ok(()),
    }
}

fn check_option_label_expr(
    label_expr: &Value,
    dm: &Value,
    options: &A2UiCompileOptions,
    budget: &mut WorkBudget,
    replay_mode: A2UiReplayMode,
) -> Result<Option<String>, A2UiExpressError> {
    let label_outcomes = validated_outcomes(label_expr, dm, options, budget, replay_mode)?;
    let mut active_label = None;
    for outcome in &label_outcomes {
        let coerced = coerce_a2ui_string(Some(outcome));
        budget.charge_bytes(coerced.len())?;
        validate_string_security(&coerced, options.input_limits.max_string_len)?;
        if is_secret_field_hint(&coerced) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::SecretFieldForbidden,
                "evaluated choice option label requests secret credentials",
            ));
        }
        if active_label.is_none() {
            active_label = Some(coerced);
        }
    }
    Ok(active_label)
}

fn reject_secret_option_labels(
    component: &str,
    prop_key: &str,
    outcomes: &[Value],
    dm: &Value,
    options: &A2UiCompileOptions,
    budget: &mut WorkBudget,
    replay_mode: A2UiReplayMode,
) -> Result<Option<Value>, A2UiExpressError> {
    if component != "ChoicePicker" || prop_key != "options" {
        return Ok(None);
    }
    let mut materialized_active: Option<Value> = None;
    for (outcome_idx, outcome) in outcomes.iter().enumerate() {
        let Some(items) = outcome.as_array() else {
            continue;
        };
        let mut materialized_items = (outcome_idx == 0).then(|| Vec::with_capacity(items.len()));
        for item in items {
            let item_outcomes = if is_expr_node(item) {
                validated_outcomes(item, dm, options, budget, replay_mode)?
            } else {
                vec![item.clone()]
            };
            let mut active_item = item_outcomes
                .first()
                .cloned()
                .unwrap_or_else(|| item.clone());
            for (cand_idx, cand) in item_outcomes.iter().enumerate() {
                if let Some(obj) = cand.as_object() {
                    if let Some(label_expr) = obj.get("label") {
                        let mat_label =
                            check_option_label_expr(label_expr, dm, options, budget, replay_mode)?;
                        if outcome_idx == 0
                            && cand_idx == 0
                            && let Some(rendered) = mat_label
                            && let Some(active_obj) = active_item.as_object_mut()
                        {
                            active_obj.insert("label".to_string(), Value::String(rendered));
                        }
                    }
                } else if cand.is_string() {
                    let coerced = coerce_a2ui_string(Some(cand));
                    budget.charge_bytes(coerced.len())?;
                    validate_string_security(&coerced, options.input_limits.max_string_len)?;
                    if is_secret_field_hint(&coerced) {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::SecretFieldForbidden,
                            "evaluated choice option label requests secret credentials",
                        ));
                    }
                }
            }
            if let Some(vec) = materialized_items.as_mut() {
                vec.push(active_item);
            }
        }
        if let Some(vec) = materialized_items {
            materialized_active = Some(Value::Array(vec));
        }
    }
    Ok(materialized_active)
}

fn validate_expr_ast(
    val: &Value,
    expr_depth: usize,
    container_depth: usize,
    limits: &A2UiWorkBudgetLimits,
    budget: &mut WorkBudget,
) -> Result<(), A2UiExpressError> {
    budget.step_eval()?;
    if expr_depth > limits.max_expr_depth || container_depth > limits.max_data_depth * 2 {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "expression nesting depth exceeds maximum limit",
        ));
    }
    match val {
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(()),
        Value::Number(n) => {
            if !n.as_f64().is_some_and(f64::is_finite) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidProps,
                    "non-finite number in expression",
                ));
            }
            Ok(())
        }
        Value::Array(items) => {
            if items.len() > A2UI_MAX_EXPR_ARRAY_LEN {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "array in expression exceeds maximum length",
                ));
            }
            for item in items {
                validate_expr_ast(item, expr_depth, container_depth + 1, limits, budget)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            reject_forged_trust_keys_in_map(map)?;
            for k in map.keys() {
                reject_unsafe_object_key(k)?;
            }
            let has_path = map.contains_key("@path");
            let has_call = map.contains_key("@call");
            if has_path && has_call {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidProps,
                    "expression object cannot contain both '@path' and '@call'",
                ));
            }
            if has_path {
                if map.len() != 1 {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnsafePointer,
                        "@path binding object must contain only '@path'",
                    ));
                }
                let Some(ptr) = map.get("@path").and_then(Value::as_str) else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnsafePointer,
                        "@path value must be a JSON pointer string",
                    ));
                };
                validate_json_pointer(ptr)?;
                return Ok(());
            }
            if has_call {
                if expr_depth >= limits.max_expr_depth {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::DepthLimitExceeded,
                        "@call nesting depth exceeds maximum limit",
                    ));
                }
                for k in map.keys() {
                    if k != "@call" && k != "args" {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidProps,
                            format!("unexpected key '{k}' in @call expression"),
                        ));
                    }
                }
                let Some(func) = map.get("@call").and_then(Value::as_str) else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnregisteredFunction,
                        "@call target must be a function name string",
                    ));
                };
                if !A2UI_ALLOWED_EXPRESSION_FUNCTIONS.contains(&func) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnregisteredFunction,
                        format!("@call function '{func}' is not registered"),
                    ));
                }
                if let Some(args_val) = map.get("args") {
                    let Some(args) = args_val.as_object() else {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidProps,
                            "@call 'args' must be a JSON object",
                        ));
                    };
                    if args.len() > 32 {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::SizeLimitExceeded,
                            "@call 'args' exceeds maximum argument count",
                        ));
                    }
                    if let Some(allowed) = allowed_call_arg_keys(func)
                        && !args.keys().all(|k| allowed.contains(&k.as_str()))
                    {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidProps,
                            format!("unexpected argument key in @call '{func}'"),
                        ));
                    }
                    if func == "formatString"
                        && let Some(template) = args.get("value").and_then(Value::as_str)
                    {
                        let mut scratch = WorkBudget::new(limits);
                        scan_format_string(template, &Value::Null, &Map::new(), &mut scratch)?;
                    }
                    for v in args.values() {
                        validate_expr_ast(v, expr_depth + 1, container_depth + 1, limits, budget)?;
                    }
                }
                return Ok(());
            }
            for v in map.values() {
                validate_expr_ast(v, expr_depth, container_depth + 1, limits, budget)?;
            }
            Ok(())
        }
    }
}

fn eval_expr_active(
    node: &Value,
    dm: &Value,
    depth: usize,
    limits: &A2UiWorkBudgetLimits,
    budget: &mut WorkBudget,
) -> Result<Value, A2UiExpressError> {
    budget.step_eval()?;
    if depth > limits.max_expr_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "expression evaluation depth exceeded",
        ));
    }
    let Some(map) = node.as_object() else {
        return Ok(node.clone());
    };
    if let Some(ptr) = map.get("@path").and_then(Value::as_str) {
        return Ok(resolve_json_pointer(dm, ptr)
            .cloned()
            .unwrap_or(Value::Null));
    }
    let Some(fn_name) = map.get("@call").and_then(Value::as_str) else {
        return Ok(node.clone());
    };

    let empty = Map::new();
    let raw = map.get("args").and_then(Value::as_object).unwrap_or(&empty);
    let next = depth + 1;

    match fn_name {
        "if" => {
            let cond_raw = require_arg(raw, "condition", fn_name)?;
            let then_raw = require_arg(raw, "then", fn_name)?;
            let cond_val = eval_expr_active(cond_raw, dm, next, limits, budget)?;
            let Some(cond) = cond_val.as_bool() else {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'if' condition must evaluate to a boolean",
                ));
            };
            if cond {
                eval_expr_active(then_raw, dm, next, limits, budget)
            } else if let Some(else_raw) = raw.get("else") {
                eval_expr_active(else_raw, dm, next, limits, budget)
            } else {
                Ok(Value::Null)
            }
        }
        "and" | "or" => {
            let items = require_arg(raw, "values", fn_name)?
                .as_array()
                .filter(|a| !a.is_empty())
                .ok_or_else(|| {
                    A2UiExpressError::new(
                        A2UiRejectionCode::UnprovableEvaluationEquivalence,
                        format!("@call '{fn_name}' requires non-empty values array"),
                    )
                })?;
            let mut acc = fn_name == "and";
            for it in items {
                let b = eval_expr_active(it, dm, next, limits, budget)?
                    .as_bool()
                    .ok_or_else(|| {
                        A2UiExpressError::new(
                            A2UiRejectionCode::UnprovableEvaluationEquivalence,
                            format!("@call '{fn_name}' items must evaluate to booleans"),
                        )
                    })?;
                acc = if fn_name == "and" { acc && b } else { acc || b };
            }
            Ok(Value::Bool(acc))
        }
        "not" => {
            let v = eval_expr_active(
                require_arg(raw, "value", fn_name)?,
                dm,
                next,
                limits,
                budget,
            )?;
            let b = v.as_bool().ok_or_else(|| {
                A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'not' value must evaluate to a boolean",
                )
            })?;
            Ok(Value::Bool(!b))
        }
        "eq" | "neq" | "gt" | "gte" | "lt" | "lte" => {
            let pair = if raw.len() == 2 {
                raw.get("a")
                    .zip(raw.get("b"))
                    .or_else(|| raw.get("left").zip(raw.get("right")))
            } else {
                None
            };
            let Some((a_r, b_r)) = pair else {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    format!("@call '{fn_name}' requires a/b or left/right arguments"),
                ));
            };
            let av = eval_expr_active(a_r, dm, next, limits, budget)?;
            let bv = eval_expr_active(b_r, dm, next, limits, budget)?;
            eval_comparison(fn_name, &av, &bv)
        }
        "regex" => Err(A2UiExpressError::new(
            A2UiRejectionCode::UnprovableEvaluationEquivalence,
            "@call 'regex' cannot prove deterministic display equivalence in af-protocol",
        )),
        _ => {
            let mut ev = Map::new();
            for (k, v) in raw {
                ev.insert(k.clone(), eval_expr_active(v, dm, next, limits, budget)?);
            }
            eval_eager_function(fn_name, &ev, dm, budget)
        }
    }
}

fn eval_expr_all_branches(
    node: &Value,
    dm: &Value,
    depth: usize,
    limits: &A2UiWorkBudgetLimits,
    budget: &mut WorkBudget,
) -> Result<Vec<Value>, A2UiExpressError> {
    budget.step_eval()?;
    if depth > limits.max_expr_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "branch evaluation depth exceeded",
        ));
    }
    let Some(map) = node.as_object() else {
        return Ok(vec![node.clone()]);
    };
    if let Some(ptr) = map.get("@path").and_then(Value::as_str) {
        return Ok(vec![
            resolve_json_pointer(dm, ptr)
                .cloned()
                .unwrap_or(Value::Null),
        ]);
    }
    let Some(fn_name) = map.get("@call").and_then(Value::as_str) else {
        return Ok(vec![node.clone()]);
    };

    let empty = Map::new();
    let raw = map.get("args").and_then(Value::as_object).unwrap_or(&empty);
    let next = depth + 1;

    match fn_name {
        "if" => {
            let cond_raw = require_arg(raw, "condition", fn_name)?;
            for cond_val in eval_expr_all_branches(cond_raw, dm, next, limits, budget)? {
                if !cond_val.is_boolean() {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnprovableEvaluationEquivalence,
                        "@call 'if' condition must evaluate to a boolean",
                    ));
                }
            }
            let then_raw = require_arg(raw, "then", fn_name)?;
            let mut out = eval_expr_all_branches(then_raw, dm, next, limits, budget)?;
            if let Some(else_raw) = raw.get("else") {
                for v in eval_expr_all_branches(else_raw, dm, next, limits, budget)? {
                    push_unique_value(&mut out, v, budget.max_branch_combinations)?;
                }
            } else {
                push_unique_value(&mut out, Value::Null, budget.max_branch_combinations)?;
            }
            Ok(out)
        }
        "pluralize" => {
            let active = eval_expr_active(node, dm, depth, limits, budget)?;
            let mut out = vec![active];
            let count_val = eval_expr_active(
                require_arg(raw, "count", fn_name)?,
                dm,
                next,
                limits,
                budget,
            )?;
            let cnt = to_num(&count_val).ok_or_else(|| {
                A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'pluralize' requires numeric count",
                )
            })?;
            for branch_key in ["zero", "one", "other"] {
                if let Some(branch_expr) = raw.get(branch_key) {
                    for bv in eval_expr_all_branches(branch_expr, dm, next, limits, budget)? {
                        let Some(tpl) = bv.as_str() else {
                            return Err(A2UiExpressError::new(
                                A2UiRejectionCode::UnprovableEvaluationEquivalence,
                                "@call 'pluralize' branches must evaluate to strings",
                            ));
                        };
                        let rendered = tpl.replace("{count}", &canonical_number_string(cnt));
                        if rendered.chars().count() > A2UI_MAX_FMT_CHARS {
                            return Err(A2UiExpressError::new(
                                A2UiRejectionCode::WorkBudgetExceeded,
                                "@call 'pluralize' output exceeds 4096 char limit",
                            ));
                        }
                        push_unique_value(
                            &mut out,
                            Value::String(rendered),
                            budget.max_branch_combinations,
                        )?;
                    }
                }
            }
            Ok(out)
        }
        "formatString" | "upper" | "lower" | "trim" | "formatNumber" | "formatCurrency"
        | "formatDate" => {
            let mut arg_envs: Vec<Map<String, Value>> = vec![Map::new()];
            for (k, v) in raw {
                let branch_vals = eval_expr_all_branches(v, dm, next, limits, budget)?;
                if arg_envs.len().saturating_mul(branch_vals.len()) > budget.max_branch_combinations
                {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::WorkBudgetExceeded,
                        "@call branch cartesian product exceeds work budget",
                    ));
                }
                let mut next_envs = Vec::with_capacity(arg_envs.len() * branch_vals.len());
                for env in &arg_envs {
                    for bv in &branch_vals {
                        budget.step_eval()?;
                        let mut cloned = env.clone();
                        cloned.insert(k.clone(), bv.clone());
                        next_envs.push(cloned);
                    }
                }
                arg_envs = next_envs;
            }
            let mut out = Vec::with_capacity(arg_envs.len());
            for env in &arg_envs {
                let res = eval_eager_function(fn_name, env, dm, budget)?;
                push_unique_value(&mut out, res, budget.max_branch_combinations)?;
            }
            Ok(out)
        }
        _ => Ok(vec![eval_expr_active(node, dm, depth, limits, budget)?]),
    }
}

fn push_unique_value(
    out: &mut Vec<Value>,
    val: Value,
    max_len: usize,
) -> Result<(), A2UiExpressError> {
    if out.iter().any(|existing| existing == &val) {
        return Ok(());
    }
    if out.len() >= max_len {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::WorkBudgetExceeded,
            "distinct expression branch outcomes exceed work budget",
        ));
    }
    out.push(val);
    Ok(())
}

fn require_arg<'a>(
    raw: &'a Map<String, Value>,
    key: &str,
    fn_name: &str,
) -> Result<&'a Value, A2UiExpressError> {
    raw.get(key).ok_or_else(|| {
        A2UiExpressError::new(
            A2UiRejectionCode::UnprovableEvaluationEquivalence,
            format!("@call '{fn_name}' missing required argument '{key}'"),
        )
    })
}

fn eval_comparison(fn_name: &str, av: &Value, bv: &Value) -> Result<Value, A2UiExpressError> {
    if fn_name == "eq" || fn_name == "neq" {
        let same = canonicalize_json_for_eq(av) == canonicalize_json_for_eq(bv);
        return Ok(Value::Bool(if fn_name == "eq" { same } else { !same }));
    }
    let an = to_num(av).ok_or_else(|| {
        A2UiExpressError::new(
            A2UiRejectionCode::UnprovableEvaluationEquivalence,
            format!("@call '{fn_name}' left operand must be numeric"),
        )
    })?;
    let bn = to_num(bv).ok_or_else(|| {
        A2UiExpressError::new(
            A2UiRejectionCode::UnprovableEvaluationEquivalence,
            format!("@call '{fn_name}' right operand must be numeric"),
        )
    })?;
    Ok(Value::Bool(match fn_name {
        "gt" => an > bn,
        "gte" => an >= bn,
        "lt" => an < bn,
        _ => an <= bn,
    }))
}

fn eval_eager_function(
    fn_name: &str,
    ev: &Map<String, Value>,
    dm: &Value,
    budget: &mut WorkBudget,
) -> Result<Value, A2UiExpressError> {
    match fn_name {
        "formatString" => {
            let tpl = coerce_a2ui_string(Some(require_arg(ev, "value", fn_name)?));
            let rendered = scan_format_string(&tpl, dm, ev, budget)?;
            Ok(Value::String(rendered))
        }
        "upper" | "lower" | "trim" => {
            let s = coerce_a2ui_string(Some(require_arg(ev, "value", fn_name)?));
            if s.chars().count() > A2UI_MAX_FMT_CHARS {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::WorkBudgetExceeded,
                    format!("@call '{fn_name}' input exceeds 4096 char limit"),
                ));
            }
            let out = match fn_name {
                "upper" => s.to_uppercase(),
                "lower" => s.to_lowercase(),
                _ => s.trim().to_string(),
            };
            budget.charge_bytes(out.len())?;
            Ok(Value::String(out))
        }
        "pluralize" => {
            let cnt = to_num(require_arg(ev, "count", fn_name)?).ok_or_else(|| {
                A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'pluralize' count must be numeric",
                )
            })?;
            let opt_str = |k: &str| -> Result<Option<&str>, A2UiExpressError> {
                match ev.get(k) {
                    None => Ok(None),
                    Some(v) => v.as_str().map(Some).ok_or_else(|| {
                        A2UiExpressError::new(
                            A2UiRejectionCode::UnprovableEvaluationEquivalence,
                            format!("@call 'pluralize' argument '{k}' must be a string"),
                        )
                    }),
                }
            };
            let other = opt_str("other")?.ok_or_else(|| {
                A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'pluralize' requires 'other' string argument",
                )
            })?;
            let zero = opt_str("zero")?;
            let one = opt_str("one")?;
            let sel = if cnt == 0.0 {
                zero.unwrap_or(other)
            } else if cnt == 1.0 {
                one.unwrap_or(other)
            } else {
                other
            };
            let out = sel.replace("{count}", &canonical_number_string(cnt));
            if out.chars().count() > A2UI_MAX_FMT_CHARS {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::WorkBudgetExceeded,
                    "@call 'pluralize' output exceeds 4096 char limit",
                ));
            }
            budget.charge_bytes(out.len())?;
            Ok(Value::String(out))
        }
        "formatNumber" | "formatCurrency" => {
            let num = to_num(require_arg(ev, "value", fn_name)?).ok_or_else(|| {
                A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    format!("@call '{fn_name}' value must be numeric"),
                )
            })?;
            if num.abs() > 1e15 {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::WorkBudgetExceeded,
                    format!("@call '{fn_name}' value exceeds magnitude limit"),
                ));
            }
            let grp = match ev.get("grouping") {
                None => true,
                Some(v) => v.as_bool().ok_or_else(|| {
                    A2UiExpressError::new(
                        A2UiRejectionCode::UnprovableEvaluationEquivalence,
                        "@call 'grouping' must be boolean",
                    )
                })?,
            };
            if fn_name == "formatNumber" {
                let dec = opt_uint_arg(ev, "decimals", 10)?;
                let out = format_decimal(num, dec, grp);
                budget.charge_bytes(out.len())?;
                return Ok(Value::String(out));
            }
            let code = require_arg(ev, "currency", fn_name)?
                .as_str()
                .ok_or_else(|| {
                    A2UiExpressError::new(
                        A2UiRejectionCode::UnprovableEvaluationEquivalence,
                        "@call 'formatCurrency' requires 3-letter currency string",
                    )
                })?;
            if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'formatCurrency' requires 3-letter uppercase ISO currency",
                ));
            }
            let def_d = if matches!(code, "KRW" | "JPY") { 0 } else { 2 };
            let dec = opt_uint_arg(ev, "decimals", 6)?.unwrap_or(def_d);
            let fmt = format_decimal(num, Some(dec), grp);
            let pre = match code {
                "USD" => "$".to_string(),
                "KRW" => "₩".to_string(),
                "EUR" => "€".to_string(),
                "GBP" => "£".to_string(),
                "JPY" => "¥".to_string(),
                _ => format!("{code} "),
            };
            let out = if let Some(rest) = fmt.strip_prefix('-') {
                format!("-{pre}{rest}")
            } else {
                format!("{pre}{fmt}")
            };
            budget.charge_bytes(out.len())?;
            Ok(Value::String(out))
        }
        "formatDate" => {
            let dt = parse_utc_date_parts(require_arg(ev, "value", fn_name)?).ok_or_else(|| {
                A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'formatDate' requires valid ISO date string or UTC epoch ms",
                )
            })?;
            let fmt = match ev.get("format") {
                None => "yyyy-MM-dd",
                Some(v) => v.as_str().ok_or_else(|| {
                    A2UiExpressError::new(
                        A2UiRejectionCode::UnprovableEvaluationEquivalence,
                        "@call 'formatDate' format must be a string",
                    )
                })?,
            };
            if fmt.chars().count() > 64 {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::WorkBudgetExceeded,
                    "@call 'formatDate' format exceeds 64 chars",
                ));
            }
            let out = format_utc_date_parts(dt, fmt);
            budget.charge_bytes(out.len())?;
            Ok(Value::String(out))
        }
        "required" => {
            let v = require_arg(ev, "value", fn_name)?;
            Ok(Value::Bool(match v {
                Value::Null => false,
                Value::String(s) => !s.trim().is_empty(),
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
                Value::Array(a) => !a.is_empty(),
                Value::Object(o) => !o.is_empty(),
            }))
        }
        "length" => {
            let v = require_arg(ev, "value", fn_name)?;
            let min = opt_uint_arg(ev, "min", usize::MAX)?;
            let max = opt_uint_arg(ev, "max", usize::MAX)?;
            if (min.is_none() && max.is_none())
                || matches!((min, max), (Some(lo), Some(hi)) if lo > hi)
            {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'length' requires valid min/max bounds",
                ));
            }
            let len = match v {
                Value::Null => 0,
                Value::String(s) => s.chars().count(),
                Value::Array(a) => a.len(),
                _ => {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnprovableEvaluationEquivalence,
                        "@call 'length' value must be string, array, or null",
                    ));
                }
            };
            Ok(Value::Bool(
                min.is_none_or(|lo| len >= lo) && max.is_none_or(|hi| len <= hi),
            ))
        }
        "email" => {
            let raw_s = coerce_a2ui_string(Some(require_arg(ev, "value", fn_name)?));
            if raw_s.chars().count() > A2UI_MAX_FMT_CHARS {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::WorkBudgetExceeded,
                    "@call 'email' input exceeds 4096 chars",
                ));
            }
            Ok(Value::Bool(is_valid_email(raw_s.trim())))
        }
        "numeric" => {
            let v = require_arg(ev, "value", fn_name)?;
            let min = opt_f64_arg(ev, "min")?;
            let max = opt_f64_arg(ev, "max")?;
            if matches!((min, max), (Some(lo), Some(hi)) if lo > hi) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "@call 'numeric' requires min <= max",
                ));
            }
            let integer = match ev.get("integer") {
                None => false,
                Some(b) => b.as_bool().ok_or_else(|| {
                    A2UiExpressError::new(
                        A2UiRejectionCode::UnprovableEvaluationEquivalence,
                        "@call 'numeric' integer must be boolean",
                    )
                })?,
            };
            let Some(num) = to_num(v) else {
                return Ok(Value::Bool(false));
            };
            let ok = min.is_none_or(|lo| num >= lo)
                && max.is_none_or(|hi| num <= hi)
                && (!integer || num.fract() == 0.0);
            Ok(Value::Bool(ok))
        }
        _ => Err(A2UiExpressError::new(
            A2UiRejectionCode::UnregisteredFunction,
            format!("@call function '{fn_name}' is not registered"),
        )),
    }
}

fn scan_format_string(
    tpl: &str,
    dm: &Value,
    ev_args: &Map<String, Value>,
    budget: &mut WorkBudget,
) -> Result<String, A2UiExpressError> {
    if tpl.chars().count() > A2UI_MAX_FMT_CHARS {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::WorkBudgetExceeded,
            "formatString template exceeds 4096 char limit",
        ));
    }
    let bytes = tpl.as_bytes();
    let mut i = 0usize;
    let mut placeholder_count = 0usize;
    let mut out = String::with_capacity(tpl.len().min(A2UI_MAX_FMT_CHARS));
    let mut out_chars = 0usize;

    while i < bytes.len() {
        if i + 2 < bytes.len() && bytes[i] == b'\\' && bytes[i + 1] == b'$' && bytes[i + 2] == b'{'
        {
            push_fmt_piece(&mut out, &mut out_chars, "${", budget)?;
            i += 3;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'$' && bytes[i + 1] == b'{' {
            let expr_start = i + 2;
            let Some(rel_end) = tpl[expr_start..].find('}') else {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "unclosed '${' placeholder in formatString",
                ));
            };
            let expr = tpl[expr_start..expr_start + rel_end].trim();
            placeholder_count += 1;
            if placeholder_count > A2UI_MAX_FMT_PLACEHOLDERS {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::WorkBudgetExceeded,
                    "formatString placeholder count exceeds 64",
                ));
            }
            if expr.is_empty() {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    "empty '${}' placeholder in formatString",
                ));
            }
            let replacement = if expr.starts_with('/') {
                validate_json_pointer(expr)?;
                coerce_a2ui_string(resolve_json_pointer(dm, expr))
            } else if is_fmt_named_ident(expr) {
                reject_unsafe_object_key(expr)?;
                if expr != "value" {
                    coerce_a2ui_string(ev_args.get(expr))
                } else {
                    String::new()
                }
            } else {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnprovableEvaluationEquivalence,
                    format!("invalid formatString placeholder '{expr}'"),
                ));
            };
            push_fmt_piece(&mut out, &mut out_chars, &replacement, budget)?;
            i = expr_start + rel_end + 1;
            continue;
        }
        let ch = tpl[i..].chars().next().expect("valid utf-8 boundary");
        let ch_len = ch.len_utf8();
        push_fmt_piece(&mut out, &mut out_chars, &tpl[i..i + ch_len], budget)?;
        i += ch_len;
    }
    Ok(out)
}

fn push_fmt_piece(
    out: &mut String,
    out_chars: &mut usize,
    piece: &str,
    budget: &mut WorkBudget,
) -> Result<(), A2UiExpressError> {
    let added_chars = piece.chars().count();
    *out_chars = out_chars.saturating_add(added_chars);
    if *out_chars > A2UI_MAX_FMT_CHARS {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::WorkBudgetExceeded,
            "formatString expanded output exceeds 4096 char limit",
        ));
    }
    budget.charge_bytes(piece.len())?;
    out.push_str(piece);
    Ok(())
}

fn is_fmt_named_ident(expr: &str) -> bool {
    let mut bytes = expr.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn canonical_number_string(n: f64) -> String {
    if !n.is_finite() {
        String::new()
    } else if n == 0.0 {
        "0".to_string()
    } else if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

pub fn coerce_a2ui_string(val: Option<&Value>) -> String {
    match val {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "true" } else { "false" }.to_string(),
        Some(Value::Number(n)) if n.is_f64() => canonical_number_string(n.as_f64().unwrap_or(0.0)),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => serde_json::to_string(&canonicalize_json_for_eq(other)).unwrap_or_default(),
    }
}

fn canonicalize_json_for_eq(v: &Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => match n.as_f64().filter(|x| x.is_finite()) {
            None => Value::Null,
            Some(0.0) => Value::Number(Number::from(0)),
            Some(f) if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => {
                Value::Number(Number::from(f as i64))
            }
            _ => v.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(canonicalize_json_for_eq).collect()),
        Value::Object(m) => {
            let mut sorted: BTreeMap<String, Value> = BTreeMap::new();
            for (k, val) in m {
                sorted.insert(k.clone(), canonicalize_json_for_eq(val));
            }
            Value::Object(sorted.into_iter().collect())
        }
        _ => v.clone(),
    }
}

fn to_num(v: &Value) -> Option<f64> {
    let f = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim();
            if !is_decimal_literal(t) {
                return None;
            }
            t.parse::<f64>().ok()
        }
        _ => None,
    }?;
    f.is_finite().then_some(if f == 0.0 { 0.0 } else { f })
}

fn is_decimal_literal(t: &str) -> bool {
    let b = t.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let int_start = i;
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    let int_digits = i - int_start;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let frac_start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == frac_start {
            return false;
        }
    } else if int_digits == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp_start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }
    i == b.len()
}

fn ascii_digits<T: std::str::FromStr>(part: Option<&str>) -> Option<T> {
    let text = part?;
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn opt_uint_arg(
    m: &Map<String, Value>,
    k: &str,
    max: usize,
) -> Result<Option<usize>, A2UiExpressError> {
    let Some(v) = m.get(k) else {
        return Ok(None);
    };
    let ok = |f: f64| f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f < 9_007_199_254_740_992.0;
    let parsed = v
        .as_f64()
        .filter(|&f| ok(f))
        .map(|f| f as usize)
        .filter(|&n| n <= max)
        .ok_or_else(|| {
            A2UiExpressError::new(
                A2UiRejectionCode::UnprovableEvaluationEquivalence,
                format!("invalid integer argument '{k}'"),
            )
        })?;
    Ok(Some(parsed))
}

fn opt_f64_arg(m: &Map<String, Value>, k: &str) -> Result<Option<f64>, A2UiExpressError> {
    let Some(v) = m.get(k) else {
        return Ok(None);
    };
    let f = v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
        A2UiExpressError::new(
            A2UiRejectionCode::UnprovableEvaluationEquivalence,
            format!("invalid numeric argument '{k}'"),
        )
    })?;
    Ok(Some(f))
}

fn format_decimal(value: f64, dec: Option<usize>, grouping: bool) -> String {
    let (ip, fp) = match dec {
        Some(d) => {
            let s = format!(
                "{:0w$}",
                (value.abs() * 10f64.powi(d as i32) + 0.5).floor() as u128,
                w = d + 1
            );
            (s[..s.len() - d].to_string(), s[s.len() - d..].to_string())
        }
        None => {
            let raw = canonical_number_string(value.abs());
            raw.split_once('.')
                .map_or((raw.clone(), String::new()), |(a, b)| {
                    (a.to_string(), b.to_string())
                })
        }
    };
    let zero = ip.bytes().chain(fp.bytes()).all(|b| b == b'0');
    let mut out = if value < 0.0 && !zero {
        "-".to_string()
    } else {
        String::new()
    };
    for (i, b) in ip.bytes().enumerate() {
        if grouping && i > 0 && (ip.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    if !fp.is_empty() {
        out.push('.');
        out.push_str(&fp);
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct UtcDateParts {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

fn is_valid_civil_date(year: i32, month: u32, day: u32) -> bool {
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    day <= max_day
}

fn utc_parts_from_unix_secs(secs: i64) -> Option<UtcDateParts> {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    if !(1..=9999).contains(&year) {
        return None;
    }
    Some(UtcDateParts {
        year,
        month,
        day,
        hour: rem / 3_600,
        minute: (rem % 3_600) / 60,
        second: rem % 60,
    })
}

fn parse_utc_date_parts(v: &Value) -> Option<UtcDateParts> {
    if let Some(ms) = v.as_f64() {
        if !ms.is_finite() || !(-62_135_596_800_000.0..=253_402_300_799_999.0).contains(&ms) {
            return None;
        }
        let secs = (ms / 1000.0).floor() as i64;
        return utc_parts_from_unix_secs(secs);
    }
    let s = v.as_str()?.trim();
    if s.len() > 64 || s.len() < 10 {
        return None;
    }
    let b = s.as_bytes();
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let year: i32 = ascii_digits(s.get(0..4))?;
    let month: u32 = ascii_digits(s.get(5..7))?;
    let day: u32 = ascii_digits(s.get(8..10))?;
    if !is_valid_civil_date(year, month, day) {
        return None;
    }
    let rest = &s[10..];
    if rest.is_empty() {
        return Some(UtcDateParts {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
        });
    }
    let first = rest.as_bytes()[0];
    if first != b'T' && first != b' ' {
        return None;
    }
    let time_part = &rest[1..];
    if time_part.len() < 5 || time_part.as_bytes()[2] != b':' {
        return None;
    }
    let hour: u32 = ascii_digits(time_part.get(0..2))?;
    let minute: u32 = ascii_digits(time_part.get(3..5))?;
    let mut idx = 5usize;
    let has_seconds = time_part.as_bytes().get(idx) == Some(&b':');
    let second: u32 = if has_seconds {
        let sec: u32 = ascii_digits(time_part.get(idx + 1..idx + 3))?;
        idx += 3;
        sec
    } else {
        0
    };
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    if has_seconds && time_part.as_bytes().get(idx) == Some(&b'.') {
        idx += 1;
        let frac_start = idx;
        while time_part
            .as_bytes()
            .get(idx)
            .is_some_and(u8::is_ascii_digit)
        {
            idx += 1;
        }
        let frac_len = idx - frac_start;
        if frac_len == 0 || frac_len > 9 {
            return None;
        }
    }
    let tz = &time_part[idx..];
    let offset_secs: i64 = if tz.is_empty() || tz.eq_ignore_ascii_case("z") {
        0
    } else if tz.len() == 6 && matches!(tz.as_bytes()[0], b'+' | b'-') && tz.as_bytes()[3] == b':' {
        let th: i64 = ascii_digits(tz.get(1..3))?;
        let tm: i64 = ascii_digits(tz.get(4..6))?;
        if th > 23 || tm > 59 {
            return None;
        }
        let sgn = if tz.starts_with('+') { 1 } else { -1 };
        sgn * (th * 3_600 + tm * 60)
    } else {
        return None;
    };
    let total_secs = days_from_civil(year, month, day) * 86_400
        + i64::from(hour) * 3_600
        + i64::from(minute) * 60
        + i64::from(second)
        - offset_secs;
    utc_parts_from_unix_secs(total_secs)
}

fn format_utc_date_parts(dt: UtcDateParts, fmt: &str) -> String {
    let pat = match fmt {
        "date" | "short" => "yyyy-MM-dd",
        "datetime" | "medium" => "yyyy-MM-dd HH:mm",
        "iso" => "yyyy-MM-ddTHH:mm:ssZ",
        "time" => "HH:mm",
        other => other,
    };
    let mut out = String::with_capacity(pat.len() + 4);
    let mut i = 0usize;
    let bytes = pat.as_bytes();
    while i < bytes.len() {
        if pat[i..].starts_with("yyyy") {
            out.push_str(&format!("{:04}", dt.year));
            i += 4;
        } else if pat[i..].starts_with("MM") {
            out.push_str(&format!("{:02}", dt.month));
            i += 2;
        } else if pat[i..].starts_with("dd") {
            out.push_str(&format!("{:02}", dt.day));
            i += 2;
        } else if pat[i..].starts_with("HH") {
            out.push_str(&format!("{:02}", dt.hour));
            i += 2;
        } else if pat[i..].starts_with("mm") {
            out.push_str(&format!("{:02}", dt.minute));
            i += 2;
        } else if pat[i..].starts_with("ss") {
            out.push_str(&format!("{:02}", dt.second));
            i += 2;
        } else {
            let ch = pat[i..].chars().next().expect("valid utf-8");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn is_valid_email(s: &str) -> bool {
    if s.is_empty() || s.len() > 254 {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if domain.contains('@')
        || local.is_empty()
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
    {
        return false;
    }
    let local_ok = local.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'.' | b'!'
                    | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'/'
                    | b'='
                    | b'?'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'{'
                    | b'|'
                    | b'}'
                    | b'~'
                    | b'-'
            )
    });
    if !local_ok {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for (idx, label) in labels.iter().enumerate() {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
        if idx + 1 == labels.len()
            && (label.len() < 2 || !label.bytes().all(|b| b.is_ascii_alphabetic()))
        {
            return false;
        }
    }
    true
}

fn validate_json_value_security(
    val: &Value,
    options: &A2UiCompileOptions,
    depth: usize,
    entries: &mut usize,
) -> Result<(), A2UiExpressError> {
    if depth > options.work_limits.max_data_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "JSON value nesting depth exceeds maximum limit",
        ));
    }
    *entries += 1;
    if *entries > options.input_limits.max_data_entries * 4 {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "JSON value exceeds maximum node count",
        ));
    }
    match val {
        Value::String(s) => validate_string_security(s, options.input_limits.max_string_len),
        Value::Array(items) => {
            for item in items {
                validate_json_value_security(item, options, depth + 1, entries)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            reject_forged_trust_keys_in_map(map)?;
            for (k, v) in map {
                reject_unsafe_object_key(k)?;
                validate_json_value_security(v, options, depth + 1, entries)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_component_name(
    component: &str,
    profile: A2UiCatalogProfile,
    line: usize,
    column: usize,
) -> Result<(), A2UiExpressError> {
    let err_at = |code: A2UiRejectionCode, msg: String| {
        if line > 0 {
            A2UiExpressError::at(code, msg, line, column)
        } else {
            A2UiExpressError::new(code, msg)
        }
    };
    if is_rejected_catalog_component(component) {
        return Err(err_at(
            A2UiRejectionCode::RejectedCatalogComponent,
            format!("component '{component}' is explicitly rejected by catalog policy"),
        ));
    }
    if is_forbidden_component_name(component) {
        return Err(err_at(
            A2UiRejectionCode::AuthorityMimicry,
            format!("component '{component}' is forbidden authority chrome"),
        ));
    }
    if !profile.allows_component(component) {
        return Err(err_at(
            A2UiRejectionCode::UnknownComponent,
            format!("component '{component}' is not registered in active A2UI catalog"),
        ));
    }
    Ok(())
}

fn strip_actions_in_unknown_subtrees(
    components: &mut [A2UiWireComponent],
    unknown_ids: &mut HashSet<String>,
    dropped_actions: &mut bool,
) {
    let by_id: HashMap<String, Vec<String>> = components
        .iter()
        .map(|node| {
            (
                node.id.clone(),
                node.child_ids().into_iter().map(str::to_string).collect(),
            )
        })
        .collect();
    let mut stack: Vec<String> = unknown_ids.iter().cloned().collect();
    let mut subtree = HashSet::new();
    while let Some(id) = stack.pop() {
        if !subtree.insert(id.clone()) {
            continue;
        }
        if let Some(children) = by_id.get(&id) {
            for cid in children {
                if !subtree.contains(cid) {
                    stack.push(cid.clone());
                }
            }
        }
    }
    for node in components.iter_mut() {
        if !subtree.contains(&node.id) {
            continue;
        }
        if node.props.remove("action").is_some() {
            *dropped_actions = true;
            node.props.remove("enabled");
            unknown_ids.insert(node.id.clone());
        }
        if node.component == "Button" {
            unknown_ids.insert(node.id.clone());
            if !node.child_ids().is_empty() {
                let mut kids = Vec::new();
                if let Some(c) = node.child.take() {
                    kids.push(c);
                }
                kids.append(&mut node.children);
                node.component = "Column".to_string();
                node.children = kids;
                node.props.clear();
            } else {
                let mut text_val: Option<Value> = None;
                let mut texts = Vec::new();
                for k in DISPLAY_TEXT_PROP_KEYS {
                    if let Some(val) = node.props.get(k) {
                        if let Some(s) = val.as_str() {
                            let clean = s.trim().to_string();
                            if !clean.is_empty() && !texts.contains(&clean) {
                                texts.push(clean);
                            }
                        } else if text_val.is_none()
                            && (extract_path_pointer(val).is_some() || is_expr_node(val))
                        {
                            text_val = Some(val.clone());
                        }
                    }
                }
                node.component = "Text".to_string();
                node.props.clear();
                let next_text = if !texts.is_empty() {
                    Value::String(cap_fallback_text(texts.join("\n")))
                } else if let Some(bound) = text_val {
                    bound
                } else {
                    Value::String(String::new())
                };
                node.props.insert("text".to_string(), next_text);
            }
        }
    }
}

pub fn is_allowed_model_reply_action(action: &str) -> bool {
    A2UI_ALLOWED_MODEL_REPLY_ACTIONS.contains(&action.trim())
}

fn validate_action_policy(
    action_name: &str,
    issuer: &A2UiSurfaceIssuer,
    replay_mode: A2UiReplayMode,
    line: usize,
    column: usize,
) -> Result<(), A2UiExpressError> {
    let err_at = |code: A2UiRejectionCode, msg: String| {
        if line > 0 {
            A2UiExpressError::at(code, msg, line, column)
        } else {
            A2UiExpressError::new(code, msg)
        }
    };
    if !is_safe_identifier(action_name) {
        return Err(err_at(
            A2UiRejectionCode::InvalidAction,
            format!("invalid action name '{action_name}'"),
        ));
    }
    if !issuer.is_host_template() {
        if is_privileged_action_name(action_name) {
            return Err(err_at(
                A2UiRejectionCode::PrivilegedActionForbidden,
                format!("untrusted model surface cannot bind privileged action '{action_name}'"),
            ));
        }
        if replay_mode == A2UiReplayMode::Live && !is_allowed_model_reply_action(action_name) {
            return Err(err_at(
                A2UiRejectionCode::PrivilegedActionForbidden,
                format!(
                    "untrusted model surface action '{action_name}' is outside reply-only allowlist"
                ),
            ));
        }
    }
    Ok(())
}

fn extract_wire_action_name(raw: &Value) -> Option<String> {
    if let Some(s) = raw.as_str() {
        if has_unsafe_control_or_bidi(s) || s.chars().any(char::is_control) {
            return None;
        }
        let trimmed = s.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_string());
    }
    let obj = raw.as_object()?;
    let has_event = obj.contains_key("event");
    let has_name = obj.contains_key("name");
    if has_event && has_name {
        return None;
    }
    if has_event {
        if obj.len() != 1 {
            return None;
        }
        let ev = obj.get("event")?.as_object()?;
        for k in ev.keys() {
            if k != "name" && k != "context" {
                return None;
            }
        }
        if let Some(ctx) = ev.get("context")
            && !ctx.is_object()
        {
            return None;
        }
        let raw_name = ev.get("name")?.as_str()?;
        if has_unsafe_control_or_bidi(raw_name) || raw_name.chars().any(char::is_control) {
            return None;
        }
        let name = raw_name.trim();
        return (!name.is_empty()).then(|| name.to_string());
    }
    if has_name {
        for k in obj.keys() {
            if k != "name" && k != "context" {
                return None;
            }
        }
        if let Some(ctx) = obj.get("context")
            && !ctx.is_object()
        {
            return None;
        }
        let raw_name = obj.get("name")?.as_str()?;
        if has_unsafe_control_or_bidi(raw_name) || raw_name.chars().any(char::is_control) {
            return None;
        }
        let name = raw_name.trim();
        return (!name.is_empty()).then(|| name.to_string());
    }
    None
}

fn extract_path_pointer(value: &Value) -> Option<&str> {
    let obj = value.as_object()?;
    if obj.len() != 1 {
        return None;
    }
    obj.get("@path")?.as_str()
}

fn validate_media_url_prop(
    raw: &Value,
    data_model: &Value,
    max_string_len: usize,
) -> Result<(), A2UiExpressError> {
    if let Some(s) = raw.as_str() {
        if s.contains("${") {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafeUrlScheme,
                "template interpolation is forbidden in media URL",
            ));
        }
        return validate_media_url(s, max_string_len);
    }
    if let Some(ptr) = extract_path_pointer(raw) {
        let Some(resolved) = resolve_json_pointer(data_model, ptr) else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafeUrlScheme,
                "media URL @path must resolve to a literal http:// or https:// string in dataModel",
            ));
        };
        let Some(url) = resolved.as_str() else {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafeUrlScheme,
                "media URL @path target must be a string",
            ));
        };
        if url.contains("${") {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafeUrlScheme,
                "template interpolation is forbidden in media URL",
            ));
        }
        return validate_media_url(url, max_string_len);
    }
    Err(A2UiExpressError::new(
        A2UiRejectionCode::UnsafeUrlScheme,
        "media URL must be a literal string or resolved @path, not a @call expression",
    ))
}

pub fn resolve_json_pointer<'a>(data_model: &'a Value, pointer: &str) -> Option<&'a Value> {
    let segments = decode_json_pointer_segments(pointer).ok()?;
    let mut current = data_model;
    for seg in segments {
        match current {
            Value::Object(map) => {
                current = map.get(&seg)?;
            }
            Value::Array(items) => {
                let idx = parse_canonical_array_index(&seg).ok()?;
                current = items.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

fn validate_json_pointer(pointer: &str) -> Result<(), A2UiExpressError> {
    let _ = decode_json_pointer_segments(pointer)?;
    Ok(())
}

fn decode_json_pointer_segments(pointer: &str) -> Result<Vec<String>, A2UiExpressError> {
    if pointer.len() > A2UI_MAX_POINTER_LEN {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "JSON pointer exceeds maximum length",
        ));
    }
    if has_unsafe_control_or_bidi(pointer) || pointer.chars().any(char::is_control) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            "JSON pointer contains unsafe control or bidi characters",
        ));
    }
    if pointer.is_empty() {
        return Ok(Vec::new());
    }
    if !pointer.starts_with('/') {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafePointer,
            "JSON pointer must start with '/'",
        ));
    }
    let bytes = pointer.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'~' {
            if i + 1 >= bytes.len() || (bytes[i + 1] != b'0' && bytes[i + 1] != b'1') {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnsafePointer,
                    "invalid RFC 6901 escape in JSON pointer",
                ));
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    let mut segments = Vec::new();
    for raw in pointer[1..].split('/') {
        let decoded = raw.replace("~1", "/").replace("~0", "~");
        if decoded.is_empty() {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafePointer,
                "empty JSON pointer segment is disallowed",
            ));
        }
        reject_unsafe_object_key(&decoded)?;
        reject_forged_trust_key(&decoded)?;
        segments.push(decoded);
    }
    Ok(segments)
}

fn set_json_pointer_checked(
    data_model: &Value,
    pointer: &str,
    new_value: Value,
) -> Result<Value, A2UiExpressError> {
    let segments = decode_json_pointer_segments(pointer)?;
    if segments.is_empty() {
        if new_value.is_object() {
            return Ok(new_value);
        }
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafePointer,
            "root data model must be a JSON object",
        ));
    }
    set_pointer_segments(data_model, &segments, new_value)
}

fn parse_canonical_array_index(segment: &str) -> Result<usize, A2UiExpressError> {
    if segment.is_empty()
        || (segment.len() > 1 && segment.starts_with('0'))
        || !segment.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafePointer,
            format!("invalid JSON pointer array index '{segment}'"),
        ));
    }
    segment.parse::<usize>().map_err(|_| {
        A2UiExpressError::new(
            A2UiRejectionCode::UnsafePointer,
            format!("JSON pointer array index overflow '{segment}'"),
        )
    })
}

fn set_pointer_segments(
    current: &Value,
    segments: &[String],
    new_value: Value,
) -> Result<Value, A2UiExpressError> {
    let Some((head, tail)) = segments.split_first() else {
        return Ok(new_value);
    };
    match current {
        Value::Array(items) => {
            let idx = parse_canonical_array_index(head)?;
            if idx >= items.len() {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::UnsafePointer,
                    format!("JSON pointer array index {idx} out of bounds"),
                ));
            }
            let mut next_items = items.clone();
            next_items[idx] = if tail.is_empty() {
                new_value
            } else {
                set_pointer_segments(&next_items[idx], tail, new_value)?
            };
            Ok(Value::Array(next_items))
        }
        Value::Object(existing) => {
            let mut map = existing.clone();
            if tail.is_empty() {
                map.insert(head.clone(), new_value);
            } else {
                let next = map
                    .get(head)
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new()));
                map.insert(head.clone(), set_pointer_segments(&next, tail, new_value)?);
            }
            Ok(Value::Object(map))
        }
        Value::Null => {
            let mut map = Map::new();
            if tail.is_empty() {
                map.insert(head.clone(), new_value);
            } else {
                let empty = Value::Object(Map::new());
                map.insert(head.clone(), set_pointer_segments(&empty, tail, new_value)?);
            }
            Ok(Value::Object(map))
        }
        _ => Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafePointer,
            format!("cannot traverse JSON pointer segment '{head}' through scalar value"),
        )),
    }
}

fn canonicalize_value(val: &Value) -> Value {
    match val {
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_value).collect()),
        Value::Object(map) => {
            let mut sorted: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), canonicalize_value(v));
            }
            Value::Object(sorted.into_iter().collect())
        }
        _ => val.clone(),
    }
}

fn is_safe_identifier(id: &str) -> bool {
    if id.is_empty() || id.len() > A2UI_MAX_IDENTIFIER_LEN {
        return false;
    }
    if has_unsafe_control_or_bidi(id) {
        return false;
    }
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '-'))
}

fn is_valid_sha256_hex(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

fn require_safe_string_meta<'a>(
    raw: &'a Value,
    field_name: &str,
) -> Result<&'a str, A2UiExpressError> {
    let Some(s) = raw.as_str() else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            format!("wire metadata '{field_name}' must be a string"),
        ));
    };
    if has_unsafe_control_or_bidi(s) || s.chars().any(char::is_control) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            format!("wire metadata '{field_name}' contains unsafe control or bidi characters"),
        ));
    }
    let trimmed = s.trim();
    if !is_safe_identifier(trimmed) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            format!("invalid '{field_name}' identifier"),
        ));
    }
    Ok(trimmed)
}

fn validate_catalog_id_value(raw: &Value) -> Result<String, A2UiExpressError> {
    let Some(cat) = raw.as_str() else {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "catalogId must be a string",
        ));
    };
    validate_catalog_id_str(cat)
}

fn validate_catalog_id_str(cat: &str) -> Result<String, A2UiExpressError> {
    if has_unsafe_control_or_bidi(cat) || cat.chars().any(char::is_control) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            "catalogId contains unsafe control or bidi characters",
        ));
    }
    let trimmed = cat.trim();
    if trimmed.is_empty() || trimmed.len() > A2UI_MAX_POINTER_LEN {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "invalid catalogId length",
        ));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            "catalogId contains whitespace characters",
        ));
    }
    validate_string_security(trimmed, A2UI_MAX_STRING_LEN)?;
    if is_safe_identifier(trimmed) {
        return Ok(trimmed.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("https://")
        && !rest.is_empty()
        && !rest.starts_with('/')
    {
        return Ok(trimmed.to_string());
    }
    Err(A2UiExpressError::new(
        A2UiRejectionCode::InvalidLegacyRecord,
        "catalogId must be a safe identifier or https:// URI",
    ))
}

fn has_unsafe_control_or_bidi(text: &str) -> bool {
    text.chars().any(|c| {
        (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            || matches!(
                c,
                '\u{061C}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202E}'
                    | '\u{2060}'..='\u{2069}'
                    | '\u{FEFF}'
                    | '\u{E0000}'..='\u{E007F}'
            )
    })
}

fn compose_hangul_jamo(chars: &[char]) -> String {
    let mut out = String::with_capacity(chars.len());
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        let code = ch as u32;
        if (0x1100..=0x1112).contains(&code) && i + 1 < chars.len() {
            let v_code = chars[i + 1] as u32;
            if (0x1161..=0x1175).contains(&v_code) {
                let l_idx = code - 0x1100;
                let v_idx = v_code - 0x1161;
                let mut t_idx = 0u32;
                let mut step = 2usize;
                if i + 2 < chars.len() {
                    let t_code = chars[i + 2] as u32;
                    if (0x11A8..=0x11C2).contains(&t_code) {
                        t_idx = t_code - 0x11A7;
                        step = 3;
                    }
                }
                let syllable = 0xAC00 + (l_idx * 21 + v_idx) * 28 + t_idx;
                if let Some(composed) = char::from_u32(syllable) {
                    out.push(composed);
                    i += step;
                    continue;
                }
            }
        }
        if (0xAC00..=0xD7A3).contains(&code) && (code - 0xAC00) % 28 == 0 && i + 1 < chars.len() {
            let t_code = chars[i + 1] as u32;
            if (0x11A8..=0x11C2).contains(&t_code) {
                let syllable = code + (t_code - 0x11A7);
                if let Some(composed) = char::from_u32(syllable) {
                    out.push(composed);
                    i += 2;
                    continue;
                }
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn is_default_ignorable_or_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{070F}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

fn fold_math_alphanumeric(c: char) -> Option<char> {
    let code = c as u32;
    if (0x1D400..=0x1D6A3).contains(&code) {
        let offset = (code - 0x1D400) % 52;
        return char::from_u32(if offset < 26 {
            'A' as u32 + offset
        } else {
            'a' as u32 + (offset - 26)
        });
    }
    if (0x1D6A8..=0x1D7CB).contains(&code) {
        return None;
    }
    if (0x1D7CE..=0x1D7FF).contains(&code) {
        return char::from_u32('0' as u32 + ((code - 0x1D7CE) % 10));
    }
    match c {
        '\u{2102}' | '\u{212D}' => Some('C'),
        '\u{210A}' => Some('g'),
        '\u{210B}' | '\u{210C}' | '\u{210D}' => Some('H'),
        '\u{210E}' | '\u{210F}' => Some('h'),
        '\u{2110}' | '\u{2111}' => Some('I'),
        '\u{2112}' => Some('L'),
        '\u{2113}' => Some('l'),
        '\u{2115}' => Some('N'),
        '\u{2119}' => Some('P'),
        '\u{211A}' => Some('Q'),
        '\u{211B}' | '\u{211C}' | '\u{211D}' => Some('R'),
        '\u{2124}' | '\u{2128}' => Some('Z'),
        '\u{212A}' => Some('K'),
        '\u{212B}' => Some('A'),
        '\u{212C}' => Some('B'),
        '\u{212F}' | '\u{2147}' => Some('e'),
        '\u{2130}' => Some('E'),
        '\u{2131}' => Some('F'),
        '\u{2133}' => Some('M'),
        '\u{2134}' => Some('o'),
        '\u{2139}' | '\u{2148}' => Some('i'),
        '\u{2145}' => Some('D'),
        '\u{2146}' => Some('d'),
        '\u{2149}' => Some('j'),
        _ => None,
    }
}

fn fold_fullwidth_and_compose_hangul(text: &str) -> String {
    let filtered: Vec<char> = text
        .chars()
        .filter_map(|c| {
            if is_default_ignorable_or_invisible(c) || (c.is_control() && !c.is_whitespace()) {
                return None;
            }
            if matches!(
                c,
                '\u{00A0}' | '\u{1680}' | '\u{2000}'
                    ..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
            ) {
                return Some(' ');
            }
            if ('\u{FF01}'..='\u{FF5E}').contains(&c) {
                return char::from_u32(c as u32 - 0xFEE0);
            }
            if let Some(folded) = fold_math_alphanumeric(c) {
                return Some(folded);
            }
            Some(c)
        })
        .collect();
    compose_hangul_jamo(&filtered)
}

fn normalize_policy_text(text: &str) -> String {
    fold_fullwidth_and_compose_hangul(text)
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn find_inline_event_handler(lowered: &str) -> Option<&'static str> {
    let bytes = lowered.as_bytes();
    for attr in INLINE_EVENT_HANDLER_ATTRS {
        let mut start = 0usize;
        while let Some(rel) = lowered[start..].find(attr) {
            let pos = start + rel;
            let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
            let after = pos + attr.len();
            if before_ok && after < bytes.len() {
                let tail = lowered[after..].trim_start_matches(|c: char| c.is_ascii_whitespace());
                if tail.starts_with('=') {
                    return Some(attr);
                }
            }
            start = pos + attr.len();
        }
    }
    None
}

fn validate_string_security(s: &str, max_string_len: usize) -> Result<(), A2UiExpressError> {
    if s.len() > max_string_len {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "string value exceeds maximum allowed length",
        ));
    }
    if has_unsafe_control_or_bidi(s) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            "string contains unsafe control or bidi override characters",
        ));
    }
    let lowered = s.to_ascii_lowercase();
    let compact: String = lowered.chars().filter(|c| !c.is_whitespace()).collect();
    for pat in SCRIPT_INJECTION_PATTERNS {
        if lowered.contains(pat) || compact.contains(pat) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::ScriptInjectionRejected,
                format!("string contains forbidden script or protocol payload '{pat}'"),
            ));
        }
    }
    if let Some(attr) = find_inline_event_handler(&lowered) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::ScriptInjectionRejected,
            format!("string contains forbidden script or protocol payload '{attr}='"),
        ));
    }
    Ok(())
}

fn validate_media_url(url: &str, max_string_len: usize) -> Result<(), A2UiExpressError> {
    validate_string_security(url, max_string_len)?;
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let lowered = trimmed.to_ascii_lowercase();
    if lowered.starts_with("https://") || lowered.starts_with("http://") {
        return Ok(());
    }
    Err(A2UiExpressError::new(
        A2UiRejectionCode::UnsafeUrlScheme,
        "media URL must use http:// or https:// scheme",
    ))
}

fn reject_unsafe_object_key(key: &str) -> Result<(), A2UiExpressError> {
    if has_unsafe_control_or_bidi(key) || key.chars().any(char::is_control) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            "object key contains unsafe control or bidi characters",
        ));
    }
    if UNSAFE_POINTER_SEGMENTS.contains(&key) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafePointer,
            format!("unsafe object key '{key}' is forbidden"),
        ));
    }
    Ok(())
}

pub fn is_forbidden_trust_field_key(key: &str) -> bool {
    let normalized = key.trim().to_ascii_lowercase();
    FORBIDDEN_TRUST_FIELD_KEYS.contains(&normalized.as_str())
}

fn reject_forged_trust_key(key: &str) -> Result<(), A2UiExpressError> {
    if is_forbidden_trust_field_key(key) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::ForgedTrustField,
            format!(
                "payload trust field '{key}' is forbidden; trust is derived solely from host issuance and server approval records"
            ),
        ));
    }
    Ok(())
}

fn reject_forged_trust_keys_in_map(map: &Map<String, Value>) -> Result<(), A2UiExpressError> {
    for key in map.keys() {
        reject_forged_trust_key(key)?;
    }
    Ok(())
}

pub fn is_rejected_catalog_component(component: &str) -> bool {
    matches!(
        component.trim().to_ascii_lowercase().as_str(),
        "tabs" | "modal" | "map" | "favicon" | "linkcard" | "link_card" | "citation"
    )
}

pub fn is_forbidden_component_name(component: &str) -> bool {
    let normalized = component.trim().to_ascii_lowercase();
    FORBIDDEN_COMPONENT_NAMES.contains(&normalized.as_str())
}

pub fn is_forbidden_approval_substring(label: &str) -> bool {
    let normalized = normalize_policy_text(label);
    FORBIDDEN_APPROVAL_SUBSTRING_WORDS
        .iter()
        .any(|word| normalized.contains(word))
}

pub fn is_forbidden_approval_exact(label: &str) -> bool {
    let normalized = normalize_policy_text(label);
    let stripped = normalized.trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '.' | '!' | '?' | ',' | ':' | ';' | '…' | '(' | ')' | '[' | ']' | '"' | '\''
            )
    });
    FORBIDDEN_APPROVAL_EXACT_WORDS.contains(&stripped)
}

pub fn is_forbidden_approval_copy(label: &str) -> bool {
    is_forbidden_approval_substring(label) || is_forbidden_approval_exact(label)
}

pub fn is_forbidden_title(title: &str) -> bool {
    let normalized = normalize_policy_text(title);
    FORBIDDEN_TITLE_PHRASES
        .iter()
        .any(|phrase| normalized.contains(phrase))
}

fn split_action_words(action: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = action.trim().chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if matches!(ch, '.' | ':' | '/' | '-' | '_' | ' ') {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let prev_lower = i > 0 && chars[i - 1].is_ascii_lowercase();
        let prev_upper = i > 0 && chars[i - 1].is_ascii_uppercase();
        let next_lower = i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase();
        if ch.is_ascii_uppercase() && !cur.is_empty() && (prev_lower || (prev_upper && next_lower))
        {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(ch.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

pub fn is_privileged_action_name(action: &str) -> bool {
    let words = split_action_words(action);
    if words.is_empty() {
        return false;
    }
    if words
        .iter()
        .any(|w| PRIVILEGED_ACTION_WORDS.contains(&w.as_str()))
    {
        return true;
    }
    if words.iter().any(|w| w == "send")
        && words
            .iter()
            .any(|w| OUTBOUND_ACTION_TARGETS.contains(&w.as_str()))
    {
        return true;
    }
    if words.len() >= 2 {
        for pair_idx in 0..words.len() - 1 {
            let pair = (words[pair_idx].as_str(), words[pair_idx + 1].as_str());
            if PRIVILEGED_ACTION_PAIRS.contains(&pair) {
                return true;
            }
        }
    }
    false
}

pub fn is_secret_field_hint(text: &str) -> bool {
    let lowered = normalize_policy_text(text);
    if SECRET_FIELD_SUBSTRINGS.iter().any(|s| lowered.contains(s)) {
        return true;
    }
    if SECRET_FIELD_KO_SPACED.iter().any(|s| lowered.contains(s)) {
        return true;
    }
    lowered
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| SECRET_FIELD_WHOLE_WORDS.contains(&word))
}

pub const A2UI_DEFAULT_PROGRESSIVE_KEYS: [&str; 5] =
    ["text", "label", "title", "subtitle", "description"];

const A2UI_STREAM_MAX_PROSE_PENDING_BYTES: usize = 4_096;
const A2UI_STREAM_MAX_HEAL_ATTEMPTS_PER_BLOCK: usize = 64;

pub fn generate_a2ui_express_prompt_snippet(profile: A2UiCatalogProfile) -> String {
    let mut components: Vec<String> = A2UI_CORE_CATALOG_COMPONENTS
        .iter()
        .map(|name| {
            let sig = component_positional_signature(name);
            format!("{name}({})", sig.join(","))
        })
        .collect();
    if matches!(profile, A2UiCatalogProfile::ExtendedV1) {
        for name in A2UI_EXTENDED_CATALOG_COMPONENTS {
            let sig = component_positional_signature(name);
            components.push(format!("{name}({})", sig.join(",")));
        }
    }
    let funcs = A2UI_ALLOWED_EXPRESSION_FUNCTIONS
        .iter()
        .copied()
        .filter(|f| *f != "regex")
        .collect::<Vec<_>>()
        .join(",");
    let actions = A2UI_ALLOWED_MODEL_REPLY_ACTIONS.join(",");
    let rejected = A2UI_REJECTED_CATALOG_COMPONENTS.join(",");
    format!(
        "<a2ui> Express (no JSON/surface()):\n{}\n$/p=v; root=C(..); _ omit; action=Event(n,ctx?)\n?fn:{funcs}\nAct:{actions}\nNo:{rejected};no secret/trust/approval\nEx:<a2ui>$/s=\"\";root=Card(Column([ChoicePicker([{{id:\"a\",label:\"A\"}}],$/s),Button(\"Go\",action=Event(\"choice.submit\",{{s:$/s}}))]))</a2ui>",
        components.join(" ")
    )
}

fn is_express_bare_ident_key(key: &str) -> bool {
    if key.is_empty() || key == "_" || RESERVED_KEYWORDS.contains(&key) {
        return false;
    }
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_express_binding_ident(id: &str) -> bool {
    is_express_bare_ident_key(id)
}

fn is_express_pointer_disallowed_byte(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'(' | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b','
                | b'='
                | b':'
                | b';'
                | b'"'
                | b'\''
                | b'<'
                | b'>'
        )
}

fn can_encode_pointer_segment(seg: &str) -> bool {
    if seg.is_empty() || UNSAFE_POINTER_SEGMENTS.contains(&seg) {
        return false;
    }
    let escaped = seg.replace('~', "~0").replace('/', "~1");
    !escaped.bytes().any(is_express_pointer_disallowed_byte)
}

fn format_express_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn encode_express_pointer(segments: &[String]) -> Result<String, A2UiExpressError> {
    if segments.is_empty() {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafePointer,
            "JSON pointer cannot be empty in A2UI Express",
        ));
    }
    let mut out = String::from("$");
    for seg in segments {
        let escaped = seg.replace('~', "~0").replace('/', "~1");
        if escaped.is_empty() || escaped.bytes().any(is_express_pointer_disallowed_byte) {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::InvalidSyntax,
                format!("data model key '{seg}' cannot be encoded as A2UI Express $/pointer"),
            ));
        }
        out.push('/');
        out.push_str(&escaped);
    }
    validate_json_pointer(&out[1..])?;
    Ok(out)
}

fn format_express_object_key(key: &str) -> String {
    if is_express_bare_ident_key(key) {
        key.to_string()
    } else {
        format_express_string(key)
    }
}

fn format_express_call_args(
    positional: Vec<Option<String>>,
    keyword: Vec<(String, String)>,
) -> String {
    let last_present = positional.iter().rposition(Option::is_some);
    let mut parts = Vec::new();
    if let Some(last) = last_present {
        for item in positional.into_iter().take(last + 1) {
            parts.push(item.unwrap_or_else(|| "_".to_string()));
        }
    }
    for (k, v) in keyword {
        parts.push(format!("{k}={v}"));
    }
    parts.join(", ")
}

fn decompile_value_expr(
    value: &Value,
    allow_express_nodes: bool,
) -> Result<String, A2UiExpressError> {
    match value {
        Value::Null => Ok("null".to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        Value::Number(n) => {
            if let Some(u) = n.as_u64()
                && u > i64::MAX as u64
            {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidSyntax,
                    format!("integer literal '{u}' exceeds A2UI Express i64 range"),
                ));
            }
            Ok(n.to_string())
        }
        Value::String(s) => Ok(format_express_string(s)),
        Value::Array(items) => {
            let mut rendered = Vec::with_capacity(items.len());
            for item in items {
                rendered.push(decompile_value_expr(item, allow_express_nodes)?);
            }
            Ok(format!("[{}]", rendered.join(", ")))
        }
        Value::Object(map) => {
            if allow_express_nodes
                && map.len() == 1
                && let Some(ptr) = map.get("@path").and_then(Value::as_str)
            {
                if ptr.is_empty() || !ptr.starts_with('/') {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnsafePointer,
                        format!("pointer '{ptr}' cannot be encoded in A2UI Express"),
                    ));
                }
                validate_json_pointer(ptr)?;
                if ptr.bytes().any(is_express_pointer_disallowed_byte) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidSyntax,
                        format!("pointer '{ptr}' cannot be encoded in A2UI Express"),
                    ));
                }
                return Ok(format!("${ptr}"));
            }
            if allow_express_nodes
                && let Some(func) = map.get("@call").and_then(Value::as_str)
                && map.len() <= 2
            {
                if !A2UI_ALLOWED_EXPRESSION_FUNCTIONS.contains(&func) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnregisteredFunction,
                        format!("expression function '{func}' is not registered"),
                    ));
                }
                let args_map = map.get("args").and_then(Value::as_object);
                let sig = check_function_signature(func);
                let mut positional = Vec::with_capacity(sig.len());
                let mut consumed = HashSet::new();
                for &key in sig {
                    if let Some(arg_val) = args_map.and_then(|m| m.get(key)) {
                        positional.push(Some(decompile_value_expr(arg_val, true)?));
                        consumed.insert(key);
                    } else {
                        positional.push(None);
                    }
                }
                let mut keyword = Vec::new();
                if let Some(m) = args_map {
                    let sorted: BTreeMap<&String, &Value> = m.iter().collect();
                    for (k, v) in sorted {
                        if consumed.contains(k.as_str()) {
                            continue;
                        }
                        if !is_express_bare_ident_key(k) {
                            return Err(A2UiExpressError::new(
                                A2UiRejectionCode::InvalidProps,
                                format!("invalid keyword argument '{k}' in ?{func}(...)"),
                            ));
                        }
                        keyword.push((k.clone(), decompile_value_expr(v, true)?));
                    }
                }
                let args_str = format_express_call_args(positional, keyword);
                return Ok(format!("?{func}({args_str})"));
            }
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            let mut entries = Vec::with_capacity(sorted.len());
            for (k, v) in sorted {
                entries.push(format!(
                    "{}: {}",
                    format_express_object_key(k),
                    decompile_value_expr(v, allow_express_nodes)?
                ));
            }
            Ok(format!("{{{}}}", entries.join(", ")))
        }
    }
}

fn decompile_event_expr(action: &Value) -> Result<String, A2UiExpressError> {
    let name = extract_wire_action_name(action).ok_or_else(|| {
        A2UiExpressError::new(
            A2UiRejectionCode::InvalidAction,
            "action payload missing event name",
        )
    })?;
    if let Some(ctx) = wire_action_context(action) {
        let ctx_map = ctx.as_object().ok_or_else(|| {
            A2UiExpressError::new(
                A2UiRejectionCode::InvalidAction,
                "action event context must be an object",
            )
        })?;
        if !ctx_map.is_empty() {
            let ctx_str = decompile_value_expr(ctx, true)?;
            return Ok(format!(
                "Event({}, {ctx_str})",
                format_express_string(&name)
            ));
        }
    }
    Ok(format!("Event({})", format_express_string(&name)))
}

fn collect_data_bindings(
    value: &Value,
    path: &mut Vec<String>,
    out: &mut Vec<String>,
) -> Result<(), A2UiExpressError> {
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                if !path.is_empty() {
                    let ptr = encode_express_pointer(path)?;
                    out.push(format!("{ptr} = {{}}"));
                }
                return Ok(());
            }
            if !path.is_empty() && map.keys().any(|k| !can_encode_pointer_segment(k)) {
                let ptr = encode_express_pointer(path)?;
                let rhs = decompile_value_expr(value, false)?;
                out.push(format!("{ptr} = {rhs}"));
                return Ok(());
            }
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            for (k, v) in sorted {
                path.push(k.clone());
                collect_data_bindings(v, path, out)?;
                path.pop();
            }
            Ok(())
        }
        other => {
            if path.is_empty() {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidLegacyRecord,
                    "dataModel root must be an object",
                ));
            }
            let ptr = encode_express_pointer(path)?;
            let rhs = decompile_value_expr(other, false)?;
            out.push(format!("{ptr} = {rhs}"));
            Ok(())
        }
    }
}

struct DecompileCtx<'a> {
    by_id: HashMap<&'a str, &'a A2UiWireComponent>,
    hoisted: HashSet<&'a str>,
    ident_map: HashMap<&'a str, String>,
}

impl<'a> DecompileCtx<'a> {
    fn render_child(&self, id: &str) -> Result<String, A2UiExpressError> {
        if self.hoisted.contains(id) {
            self.ident_map.get(id).cloned().ok_or_else(|| {
                A2UiExpressError::new(
                    A2UiRejectionCode::DanglingComponentRef,
                    format!("missing hoisted identifier for '{id}'"),
                )
            })
        } else {
            let node = self.by_id.get(id).copied().ok_or_else(|| {
                A2UiExpressError::new(
                    A2UiRejectionCode::DanglingComponentRef,
                    format!("missing child component '{id}'"),
                )
            })?;
            self.render_component_call(node)
        }
    }

    fn render_component_call(&self, node: &A2UiWireComponent) -> Result<String, A2UiExpressError> {
        let sig = component_positional_signature(&node.component);
        let mut positional = Vec::with_capacity(sig.len());
        let mut consumed_props = HashSet::new();
        let mut consumed_child = false;
        let mut consumed_children = false;
        let mut keyword = Vec::new();

        for &slot in sig {
            match slot {
                "child" => {
                    if let Some(cid) = node.child.as_deref() {
                        positional.push(Some(self.render_child(cid)?));
                        consumed_child = true;
                    } else if node.component == "Button"
                        && let Some(lbl) = node.props.get("label")
                    {
                        positional.push(Some(decompile_value_expr(lbl, true)?));
                        consumed_props.insert("label");
                    } else {
                        positional.push(None);
                    }
                }
                "children" => {
                    if !node.children.is_empty() {
                        let mut rendered = Vec::with_capacity(node.children.len());
                        for cid in &node.children {
                            rendered.push(self.render_child(cid)?);
                        }
                        positional.push(Some(format!("[{}]", rendered.join(", "))));
                        consumed_children = true;
                    } else if matches!(node.component.as_str(), "Row" | "Column" | "List") {
                        positional.push(Some("[]".to_string()));
                        consumed_children = true;
                    } else {
                        positional.push(None);
                    }
                }
                "action" => {
                    if let Some(action_val) = node.props.get("action") {
                        keyword.push(("action".to_string(), decompile_event_expr(action_val)?));
                        consumed_props.insert("action");
                    }
                    positional.push(None);
                }
                other => {
                    if let Some(val) = node.props.get(other) {
                        positional.push(Some(decompile_value_expr(val, true)?));
                        consumed_props.insert(other);
                    } else {
                        positional.push(None);
                    }
                }
            }
        }

        if !consumed_child && let Some(cid) = node.child.as_deref() {
            keyword.push(("child".to_string(), self.render_child(cid)?));
        }
        if !consumed_children && !node.children.is_empty() {
            let mut rendered = Vec::with_capacity(node.children.len());
            for cid in &node.children {
                rendered.push(self.render_child(cid)?);
            }
            keyword.push(("children".to_string(), format!("[{}]", rendered.join(", "))));
        }

        for (k, v) in &node.props {
            if consumed_props.contains(k.as_str()) {
                continue;
            }
            if matches!(k.as_str(), "id" | "component" | "type") {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidProps,
                    format!(
                        "reserved wire property '{k}' on '{}' cannot be encoded as keyword argument",
                        node.component
                    ),
                ));
            }
            if !is_express_bare_ident_key(k) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::InvalidProps,
                    format!(
                        "property '{k}' on '{}' cannot be encoded as keyword argument",
                        node.component
                    ),
                ));
            }
            let rendered = if k == "action" {
                decompile_event_expr(v)?
            } else {
                decompile_value_expr(v, true)?
            };
            keyword.push((k.clone(), rendered));
        }

        let args_str = format_express_call_args(positional, keyword);
        Ok(format!("{}({args_str})", node.component))
    }
}

fn decompile_trees_equal<'a>(
    orig_by_id: &HashMap<&'a str, &'a A2UiWireComponent>,
    orig_id: &'a str,
    recomp_by_id: &HashMap<&'a str, &'a A2UiWireComponent>,
    recomp_id: &'a str,
    memo: &mut HashMap<(&'a str, &'a str), bool>,
    visits: &mut usize,
    max_visits: usize,
) -> Result<bool, A2UiExpressError> {
    if let Some(&cached) = memo.get(&(orig_id, recomp_id)) {
        return Ok(cached);
    }
    *visits += 1;
    if *visits > max_visits {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::WorkBudgetExceeded,
            "round-trip equivalence check exceeded graph visit budget",
        ));
    }
    let orig = orig_by_id.get(orig_id).copied().ok_or_else(|| {
        A2UiExpressError::new(
            A2UiRejectionCode::DanglingComponentRef,
            format!("missing component '{orig_id}' during round-trip check"),
        )
    })?;
    let recomp = recomp_by_id.get(recomp_id).copied().ok_or_else(|| {
        A2UiExpressError::new(
            A2UiRejectionCode::DanglingComponentRef,
            format!("missing component '{recomp_id}' during round-trip check"),
        )
    })?;
    if orig.component != recomp.component
        || orig.child.is_some() != recomp.child.is_some()
        || orig.children.len() != recomp.children.len()
        || orig.props.len() != recomp.props.len()
    {
        memo.insert((orig_id, recomp_id), false);
        return Ok(false);
    }
    for (k, v) in &orig.props {
        match recomp.props.get(k) {
            Some(rv) if canonicalize_value(v) == canonicalize_value(rv) => {}
            _ => {
                memo.insert((orig_id, recomp_id), false);
                return Ok(false);
            }
        }
    }
    if let (Some(oc), Some(rc)) = (orig.child.as_deref(), recomp.child.as_deref())
        && !decompile_trees_equal(orig_by_id, oc, recomp_by_id, rc, memo, visits, max_visits)?
    {
        memo.insert((orig_id, recomp_id), false);
        return Ok(false);
    }
    for (oc, rc) in orig.children.iter().zip(recomp.children.iter()) {
        if !decompile_trees_equal(orig_by_id, oc, recomp_by_id, rc, memo, visits, max_visits)? {
            memo.insert((orig_id, recomp_id), false);
            return Ok(false);
        }
    }
    memo.insert((orig_id, recomp_id), true);
    Ok(true)
}

pub fn decompile_a2ui_wire_to_express(messages: &[Value]) -> Result<String, A2UiExpressError> {
    let options = A2UiCompileOptions::default();
    let validated = validate_wire_messages(messages, &options, A2UiReplayMode::ReadOnlyReplay)?;
    let surface = &validated.surface;

    let mut data_lines = Vec::new();
    let mut path_buf = Vec::new();
    collect_data_bindings(&surface.data_model, &mut path_buf, &mut data_lines)?;

    let mut by_id: HashMap<&str, &A2UiWireComponent> = HashMap::new();
    let mut ref_counts: HashMap<&str, usize> = HashMap::new();
    for node in &surface.components {
        by_id.insert(node.id.as_str(), node);
        ref_counts.entry(node.id.as_str()).or_insert(0);
    }
    *ref_counts.entry(surface.root.as_str()).or_insert(0) += 1;
    for node in &surface.components {
        for cid in node.child_ids() {
            *ref_counts.entry(cid).or_insert(0) += 1;
        }
    }

    let mut hoisted: HashSet<&str> = HashSet::new();
    for node in &surface.components {
        let count = ref_counts.get(node.id.as_str()).copied().unwrap_or(0);
        if node.id == surface.root || count != 1 {
            hoisted.insert(node.id.as_str());
        }
    }

    let mut used_idents: HashSet<String> = HashSet::new();
    let mut ident_map: HashMap<&str, String> = HashMap::new();
    used_idents.insert("root".to_string());
    ident_map.insert(surface.root.as_str(), "root".to_string());

    let mut next_id = 1usize;
    let mut ordered_hoisted: Vec<&str> = surface
        .components
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| hoisted.contains(id) && *id != surface.root.as_str())
        .collect();
    ordered_hoisted.sort_unstable();

    for id in &ordered_hoisted {
        let chosen = if is_express_binding_ident(id) && !used_idents.contains(*id) {
            (*id).to_string()
        } else {
            loop {
                let candidate = format!("n{next_id}");
                next_id += 1;
                if !used_idents.contains(&candidate) {
                    break candidate;
                }
            }
        };
        used_idents.insert(chosen.clone());
        ident_map.insert(*id, chosen);
    }

    let ctx = DecompileCtx {
        by_id: by_id.clone(),
        hoisted,
        ident_map,
    };

    let mut comp_lines = Vec::new();
    for id in ordered_hoisted {
        let node = ctx.by_id[id];
        let ident = &ctx.ident_map[id];
        comp_lines.push(format!("{ident} = {}", ctx.render_component_call(node)?));
    }
    let root_node = ctx
        .by_id
        .get(surface.root.as_str())
        .copied()
        .ok_or_else(|| {
            A2UiExpressError::new(
                A2UiRejectionCode::MissingRoot,
                format!("missing root component '{}'", surface.root),
            )
        })?;
    comp_lines.push(format!("root = {}", ctx.render_component_call(root_node)?));

    let mut body = Vec::with_capacity(data_lines.len() + comp_lines.len());
    body.extend(data_lines);
    body.extend(comp_lines);
    let express = format!("<a2ui>\n{}\n</a2ui>", body.join("\n"));
    if express.len() > options.input_limits.max_source_bytes {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "decompiled A2UI Express exceeds maximum source byte limit",
        ));
    }

    let mut recompile_opts = options;
    recompile_opts.surface_id = surface.surface_id.clone();
    recompile_opts.catalog_id = surface.catalog_id.clone();
    let recompiled = compile_a2ui_express(&express, &recompile_opts)?;
    if canonicalize_value(&surface.data_model) != canonicalize_value(&recompiled.data_model) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "decompiled Express data model mismatch on round-trip verification",
        ));
    }
    let max_visits = recompile_opts.work_limits.max_graph_visits;
    let recompiled_by_id: HashMap<&str, &A2UiWireComponent> = recompiled
        .components
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let mut memo = HashMap::new();
    let mut visits = 0usize;
    if !decompile_trees_equal(
        &by_id,
        &surface.root,
        &recompiled_by_id,
        &recompiled.root,
        &mut memo,
        &mut visits,
        max_visits,
    )? {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::InvalidLegacyRecord,
            "decompiled Express component tree mismatch on round-trip verification",
        ));
    }
    Ok(express)
}

#[derive(Debug, Clone, PartialEq)]
pub enum A2UiStreamPart {
    TextDelta(String),
    SurfaceSnapshot {
        block_index: usize,
        complete: bool,
        surface: Box<A2UiCompiledSurface>,
    },
    BlockFallback {
        block_index: usize,
        fallback: A2UiCardFallback,
    },
}

enum StreamState {
    Prose,
    InBlock,
}

pub struct A2UiExpressStream {
    options: A2UiCompileOptions,
    progressive_keys: HashSet<String>,
    state: StreamState,
    prose_pending: String,
    at_line_start: bool,
    in_md_fence: Option<(char, usize)>,
    block_buf: String,
    refused_tail: String,
    block_index: usize,
    block_refused: bool,
    last_emitted_json: Option<String>,
    heal_attempts: usize,
    last_heal_len: usize,
}

pub fn open_a2ui_express_stream(
    options: A2UiCompileOptions,
    progressive_keys: Option<Vec<String>>,
) -> A2UiExpressStream {
    let keys = progressive_keys.unwrap_or_else(A2UiExpressStream::default_progressive_keys);
    A2UiExpressStream::new(options, keys)
}

impl A2UiExpressStream {
    pub fn default_progressive_keys() -> Vec<String> {
        A2UI_DEFAULT_PROGRESSIVE_KEYS
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    }

    pub fn new(options: A2UiCompileOptions, progressive_keys: Vec<String>) -> Self {
        Self {
            options,
            progressive_keys: progressive_keys.into_iter().collect(),
            state: StreamState::Prose,
            prose_pending: String::new(),
            at_line_start: true,
            in_md_fence: None,
            block_buf: String::new(),
            refused_tail: String::new(),
            block_index: 0,
            block_refused: false,
            last_emitted_json: None,
            heal_attempts: 0,
            last_heal_len: 0,
        }
    }

    fn current_block_options(&self) -> A2UiCompileOptions {
        let mut opts = self.options.clone();
        if self.block_index > 0 {
            opts.surface_id = format!("{}-{}", self.options.surface_id, self.block_index);
        }
        opts
    }

    fn reset_block(&mut self) {
        self.block_buf = String::new();
        self.refused_tail.clear();
        self.block_refused = false;
        self.last_emitted_json = None;
        self.heal_attempts = 0;
        self.last_heal_len = 0;
        self.block_index = self.block_index.saturating_add(1);
        self.state = StreamState::Prose;
        self.at_line_start = false;
    }

    fn poison_block(&mut self) {
        self.block_refused = true;
        let keep = trailing_tag_prefix_len(&self.block_buf, "</a2ui>");
        self.refused_tail = self.block_buf[self.block_buf.len() - keep..].to_string();
        self.block_buf = String::new();
    }

    pub fn push_chunk(&mut self, chunk: &str) -> Vec<A2UiStreamPart> {
        let mut parts = Vec::new();
        let mut pending = chunk.to_string();
        loop {
            match self.state {
                StreamState::Prose => {
                    let src = std::mem::take(&mut pending);
                    if let Some(leftover) = self.step_prose(&src, &mut parts) {
                        pending = leftover;
                    } else {
                        break;
                    }
                }
                StreamState::InBlock => {
                    let src = std::mem::take(&mut pending);
                    if let Some(leftover) = self.step_block(&src, &mut parts) {
                        pending = leftover;
                    } else {
                        break;
                    }
                }
            }
        }
        parts
    }

    pub fn finish(mut self) -> Vec<A2UiStreamPart> {
        let mut parts = Vec::new();
        match self.state {
            StreamState::Prose => {
                if !self.prose_pending.is_empty() {
                    parts.push(A2UiStreamPart::TextDelta(std::mem::take(
                        &mut self.prose_pending,
                    )));
                }
            }
            StreamState::InBlock => {
                if !self.block_refused {
                    if let Some(code) = detect_raw_refusal_reason(
                        &self.block_buf,
                        self.options.input_limits.max_string_len,
                    ) {
                        if let Some(fallback) = refused_card_resolution(code).fallback {
                            parts.push(A2UiStreamPart::BlockFallback {
                                block_index: self.block_index,
                                fallback,
                            });
                        }
                    } else if let Some(fallback) = malformed_card_resolution(
                        A2UiRejectionCode::UnclosedTag,
                        extract_plain_text_from_malformed(&self.block_buf),
                    )
                    .fallback
                    {
                        parts.push(A2UiStreamPart::BlockFallback {
                            block_index: self.block_index,
                            fallback,
                        });
                    }
                }
            }
        }
        parts
    }

    fn step_prose(&mut self, input: &str, parts: &mut Vec<A2UiStreamPart>) -> Option<String> {
        self.prose_pending.push_str(input);
        let mut emit_buf = String::new();
        let mut open_found = false;

        while !self.prose_pending.is_empty() {
            if self.at_line_start {
                if let Some(nl_idx) = self.prose_pending.find('\n') {
                    let line = self.prose_pending[..nl_idx].to_string();
                    let trimmed = line.trim_start();
                    if let Some((fc, flen)) = self.in_md_fence {
                        if is_md_fence_close(trimmed, fc, flen) {
                            self.in_md_fence = None;
                        }
                        emit_buf.push_str(&self.prose_pending[..=nl_idx]);
                        self.prose_pending.drain(..=nl_idx);
                        self.at_line_start = true;
                        continue;
                    }
                    if let Some((fc, flen)) = parse_md_fence_open(trimmed) {
                        self.in_md_fence = Some((fc, flen));
                        emit_buf.push_str(&self.prose_pending[..=nl_idx]);
                        self.prose_pending.drain(..=nl_idx);
                        self.at_line_start = true;
                        continue;
                    }
                    self.at_line_start = false;
                } else {
                    let trimmed = self.prose_pending.trim_start();
                    let under_cap = self.prose_pending.len() < A2UI_STREAM_MAX_PROSE_PENDING_BYTES;
                    if let Some((fc, flen)) = self.in_md_fence {
                        if under_cap && is_potential_md_fence_close(trimmed, fc, flen) {
                            break;
                        }
                        self.at_line_start = false;
                        emit_buf.push_str(&std::mem::take(&mut self.prose_pending));
                        break;
                    }
                    if under_cap && is_potential_md_fence_open(trimmed) {
                        break;
                    }
                    self.at_line_start = false;
                }
            }

            if self.in_md_fence.is_some() {
                if let Some(nl_idx) = self.prose_pending.find('\n') {
                    emit_buf.push_str(&self.prose_pending[..=nl_idx]);
                    self.prose_pending.drain(..=nl_idx);
                    self.at_line_start = true;
                    continue;
                }
                emit_buf.push_str(&std::mem::take(&mut self.prose_pending));
                break;
            }

            let open_tag = "<a2ui>";
            if let Some(idx) = self.prose_pending.find(open_tag) {
                if let Some(nl_idx) = self.prose_pending[..idx].find('\n') {
                    emit_buf.push_str(&self.prose_pending[..=nl_idx]);
                    self.prose_pending.drain(..=nl_idx);
                    self.at_line_start = true;
                    continue;
                }
                emit_buf.push_str(&self.prose_pending[..idx]);
                self.prose_pending.drain(..idx + open_tag.len());
                open_found = true;
                break;
            }

            if let Some(nl_idx) = self.prose_pending.find('\n') {
                emit_buf.push_str(&self.prose_pending[..=nl_idx]);
                self.prose_pending.drain(..=nl_idx);
                self.at_line_start = true;
                continue;
            }

            let hold = trailing_tag_prefix_len(&self.prose_pending, open_tag);
            let flush_len = self.prose_pending.len() - hold;
            if flush_len > 0 {
                emit_buf.push_str(&self.prose_pending[..flush_len]);
                self.prose_pending.drain(..flush_len);
            }
            break;
        }

        if !emit_buf.is_empty() {
            parts.push(A2UiStreamPart::TextDelta(emit_buf));
        }

        if open_found {
            let leftover = std::mem::take(&mut self.prose_pending);
            self.state = StreamState::InBlock;
            self.block_buf = String::new();
            self.refused_tail.clear();
            self.block_refused = false;
            self.last_emitted_json = None;
            self.heal_attempts = 0;
            self.last_heal_len = 0;
            if self.block_index >= A2UI_MAX_BLOCKS_PER_DOCUMENT {
                self.poison_block();
                if let Some(fallback) =
                    malformed_card_resolution(A2UiRejectionCode::SizeLimitExceeded, String::new())
                        .fallback
                {
                    parts.push(A2UiStreamPart::BlockFallback {
                        block_index: self.block_index,
                        fallback,
                    });
                }
            }
            return Some(leftover);
        }

        None
    }

    fn step_block(&mut self, input: &str, parts: &mut Vec<A2UiStreamPart>) -> Option<String> {
        let close_tag = "</a2ui>";
        if self.block_refused {
            if input.is_empty() {
                return None;
            }
            let mut scan = std::mem::take(&mut self.refused_tail);
            scan.push_str(input);
            if let Some(end_idx) = scan.find(close_tag) {
                let after = scan[end_idx + close_tag.len()..].to_string();
                self.reset_block();
                return (!after.is_empty()).then_some(after);
            }
            let keep = trailing_tag_prefix_len(&scan, close_tag);
            self.refused_tail = scan[scan.len() - keep..].to_string();
            return None;
        }

        let search_base = self.block_buf.len();
        self.block_buf.push_str(input);

        let scan_start = search_base.saturating_sub(close_tag.len());
        let mut aligned_start = scan_start;
        while aligned_start > 0 && !self.block_buf.is_char_boundary(aligned_start) {
            aligned_start -= 1;
        }
        if let Some(rel_end) = self.block_buf[aligned_start..].find(close_tag) {
            let end_idx = aligned_start + rel_end;
            let after = self.block_buf[end_idx + close_tag.len()..].to_string();
            let block_index = self.block_index;
            let block_opts = self.current_block_options();
            if end_idx > self.options.input_limits.max_source_bytes {
                let mut cap = end_idx.min(A2UI_MAX_STRING_LEN);
                while cap > 0 && !self.block_buf.is_char_boundary(cap) {
                    cap -= 1;
                }
                let fallback_text = extract_plain_text_from_malformed(&self.block_buf[..cap]);
                self.reset_block();
                if let Some(fallback) =
                    malformed_card_resolution(A2UiRejectionCode::SizeLimitExceeded, fallback_text)
                        .fallback
                {
                    parts.push(A2UiStreamPart::BlockFallback {
                        block_index,
                        fallback,
                    });
                }
                return (!after.is_empty()).then_some(after);
            }
            let body = self.block_buf[..end_idx].to_string();
            self.reset_block();

            if body.contains("<a2ui>") {
                if let Some(fallback) = malformed_card_resolution(
                    A2UiRejectionCode::InvalidSyntax,
                    extract_plain_text_from_malformed(&body),
                )
                .fallback
                {
                    parts.push(A2UiStreamPart::BlockFallback {
                        block_index,
                        fallback,
                    });
                }
            } else {
                let res = resolve_a2ui_express_card(&body, &block_opts);
                match res.kind {
                    A2UiFallbackKind::Rendered => {
                        if let Some(surface) = res.surface {
                            parts.push(A2UiStreamPart::SurfaceSnapshot {
                                block_index,
                                complete: true,
                                surface: Box::new(surface),
                            });
                        }
                    }
                    _ => {
                        if let Some(fallback) = res.fallback {
                            parts.push(A2UiStreamPart::BlockFallback {
                                block_index,
                                fallback,
                            });
                        }
                    }
                }
            }

            return (!after.is_empty()).then_some(after);
        }

        if self.block_buf.len() > self.options.input_limits.max_source_bytes {
            let mut cap = self.block_buf.len().min(A2UI_MAX_STRING_LEN);
            while cap > 0 && !self.block_buf.is_char_boundary(cap) {
                cap -= 1;
            }
            let fallback_text = extract_plain_text_from_malformed(&self.block_buf[..cap]);
            self.poison_block();
            if let Some(fallback) =
                malformed_card_resolution(A2UiRejectionCode::SizeLimitExceeded, fallback_text)
                    .fallback
            {
                parts.push(A2UiStreamPart::BlockFallback {
                    block_index: self.block_index,
                    fallback,
                });
            }
            return None;
        }

        if self.block_buf.contains("<a2ui>") {
            let fallback_text = extract_plain_text_from_malformed(&self.block_buf);
            self.poison_block();
            if let Some(fallback) =
                malformed_card_resolution(A2UiRejectionCode::InvalidSyntax, fallback_text).fallback
            {
                parts.push(A2UiStreamPart::BlockFallback {
                    block_index: self.block_index,
                    fallback,
                });
            }
            return None;
        }

        let hold = trailing_tag_prefix_len(&self.block_buf, close_tag);
        let candidate = &self.block_buf[..self.block_buf.len() - hold];
        if candidate.trim().is_empty() {
            return None;
        }

        if let Some(code) = detect_closed_early_refusal(candidate) {
            self.poison_block();
            if let Some(fallback) = refused_card_resolution(code).fallback {
                parts.push(A2UiStreamPart::BlockFallback {
                    block_index: self.block_index,
                    fallback,
                });
            }
            return None;
        }

        if self.heal_attempts >= A2UI_STREAM_MAX_HEAL_ATTEMPTS_PER_BLOCK {
            return None;
        }
        let min_step = if self.heal_attempts < 16 {
            1
        } else {
            (candidate.len() / 64).max(16)
        };
        if candidate.len() < self.last_heal_len.saturating_add(min_step) {
            return None;
        }

        self.heal_attempts += 1;
        self.last_heal_len = candidate.len();
        if let Some(healed) = heal_express_stream_source(candidate, &self.progressive_keys) {
            let block_opts = self.current_block_options();
            if let Ok(compiled) = compile_a2ui_express(&healed, &block_opts)
                && let Ok(validated) = validate_wire_messages(
                    &compiled.to_wire_json_messages(),
                    &block_opts,
                    A2UiReplayMode::Live,
                )
                && let Ok(json_sig) = validated.surface.to_deterministic_json()
                && self.last_emitted_json.as_deref() != Some(json_sig.as_str())
            {
                self.last_emitted_json = Some(json_sig);
                parts.push(A2UiStreamPart::SurfaceSnapshot {
                    block_index: self.block_index,
                    complete: false,
                    surface: Box::new(validated.surface),
                });
            }
        }

        None
    }
}

fn is_potential_md_fence_open(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    let Some(first) = trimmed.chars().next() else {
        return true;
    };
    if first != '`' && first != '~' {
        return false;
    }
    let fence_len = trimmed.bytes().take_while(|&b| b == first as u8).count();
    if fence_len == trimmed.len() {
        return true;
    }
    if fence_len < 3 {
        return false;
    }
    if first == '`' && trimmed[fence_len..].contains('`') {
        return false;
    }
    true
}

fn is_potential_md_fence_close(trimmed: &str, open_char: char, open_len: usize) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    let Some(first) = trimmed.chars().next() else {
        return true;
    };
    if first != open_char {
        return false;
    }
    let fence_len = trimmed.bytes().take_while(|&b| b == first as u8).count();
    if fence_len == trimmed.len() {
        return true;
    }
    fence_len >= open_len
        && trimmed[fence_len..]
            .chars()
            .all(|c| matches!(c, ' ' | '\t' | '\r'))
}

fn trailing_tag_prefix_len(text: &str, tag: &str) -> usize {
    let max_len = text.len().min(tag.len().saturating_sub(1));
    for len in (1..=max_len).rev() {
        let start = text.len() - len;
        if text.is_char_boundary(start) && text[start..] == tag[..len] {
            return len;
        }
    }
    0
}

fn detect_closed_early_refusal(candidate: &str) -> Option<A2UiRejectionCode> {
    if has_unsafe_control_or_bidi(candidate) {
        return Some(A2UiRejectionCode::UnsafeControlChars);
    }
    let bytes = candidate.as_bytes();
    let mut i = 0usize;
    let mut in_string: Option<u8> = None;
    let mut escape = false;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(quote) = in_string {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == quote {
                in_string = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            in_string = Some(b);
            i += 1;
            continue;
        }
        if b == b'$' && bytes.get(i + 1) == Some(&b'/') {
            let ptr_start = i + 2;
            i = ptr_start;
            while i < bytes.len() && !is_express_pointer_disallowed_byte(bytes[i]) {
                i += 1;
            }
            if i < bytes.len() {
                let ptr_body = &candidate[ptr_start..i];
                for seg in ptr_body.split('/') {
                    let lower_seg = seg.to_ascii_lowercase();
                    if UNSAFE_POINTER_SEGMENTS.contains(&lower_seg.as_str()) {
                        return Some(A2UiRejectionCode::UnsafePointer);
                    }
                    if FORBIDDEN_TRUST_FIELD_KEYS.contains(&lower_seg.as_str()) {
                        return Some(A2UiRejectionCode::ForgedTrustField);
                    }
                }
            }
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if i == bytes.len() {
                break;
            }
            let ident = &candidate[start..i];
            let lower = ident.to_ascii_lowercase();
            let mut look = i;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            let next_byte = bytes.get(look).copied();
            if next_byte == Some(b'(') {
                if is_rejected_catalog_component(ident) {
                    return Some(A2UiRejectionCode::RejectedCatalogComponent);
                }
                if is_forbidden_component_name(ident) {
                    return Some(A2UiRejectionCode::AuthorityMimicry);
                }
            }
            if UNSAFE_POINTER_SEGMENTS.contains(&lower.as_str()) {
                return Some(A2UiRejectionCode::UnsafePointer);
            }
            if FORBIDDEN_TRUST_FIELD_KEYS.contains(&lower.as_str())
                && matches!(next_byte, Some(b'=' | b':' | b',' | b')' | b'}' | b']'))
            {
                return Some(A2UiRejectionCode::ForgedTrustField);
            }
            continue;
        }
        i += 1;
    }
    None
}

enum HealFrame {
    Paren {
        name: String,
        arg_index: usize,
        current_kw: Option<String>,
    },
    Bracket,
    Brace {
        last_key: Option<String>,
        expect_value: bool,
    },
}

fn has_event_ancestor(frames: &[HealFrame]) -> bool {
    frames
        .iter()
        .any(|f| matches!(f, HealFrame::Paren { name, .. } if name == "Event"))
}

fn active_progressive_key(frames: &[HealFrame], data_binding_key: Option<&str>) -> Option<String> {
    if has_event_ancestor(frames) {
        return None;
    }
    if let Some(frame) = frames.last() {
        return match frame {
            HealFrame::Brace {
                last_key,
                expect_value,
            } => {
                if *expect_value {
                    last_key.clone()
                } else {
                    None
                }
            }
            HealFrame::Paren {
                name,
                arg_index,
                current_kw,
            } => {
                if let Some(kw) = current_kw {
                    return Some(kw.clone());
                }
                if name == "Button" && *arg_index == 0 {
                    return Some("label".to_string());
                }
                let sig = if let Some(fn_name) = name.strip_prefix('?') {
                    check_function_signature(fn_name)
                } else {
                    component_positional_signature(name)
                };
                sig.get(*arg_index).map(|s| (*s).to_string())
            }
            HealFrame::Bracket => {
                if frames.len() == 1 {
                    return data_binding_key.map(ToString::to_string);
                }
                None
            }
        };
    }
    data_binding_key.map(ToString::to_string)
}

fn ends_with_incomplete_non_string_token(candidate: &str) -> bool {
    let trimmed = candidate.trim_end();
    let Some(&last) = trimmed.as_bytes().last() else {
        return true;
    };
    !matches!(last, b'"' | b'\'' | b')' | b']' | b'}')
}

fn heal_express_stream_source(
    candidate: &str,
    progressive_keys: &HashSet<String>,
) -> Option<String> {
    let bytes = candidate.as_bytes();
    let mut frames: Vec<HealFrame> = Vec::new();
    let mut i = 0usize;
    let mut last_ident = String::new();
    let mut in_string: Option<u8> = None;
    let mut escape = false;
    let mut data_binding_key: Option<String> = None;
    let mut saw_equals_for_data = false;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(quote) = in_string {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == quote {
                in_string = None;
            } else if b == b'\n' || b == b'\r' {
                return None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => {
                in_string = Some(b);
                i += 1;
            }
            b'$' if bytes.get(i + 1) == Some(&b'/') => {
                let start = i + 2;
                let mut end = start;
                while end < bytes.len()
                    && !bytes[end].is_ascii_whitespace()
                    && !matches!(
                        bytes[end],
                        b'(' | b')'
                            | b'['
                            | b']'
                            | b'{'
                            | b'}'
                            | b','
                            | b'='
                            | b':'
                            | b';'
                            | b'"'
                            | b'\''
                    )
                {
                    end += 1;
                }
                if frames.is_empty() && !saw_equals_for_data {
                    let ptr = &candidate[start..end];
                    let leaf = ptr.rsplit('/').next().unwrap_or(ptr);
                    data_binding_key = (!leaf.is_empty()).then(|| leaf.to_string());
                }
                i = end;
            }
            b'(' => {
                let name = std::mem::take(&mut last_ident);
                frames.push(HealFrame::Paren {
                    name,
                    arg_index: 0,
                    current_kw: None,
                });
                i += 1;
            }
            b')' => {
                match frames.pop() {
                    Some(HealFrame::Paren { .. }) => {}
                    _ => return None,
                }
                i += 1;
            }
            b'[' => {
                last_ident.clear();
                frames.push(HealFrame::Bracket);
                i += 1;
            }
            b']' => {
                match frames.pop() {
                    Some(HealFrame::Bracket) => {}
                    _ => return None,
                }
                i += 1;
            }
            b'{' => {
                last_ident.clear();
                frames.push(HealFrame::Brace {
                    last_key: None,
                    expect_value: false,
                });
                i += 1;
            }
            b'}' => {
                match frames.pop() {
                    Some(HealFrame::Brace { .. }) => {}
                    _ => return None,
                }
                i += 1;
            }
            b',' => {
                last_ident.clear();
                match frames.last_mut() {
                    Some(HealFrame::Paren {
                        arg_index,
                        current_kw,
                        ..
                    }) => {
                        *arg_index += 1;
                        *current_kw = None;
                    }
                    Some(HealFrame::Brace {
                        last_key,
                        expect_value,
                    }) => {
                        *last_key = None;
                        *expect_value = false;
                    }
                    _ => {}
                }
                i += 1;
            }
            b':' => {
                if let Some(HealFrame::Brace {
                    last_key,
                    expect_value,
                }) = frames.last_mut()
                {
                    if !last_ident.is_empty() {
                        *last_key = Some(std::mem::take(&mut last_ident));
                    }
                    *expect_value = true;
                }
                i += 1;
            }
            b'=' => {
                if let Some(HealFrame::Paren { current_kw, .. }) = frames.last_mut() {
                    if !last_ident.is_empty() {
                        *current_kw = Some(std::mem::take(&mut last_ident));
                    }
                } else if frames.is_empty() && data_binding_key.is_some() {
                    saw_equals_for_data = true;
                    last_ident.clear();
                } else {
                    last_ident.clear();
                }
                i += 1;
            }
            b'\n' | b';' => {
                last_ident.clear();
                if frames.is_empty() {
                    data_binding_key = None;
                    saw_equals_for_data = false;
                }
                i += 1;
            }
            b'?' => {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                last_ident = candidate[start..i].to_string();
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                last_ident = candidate[start..i].to_string();
            }
            b' ' | b'\t' | b'\r' => {
                i += 1;
            }
            _ => {
                last_ident.clear();
                i += 1;
            }
        }
    }

    if has_event_ancestor(&frames) {
        return None;
    }

    let mut healed = candidate.to_string();
    if let Some(quote) = in_string {
        let active_key = active_progressive_key(&frames, data_binding_key.as_deref());
        let is_progressive = active_key
            .as_deref()
            .is_some_and(|k| progressive_keys.contains(k));
        if !is_progressive {
            return None;
        }
        if escape {
            healed.pop();
        }
        healed.push(quote as char);
    } else if ends_with_incomplete_non_string_token(candidate) {
        return None;
    }

    for frame in frames.iter().rev() {
        match frame {
            HealFrame::Paren { .. } => healed.push(')'),
            HealFrame::Bracket => healed.push(']'),
            HealFrame::Brace { .. } => healed.push('}'),
        }
    }

    Some(healed)
}
