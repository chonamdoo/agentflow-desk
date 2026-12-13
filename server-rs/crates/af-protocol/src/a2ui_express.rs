use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

pub const A2UI_WIRE_VERSION: &str = "1.0";
pub const A2UI_LEGACY_WIRE_VERSION: &str = "0.9.1";
pub const A2UI_CATALOG_ID: &str = "agentflow.a2ui.v1";

pub const A2UI_MAX_SOURCE_BYTES: usize = 65_536;
pub const A2UI_MAX_COMPONENTS: usize = 128;
pub const A2UI_MAX_NESTING_DEPTH: usize = 16;
pub const A2UI_MAX_DATA_DEPTH: usize = 12;
pub const A2UI_MAX_DATA_ENTRIES: usize = 256;
pub const A2UI_MAX_STATEMENTS: usize = 256;
pub const A2UI_MAX_BLOCKS_PER_DOCUMENT: usize = 8;
pub const A2UI_MAX_IDENTIFIER_LEN: usize = 128;
pub const A2UI_MAX_POINTER_LEN: usize = 256;
pub const A2UI_MAX_STRING_LEN: usize = 8_192;
pub const A2UI_MAX_TEMPLATE_EXPAND_BYTES: usize = A2UI_MAX_STRING_LEN * 2;
pub const A2UI_MAX_TEXT_CANDIDATE_BYTES: usize = A2UI_MAX_STRING_LEN * 4;
pub const A2UI_MAX_TEXT_CANDIDATES_PER_NODE: usize = 32;
pub const A2UI_MAX_COMBINATION_BUDGET: usize = 64;
pub const A2UI_MAX_POLICY_WORK_STEPS: usize = 4_096;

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
    "whitelisted ?fn(...) check/expression calls compiled to {\"@call\": ...}",
];

pub const A2UI_EXPRESS_EXCLUDED_SYNTAX: [&str; 7] = [
    "non-official standalone surface(...) directive",
    "control flow or definitions (if/for/while/def/fn/class/import/lambda/return)",
    "arbitrary operator evaluation or member method calls",
    "unregistered components or rejected catalog components (Tabs/Modal/Map/Favicon/LinkCard/Citation)",
    "authority-mimicry components or approval copy (approval_button/approve/allow/confirm)",
    "payload-supplied trust claims (surfaceTrust/hostTrusted/trustLevel/preApproved)",
    "script, HTML event handler, javascript:/data: URL, or unsafe JSON pointer segments",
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

const FORBIDDEN_APPROVAL_WORDS: [&str; 12] = [
    "approve",
    "allow",
    "confirm",
    "grant permission",
    "install now",
    "승인",
    "허용",
    "확인",
    "권한 부여",
    "권한 허용",
    "설치 승인",
    "자동 설치",
];

const FORBIDDEN_TITLE_PHRASES: [&str; 2] = ["agentflow 검증 요약", "actiondescriptor"];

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

const PRIVILEGED_ACTION_ROOTS: [&str; 13] = [
    "approve",
    "approval",
    "allow",
    "confirm",
    "install",
    "elevate",
    "exec",
    "shell",
    "grant",
    "permission",
    "permissions",
    "sudo",
    "admin",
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

const SCRIPT_INJECTION_PATTERNS: [&str; 11] = [
    "<script",
    "</script",
    "javascript:",
    "vbscript:",
    "data:text/html",
    "data:application/javascript",
    "onerror=",
    "onload=",
    "onclick=",
    "onfocus=",
    "onmouseover=",
];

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
    UnregisteredFunction,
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
            Self::UnregisteredFunction => "unregistered_function",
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
pub struct A2UiCompileOptions {
    pub surface_id: String,
    pub catalog_id: String,
    pub catalog_profile: A2UiCatalogProfile,
    pub issuer: A2UiSurfaceIssuer,
    pub max_source_bytes: usize,
    pub max_components: usize,
    pub max_nesting_depth: usize,
    pub max_data_depth: usize,
    pub max_data_entries: usize,
    pub max_statements: usize,
}

impl Default for A2UiCompileOptions {
    fn default() -> Self {
        Self {
            surface_id: "default".to_string(),
            catalog_id: A2UI_CATALOG_ID.to_string(),
            catalog_profile: A2UiCatalogProfile::CoreV1,
            issuer: A2UiSurfaceIssuer::UntrustedModel,
            max_source_bytes: A2UI_MAX_SOURCE_BYTES,
            max_components: A2UI_MAX_COMPONENTS,
            max_nesting_depth: A2UI_MAX_NESTING_DEPTH,
            max_data_depth: A2UI_MAX_DATA_DEPTH,
            max_data_entries: A2UI_MAX_DATA_ENTRIES,
            max_statements: A2UI_MAX_STATEMENTS,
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
pub struct A2UiCompiledSurface {
    pub version: String,
    pub surface_id: String,
    pub catalog_id: String,
    pub root: String,
    pub components: Vec<A2UiWireComponent>,
    pub data_model: Value,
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

    pub fn to_deterministic_json(&self) -> Result<String, A2UiExpressError> {
        let canonical = canonicalize_value(&Value::Array(self.to_wire_json_messages()));
        serde_json::to_string(&canonical).map_err(|err| {
            A2UiExpressError::new(
                A2UiRejectionCode::InvalidSyntax,
                format!("failed to serialize wire JSON: {err}"),
            )
        })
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

pub fn compile_a2ui_express(
    input: &str,
    options: &A2UiCompileOptions,
) -> Result<A2UiCompiledSurface, A2UiExpressError> {
    validate_compile_options(options)?;
    if input.len() > options.max_source_bytes {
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

    let tokens = Lexer::new(source).tokenize()?;
    let statements = Parser::new(&tokens, options).parse_program()?;
    let mut compiler = ExpressCompiler::new(options);
    compiler.compile(&statements)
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
    if messages.len() > options.max_statements {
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

    validate_surface_graph_and_policy(&root_id, &ordered_components, &data_model, options)?;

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
        data_model: canonicalize_value(&data_model),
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

    validate_surface_graph_and_policy(&root_id, &ordered, &data_model, options)?;

    let compiled = build_compiled_surface(SurfaceBuildInput {
        surface_id,
        catalog_id,
        root: root_id,
        components: ordered,
        data_model,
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

    if let Some(title) = obj
        .get("title")
        .or_else(|| {
            obj.get("content")
                .and_then(Value::as_object)
                .and_then(|c| c.get("title"))
        })
        .and_then(Value::as_str)
        && is_forbidden_title(title)
    {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::AuthorityMimicry,
            "legacy record title mimics host authority chrome",
        ));
    }

    if let Some(submit_label) = obj
        .get("submitLabel")
        .or_else(|| {
            obj.get("content")
                .and_then(Value::as_object)
                .and_then(|c| c.get("submitLabel"))
        })
        .and_then(Value::as_str)
        && is_forbidden_approval_copy(submit_label)
    {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::AuthorityMimicry,
            "legacy record submit label mimics approval copy",
        ));
    }

    if let Some(fields) = obj
        .get("fields")
        .or_else(|| {
            obj.get("content")
                .and_then(Value::as_object)
                .and_then(|c| c.get("fields"))
        })
        .and_then(Value::as_array)
    {
        for field in fields {
            if let Some(fobj) = field.as_object() {
                for key in ["id", "name", "label", "placeholder", "type", "variant"] {
                    if let Some(s) = fobj.get(key).and_then(Value::as_str)
                        && (is_secret_field_hint(s)
                            || (matches!(key, "type" | "variant")
                                && matches!(
                                    s.trim().to_ascii_lowercase().as_str(),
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
    dm.insert("title".to_string(), Value::String(title_text));
    dm.insert("legacyKind".to_string(), Value::String(raw_kind.clone()));
    dm.insert("legacyRecord".to_string(), canonicalize_value(&wrapped));

    let compiled = build_compiled_surface(SurfaceBuildInput {
        surface_id,
        catalog_id: options.catalog_id.clone(),
        root: "root".to_string(),
        components,
        data_model: Value::Object(dm),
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
        wire_messages,
        issuer: input.issuer,
        replay_mode: input.replay_mode,
        wire_format: input.wire_format,
    }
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
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
            column: 1,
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
                b'(' => {
                    tokens.push(self.single_token(TokenKind::LParen));
                }
                b')' => {
                    tokens.push(self.single_token(TokenKind::RParen));
                }
                b'[' => {
                    tokens.push(self.single_token(TokenKind::LBracket));
                }
                b']' => {
                    tokens.push(self.single_token(TokenKind::RBracket));
                }
                b'{' => {
                    tokens.push(self.single_token(TokenKind::LBrace));
                }
                b'}' => {
                    tokens.push(self.single_token(TokenKind::RBrace));
                }
                b',' => {
                    tokens.push(self.single_token(TokenKind::Comma));
                }
                b'=' => {
                    tokens.push(self.single_token(TokenKind::Equals));
                }
                b':' => {
                    tokens.push(self.single_token(TokenKind::Colon));
                }
                b';' => {
                    tokens.push(self.single_token(TokenKind::Semicolon));
                }
                b'"' | b'\'' => {
                    tokens.push(self.lex_string()?);
                }
                b'$' => {
                    tokens.push(self.lex_data_path()?);
                }
                b'?' => {
                    tokens.push(self.lex_check_ident()?);
                }
                b'-' | b'0'..=b'9' => {
                    tokens.push(self.lex_number()?);
                }
                b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                    tokens.push(self.lex_ident());
                }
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
                if out.len() > A2UI_MAX_STRING_LEN {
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
            if out.len() > A2UI_MAX_STRING_LEN {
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
                "invalid check/expression function identifier after '?'",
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
            if statements.len() >= self.options.max_statements {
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
            .max_nesting_depth
            .max(self.options.max_data_depth)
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
            if items.len() >= self.options.max_data_entries {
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
            if map.len() >= self.options.max_data_entries {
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
        validate_surface_graph_and_policy("root", &self.components, &canonical_dm, self.options)?;

        Ok(build_compiled_surface(SurfaceBuildInput {
            surface_id: self.options.surface_id.clone(),
            catalog_id: self.options.catalog_id.clone(),
            root: "root".to_string(),
            components: self.components.clone(),
            data_model: canonical_dm,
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
        if depth > self.options.max_nesting_depth {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::DepthLimitExceeded,
                "component nesting depth exceeds maximum limit",
                call.line,
                call.column,
            ));
        }
        if self.components.len() >= self.options.max_components {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::SizeLimitExceeded,
                "component count exceeds maximum limit",
                call.line,
                call.column,
            ));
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
                    let val = self.eval_prop_expr(prop_expr, 0, call.line, call.column)?;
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
        validate_action_policy(&ev.name, &self.options.issuer, ev.line, ev.column)?;
        let mut event_obj = Map::new();
        event_obj.insert("name".to_string(), Value::String(ev.name.clone()));
        if let Some(ctx_map) = &ev.context {
            let mut compiled_ctx = Map::new();
            for (k, v) in ctx_map {
                reject_unsafe_object_key(k)?;
                reject_forged_trust_key(k)?;
                let val = self.eval_prop_expr(v, 1, ev.line, ev.column)?;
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
        if depth > self.options.max_data_depth {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::DepthLimitExceeded,
                "data model nesting depth exceeds maximum limit",
                line,
                column,
            ));
        }
        self.data_entry_count += 1;
        if self.data_entry_count > self.options.max_data_entries {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::SizeLimitExceeded,
                "data model entry count exceeds maximum limit",
                line,
                column,
            ));
        }

        match expr {
            Expr::String(s) => {
                validate_string_security(s)?;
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
        depth: usize,
        line: usize,
        column: usize,
    ) -> Result<Value, A2UiExpressError> {
        if depth > self.options.max_data_depth {
            return Err(A2UiExpressError::at(
                A2UiRejectionCode::DepthLimitExceeded,
                "property expression nesting depth exceeds maximum limit",
                line,
                column,
            ));
        }

        match expr {
            Expr::String(s) => {
                validate_string_security(s)?;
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
                    out.push(self.eval_prop_expr(item, depth + 1, line, column)?);
                }
                Ok(Value::Array(out))
            }
            Expr::Object(map) => {
                let mut out = Map::new();
                for (k, v) in map {
                    reject_unsafe_object_key(k)?;
                    reject_forged_trust_key(k)?;
                    out.insert(k.clone(), self.eval_prop_expr(v, depth + 1, line, column)?);
                }
                Ok(Value::Object(out))
            }
            Expr::CheckCall(check) => self.compile_check_call(check, depth + 1),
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
        depth: usize,
    ) -> Result<Value, A2UiExpressError> {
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
            let val = self.eval_prop_expr(arg, depth + 1, call.line, call.column)?;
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
            let val = self.eval_prop_expr(v, depth + 1, call.line, call.column)?;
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
        "formatCurrency" => &["value", "currency", "decimals"],
        "formatDate" => &["value", "format"],
        "pluralize" => &["count", "one", "other"],
        _ => &["value"],
    }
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
    if raw_list.len() > options.max_components {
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
            if order.len() >= options.max_components {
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
            for item in items {
                let Some(cid) = item.as_str() else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        "children list entries must be component id strings",
                    ));
                };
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
            for item in list {
                let Some(cid) = item.as_str() else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::InvalidLegacyRecord,
                        "explicitList entries must be component id strings",
                    ));
                };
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

fn validate_surface_graph_and_policy(
    root_id: &str,
    components: &[A2UiWireComponent],
    data_model: &Value,
    options: &A2UiCompileOptions,
) -> Result<(), A2UiExpressError> {
    if components.len() > options.max_components {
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

    let mut heights: HashMap<&str, usize> = HashMap::new();
    for node in components {
        if !heights.contains_key(node.id.as_str()) {
            let mut visiting = HashSet::new();
            let _ = check_graph_cycles_and_depth(
                node.id.as_str(),
                &by_id,
                0,
                options.max_nesting_depth,
                &mut visiting,
                &mut heights,
            )?;
        }
    }

    let mut data_entries = 0usize;
    validate_json_value_security(data_model, options, 0, &mut data_entries)?;

    let mut summaries: HashMap<&str, NodeTextSummary> = HashMap::new();
    let mut work_steps = 0usize;
    for node in components {
        validate_component_policy(
            node,
            &by_id,
            data_model,
            options,
            &mut summaries,
            &mut work_steps,
        )?;
    }

    Ok(())
}

fn check_graph_cycles_and_depth<'a>(
    id: &'a str,
    by_id: &HashMap<&'a str, &'a A2UiWireComponent>,
    depth: usize,
    max_depth: usize,
    visiting: &mut HashSet<&'a str>,
    heights: &mut HashMap<&'a str, usize>,
) -> Result<usize, A2UiExpressError> {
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
        let child_height =
            check_graph_cycles_and_depth(child_id, by_id, depth + 1, max_depth, visiting, heights)?;
        max_height = max_height.max(child_height + 1);
    }
    visiting.remove(id);
    heights.insert(id, max_height);
    Ok(max_height)
}

fn validate_component_policy<'a>(
    node: &'a A2UiWireComponent,
    by_id: &HashMap<&'a str, &'a A2UiWireComponent>,
    data_model: &Value,
    options: &A2UiCompileOptions,
    summaries: &mut HashMap<&'a str, NodeTextSummary>,
    work_steps: &mut usize,
) -> Result<(), A2UiExpressError> {
    for (prop_key, prop_val) in &node.props {
        reject_unsafe_object_key(prop_key)?;
        reject_forged_trust_key(prop_key)?;
        validate_prop_value_expressions(prop_val, 0, options.max_data_depth)?;
    }

    for title_key in [
        "title",
        "text",
        "label",
        "subtitle",
        "description",
        "header",
        "heading",
    ] {
        for candidate in collect_resolved_text_candidates(
            node.props.get(title_key),
            data_model,
            options.max_data_depth,
            work_steps,
        )? {
            if is_forbidden_title(&candidate) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::AuthorityMimicry,
                    "component content mimics host authority chrome",
                ));
            }
        }
    }

    if !node.child_ids().is_empty() {
        let ctx = SubtreeSummaryCtx {
            by_id,
            data_model,
            max_depth: options.max_nesting_depth,
            max_data_depth: options.max_data_depth,
        };
        compute_node_text_summary_owned(node.id.as_str(), &ctx, summaries, work_steps, 0)?;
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
                    "combined component text mimics host authority chrome",
                ));
            }
        }

        if node.component == "Button" {
            for txt in summary
                .leaf_texts
                .iter()
                .chain(summary.tight_variants.iter())
                .chain(summary.spaced_variants.iter())
            {
                if is_forbidden_approval_copy(txt) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::AuthorityMimicry,
                        format!("button text '{txt}' mimics approval copy"),
                    ));
                }
            }
        }
    }

    if node.component == "Button" {
        for btn_key in ["label", "text"] {
            for candidate in collect_resolved_text_candidates(
                node.props.get(btn_key),
                data_model,
                options.max_data_depth,
                work_steps,
            )? {
                if is_forbidden_approval_copy(&candidate) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::AuthorityMimicry,
                        format!("button {btn_key} '{candidate}' mimics approval copy"),
                    ));
                }
            }
        }
    }

    if let Some(action_val) = node.props.get("action") {
        let action_name = extract_wire_action_name(action_val).ok_or_else(|| {
            A2UiExpressError::new(
                A2UiRejectionCode::InvalidAction,
                format!("component '{}' has malformed action payload", node.id),
            )
        })?;
        validate_action_policy(&action_name, &options.issuer, 0, 0)?;
    }

    if matches!(
        node.component.as_str(),
        "TextField" | "CheckBox" | "Slider" | "ChoicePicker" | "DateTimeInput"
    ) {
        for variant in collect_resolved_text_candidates(
            node.props.get("variant"),
            data_model,
            options.max_data_depth,
            work_steps,
        )? {
            if matches!(
                normalize_policy_text(&variant).as_str(),
                "password" | "obscured"
            ) {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::SecretFieldForbidden,
                    "obscured/password input fields are forbidden in A2UI surfaces",
                ));
            }
        }
        for key in ["label", "placeholder", "name", "hint"] {
            for candidate in collect_resolved_text_candidates(
                node.props.get(key),
                data_model,
                options.max_data_depth,
                work_steps,
            )? {
                if is_secret_field_hint(&candidate) {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::SecretFieldForbidden,
                        format!("input field '{key}' requests secret credentials"),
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
        validate_media_url_prop(raw_url, data_model)?;
    }

    Ok(())
}

#[derive(Debug, Clone, Default)]
struct NodeTextSummary {
    tight_variants: Vec<String>,
    spaced_variants: Vec<String>,
    leaf_texts: Vec<String>,
}

struct SubtreeSummaryCtx<'ctx, 'node> {
    by_id: &'ctx HashMap<&'node str, &'node A2UiWireComponent>,
    data_model: &'ctx Value,
    max_depth: usize,
    max_data_depth: usize,
}

fn charge_work_step(work_steps: &mut usize) -> Result<(), A2UiExpressError> {
    *work_steps += 1;
    if *work_steps > A2UI_MAX_POLICY_WORK_STEPS {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "surface policy evaluation exceeds maximum work step budget",
        ));
    }
    Ok(())
}

fn combine_variant_sets(
    left: &[String],
    right: &[String],
    separator: &str,
    work_steps: &mut usize,
) -> Result<Vec<String>, A2UiExpressError> {
    if right.is_empty() {
        return Ok(left.to_vec());
    }
    if left.is_empty() {
        return Ok(right.to_vec());
    }
    if left.len().saturating_mul(right.len()) > A2UI_MAX_COMBINATION_BUDGET {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "component branch text combinations exceed maximum budget",
        ));
    }
    let mut out = Vec::with_capacity(left.len() * right.len());
    let mut seen: HashSet<String> = HashSet::new();
    let mut total_bytes = 0usize;
    for lhs in left {
        for rhs in right {
            charge_work_step(work_steps)?;
            let needs_sep = !separator.is_empty() && !lhs.is_empty() && !rhs.is_empty();
            let combined_len = lhs
                .len()
                .saturating_add(rhs.len())
                .saturating_add(if needs_sep { separator.len() } else { 0 });
            if combined_len > A2UI_MAX_TEXT_CANDIDATE_BYTES {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "combined component text exceeds maximum byte budget",
                ));
            }
            total_bytes = total_bytes.saturating_add(combined_len);
            if total_bytes > A2UI_MAX_TEXT_CANDIDATE_BYTES * 2 {
                return Err(A2UiExpressError::new(
                    A2UiRejectionCode::SizeLimitExceeded,
                    "combined component text variants exceed cumulative byte budget",
                ));
            }
            let mut combined = String::with_capacity(combined_len);
            combined.push_str(lhs);
            if needs_sep {
                combined.push_str(separator);
            }
            combined.push_str(rhs);
            if seen.insert(combined.clone()) {
                if out.len() >= A2UI_MAX_COMBINATION_BUDGET {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::SizeLimitExceeded,
                        "distinct combined text variants exceed maximum budget",
                    ));
                }
                out.push(combined);
            }
        }
    }
    Ok(out)
}

fn push_unique_bounded(
    target: &mut Vec<String>,
    seen: &mut HashSet<String>,
    total_bytes: &mut usize,
    value: &str,
) -> Result<(), A2UiExpressError> {
    if seen.contains(value) {
        return Ok(());
    }
    if target.len() >= A2UI_MAX_COMBINATION_BUDGET {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "collected subtree text count exceeds maximum budget",
        ));
    }
    *total_bytes = total_bytes.saturating_add(value.len());
    if *total_bytes > A2UI_MAX_TEXT_CANDIDATE_BYTES * 2 {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "collected subtree text bytes exceed maximum budget",
        ));
    }
    let owned = value.to_string();
    seen.insert(owned.clone());
    target.push(owned);
    Ok(())
}

fn compute_node_text_summary_owned<'a>(
    id: &'a str,
    ctx: &SubtreeSummaryCtx<'_, 'a>,
    memo: &mut HashMap<&'a str, NodeTextSummary>,
    work_steps: &mut usize,
    depth: usize,
) -> Result<(), A2UiExpressError> {
    charge_work_step(work_steps)?;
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
    let mut leaf_bytes = 0usize;

    for key in ["text", "label", "title"] {
        let candidates = collect_resolved_text_candidates(
            node.props.get(key),
            ctx.data_model,
            ctx.max_data_depth,
            work_steps,
        )?;
        if !candidates.is_empty() {
            for item in &candidates {
                push_unique_bounded(&mut leaf_texts, &mut leaf_seen, &mut leaf_bytes, item)?;
            }
            tight_variants = combine_variant_sets(&tight_variants, &candidates, "", work_steps)?;
            spaced_variants = combine_variant_sets(&spaced_variants, &candidates, " ", work_steps)?;
        }
    }

    for child_id in node.child_ids() {
        compute_node_text_summary_owned(child_id, ctx, memo, work_steps, depth + 1)?;
        let child_summary = memo.get(child_id).cloned().unwrap_or_default();
        for item in &child_summary.leaf_texts {
            push_unique_bounded(&mut leaf_texts, &mut leaf_seen, &mut leaf_bytes, item)?;
        }
        tight_variants = combine_variant_sets(
            &tight_variants,
            &child_summary.tight_variants,
            "",
            work_steps,
        )?;
        spaced_variants = combine_variant_sets(
            &spaced_variants,
            &child_summary.spaced_variants,
            " ",
            work_steps,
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

fn validate_prop_value_expressions(
    val: &Value,
    depth: usize,
    max_depth: usize,
) -> Result<(), A2UiExpressError> {
    if depth > max_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "expression nesting depth exceeds maximum limit",
        ));
    }
    match val {
        Value::String(s) => validate_string_security(s),
        Value::Array(items) => {
            for item in items {
                validate_prop_value_expressions(item, depth + 1, max_depth)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            reject_forged_trust_keys_in_map(map)?;
            if let Some(ptr_val) = map.get("@path") {
                if map.len() != 1 {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnsafePointer,
                        "@path binding object must contain only '@path'",
                    ));
                }
                let Some(ptr) = ptr_val.as_str() else {
                    return Err(A2UiExpressError::new(
                        A2UiRejectionCode::UnsafePointer,
                        "@path value must be a JSON pointer string",
                    ));
                };
                validate_json_pointer(ptr)?;
                return Ok(());
            }
            if let Some(call_val) = map.get("@call") {
                let Some(func) = call_val.as_str() else {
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
                for (k, v) in map {
                    if k != "@call" && k != "args" {
                        return Err(A2UiExpressError::new(
                            A2UiRejectionCode::InvalidProps,
                            format!("unexpected key '{k}' in @call expression"),
                        ));
                    }
                    if k == "args" {
                        if !v.is_object() {
                            return Err(A2UiExpressError::new(
                                A2UiRejectionCode::InvalidProps,
                                "@call 'args' must be a JSON object",
                            ));
                        }
                        validate_prop_value_expressions(v, depth + 1, max_depth)?;
                    }
                }
                return Ok(());
            }
            for (k, v) in map {
                reject_unsafe_object_key(k)?;
                validate_prop_value_expressions(v, depth + 1, max_depth)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_json_value_security(
    val: &Value,
    options: &A2UiCompileOptions,
    depth: usize,
    entries: &mut usize,
) -> Result<(), A2UiExpressError> {
    if depth > options.max_data_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "JSON value nesting depth exceeds maximum limit",
        ));
    }
    *entries += 1;
    if *entries > options.max_data_entries * 4 {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "JSON value exceeds maximum node count",
        ));
    }
    match val {
        Value::String(s) => validate_string_security(s),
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

fn validate_action_policy(
    action_name: &str,
    issuer: &A2UiSurfaceIssuer,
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
    if !issuer.is_host_template() && is_privileged_action_name(action_name) {
        return Err(err_at(
            A2UiRejectionCode::PrivilegedActionForbidden,
            format!("untrusted model surface cannot bind privileged action '{action_name}'"),
        ));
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

fn push_bounded_str(
    buf: &mut String,
    piece: &str,
    max_bytes: usize,
) -> Result<(), A2UiExpressError> {
    if buf.len().saturating_add(piece.len()) > max_bytes {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "template interpolation exceeds maximum expanded byte budget",
        ));
    }
    buf.push_str(piece);
    Ok(())
}

fn expand_template_interpolations(
    template: &str,
    data_model: &Value,
    max_bytes: usize,
) -> Result<Option<String>, A2UiExpressError> {
    if !template.contains("${/") {
        return Ok(None);
    }
    let mut expanded = String::with_capacity(template.len().min(max_bytes));
    let mut rest = template;
    while let Some(start) = rest.find("${/") {
        push_bounded_str(&mut expanded, &rest[..start], max_bytes)?;
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find('}') else {
            push_bounded_str(&mut expanded, &rest[start..], max_bytes)?;
            return Ok(Some(expanded));
        };
        let pointer = &after_open[..end];
        if let Some(resolved) = resolve_json_pointer(data_model, pointer) {
            match resolved {
                Value::String(s) => push_bounded_str(&mut expanded, s, max_bytes)?,
                Value::Number(n) => push_bounded_str(&mut expanded, &n.to_string(), max_bytes)?,
                Value::Bool(b) => {
                    push_bounded_str(&mut expanded, if *b { "true" } else { "false" }, max_bytes)?;
                }
                _ => {}
            }
        }
        rest = &after_open[end + 1..];
    }
    push_bounded_str(&mut expanded, rest, max_bytes)?;
    Ok(Some(expanded))
}

struct TextCandidateBudget {
    total_bytes: usize,
    visited_nodes: usize,
}

impl TextCandidateBudget {
    fn new() -> Self {
        Self {
            total_bytes: 0,
            visited_nodes: 0,
        }
    }

    fn visit_node(&mut self) -> Result<(), A2UiExpressError> {
        self.visited_nodes += 1;
        if self.visited_nodes > A2UI_MAX_DATA_ENTRIES * 4 {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::SizeLimitExceeded,
                "text candidate extraction exceeds maximum node budget",
            ));
        }
        Ok(())
    }

    fn charge_bytes(&mut self, bytes: usize) -> Result<(), A2UiExpressError> {
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        if self.total_bytes > A2UI_MAX_TEXT_CANDIDATE_BYTES {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::SizeLimitExceeded,
                "text candidate extraction exceeds maximum byte budget",
            ));
        }
        Ok(())
    }
}

fn push_candidate_unique(
    out: &mut Vec<String>,
    value: String,
    budget: &mut TextCandidateBudget,
) -> Result<(), A2UiExpressError> {
    budget.charge_bytes(value.len())?;
    if out.iter().any(|existing| existing == &value) {
        return Ok(());
    }
    if out.len() >= A2UI_MAX_TEXT_CANDIDATES_PER_NODE {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "expression produces more text branch candidates than allowed",
        ));
    }
    out.push(value);
    Ok(())
}

fn collect_resolved_text_candidates(
    raw: Option<&Value>,
    data_model: &Value,
    max_depth: usize,
    work_steps: &mut usize,
) -> Result<Vec<String>, A2UiExpressError> {
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let mut budget = TextCandidateBudget::new();
    collect_text_candidates_inner(
        val,
        data_model,
        0,
        max_depth,
        &mut out,
        &mut budget,
        work_steps,
    )?;
    Ok(out)
}

fn collect_text_candidates_inner(
    val: &Value,
    data_model: &Value,
    depth: usize,
    max_depth: usize,
    out: &mut Vec<String>,
    budget: &mut TextCandidateBudget,
    work_steps: &mut usize,
) -> Result<(), A2UiExpressError> {
    charge_work_step(work_steps)?;
    if depth > max_depth {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::DepthLimitExceeded,
            "text candidate extraction exceeds maximum nesting depth",
        ));
    }
    budget.visit_node()?;
    match val {
        Value::String(s) => {
            push_candidate_unique(out, s.clone(), budget)?;
            if let Some(expanded) =
                expand_template_interpolations(s, data_model, A2UI_MAX_TEMPLATE_EXPAND_BYTES)?
            {
                push_candidate_unique(out, expanded, budget)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                collect_text_candidates_inner(
                    item,
                    data_model,
                    depth + 1,
                    max_depth,
                    out,
                    budget,
                    work_steps,
                )?;
            }
            Ok(())
        }
        Value::Object(map) => {
            if let Some(ptr) = extract_path_pointer(val) {
                if let Some(resolved) = resolve_json_pointer(data_model, ptr) {
                    collect_text_candidates_inner(
                        resolved,
                        data_model,
                        depth + 1,
                        max_depth,
                        out,
                        budget,
                        work_steps,
                    )?;
                }
                return Ok(());
            }
            if let Some(func) = map.get("@call").and_then(Value::as_str) {
                if let Some(args) = map.get("args").and_then(Value::as_object) {
                    match func {
                        "if" => {
                            for branch_key in ["then", "else"] {
                                if let Some(branch) = args.get(branch_key) {
                                    collect_text_candidates_inner(
                                        branch,
                                        data_model,
                                        depth + 1,
                                        max_depth,
                                        out,
                                        budget,
                                        work_steps,
                                    )?;
                                }
                            }
                        }
                        "pluralize" => {
                            for branch_key in ["zero", "one", "two", "few", "many", "other"] {
                                if let Some(branch) = args.get(branch_key) {
                                    collect_text_candidates_inner(
                                        branch,
                                        data_model,
                                        depth + 1,
                                        max_depth,
                                        out,
                                        budget,
                                        work_steps,
                                    )?;
                                }
                            }
                        }
                        "formatString" | "formatNumber" | "formatCurrency" | "formatDate"
                        | "upper" | "lower" | "trim" => {
                            if let Some(v) = args.get("value") {
                                collect_text_candidates_inner(
                                    v,
                                    data_model,
                                    depth + 1,
                                    max_depth,
                                    out,
                                    budget,
                                    work_steps,
                                )?;
                            } else {
                                for v in args.values() {
                                    collect_text_candidates_inner(
                                        v,
                                        data_model,
                                        depth + 1,
                                        max_depth,
                                        out,
                                        budget,
                                        work_steps,
                                    )?;
                                }
                            }
                        }
                        _ => {
                            for v in args.values() {
                                collect_text_candidates_inner(
                                    v,
                                    data_model,
                                    depth + 1,
                                    max_depth,
                                    out,
                                    budget,
                                    work_steps,
                                )?;
                            }
                        }
                    }
                }
                return Ok(());
            }
            for v in map.values() {
                collect_text_candidates_inner(
                    v,
                    data_model,
                    depth + 1,
                    max_depth,
                    out,
                    budget,
                    work_steps,
                )?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_media_url_prop(raw: &Value, data_model: &Value) -> Result<(), A2UiExpressError> {
    if let Some(s) = raw.as_str() {
        if s.contains("${/") {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafeUrlScheme,
                "template interpolation is forbidden in media URL",
            ));
        }
        return validate_media_url(s);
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
        if url.contains("${/") {
            return Err(A2UiExpressError::new(
                A2UiRejectionCode::UnsafeUrlScheme,
                "template interpolation is forbidden in media URL",
            ));
        }
        return validate_media_url(url);
    }
    Err(A2UiExpressError::new(
        A2UiRejectionCode::UnsafeUrlScheme,
        "media URL must be a literal string or resolved @path, not a @call expression",
    ))
}

fn resolve_json_pointer<'a>(data_model: &'a Value, pointer: &str) -> Option<&'a Value> {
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
    validate_string_security(trimmed)?;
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

fn normalize_policy_text(text: &str) -> String {
    text.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn validate_string_security(s: &str) -> Result<(), A2UiExpressError> {
    if s.len() > A2UI_MAX_STRING_LEN {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::SizeLimitExceeded,
            "string value exceeds maximum allowed length",
        ));
    }
    if has_unsafe_control_or_bidi(s) {
        return Err(A2UiExpressError::new(
            A2UiRejectionCode::UnsafeControlChars,
            "string contains unsafe null or bidi override characters",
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
    Ok(())
}

fn validate_media_url(url: &str) -> Result<(), A2UiExpressError> {
    validate_string_security(url)?;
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
    if has_unsafe_control_or_bidi(key) {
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

fn reject_forged_trust_key(key: &str) -> Result<(), A2UiExpressError> {
    let normalized = key.trim().to_ascii_lowercase();
    if FORBIDDEN_TRUST_FIELD_KEYS.contains(&normalized.as_str()) {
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

pub fn is_forbidden_approval_copy(label: &str) -> bool {
    let normalized = normalize_policy_text(label);
    FORBIDDEN_APPROVAL_WORDS
        .iter()
        .any(|word| normalized.contains(word))
}

pub fn is_forbidden_title(title: &str) -> bool {
    let normalized = normalize_policy_text(title);
    FORBIDDEN_TITLE_PHRASES
        .iter()
        .any(|phrase| normalized.contains(phrase))
}

pub fn is_privileged_action_name(action: &str) -> bool {
    let normalized = action.trim().to_ascii_lowercase();
    let segments: Vec<&str> = normalized
        .split(['.', ':', '/', '-', '_'])
        .filter(|s| !s.is_empty())
        .collect();
    let Some(&first) = segments.first() else {
        return false;
    };
    if PRIVILEGED_ACTION_ROOTS.contains(&first) {
        return true;
    }
    if segments.len() >= 2 {
        let pair = (first, segments[1]);
        if PRIVILEGED_ACTION_PAIRS.contains(&pair) {
            return true;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn official_express_example_compiles_without_surface_directive() {
        let src = r#"
<a2ui>
  $/flight/number = "NH 105"
  $/flight/gate = "B12"
  root = Card(
    Column([
      Text($/flight/number),
      Text($/flight/gate, "caption"),
      Button(Text("Board now"), action=Event("check_in", {flight: $/flight/number}))
    ])
  )
</a2ui>
"#;
        let opts = A2UiCompileOptions::for_untrusted_model("flight-card");
        let compiled = compile_a2ui_express(src, &opts).expect("compile official example");

        assert_eq!(compiled.version, A2UI_WIRE_VERSION);
        assert_eq!(compiled.surface_id, "flight-card");
        assert_eq!(compiled.root, "root");
        assert_eq!(compiled.wire_format, A2UiWireFormat::V1BundledCreateSurface);
        assert_eq!(compiled.wire_messages.len(), 1);
        assert_eq!(compiled.components.len(), 6);
        assert_eq!(
            compiled.data_model,
            json!({
                "flight": {
                    "gate": "B12",
                    "number": "NH 105"
                }
            })
        );

        let wire = compiled.to_wire_json_messages();
        assert_eq!(wire[0]["version"], "1.0");
        assert_eq!(wire[0]["createSurface"]["surfaceId"], "flight-card");
        assert_eq!(wire[0]["createSurface"]["root"], "root");
        assert_eq!(
            wire[0]["createSurface"]["components"]
                .as_array()
                .unwrap()
                .len(),
            6
        );
        assert_eq!(
            wire[0]["createSurface"]["dataModel"]["flight"]["gate"],
            "B12"
        );
    }

    #[test]
    fn compilation_is_byte_for_byte_deterministic() {
        let src = r#"
$/z = {b: [1, [2, 3]], a: true}
$/a = "first"
header = Text($/a, "h2")
root = Card(Column([header, Button(Text("Continue"), action=Event("next", {z: $/z, a: $/a}))]))
"#;
        let opts = A2UiCompileOptions::for_untrusted_model("det-1");
        let first = compile_a2ui_express(src, &opts)
            .expect("first compile")
            .to_deterministic_json()
            .expect("json 1");
        let second = compile_a2ui_express(src, &opts)
            .expect("second compile")
            .to_deterministic_json()
            .expect("json 2");
        assert_eq!(first, second);
    }

    #[test]
    fn standalone_surface_directive_is_rejected_as_non_official_syntax() {
        let src = r#"
<a2ui>
  surface("custom-id")
  root = Card(Text("Hello"))
</a2ui>
"#;
        let err = compile_a2ui_express(src, &A2UiCompileOptions::default())
            .expect_err("surface(...) must not be accepted as official Express");
        assert_eq!(err.code, A2UiRejectionCode::UnsupportedSyntax);
    }

    #[test]
    fn extracts_express_and_direct_json_ignoring_markdown_fences() {
        let doc = concat!(
            "Prose before.\n",
            "```html\n<a2ui>\nroot = Card(Text(\"ignored in fence\"))\n</a2ui>\n```\n",
            "<a2ui>\nroot = Card(Text(\"live\"))\n</a2ui>\n",
            "Middle.\n",
            "<a2ui-json>{\"components\":[]}</a2ui-json>\n",
            "After."
        );
        let extracted = extract_a2ui_document_blocks(doc).expect("extract blocks");
        assert_eq!(extracted.express_blocks.len(), 1);
        assert_eq!(extracted.direct_json_blocks.len(), 1);
        assert!(extracted.express_blocks[0].source.contains("live"));
        assert!(extracted.text_without_blocks.contains("ignored in fence"));
        assert!(
            !extracted
                .text_without_blocks
                .contains("<a2ui>\nroot = Card(Text(\"live\"))")
        );
    }

    #[test]
    fn forbids_modal_approval_button_and_approval_copy() {
        let opts = A2UiCompileOptions::default();

        let modal_err =
            compile_a2ui_express("root = Modal(Text(\"hi\"))", &opts).expect_err("Modal rejected");
        assert_eq!(modal_err.code, A2UiRejectionCode::RejectedCatalogComponent);

        let approval_btn_err = compile_a2ui_express("root = Card(approval_button(\"Run\"))", &opts)
            .expect_err("approval_button rejected");
        assert_eq!(approval_btn_err.code, A2UiRejectionCode::AuthorityMimicry);

        let copy_err = compile_a2ui_express(
            "root = Card(Button(Text(\"승인\"), action=Event(\"choice.submit\")))",
            &opts,
        )
        .expect_err("Korean approval copy rejected");
        assert_eq!(copy_err.code, A2UiRejectionCode::AuthorityMimicry);

        let indirect_copy_err = compile_a2ui_express(
            "$/lbl = \"Approve\"\nroot = Card(Button(Text($/lbl), action=Event(\"choice.submit\")))",
            &opts,
        )
        .expect_err("indirect $/path approval copy rejected");
        assert_eq!(indirect_copy_err.code, A2UiRejectionCode::AuthorityMimicry);
    }

    #[test]
    fn forbids_surface_trust_payload_field_everywhere() {
        let opts = A2UiCompileOptions::default();

        let dm_err = compile_a2ui_express(
            "$/surfaceTrust = \"host_trusted\"\nroot = Card(Text(\"hello\"))",
            &opts,
        )
        .expect_err("surfaceTrust in dataModel rejected");
        assert_eq!(dm_err.code, A2UiRejectionCode::ForgedTrustField);

        let prop_err = compile_a2ui_express(
            "root = Card(Text(\"hello\"), surfaceTrust=\"host_trusted\")",
            &opts,
        )
        .expect_err("surfaceTrust keyword prop rejected");
        assert_eq!(prop_err.code, A2UiRejectionCode::ForgedTrustField);

        let wire_err = validate_stored_record(
            &json!({
                "version": "1.0",
                "createSurface": {
                    "surfaceId": "s1",
                    "surfaceTrust": "host_trusted",
                    "root": "root",
                    "components": [{ "id": "root", "component": "Card" }]
                }
            }),
            &opts,
        )
        .expect_err("surfaceTrust in wire createSurface rejected");
        assert_eq!(wire_err.code, A2UiRejectionCode::ForgedTrustField);
    }
}
