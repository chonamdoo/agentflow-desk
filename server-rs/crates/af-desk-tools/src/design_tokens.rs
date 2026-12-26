use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

pub const COLORS_SCHEMA: &str = "agentflow.design.colors.v1";
pub const PRIMITIVES_SCHEMA: &str = "agentflow.design.primitives.v1";

pub const COLORS_SOURCE_REL: &str = "design/tokens/colors.json";
pub const PRIMITIVES_SOURCE_REL: &str = "design/tokens/primitives.json";

pub const WEB_TOKENS_OUT_REL: &str = "app/apps/web/src/styles/generated-tokens.css";
pub const GPUI_TOKENS_OUT_REL: &str =
    "experiments/desk-gpui/crates/desk-ui-kit/src/generated_tokens.rs";
pub const ANDROID_TOKENS_OUT_REL: &str = "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowTokens.kt";
pub const IOS_TOKENS_OUT_REL: &str =
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowTokens.swift";

pub const WEB_WIRING_REL: &str = "app/apps/web/src/index.css";
pub const GPUI_WIRING_REL: &str = "experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs";
pub const ANDROID_WIRING_REL: &str = "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/AgentFlowTheme.kt";
pub const IOS_WIRING_REL: &str =
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/Theme.swift";

const REQUIRED_COLOR_IDS: [&str; 44] = [
    "bg",
    "sunk",
    "s1",
    "s2",
    "s3",
    "fg",
    "fg2",
    "fg3",
    "fg4",
    "hl",
    "hl2",
    "line",
    "line2",
    "hov",
    "sel",
    "tint",
    "edge",
    "scrim_bg",
    "ember",
    "ember_ink",
    "action",
    "action_ink",
    "ring",
    "tile_bg",
    "tile_fg",
    "running",
    "needs",
    "done",
    "failed",
    "idle",
    "refusal",
    "sealed",
    "human",
    "merged",
    "taint",
    "diff_add",
    "diff_del",
    "agent_1",
    "agent_2",
    "agent_3",
    "agent_4",
    "agent_5",
    "agent_6",
    "agent_7",
];

const REQUIRED_RADIUS_IDS: [&str; 7] = ["xs", "sm", "md", "lg", "xl", "xxl", "pill"];

const REQUIRED_TYPOGRAPHY_IDS: [&str; 8] =
    ["hero", "display", "h2", "title", "body", "ui", "xs2", "xs3"];

const REQUIRED_BORDER_IDS: [&str; 3] = ["hairline", "focus", "thick"];

const REQUIRED_DURATION_IDS: [&str; 4] = ["dur_1", "dur_2", "dur_3", "dur_4"];

const REQUIRED_OPACITY_IDS: [&str; 5] = ["tint_bg", "tint_border", "disabled", "muted", "scrim"];

const REQUIRED_COMPONENT_SIZE_IDS: [&str; 14] = [
    "icon_sm",
    "icon_md",
    "icon_lg",
    "control_sm",
    "control_md",
    "control_lg",
    "avatar_sm",
    "avatar_md",
    "composer_max_width",
    "composer_min_height",
    "composer_radius",
    "composer_button",
    "composer_compact_button",
    "composer_panel",
];

const VALID_COLOR_GROUPS: [&str; 7] = [
    "surface",
    "foreground",
    "chrome",
    "brand_action",
    "status",
    "diff",
    "agent",
];

const TERMINAL_ANSI_IDS: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "bright_black",
    "bright_red",
    "bright_green",
    "bright_yellow",
    "bright_blue",
    "bright_magenta",
    "bright_cyan",
    "bright_white",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TokenTarget {
    Web,
    Gpui,
    Android,
    Ios,
}

impl TokenTarget {
    pub const ALL: [TokenTarget; 4] = [
        TokenTarget::Web,
        TokenTarget::Gpui,
        TokenTarget::Android,
        TokenTarget::Ios,
    ];

    pub fn rel_path(self) -> &'static str {
        match self {
            TokenTarget::Web => WEB_TOKENS_OUT_REL,
            TokenTarget::Gpui => GPUI_TOKENS_OUT_REL,
            TokenTarget::Android => ANDROID_TOKENS_OUT_REL,
            TokenTarget::Ios => IOS_TOKENS_OUT_REL,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            TokenTarget::Web => "web",
            TokenTarget::Gpui => "gpui",
            TokenTarget::Android => "android",
            TokenTarget::Ios => "ios",
        }
    }

    pub fn parse_name(raw: &str) -> Option<Self> {
        match raw {
            "web" => Some(TokenTarget::Web),
            "gpui" => Some(TokenTarget::Gpui),
            "android" => Some(TokenTarget::Android),
            "ios" => Some(TokenTarget::Ios),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetSelection {
    Present,
    Explicit(BTreeSet<TokenTarget>),
}

impl TargetSelection {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("empty --targets value".to_string());
        }
        if trimmed == "present" {
            return Ok(Self::Present);
        }
        if trimmed == "all" {
            return Ok(Self::Explicit(TokenTarget::ALL.into_iter().collect()));
        }
        let mut set = BTreeSet::new();
        for part in trimmed.split(',') {
            let item = part.trim();
            if item.is_empty() {
                return Err(format!("invalid empty target in --targets {raw:?}"));
            }
            if item == "all" {
                set.extend(TokenTarget::ALL);
            } else if let Some(target) = TokenTarget::parse_name(item) {
                set.insert(target);
            } else {
                return Err(format!(
                    "unknown target {item:?}; expected web, gpui, android, ios, all, or present"
                ));
            }
        }
        Ok(Self::Explicit(set))
    }

    pub fn resolve_for_check(&self, repo_root: &Path) -> Vec<TokenTarget> {
        match self {
            Self::Explicit(set) => set.iter().copied().collect(),
            Self::Present => {
                let mut out = vec![TokenTarget::Web];
                for target in [TokenTarget::Gpui, TokenTarget::Android, TokenTarget::Ios] {
                    if repo_root.join(target.rel_path()).exists() {
                        out.push(target);
                    }
                }
                out
            }
        }
    }

    pub fn resolve_for_write(&self, repo_root: &Path) -> Vec<TokenTarget> {
        self.resolve_for_check(repo_root)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformSymbols {
    pub css: String,
    pub rust: String,
    pub kotlin: String,
    pub swift: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformColorValues {
    pub web: String,
    pub gpui: String,
    pub android: String,
    pub ios: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorToken {
    pub id: String,
    pub group: String,
    pub symbols: PlatformSymbols,
    pub light: PlatformColorValues,
    pub dark: PlatformColorValues,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorsSpec {
    pub schema: String,
    pub tokens: Vec<ColorToken>,
    pub terminal: Vec<TerminalColorToken>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopColorValues {
    pub web: String,
    pub gpui: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalColorToken {
    pub id: String,
    pub css: String,
    pub light: DesktopColorValues,
    pub dark: DesktopColorValues,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformU32Values {
    pub web: u32,
    pub gpui: u32,
    pub android: u32,
    pub ios: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RadiusToken {
    pub id: String,
    pub symbols: PlatformSymbols,
    pub values: PlatformU32Values,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypographySymbols {
    pub css_size: String,
    pub css_line_height: String,
    pub rust_size: String,
    pub rust_line_height: String,
    pub kotlin: String,
    pub swift: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SizeLineHeight {
    pub size: f64,
    pub line_height: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SizeOnly {
    pub size: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypographyValues {
    pub web: SizeLineHeight,
    pub gpui: SizeLineHeight,
    pub android: SizeLineHeight,
    pub ios: SizeOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimitiveTargets {
    #[default]
    All,
    WebGpui,
}

impl PrimitiveTargets {
    fn validate(self, id: &str, required: &[&str]) -> Result<(), String> {
        if self != Self::All && required.contains(&id) {
            return Err(format!("required token {id:?} must target all platforms"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypographyToken {
    pub id: String,
    #[serde(default)]
    pub targets: PrimitiveTargets,
    pub symbols: TypographySymbols,
    pub values: TypographyValues,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BorderToken {
    pub id: String,
    pub px: f64,
    pub symbols: PlatformSymbols,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DurationToken {
    pub id: String,
    #[serde(default)]
    pub targets: PrimitiveTargets,
    pub ms: u64,
    pub symbols: PlatformSymbols,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpacityToken {
    pub id: String,
    pub value: f64,
    pub symbols: PlatformSymbols,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentSizeToken {
    pub id: String,
    #[serde(default)]
    pub targets: PrimitiveTargets,
    pub symbols: PlatformSymbols,
    pub values: PlatformU32Values,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScalarMotionToken {
    pub value: f64,
    pub symbols: PlatformSymbols,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionSpec {
    pub press_scale: ScalarMotionToken,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrimitivesSpec {
    pub schema: String,
    pub radii: Vec<RadiusToken>,
    pub typography: Vec<TypographyToken>,
    pub borders: Vec<BorderToken>,
    pub durations: Vec<DurationToken>,
    pub opacity: Vec<OpacityToken>,
    pub component_sizes: Vec<ComponentSizeToken>,
    pub motion: MotionSpec,
}

impl PrimitivesSpec {
    pub fn mobile_typography(&self) -> impl Iterator<Item = &TypographyToken> {
        self.typography
            .iter()
            .filter(|t| t.targets == PrimitiveTargets::All)
    }

    pub fn mobile_durations(&self) -> impl Iterator<Item = &DurationToken> {
        self.durations
            .iter()
            .filter(|t| t.targets == PrimitiveTargets::All)
    }

    pub fn mobile_component_sizes(&self) -> impl Iterator<Item = &ComponentSizeToken> {
        self.component_sizes
            .iter()
            .filter(|t| t.targets == PrimitiveTargets::All)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesignTokensBundle {
    pub colors: ColorsSpec,
    pub primitives: PrimitivesSpec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TokenDriftKind {
    Missing,
    Modified,
    WiringDrift,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TokenDriftEntry {
    pub path: String,
    pub kind: TokenDriftKind,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckOptions {
    pub strict_wiring: bool,
    pub check_wiring: bool,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            strict_wiring: false,
            check_wiring: true,
        }
    }
}

pub fn load_bundle(
    colors_path: &Path,
    primitives_path: &Path,
) -> Result<DesignTokensBundle, String> {
    let raw_colors = fs::read_to_string(colors_path)
        .map_err(|err| format!("read colors spec {}: {err}", colors_path.display()))?;
    let colors: ColorsSpec = serde_json::from_str(&raw_colors)
        .map_err(|err| format!("parse colors spec {}: {err}", colors_path.display()))?;

    let raw_primitives = fs::read_to_string(primitives_path)
        .map_err(|err| format!("read primitives spec {}: {err}", primitives_path.display()))?;
    let primitives: PrimitivesSpec = serde_json::from_str(&raw_primitives)
        .map_err(|err| format!("parse primitives spec {}: {err}", primitives_path.display()))?;

    let bundle = DesignTokensBundle { colors, primitives };
    validate_bundle(&bundle)?;
    Ok(bundle)
}

pub fn validate_bundle(bundle: &DesignTokensBundle) -> Result<(), String> {
    validate_colors(&bundle.colors)?;
    validate_primitives(&bundle.primitives)?;

    let mut css_vars = BTreeSet::new();
    for token in &bundle.colors.tokens {
        if !css_vars.insert(token.symbols.css.as_str()) {
            return Err(format!("duplicate css var {:?}", token.symbols.css));
        }
    }
    for token in &bundle.colors.terminal {
        if !css_vars.insert(token.css.as_str()) {
            return Err(format!("duplicate css var {:?}", token.css));
        }
    }
    for token in &bundle.primitives.radii {
        if !css_vars.insert(token.symbols.css.as_str()) {
            return Err(format!("duplicate css var {:?}", token.symbols.css));
        }
    }
    for token in &bundle.primitives.typography {
        if !css_vars.insert(token.symbols.css_size.as_str()) {
            return Err(format!("duplicate css var {:?}", token.symbols.css_size));
        }
        if !css_vars.insert(token.symbols.css_line_height.as_str()) {
            return Err(format!(
                "duplicate css var {:?}",
                token.symbols.css_line_height
            ));
        }
    }
    for token in &bundle.primitives.borders {
        if !css_vars.insert(token.symbols.css.as_str()) {
            return Err(format!("duplicate css var {:?}", token.symbols.css));
        }
    }
    for token in &bundle.primitives.durations {
        if !css_vars.insert(token.symbols.css.as_str()) {
            return Err(format!("duplicate css var {:?}", token.symbols.css));
        }
    }
    for token in &bundle.primitives.opacity {
        if !css_vars.insert(token.symbols.css.as_str()) {
            return Err(format!("duplicate css var {:?}", token.symbols.css));
        }
    }
    for token in &bundle.primitives.component_sizes {
        if !css_vars.insert(token.symbols.css.as_str()) {
            return Err(format!("duplicate css var {:?}", token.symbols.css));
        }
    }
    if !css_vars.insert(bundle.primitives.motion.press_scale.symbols.css.as_str()) {
        return Err(format!(
            "duplicate css var {:?}",
            bundle.primitives.motion.press_scale.symbols.css
        ));
    }

    validate_web_color_refs(&bundle.colors)?;

    Ok(())
}

fn parse_css_var_ref(raw: &str) -> Option<&str> {
    let inner = raw.strip_prefix("var(")?.strip_suffix(')')?;
    if is_valid_css_var(inner) {
        Some(inner)
    } else {
        None
    }
}

fn validate_ref_graph(theme: &str, refs: &BTreeMap<&str, &str>) -> Result<(), String> {
    for &start in refs.keys() {
        let mut visited = BTreeSet::new();
        let mut current = start;
        while let Some(&next) = refs.get(current) {
            if !visited.insert(current) {
                return Err(format!(
                    "cyclic {theme}.web css var reference involving {:?}",
                    start
                ));
            }
            current = next;
        }
    }
    Ok(())
}

fn validate_web_color_refs(colors: &ColorsSpec) -> Result<(), String> {
    let token_css_vars: BTreeSet<&str> = colors
        .tokens
        .iter()
        .map(|t| t.symbols.css.as_str())
        .collect();
    let terminal_css_vars: BTreeSet<&str> =
        colors.terminal.iter().map(|t| t.css.as_str()).collect();
    let mut light_refs: BTreeMap<&str, &str> = BTreeMap::new();
    let mut dark_refs: BTreeMap<&str, &str> = BTreeMap::new();
    for token in &colors.tokens {
        for (theme, raw, refs) in [
            ("light", token.light.web.as_str(), &mut light_refs),
            ("dark", token.dark.web.as_str(), &mut dark_refs),
        ] {
            if let Some(target) = parse_css_var_ref(raw) {
                if !token_css_vars.contains(target) {
                    return Err(format!(
                        "color {:?} {theme}.web references undefined color css var {:?}",
                        token.id, target
                    ));
                }
                refs.insert(token.symbols.css.as_str(), target);
            }
        }
    }
    for token in &colors.terminal {
        for (theme, raw, refs) in [
            ("light", token.light.web.as_str(), &mut light_refs),
            ("dark", token.dark.web.as_str(), &mut dark_refs),
        ] {
            if let Some(target) = parse_css_var_ref(raw) {
                if !token_css_vars.contains(target) && !terminal_css_vars.contains(target) {
                    return Err(format!(
                        "terminal color {:?} {theme}.web references undefined color css var {:?}",
                        token.id, target
                    ));
                }
                refs.insert(token.css.as_str(), target);
            }
        }
    }
    validate_ref_graph("light", &light_refs)?;
    validate_ref_graph("dark", &dark_refs)?;
    Ok(())
}

fn validate_colors(spec: &ColorsSpec) -> Result<(), String> {
    if spec.schema != COLORS_SCHEMA {
        return Err(format!(
            "unsupported colors schema {:?}; expected {:?}",
            spec.schema, COLORS_SCHEMA
        ));
    }
    if spec.tokens.is_empty() {
        return Err("colors tokens list must not be empty".to_string());
    }

    let mut seen_ids = BTreeSet::new();
    let mut seen_css = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();
    let mut agent_ids = Vec::new();

    for token in &spec.tokens {
        if !is_valid_ascii_ident(&token.id) {
            return Err(format!("invalid color token id {:?}", token.id));
        }
        if !VALID_COLOR_GROUPS.contains(&token.group.as_str()) {
            return Err(format!(
                "invalid color group {:?} on token {:?}",
                token.group, token.id
            ));
        }
        if !is_valid_css_var(&token.symbols.css) {
            return Err(format!("invalid css var {:?}", token.symbols.css));
        }
        if !is_valid_ascii_ident(&token.symbols.rust) {
            return Err(format!("invalid rust field {:?}", token.symbols.rust));
        }
        if !is_valid_ascii_ident(&token.symbols.kotlin) {
            return Err(format!("invalid kotlin ident {:?}", token.symbols.kotlin));
        }
        if !is_valid_ascii_ident(&token.symbols.swift) {
            return Err(format!("invalid swift ident {:?}", token.symbols.swift));
        }

        if !seen_ids.insert(token.id.as_str()) {
            return Err(format!("duplicate color token id {:?}", token.id));
        }
        if !seen_css.insert(token.symbols.css.as_str()) {
            return Err(format!("duplicate color css var {:?}", token.symbols.css));
        }
        if !seen_rust.insert(token.symbols.rust.as_str()) {
            return Err(format!(
                "duplicate color rust field {:?}",
                token.symbols.rust
            ));
        }
        if !seen_kotlin.insert(token.symbols.kotlin.as_str()) {
            return Err(format!(
                "duplicate color kotlin ident {:?}",
                token.symbols.kotlin
            ));
        }
        if !seen_swift.insert(token.symbols.swift.as_str()) {
            return Err(format!(
                "duplicate color swift ident {:?}",
                token.symbols.swift
            ));
        }

        validate_web_color(&token.light.web, &token.id, "light")?;
        validate_web_color(&token.dark.web, &token.id, "dark")?;
        parse_hex_rgb_or_rgba(&token.light.gpui)
            .map_err(|err| format!("color {:?} light.gpui: {err}", token.id))?;
        parse_hex_rgb_or_rgba(&token.dark.gpui)
            .map_err(|err| format!("color {:?} dark.gpui: {err}", token.id))?;
        parse_hex_rgb_or_rgba(&token.light.android)
            .map_err(|err| format!("color {:?} light.android: {err}", token.id))?;
        parse_hex_rgb_or_rgba(&token.dark.android)
            .map_err(|err| format!("color {:?} dark.android: {err}", token.id))?;
        parse_ios_color(&token.light.ios)
            .map_err(|err| format!("color {:?} light.ios: {err}", token.id))?;
        parse_ios_color(&token.dark.ios)
            .map_err(|err| format!("color {:?} dark.ios: {err}", token.id))?;

        if token.group == "agent" {
            agent_ids.push(token.id.as_str());
        }
    }

    for req_id in REQUIRED_COLOR_IDS {
        if !seen_ids.contains(req_id) {
            return Err(format!("missing required color token {:?}", req_id));
        }
    }

    let expected_agents = [
        "agent_1", "agent_2", "agent_3", "agent_4", "agent_5", "agent_6", "agent_7",
    ];
    if agent_ids != expected_agents {
        return Err(format!(
            "agent group tokens must be {:?} in order; got {:?}",
            expected_agents, agent_ids
        ));
    }

    validate_terminal_colors(&spec.terminal)
}

fn validate_terminal_colors(terminal: &[TerminalColorToken]) -> Result<(), String> {
    let ids: Vec<&str> = terminal.iter().map(|t| t.id.as_str()).collect();
    if ids != TERMINAL_ANSI_IDS {
        return Err(format!(
            "terminal colors must be {:?} in order; got {:?}",
            TERMINAL_ANSI_IDS, ids
        ));
    }
    for token in terminal {
        let expected_css = format!("--term-{}", token.id.replace('_', "-"));
        if token.css != expected_css {
            return Err(format!(
                "terminal color {:?} css must be {:?}, got {:?}",
                token.id, expected_css, token.css
            ));
        }
        validate_web_color(&token.light.web, &token.id, "light")?;
        validate_web_color(&token.dark.web, &token.id, "dark")?;
        for (theme, raw) in [("light", &token.light.gpui), ("dark", &token.dark.gpui)] {
            let parsed = parse_hex_rgb_or_rgba(raw)
                .map_err(|err| format!("terminal color {:?} {theme}.gpui: {err}", token.id))?;
            if parsed.a.is_some() {
                return Err(format!(
                    "terminal color {:?} {theme}.gpui must be #RRGGBB without alpha",
                    token.id
                ));
            }
        }
    }
    Ok(())
}

fn validate_primitives(spec: &PrimitivesSpec) -> Result<(), String> {
    if spec.schema != PRIMITIVES_SCHEMA {
        return Err(format!(
            "unsupported primitives schema {:?}; expected {:?}",
            spec.schema, PRIMITIVES_SCHEMA
        ));
    }

    validate_radii(&spec.radii)?;
    validate_typography(&spec.typography)?;
    validate_borders(&spec.borders)?;
    validate_durations(&spec.durations)?;
    validate_opacity(&spec.opacity)?;
    validate_component_sizes(&spec.component_sizes)?;
    validate_motion(&spec.motion)?;
    Ok(())
}

fn validate_radii(radii: &[RadiusToken]) -> Result<(), String> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();
    let mut prev = (0u32, 0u32, 0u32, 0u32);

    for token in radii {
        if !is_valid_ascii_ident(&token.id)
            || !is_valid_css_var(&token.symbols.css)
            || !is_valid_rust_const(&token.symbols.rust)
            || !is_valid_ascii_ident(&token.symbols.kotlin)
            || !is_valid_ascii_ident(&token.symbols.swift)
        {
            return Err(format!("invalid symbol in radius token {:?}", token.id));
        }
        if !seen_ids.insert(token.id.as_str())
            || !seen_rust.insert(token.symbols.rust.as_str())
            || !seen_kotlin.insert(token.symbols.kotlin.as_str())
            || !seen_swift.insert(token.symbols.swift.as_str())
        {
            return Err(format!("duplicate symbol in radius token {:?}", token.id));
        }
        let cur = (
            token.values.web,
            token.values.gpui,
            token.values.android,
            token.values.ios,
        );
        if cur.0 == 0 || cur.1 == 0 || cur.2 == 0 || cur.3 == 0 {
            return Err(format!("radius token {:?} values must be > 0", token.id));
        }
        if cur.0 <= prev.0 || cur.1 <= prev.1 || cur.2 <= prev.2 || cur.3 <= prev.3 {
            return Err(format!(
                "radius token {:?} values must be strictly ascending across each platform",
                token.id
            ));
        }
        prev = cur;
    }

    for req_id in REQUIRED_RADIUS_IDS {
        if !seen_ids.contains(req_id) {
            return Err(format!("missing required radius token {:?}", req_id));
        }
    }
    Ok(())
}

fn validate_typography(typography: &[TypographyToken]) -> Result<(), String> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();

    for token in typography {
        token
            .targets
            .validate(&token.id, &REQUIRED_TYPOGRAPHY_IDS)?;
        if !is_valid_ascii_ident(&token.id)
            || !is_valid_css_var(&token.symbols.css_size)
            || !is_valid_css_var(&token.symbols.css_line_height)
            || !is_valid_rust_const(&token.symbols.rust_size)
            || !is_valid_rust_const(&token.symbols.rust_line_height)
            || !is_valid_ascii_ident(&token.symbols.kotlin)
            || !is_valid_ascii_ident(&token.symbols.swift)
        {
            return Err(format!("invalid symbol in typography token {:?}", token.id));
        }
        if !seen_ids.insert(token.id.as_str())
            || !seen_rust.insert(token.symbols.rust_size.as_str())
            || !seen_rust.insert(token.symbols.rust_line_height.as_str())
            || !seen_kotlin.insert(token.symbols.kotlin.as_str())
            || !seen_swift.insert(token.symbols.swift.as_str())
        {
            return Err(format!(
                "duplicate symbol in typography token {:?}",
                token.id
            ));
        }

        for (label, pair) in [
            ("web", &token.values.web),
            ("gpui", &token.values.gpui),
            ("android", &token.values.android),
        ] {
            if !is_positive_finite(pair.size) || !is_positive_finite(pair.line_height) {
                return Err(format!(
                    "typography token {:?} {label} size/line_height must be finite > 0",
                    token.id
                ));
            }
            if pair.line_height < pair.size {
                return Err(format!(
                    "typography token {:?} {label} line_height ({}) must be >= size ({})",
                    token.id, pair.line_height, pair.size
                ));
            }
        }
        if !is_positive_finite(token.values.ios.size) {
            return Err(format!(
                "typography token {:?} ios size must be finite > 0",
                token.id
            ));
        }
    }

    for req_id in REQUIRED_TYPOGRAPHY_IDS {
        if !seen_ids.contains(req_id) {
            return Err(format!("missing required typography token {:?}", req_id));
        }
    }
    Ok(())
}

fn validate_borders(borders: &[BorderToken]) -> Result<(), String> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();
    let mut prev_px = 0.0_f64;

    for token in borders {
        if !is_valid_ascii_ident(&token.id)
            || !is_valid_css_var(&token.symbols.css)
            || !is_valid_rust_const(&token.symbols.rust)
            || !is_valid_ascii_ident(&token.symbols.kotlin)
            || !is_valid_ascii_ident(&token.symbols.swift)
        {
            return Err(format!("invalid symbol in border token {:?}", token.id));
        }
        if !seen_ids.insert(token.id.as_str())
            || !seen_rust.insert(token.symbols.rust.as_str())
            || !seen_kotlin.insert(token.symbols.kotlin.as_str())
            || !seen_swift.insert(token.symbols.swift.as_str())
        {
            return Err(format!("duplicate symbol in border token {:?}", token.id));
        }
        if !is_positive_finite(token.px) || token.px <= prev_px {
            return Err(format!(
                "border token {:?} px={} must be finite and strictly ascending > 0",
                token.id, token.px
            ));
        }
        prev_px = token.px;
    }

    for req_id in REQUIRED_BORDER_IDS {
        if !seen_ids.contains(req_id) {
            return Err(format!("missing required border token {:?}", req_id));
        }
    }
    Ok(())
}

fn validate_durations(durations: &[DurationToken]) -> Result<(), String> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();
    let mut prev_ms = 0u64;

    for token in durations {
        token.targets.validate(&token.id, &REQUIRED_DURATION_IDS)?;
        if !is_valid_ascii_ident(&token.id)
            || !is_valid_css_var(&token.symbols.css)
            || !is_valid_rust_const(&token.symbols.rust)
            || !is_valid_ascii_ident(&token.symbols.kotlin)
            || !is_valid_ascii_ident(&token.symbols.swift)
        {
            return Err(format!("invalid symbol in duration token {:?}", token.id));
        }
        if !seen_ids.insert(token.id.as_str())
            || !seen_rust.insert(token.symbols.rust.as_str())
            || !seen_kotlin.insert(token.symbols.kotlin.as_str())
            || !seen_swift.insert(token.symbols.swift.as_str())
        {
            return Err(format!("duplicate symbol in duration token {:?}", token.id));
        }
        if token.ms == 0 || token.ms <= prev_ms {
            return Err(format!(
                "duration token {:?} ms={} must be strictly ascending > 0",
                token.id, token.ms
            ));
        }
        prev_ms = token.ms;
    }

    for req_id in REQUIRED_DURATION_IDS {
        if !seen_ids.contains(req_id) {
            return Err(format!("missing required duration token {:?}", req_id));
        }
    }
    Ok(())
}

fn validate_opacity(opacity: &[OpacityToken]) -> Result<(), String> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();
    let mut prev_val = 0.0_f64;

    for token in opacity {
        if !is_valid_ascii_ident(&token.id)
            || !is_valid_css_var(&token.symbols.css)
            || !is_valid_rust_const(&token.symbols.rust)
            || !is_valid_rust_const(&token.symbols.kotlin)
            || !is_valid_ascii_ident(&token.symbols.swift)
        {
            return Err(format!("invalid symbol in opacity token {:?}", token.id));
        }
        if !seen_ids.insert(token.id.as_str())
            || !seen_rust.insert(token.symbols.rust.as_str())
            || !seen_kotlin.insert(token.symbols.kotlin.as_str())
            || !seen_swift.insert(token.symbols.swift.as_str())
        {
            return Err(format!("duplicate symbol in opacity token {:?}", token.id));
        }
        if !token.value.is_finite() || token.value <= 0.0 || token.value > 1.0 {
            return Err(format!(
                "opacity token {:?} value={} must be finite in (0.0, 1.0]",
                token.id, token.value
            ));
        }
        if token.value <= prev_val {
            return Err(format!(
                "opacity token {:?} value={} must be strictly ascending",
                token.id, token.value
            ));
        }
        prev_val = token.value;
    }

    for req_id in REQUIRED_OPACITY_IDS {
        if !seen_ids.contains(req_id) {
            return Err(format!("missing required opacity token {:?}", req_id));
        }
    }
    Ok(())
}

fn validate_component_sizes(sizes: &[ComponentSizeToken]) -> Result<(), String> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_rust = BTreeSet::new();
    let mut seen_kotlin = BTreeSet::new();
    let mut seen_swift = BTreeSet::new();

    for token in sizes {
        token
            .targets
            .validate(&token.id, &REQUIRED_COMPONENT_SIZE_IDS)?;
        if !is_valid_ascii_ident(&token.id)
            || !is_valid_css_var(&token.symbols.css)
            || !is_valid_rust_const(&token.symbols.rust)
            || !is_valid_ascii_ident(&token.symbols.kotlin)
            || !is_valid_ascii_ident(&token.symbols.swift)
        {
            return Err(format!(
                "invalid symbol in component size token {:?}",
                token.id
            ));
        }
        if !seen_ids.insert(token.id.as_str())
            || !seen_rust.insert(token.symbols.rust.as_str())
            || !seen_kotlin.insert(token.symbols.kotlin.as_str())
            || !seen_swift.insert(token.symbols.swift.as_str())
        {
            return Err(format!(
                "duplicate symbol in component size token {:?}",
                token.id
            ));
        }
        if token.values.web == 0
            || token.values.gpui == 0
            || token.values.android == 0
            || token.values.ios == 0
        {
            return Err(format!(
                "component size token {:?} values must be > 0",
                token.id
            ));
        }
    }

    for req_id in REQUIRED_COMPONENT_SIZE_IDS {
        if !seen_ids.contains(req_id) {
            return Err(format!(
                "missing required component size token {:?}",
                req_id
            ));
        }
    }
    Ok(())
}

fn validate_motion(motion: &MotionSpec) -> Result<(), String> {
    let ps = &motion.press_scale;
    if !is_valid_css_var(&ps.symbols.css)
        || !is_valid_rust_const(&ps.symbols.rust)
        || !is_valid_rust_const(&ps.symbols.kotlin)
        || !is_valid_ascii_ident(&ps.symbols.swift)
    {
        return Err("invalid symbol in motion.press_scale".to_string());
    }
    if !ps.value.is_finite() || ps.value <= 0.0 || ps.value > 1.0 {
        return Err(format!(
            "motion.press_scale={} must be finite in (0.0, 1.0]",
            ps.value
        ));
    }
    Ok(())
}

fn validate_rgba_color(raw: &str, token_id: &str, theme: &str) -> Result<(), String> {
    let Some(inner) = raw.strip_prefix("rgba(").and_then(|s| s.strip_suffix(')')) else {
        return Err(format!(
            "color {token_id:?} {theme}.web has invalid rgba expression {raw:?}"
        ));
    };
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(format!(
            "color {token_id:?} {theme}.web rgba must have 4 components, got {raw:?}"
        ));
    }
    for ch in &parts[..3] {
        if ch.is_empty() || !ch.bytes().all(|b| b.is_ascii_digit()) || ch.parse::<u8>().is_err() {
            return Err(format!(
                "color {token_id:?} {theme}.web rgba channel {ch:?} out of range 0..=255"
            ));
        }
    }
    let alpha_raw = parts[3];
    if alpha_raw.is_empty()
        || alpha_raw.ends_with('.')
        || !alpha_raw.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return Err(format!(
            "color {token_id:?} {theme}.web rgba alpha {alpha_raw:?} is invalid"
        ));
    }
    let alpha: f64 = alpha_raw.parse().map_err(|_| {
        format!("color {token_id:?} {theme}.web rgba alpha {alpha_raw:?} is invalid")
    })?;
    if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
        return Err(format!(
            "color {token_id:?} {theme}.web rgba alpha {alpha_raw:?} out of range 0..=1"
        ));
    }
    Ok(())
}

fn validate_web_color(raw: &str, token_id: &str, theme: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed != raw {
        return Err(format!(
            "color {token_id:?} {theme}.web must not have leading/trailing whitespace"
        ));
    }
    if trimmed.starts_with('#') {
        parse_hex_rgb_or_rgba(trimmed)
            .map(|_| ())
            .map_err(|err| format!("color {token_id:?} {theme}.web: {err}"))
    } else if trimmed.starts_with("rgba(") {
        validate_rgba_color(trimmed, token_id, theme)
    } else if trimmed.starts_with("var(") {
        parse_css_var_ref(trimmed).map(|_| ()).ok_or_else(|| {
            format!("color {token_id:?} {theme}.web has invalid var(...) reference {raw:?}")
        })
    } else if let Some(inner) = trimmed
        .strip_prefix("oklch(")
        .and_then(|s| s.strip_suffix(')'))
    {
        if inner.trim().is_empty()
            || !inner
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b' ' | b'/' | b'%' | b'-' | b'+'))
        {
            return Err(format!(
                "color {token_id:?} {theme}.web has invalid oklch expression {raw:?}"
            ));
        }
        Ok(())
    } else {
        Err(format!(
            "color {token_id:?} {theme}.web must be oklch(...), rgba(...), var(--...), or #RRGGBB/#RRGGBBAA, got {raw:?}"
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HexColor {
    r: u8,
    g: u8,
    b: u8,
    a: Option<u8>,
}

fn parse_hex_rgb_or_rgba(raw: &str) -> Result<HexColor, String> {
    let Some(hex) = raw.strip_prefix('#') else {
        return Err(format!("expected #RRGGBB or #RRGGBBAA, got {raw:?}"));
    };
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid hex color {raw:?}"));
    }
    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| format!("invalid red in {raw:?}"))?;
    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| format!("invalid green in {raw:?}"))?;
    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| format!("invalid blue in {raw:?}"))?;
    let a = if hex.len() == 8 {
        Some(u8::from_str_radix(&hex[6..8], 16).map_err(|_| format!("invalid alpha in {raw:?}"))?)
    } else {
        None
    };
    Ok(HexColor { r, g, b, a })
}

#[derive(Debug, Clone, PartialEq)]
struct IosColor {
    r: u8,
    g: u8,
    b: u8,
    opacity: Option<String>,
}

fn parse_ios_color(raw: &str) -> Result<IosColor, String> {
    if let Some((hex_part, op_part)) = raw.split_once('/') {
        let color = parse_hex_rgb_or_rgba(hex_part)?;
        if color.a.is_some() {
            return Err(format!("cannot combine #RRGGBBAA with /opacity in {raw:?}"));
        }
        let op: f64 = op_part
            .parse()
            .map_err(|_| format!("invalid opacity in {raw:?}"))?;
        if !op.is_finite() || !(0.0..=1.0).contains(&op) {
            return Err(format!("opacity out of [0, 1] in {raw:?}"));
        }
        return Ok(IosColor {
            r: color.r,
            g: color.g,
            b: color.b,
            opacity: Some(op_part.to_string()),
        });
    }
    let color = parse_hex_rgb_or_rgba(raw)?;
    let opacity = color.a.map(|a| format!("{:.4}", f64::from(a) / 255.0));
    Ok(IosColor {
        r: color.r,
        g: color.g,
        b: color.b,
        opacity,
    })
}

fn format_gpui_u32_hex(raw: &str) -> Result<String, String> {
    let color = parse_hex_rgb_or_rgba(raw)?;
    Ok(match color.a {
        Some(a) => format!("0x{:02x}{:02x}{:02x}{:02x}", color.r, color.g, color.b, a),
        None => format!("0x{:02x}{:02x}{:02x}", color.r, color.g, color.b),
    })
}

fn format_android_argb_hex(raw: &str) -> Result<String, String> {
    let color = parse_hex_rgb_or_rgba(raw)?;
    let a = color.a.unwrap_or(0xFF);
    Ok(format!(
        "0x{:02X}{:02X}{:02X}{:02X}",
        a, color.r, color.g, color.b
    ))
}

fn format_swift_color_expr(raw: &str) -> Result<String, String> {
    let color = parse_ios_color(raw)?;
    let base = if color.r == 255 && color.g == 255 && color.b == 255 {
        "Color.white".to_string()
    } else {
        format!(
            "Color(red: {}.0 / 255.0, green: {}.0 / 255.0, blue: {}.0 / 255.0)",
            color.r, color.g, color.b
        )
    };
    Ok(match color.opacity {
        Some(op) => format!("{base}.opacity({op})"),
        None => base,
    })
}

fn is_positive_finite(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

fn format_css_num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn format_rust_f32(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}.0", v as i64)
    } else {
        format!("{v}")
    }
}

fn format_swift_cgfloat(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn format_kotlin_dp(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}.dp", v as i64)
    } else {
        format!("{v}.dp")
    }
}

fn format_kotlin_sp(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}.sp", v as i64)
    } else {
        format!("{v}.sp")
    }
}

fn format_ms_as_seconds(ms: u64) -> String {
    let whole = ms / 1000;
    let frac = ms % 1000;
    if frac == 0 {
        return format!("{whole}.0");
    }
    let frac_str = format!("{frac:03}");
    let trimmed = frac_str.trim_end_matches('0');
    format!("{whole}.{trimmed}")
}

fn is_valid_ascii_ident(ident: &str) -> bool {
    let mut bytes = ident.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
            bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
        }
        _ => false,
    }
}

fn is_valid_rust_const(ident: &str) -> bool {
    let mut bytes = ident.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_uppercase() => {
            bytes.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        }
        _ => false,
    }
}

fn is_valid_css_var(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("--") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn owned_web_css_vars(bundle: &DesignTokensBundle) -> BTreeSet<String> {
    let mut vars = BTreeSet::new();
    for token in &bundle.colors.tokens {
        vars.insert(token.symbols.css.clone());
    }
    for token in &bundle.colors.terminal {
        vars.insert(token.css.clone());
    }
    for token in &bundle.primitives.radii {
        vars.insert(token.symbols.css.clone());
    }
    for token in &bundle.primitives.typography {
        vars.insert(token.symbols.css_size.clone());
        vars.insert(token.symbols.css_line_height.clone());
    }
    for token in &bundle.primitives.borders {
        vars.insert(token.symbols.css.clone());
    }
    for token in &bundle.primitives.durations {
        vars.insert(token.symbols.css.clone());
    }
    for token in &bundle.primitives.opacity {
        vars.insert(token.symbols.css.clone());
    }
    for token in &bundle.primitives.component_sizes {
        vars.insert(token.symbols.css.clone());
    }
    vars.insert(bundle.primitives.motion.press_scale.symbols.css.clone());
    vars
}

pub fn render_web_css(bundle: &DesignTokensBundle) -> String {
    let mut out = String::from(":root,\n[data-theme=\"light\"] {\n");
    for token in &bundle.colors.tokens {
        out.push_str(&format!("  {}: {};\n", token.symbols.css, token.light.web));
    }
    for token in &bundle.colors.terminal {
        out.push_str(&format!("  {}: {};\n", token.css, token.light.web));
    }
    for token in &bundle.primitives.typography {
        out.push_str(&format!(
            "  {}: {}px;\n",
            token.symbols.css_size,
            format_css_num(token.values.web.size)
        ));
        out.push_str(&format!(
            "  {}: {}px;\n",
            token.symbols.css_line_height,
            format_css_num(token.values.web.line_height)
        ));
    }
    for token in &bundle.primitives.radii {
        out.push_str(&format!(
            "  {}: {}px;\n",
            token.symbols.css, token.values.web
        ));
    }
    for token in &bundle.primitives.borders {
        out.push_str(&format!(
            "  {}: {}px;\n",
            token.symbols.css,
            format_css_num(token.px)
        ));
    }
    for token in &bundle.primitives.durations {
        out.push_str(&format!("  {}: {}ms;\n", token.symbols.css, token.ms));
    }
    for token in &bundle.primitives.opacity {
        out.push_str(&format!(
            "  {}: {};\n",
            token.symbols.css,
            format_css_num(token.value)
        ));
    }
    for token in &bundle.primitives.component_sizes {
        out.push_str(&format!(
            "  {}: {}px;\n",
            token.symbols.css, token.values.web
        ));
    }
    out.push_str(&format!(
        "  {}: {};\n",
        bundle.primitives.motion.press_scale.symbols.css,
        format_css_num(bundle.primitives.motion.press_scale.value)
    ));
    out.push_str("}\n\n.dark,\n[data-theme=\"dark\"] {\n");
    for token in &bundle.colors.tokens {
        if token.dark.web != token.light.web || parse_css_var_ref(&token.dark.web).is_some() {
            out.push_str(&format!("  {}: {};\n", token.symbols.css, token.dark.web));
        }
    }
    for token in &bundle.colors.terminal {
        if token.dark.web != token.light.web || parse_css_var_ref(&token.dark.web).is_some() {
            out.push_str(&format!("  {}: {};\n", token.css, token.dark.web));
        }
    }
    out.push_str("}\n");
    out
}

pub fn render_gpui_rs(bundle: &DesignTokensBundle) -> Result<String, String> {
    let mut out = String::new();

    let tile_fg = bundle
        .colors
        .tokens
        .iter()
        .find(|t| t.id == "tile_fg")
        .ok_or_else(|| "missing tile_fg color token".to_string())?;
    out.push_str(&format!(
        "pub const BRAND_AMBER_HEX: u32 = {};\n\n",
        format_gpui_u32_hex(&tile_fg.dark.gpui)?
    ));

    out.push_str("pub mod border {\n");
    for token in &bundle.primitives.borders {
        out.push_str(&format!(
            "    pub const {}: f32 = {};\n",
            token.symbols.rust,
            format_rust_f32(token.px)
        ));
    }
    out.push_str("}\n\n");

    out.push_str("pub mod radius {\n");
    for token in &bundle.primitives.radii {
        out.push_str(&format!(
            "    pub const {}: f32 = {}.0;\n",
            token.symbols.rust, token.values.gpui
        ));
    }
    out.push('\n');
    let radius_items: Vec<&str> = bundle
        .primitives
        .radii
        .iter()
        .map(|t| t.symbols.rust.as_str())
        .collect();
    out.push_str(&format!(
        "    pub const RADIUS_SCALE: [f32; {}] = [{}];\n",
        radius_items.len(),
        radius_items.join(", ")
    ));
    out.push_str("}\n\n");

    out.push_str("pub mod duration {\n");
    out.push_str("    use std::time::Duration;\n\n");
    for token in &bundle.primitives.durations {
        out.push_str(&format!(
            "    pub const {}: Duration = Duration::from_millis({});\n",
            token.symbols.rust, token.ms
        ));
    }
    out.push_str("}\n\n");

    out.push_str("pub mod motion {\n");
    out.push_str(&format!(
        "    pub const {}: f32 = {};\n",
        bundle.primitives.motion.press_scale.symbols.rust,
        format_rust_f32(bundle.primitives.motion.press_scale.value)
    ));
    out.push_str("}\n\n");

    out.push_str("pub mod opacity {\n");
    for token in &bundle.primitives.opacity {
        out.push_str(&format!(
            "    pub const {}: f32 = {};\n",
            token.symbols.rust,
            format_rust_f32(token.value)
        ));
    }
    out.push_str("}\n\n");

    out.push_str("pub mod component_size {\n");
    for token in &bundle.primitives.component_sizes {
        out.push_str(&format!(
            "    pub const {}: f32 = {}.0;\n",
            token.symbols.rust, token.values.gpui
        ));
    }
    out.push_str("}\n\n");

    out.push_str("pub mod type_scale {\n");
    for token in &bundle.primitives.typography {
        out.push_str(&format!(
            "    pub const {}: f32 = {};\n",
            token.symbols.rust_size,
            format_rust_f32(token.values.gpui.size)
        ));
        out.push_str(&format!(
            "    pub const {}: f32 = {};\n",
            token.symbols.rust_line_height,
            format_rust_f32(token.values.gpui.line_height)
        ));
    }
    out.push('\n');
    let ascending_type: Vec<&TypographyToken> = bundle.primitives.typography.iter().rev().collect();
    out.push_str(&format!(
        "    pub const TYPE_SCALE: [(f32, f32); {}] = [\n",
        ascending_type.len()
    ));
    for token in ascending_type {
        out.push_str(&format!(
            "        ({}, {}),\n",
            token.symbols.rust_size, token.symbols.rust_line_height
        ));
    }
    out.push_str("    ];\n");
    out.push_str("}\n\n");

    let non_agent_colors: Vec<&ColorToken> = bundle
        .colors
        .tokens
        .iter()
        .filter(|t| t.group != "agent")
        .collect();
    let agent_colors: Vec<&ColorToken> = bundle
        .colors
        .tokens
        .iter()
        .filter(|t| t.group == "agent")
        .collect();

    out.push_str("pub mod palette {\n");
    out.push_str("    #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n");
    out.push_str("    pub struct GeneratedPaletteColors {\n");
    for token in &non_agent_colors {
        out.push_str(&format!("        pub {}: u32,\n", token.symbols.rust));
    }
    out.push_str(&format!(
        "        pub agents: [u32; {}],\n",
        agent_colors.len()
    ));
    out.push_str(&format!(
        "        pub ansi: [u32; {}],\n",
        bundle.colors.terminal.len()
    ));
    out.push_str("    }\n\n");

    for (const_name, is_dark) in [("DARK", true), ("LIGHT", false)] {
        out.push_str(&format!(
            "    pub const {const_name}: GeneratedPaletteColors = GeneratedPaletteColors {{\n"
        ));
        for token in &non_agent_colors {
            let raw = if is_dark {
                &token.dark.gpui
            } else {
                &token.light.gpui
            };
            out.push_str(&format!(
                "        {}: {},\n",
                token.symbols.rust,
                format_gpui_u32_hex(raw)?
            ));
        }
        let mut agent_hexes = Vec::with_capacity(agent_colors.len());
        for token in &agent_colors {
            let raw = if is_dark {
                &token.dark.gpui
            } else {
                &token.light.gpui
            };
            agent_hexes.push(format_gpui_u32_hex(raw)?);
        }
        out.push_str("        agents: [\n");
        out.push_str(&format!("            {},\n", agent_hexes.join(", ")));
        out.push_str("        ],\n");
        let mut ansi_hexes = Vec::with_capacity(bundle.colors.terminal.len());
        for token in &bundle.colors.terminal {
            let raw = if is_dark {
                &token.dark.gpui
            } else {
                &token.light.gpui
            };
            ansi_hexes.push(format_gpui_u32_hex(raw)?);
        }
        out.push_str("        ansi: [\n");
        for row in ansi_hexes.chunks(8) {
            out.push_str(&format!("            {},\n", row.join(", ")));
        }
        out.push_str("        ],\n");
        out.push_str("    };\n");
        if is_dark {
            out.push('\n');
        }
    }
    out.push_str("}\n");

    Ok(out)
}

pub fn render_android_kt(bundle: &DesignTokensBundle) -> Result<String, String> {
    let mut out = String::from(
        "package com.agentflow.mobile.core.designsystem.theme\n\nimport androidx.compose.ui.graphics.Color\nimport androidx.compose.ui.unit.dp\nimport androidx.compose.ui.unit.sp\n\n",
    );

    out.push_str("internal object GeneratedAgentFlowRadius {\n");
    for token in &bundle.primitives.radii {
        out.push_str(&format!(
            "    val {} = {}.dp\n",
            token.symbols.kotlin, token.values.android
        ));
    }
    out.push_str("}\n\n");

    out.push_str("internal object GeneratedAgentFlowBorder {\n");
    for token in &bundle.primitives.borders {
        out.push_str(&format!(
            "    val {} = {}\n",
            token.symbols.kotlin,
            format_kotlin_dp(token.px)
        ));
    }
    out.push_str("}\n\n");

    out.push_str("internal object GeneratedAgentFlowDuration {\n");
    for token in bundle.primitives.mobile_durations() {
        out.push_str(&format!(
            "    const val {} = {}\n",
            token.symbols.kotlin, token.ms
        ));
    }
    out.push_str("}\n\n");

    out.push_str("internal object GeneratedAgentFlowMotion {\n");
    out.push_str(&format!(
        "    const val {} = {}f\n",
        bundle.primitives.motion.press_scale.symbols.kotlin,
        format_css_num(bundle.primitives.motion.press_scale.value)
    ));
    out.push_str("}\n\n");

    out.push_str("internal object GeneratedAgentFlowOpacity {\n");
    for token in &bundle.primitives.opacity {
        out.push_str(&format!(
            "    const val {} = {}f\n",
            token.symbols.kotlin,
            format_css_num(token.value)
        ));
    }
    out.push_str("}\n\n");

    out.push_str("internal object GeneratedAgentFlowComponentSize {\n");
    for token in bundle.primitives.mobile_component_sizes() {
        out.push_str(&format!(
            "    val {} = {}.dp\n",
            token.symbols.kotlin, token.values.android
        ));
    }
    out.push_str("}\n\n");

    out.push_str("internal object GeneratedAgentFlowTypeScale {\n");
    for token in bundle.primitives.mobile_typography() {
        out.push_str(&format!(
            "    val {}Size = {}\n",
            token.symbols.kotlin,
            format_kotlin_sp(token.values.android.size)
        ));
        out.push_str(&format!(
            "    val {}LineHeight = {}\n",
            token.symbols.kotlin,
            format_kotlin_sp(token.values.android.line_height)
        ));
    }
    out.push_str("}\n\n");

    for (obj_name, is_dark) in [
        ("GeneratedAgentFlowDarkColors", true),
        ("GeneratedAgentFlowLightColors", false),
    ] {
        out.push_str(&format!("internal object {obj_name} {{\n"));
        for token in &bundle.colors.tokens {
            let raw = if is_dark {
                &token.dark.android
            } else {
                &token.light.android
            };
            out.push_str(&format!(
                "    val {} = Color({})\n",
                token.symbols.kotlin,
                format_android_argb_hex(raw)?
            ));
        }
        out.push_str("}\n");
        if is_dark {
            out.push('\n');
        }
    }

    Ok(out)
}

pub fn render_ios_swift(bundle: &DesignTokensBundle) -> Result<String, String> {
    let mut out = String::from("import CoreGraphics\nimport Foundation\nimport SwiftUI\n\n");

    out.push_str("enum GeneratedAgentFlowRadius {\n");
    for token in &bundle.primitives.radii {
        out.push_str(&format!(
            "    static let {}: CGFloat = {}\n",
            token.symbols.swift, token.values.ios
        ));
    }
    out.push_str("}\n\n");

    out.push_str("enum GeneratedAgentFlowBorder {\n");
    for token in &bundle.primitives.borders {
        out.push_str(&format!(
            "    static let {}: CGFloat = {}\n",
            token.symbols.swift,
            format_swift_cgfloat(token.px)
        ));
    }
    out.push_str("}\n\n");

    out.push_str("enum GeneratedAgentFlowDuration {\n");
    for token in bundle.primitives.mobile_durations() {
        out.push_str(&format!(
            "    static let {}: TimeInterval = {}\n",
            token.symbols.swift,
            format_ms_as_seconds(token.ms)
        ));
    }
    out.push_str("}\n\n");

    out.push_str("enum GeneratedAgentFlowMotion {\n");
    out.push_str(&format!(
        "    static let {}: CGFloat = {}\n",
        bundle.primitives.motion.press_scale.symbols.swift,
        format_css_num(bundle.primitives.motion.press_scale.value)
    ));
    out.push_str("}\n\n");

    out.push_str("enum GeneratedAgentFlowOpacity {\n");
    for token in &bundle.primitives.opacity {
        out.push_str(&format!(
            "    static let {}: Double = {}\n",
            token.symbols.swift,
            format_css_num(token.value)
        ));
    }
    out.push_str("}\n\n");

    out.push_str("enum GeneratedAgentFlowComponentSize {\n");
    for token in bundle.primitives.mobile_component_sizes() {
        out.push_str(&format!(
            "    static let {}: CGFloat = {}\n",
            token.symbols.swift, token.values.ios
        ));
    }
    out.push_str("}\n\n");

    out.push_str("enum GeneratedAgentFlowTypeSize {\n");
    for token in bundle.primitives.mobile_typography() {
        out.push_str(&format!(
            "    static let {}: CGFloat = {}\n",
            token.symbols.swift,
            format_swift_cgfloat(token.values.ios.size)
        ));
    }
    out.push_str("}\n\n");

    for (enum_name, is_dark) in [
        ("GeneratedAgentFlowDarkColors", true),
        ("GeneratedAgentFlowLightColors", false),
    ] {
        out.push_str(&format!("enum {enum_name} {{\n"));
        for token in &bundle.colors.tokens {
            let raw = if is_dark {
                &token.dark.ios
            } else {
                &token.light.ios
            };
            out.push_str(&format!(
                "    static let {} = {}\n",
                token.symbols.swift,
                format_swift_color_expr(raw)?
            ));
        }
        out.push_str("}\n");
        if is_dark {
            out.push('\n');
        }
    }

    Ok(out)
}

pub fn render_target(bundle: &DesignTokensBundle, target: TokenTarget) -> Result<String, String> {
    match target {
        TokenTarget::Web => Ok(render_web_css(bundle)),
        TokenTarget::Gpui => render_gpui_rs(bundle),
        TokenTarget::Android => render_android_kt(bundle),
        TokenTarget::Ios => render_ios_swift(bundle),
    }
}

pub fn render_all(bundle: &DesignTokensBundle) -> Result<BTreeMap<&'static str, String>, String> {
    let mut files = BTreeMap::new();
    for target in TokenTarget::ALL {
        files.insert(target.rel_path(), render_target(bundle, target)?);
    }
    Ok(files)
}

fn ensure_non_symlink_parent(path: &Path) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    fs::create_dir_all(parent)
        .map_err(|err| format!("create parent dir {}: {err}", parent.display()))?;
    let meta = fs::symlink_metadata(parent)
        .map_err(|err| format!("stat parent dir {}: {err}", parent.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(format!(
            "refusing non-directory parent {}",
            parent.display()
        ));
    }
    Ok(())
}

fn read_regular_utf8_no_follow(path: &Path) -> Result<Option<String>, String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let mut file = match opts.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("open {}: {err}", path.display())),
    };
    let meta = file
        .metadata()
        .map_err(|err| format!("stat {}: {err}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!("refusing non-regular file {}", path.display()));
    }
    let mut buf = String::new();
    file.read_to_string(&mut buf)
        .map_err(|err| format!("read {}: {err}", path.display()))?;
    Ok(Some(buf))
}

fn write_regular_no_follow(path: &Path, content: &str) -> Result<(), String> {
    ensure_non_symlink_parent(path)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            return Err(format!("refusing non-regular target {}", path.display()));
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(format!("stat {}: {err}", path.display())),
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let mut file = opts
        .open(path)
        .map_err(|err| format!("open {} for write: {err}", path.display()))?;
    file.write_all(content.as_bytes())
        .map_err(|err| format!("write {}: {err}", path.display()))
}

pub fn write_design_tokens(
    repo_root: &Path,
    bundle: &DesignTokensBundle,
    targets: &[TokenTarget],
) -> Result<usize, String> {
    validate_bundle(bundle)?;
    for &target in targets {
        let content = render_target(bundle, target)?;
        write_regular_no_follow(&repo_root.join(target.rel_path()), &content)?;
    }
    Ok(targets.len())
}

pub fn check_design_tokens(
    repo_root: &Path,
    bundle: &DesignTokensBundle,
    targets: &[TokenTarget],
    options: CheckOptions,
) -> Result<Vec<TokenDriftEntry>, String> {
    validate_bundle(bundle)?;
    let mut drift = Vec::new();
    for &target in targets {
        let rel = target.rel_path();
        let expected = render_target(bundle, target)?;
        match read_regular_utf8_no_follow(&repo_root.join(rel))? {
            Some(actual) if actual == expected => {}
            Some(_) => drift.push(TokenDriftEntry {
                path: rel.to_string(),
                kind: TokenDriftKind::Modified,
                detail: "generated file differs from design/tokens/{colors,primitives}.json"
                    .to_string(),
            }),
            None => drift.push(TokenDriftEntry {
                path: rel.to_string(),
                kind: TokenDriftKind::Missing,
                detail: "generated file is missing".to_string(),
            }),
        }
    }

    if options.check_wiring {
        for &target in targets {
            match target {
                TokenTarget::Web => {
                    check_web_wiring(repo_root, bundle, options.strict_wiring, &mut drift)?;
                }
                TokenTarget::Gpui => {
                    check_gpui_wiring(repo_root, bundle, options.strict_wiring, &mut drift)?;
                }
                TokenTarget::Android => {
                    check_android_wiring(repo_root, bundle, options.strict_wiring, &mut drift)?;
                }
                TokenTarget::Ios => {
                    check_ios_wiring(repo_root, bundle, options.strict_wiring, &mut drift)?;
                }
            }
        }
    }

    drift.sort();
    Ok(drift)
}

fn check_web_wiring(
    repo_root: &Path,
    bundle: &DesignTokensBundle,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) -> Result<(), String> {
    let Some(content) = read_regular_utf8_no_follow(&repo_root.join(WEB_WIRING_REL))? else {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: WEB_WIRING_REL.to_string(),
                kind: TokenDriftKind::Missing,
                detail: "web wiring file is missing".to_string(),
            });
        }
        return Ok(());
    };
    let has_import = content
        .lines()
        .any(|line| line.trim() == "@import \"./styles/generated-tokens.css\";");
    if !has_import {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: WEB_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "missing @import \"./styles/generated-tokens.css\";".to_string(),
            });
        }
        return Ok(());
    }
    let owned = owned_web_css_vars(bundle);
    let uncommented = strip_css_block_comments(&content);
    let mut manual_redefs = BTreeSet::new();
    for segment in uncommented.split(['{', '}', ';']) {
        if let Some((raw_prop, _)) = segment.split_once(':') {
            let prop = raw_prop.trim();
            if owned.contains(prop) {
                manual_redefs.insert(prop.to_string());
            }
        }
    }
    for css_name in manual_redefs {
        drift.push(TokenDriftEntry {
            path: WEB_WIRING_REL.to_string(),
            kind: TokenDriftKind::WiringDrift,
            detail: format!("manual redefinition of {css_name} is forbidden"),
        });
    }
    Ok(())
}

fn check_gpui_wiring(
    repo_root: &Path,
    bundle: &DesignTokensBundle,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) -> Result<(), String> {
    let Some(content) = read_regular_utf8_no_follow(&repo_root.join(GPUI_WIRING_REL))? else {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: TokenDriftKind::Missing,
                detail: "gpui wiring file is missing".to_string(),
            });
        }
        return Ok(());
    };
    let wired = content.contains("mod generated_tokens;");
    if !wired {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "missing #[path = \"generated_tokens.rs\"] mod generated_tokens;"
                    .to_string(),
            });
        }
        return Ok(());
    }
    if !content.contains("#[path = \"generated_tokens.rs\"]") {
        drift.push(TokenDriftEntry {
            path: GPUI_WIRING_REL.to_string(),
            kind: TokenDriftKind::WiringDrift,
            detail: "missing #[path = \"generated_tokens.rs\"] attribute".to_string(),
        });
    }

    let radius_syms: Vec<&str> = bundle
        .primitives
        .radii
        .iter()
        .map(|t| t.symbols.rust.as_str())
        .collect();
    check_gpui_mod_group(&content, "radius", &radius_syms, true, strict_wiring, drift);

    let border_syms: Vec<&str> = bundle
        .primitives
        .borders
        .iter()
        .map(|t| t.symbols.rust.as_str())
        .collect();
    check_gpui_mod_group(
        &content,
        "border",
        &border_syms,
        false,
        strict_wiring,
        drift,
    );
    if let Some(block) = extract_braced_block(&content, "pub mod border") {
        check_gpui_border_no_duplicate_literals(block, &bundle.primitives.borders, drift);
    }

    let mut type_syms = Vec::with_capacity(bundle.primitives.typography.len() * 2);
    for token in &bundle.primitives.typography {
        type_syms.push(token.symbols.rust_size.as_str());
        type_syms.push(token.symbols.rust_line_height.as_str());
    }
    check_gpui_mod_group(
        &content,
        "type_scale",
        &type_syms,
        true,
        strict_wiring,
        drift,
    );

    let opacity_syms: Vec<&str> = bundle
        .primitives
        .opacity
        .iter()
        .map(|t| t.symbols.rust.as_str())
        .collect();
    check_gpui_mod_group(
        &content,
        "opacity",
        &opacity_syms,
        false,
        strict_wiring,
        drift,
    );

    let size_syms: Vec<&str> = bundle
        .primitives
        .component_sizes
        .iter()
        .map(|t| t.symbols.rust.as_str())
        .collect();
    check_gpui_mod_group(
        &content,
        "component_size",
        &size_syms,
        false,
        strict_wiring,
        drift,
    );

    let dur_syms: Vec<&str> = bundle
        .primitives
        .durations
        .iter()
        .map(|t| t.symbols.rust.as_str())
        .collect();
    let motion_syms = [bundle.primitives.motion.press_scale.symbols.rust.as_str()];
    let dur_block = extract_braced_block(&content, "pub mod duration");
    let motion_block = extract_braced_block(&content, "pub mod motion");
    if let Some(block) = dur_block {
        check_gpui_block_no_manual_consts(block, "duration", &dur_syms, drift);
    }
    if let Some(block) = motion_block {
        check_gpui_block_no_manual_consts(block, "duration", &dur_syms, drift);
        check_gpui_block_no_manual_consts(block, "motion", &motion_syms, drift);
    }
    if strict_wiring {
        let dur_reexported = content.contains("generated_tokens::duration");
        if dur_block.is_none() && motion_block.is_none() && !dur_reexported {
            drift.push(TokenDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "missing pub mod duration (or generated_tokens::duration delegation)"
                    .to_string(),
            });
        } else if !dur_reexported {
            drift.push(TokenDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "duration tokens must delegate to generated_tokens::duration".to_string(),
            });
        }
        let motion_reexported = content.contains("generated_tokens::motion");
        if motion_block.is_none() && !motion_reexported {
            drift.push(TokenDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "missing pub mod motion (or generated_tokens::motion delegation)"
                    .to_string(),
            });
        } else if !motion_reexported {
            drift.push(TokenDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "motion tokens must delegate to generated_tokens::motion".to_string(),
            });
        }
    }

    for (palette_header, palette_const) in [
        ("pub const DARK_PALETTE", "DARK"),
        ("pub const LIGHT_PALETTE", "LIGHT"),
    ] {
        let Some(block) = extract_braced_block(&content, palette_header) else {
            if strict_wiring {
                drift.push(TokenDriftEntry {
                    path: GPUI_WIRING_REL.to_string(),
                    kind: TokenDriftKind::WiringDrift,
                    detail: format!("missing {palette_header} block"),
                });
            }
            continue;
        };
        for token in bundle.colors.tokens.iter().filter(|t| t.group != "agent") {
            let sym = token.symbols.rust.as_str();
            let expected_ref = format!("generated_tokens::palette::{palette_const}.{sym}");
            match extract_colon_field_rhs(block, sym) {
                Some(rhs) => {
                    let norm = normalize_ws(rhs);
                    let brand_amber_ok =
                        sym == "brand_amber" && norm.contains("generated_tokens::BRAND_AMBER_HEX");
                    if !norm.contains(&expected_ref) && !brand_amber_ok {
                        drift.push(TokenDriftEntry {
                            path: GPUI_WIRING_REL.to_string(),
                            kind: TokenDriftKind::WiringDrift,
                            detail: format!(
                                "{palette_header}.{sym} must delegate to {expected_ref}"
                            ),
                        });
                    }
                }
                None => {
                    drift.push(TokenDriftEntry {
                        path: GPUI_WIRING_REL.to_string(),
                        kind: TokenDriftKind::WiringDrift,
                        detail: format!(
                            "{palette_header} missing {sym} delegating to {expected_ref}"
                        ),
                    });
                }
            }
        }
        let expected_agents = format!("generated_tokens::palette::{palette_const}.agents");
        match extract_colon_field_rhs(block, "agents") {
            Some(rhs) if normalize_ws(rhs).contains(&expected_agents) => {}
            _ => {
                drift.push(TokenDriftEntry {
                    path: GPUI_WIRING_REL.to_string(),
                    kind: TokenDriftKind::WiringDrift,
                    detail: format!("{palette_header}.agents must delegate to {expected_agents}"),
                });
            }
        }
        let expected_ansi = format!("generated_tokens::palette::{palette_const}.ansi");
        match extract_colon_field_rhs(block, "ansi_16") {
            Some(rhs) if normalize_ws(rhs) == expected_ansi => {}
            _ => {
                drift.push(TokenDriftEntry {
                    path: GPUI_WIRING_REL.to_string(),
                    kind: TokenDriftKind::WiringDrift,
                    detail: format!("{palette_header}.ansi_16 must delegate to {expected_ansi}"),
                });
            }
        }
    }

    Ok(())
}

fn check_gpui_mod_group(
    content: &str,
    mod_name: &str,
    syms: &[&str],
    strip_legacy: bool,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) {
    let header = format!("pub mod {mod_name}");
    let gen_prefix = format!("generated_tokens::{mod_name}");
    if let Some(block) = extract_braced_block(content, &header) {
        let top = if strip_legacy {
            strip_nested_block(block, "pub mod legacy")
        } else {
            block.to_string()
        };
        check_gpui_block_no_manual_consts(&top, mod_name, syms, drift);
        if strict_wiring && !top.contains(&gen_prefix) {
            drift.push(TokenDriftEntry {
                path: GPUI_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: format!("{header} must delegate to {gen_prefix}"),
            });
        }
    } else if strict_wiring && !content.contains(&gen_prefix) {
        drift.push(TokenDriftEntry {
            path: GPUI_WIRING_REL.to_string(),
            kind: TokenDriftKind::WiringDrift,
            detail: format!("missing {header} (or {gen_prefix} re-export)"),
        });
    }
}

fn check_gpui_block_no_manual_consts(
    block: &str,
    mod_name: &str,
    syms: &[&str],
    drift: &mut Vec<TokenDriftEntry>,
) {
    for &sym in syms {
        if let Some(rhs) = find_rust_pub_const_rhs(block, sym) {
            let expected = format!("generated_tokens::{mod_name}::{sym}");
            if !normalize_ws(rhs).contains(&expected) {
                drift.push(TokenDriftEntry {
                    path: GPUI_WIRING_REL.to_string(),
                    kind: TokenDriftKind::WiringDrift,
                    detail: format!("manual declaration of {mod_name}::{sym} is forbidden"),
                });
            }
        }
    }
}

fn check_gpui_border_no_duplicate_literals(
    block: &str,
    borders: &[BorderToken],
    drift: &mut Vec<TokenDriftEntry>,
) {
    let bytes = block.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if block[i..].starts_with("pub const ") && is_ident_boundary_before(bytes, i) {
            let mut cur = i + "pub const ".len();
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            let name_start = cur;
            while cur < bytes.len() && (bytes[cur].is_ascii_alphanumeric() || bytes[cur] == b'_') {
                cur += 1;
            }
            let name = &block[name_start..cur];
            if !name.is_empty() && !borders.iter().any(|t| t.symbols.rust == name) {
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if cur < bytes.len() && bytes[cur] == b':' {
                    let rest = &block[cur + 1..];
                    if let Some(eq_rel) = rest.find('=') {
                        let rhs_start = cur + 1 + eq_rel + 1;
                        let rhs_end = block[rhs_start..]
                            .find(';')
                            .map(|rel| rhs_start + rel)
                            .unwrap_or(block.len());
                        let rhs_trimmed = block[rhs_start..rhs_end].trim();
                        let numeric_raw = rhs_trimmed
                            .strip_suffix("f32")
                            .or_else(|| rhs_trimmed.strip_suffix("f64"))
                            .unwrap_or(rhs_trimmed)
                            .trim_end_matches('_');
                        if let Ok(val) = numeric_raw.parse::<f64>()
                            && let Some(token) =
                                borders.iter().find(|t| (t.px - val).abs() <= f64::EPSILON)
                        {
                            drift.push(TokenDriftEntry {
                                path: GPUI_WIRING_REL.to_string(),
                                kind: TokenDriftKind::WiringDrift,
                                detail: format!(
                                    "manual border literal {name} = {rhs_trimmed} duplicates generated border token {:?}; delegate to generated_tokens::border::{}",
                                    token.id, token.symbols.rust
                                ),
                            });
                        }
                    }
                }
            }
        }
        i += 1;
    }
}

fn check_android_wiring(
    repo_root: &Path,
    bundle: &DesignTokensBundle,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) -> Result<(), String> {
    let Some(content) = read_regular_utf8_no_follow(&repo_root.join(ANDROID_WIRING_REL))? else {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: ANDROID_WIRING_REL.to_string(),
                kind: TokenDriftKind::Missing,
                detail: "android wiring file is missing".to_string(),
            });
        }
        return Ok(());
    };
    let wired = [
        "GeneratedAgentFlowRadius",
        "GeneratedAgentFlowBorder",
        "GeneratedAgentFlowDuration",
        "GeneratedAgentFlowMotion",
        "GeneratedAgentFlowOpacity",
        "GeneratedAgentFlowComponentSize",
        "GeneratedAgentFlowTypeScale",
        "GeneratedAgentFlowDarkColors",
        "GeneratedAgentFlowLightColors",
    ]
    .iter()
    .any(|marker| content.contains(marker));
    if !wired {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: ANDROID_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "missing GeneratedAgentFlow* delegation in AgentFlowTheme.kt".to_string(),
            });
        }
        return Ok(());
    }

    let radius_syms: Vec<&str> = bundle
        .primitives
        .radii
        .iter()
        .map(|t| t.symbols.kotlin.as_str())
        .collect();
    check_android_object_delegations(
        &content,
        AndroidObjectDelegation {
            header: "object AgentFlowRadius",
            obj_label: "AgentFlowRadius",
            gen_obj: "GeneratedAgentFlowRadius",
            decl_prefix: "val",
            syms: &radius_syms,
        },
        strict_wiring,
        drift,
    );

    let border_syms: Vec<&str> = bundle
        .primitives
        .borders
        .iter()
        .map(|t| t.symbols.kotlin.as_str())
        .collect();
    check_android_object_delegations(
        &content,
        AndroidObjectDelegation {
            header: "object AgentFlowBorder",
            obj_label: "AgentFlowBorder",
            gen_obj: "GeneratedAgentFlowBorder",
            decl_prefix: "val",
            syms: &border_syms,
        },
        strict_wiring,
        drift,
    );

    let duration_syms: Vec<&str> = bundle
        .primitives
        .mobile_durations()
        .map(|t| t.symbols.kotlin.as_str())
        .collect();
    check_android_object_delegations(
        &content,
        AndroidObjectDelegation {
            header: "object AgentFlowDuration",
            obj_label: "AgentFlowDuration",
            gen_obj: "GeneratedAgentFlowDuration",
            decl_prefix: "const val",
            syms: &duration_syms,
        },
        strict_wiring,
        drift,
    );

    let opacity_syms: Vec<&str> = bundle
        .primitives
        .opacity
        .iter()
        .map(|t| t.symbols.kotlin.as_str())
        .collect();
    check_android_object_delegations(
        &content,
        AndroidObjectDelegation {
            header: "object AgentFlowOpacity",
            obj_label: "AgentFlowOpacity",
            gen_obj: "GeneratedAgentFlowOpacity",
            decl_prefix: "const val",
            syms: &opacity_syms,
        },
        strict_wiring,
        drift,
    );

    let size_syms: Vec<&str> = bundle
        .primitives
        .mobile_component_sizes()
        .map(|t| t.symbols.kotlin.as_str())
        .collect();
    check_android_object_delegations(
        &content,
        AndroidObjectDelegation {
            header: "object AgentFlowComponentSize",
            obj_label: "AgentFlowComponentSize",
            gen_obj: "GeneratedAgentFlowComponentSize",
            decl_prefix: "val",
            syms: &size_syms,
        },
        strict_wiring,
        drift,
    );

    let press_sym = bundle.primitives.motion.press_scale.symbols.kotlin.as_str();
    match extract_braced_block(&content, "object AgentFlowMotion") {
        Some(block) => {
            let expected_rhs = format!("= GeneratedAgentFlowMotion.{press_sym}");
            let has_delegation = block
                .lines()
                .any(|line| normalize_ws(line).contains(&expected_rhs));
            if !has_delegation {
                drift.push(TokenDriftEntry {
                    path: ANDROID_WIRING_REL.to_string(),
                    kind: TokenDriftKind::WiringDrift,
                    detail: format!(
                        "AgentFlowMotion.{press_sym} must delegate to GeneratedAgentFlowMotion.{press_sym}"
                    ),
                });
            }
        }
        None if strict_wiring => {
            drift.push(TokenDriftEntry {
                path: ANDROID_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "missing object AgentFlowMotion block".to_string(),
            });
        }
        None => {}
    }

    check_android_type_scale(&content, bundle, strict_wiring, drift);
    check_android_material_typography(&content, bundle, strict_wiring, drift);

    for (palette_header, palette_label, gen_obj) in [
        (
            "val AgentFlowDarkColors = AgentFlowColors",
            "AgentFlowDarkColors",
            "GeneratedAgentFlowDarkColors",
        ),
        (
            "val AgentFlowLightColors = AgentFlowColors",
            "AgentFlowLightColors",
            "GeneratedAgentFlowLightColors",
        ),
    ] {
        let Some(block) = extract_paren_block(&content, palette_header) else {
            if strict_wiring {
                drift.push(TokenDriftEntry {
                    path: ANDROID_WIRING_REL.to_string(),
                    kind: TokenDriftKind::WiringDrift,
                    detail: format!("missing {palette_label} block"),
                });
            }
            continue;
        };
        for token in &bundle.colors.tokens {
            let sym = token.symbols.kotlin.as_str();
            let expected = format!("{gen_obj}.{sym}");
            match extract_equals_arg_rhs(block, sym) {
                Some(rhs) if normalize_ws(rhs) == expected => {}
                _ => {
                    drift.push(TokenDriftEntry {
                        path: ANDROID_WIRING_REL.to_string(),
                        kind: TokenDriftKind::WiringDrift,
                        detail: format!("{palette_label}.{sym} must delegate to {expected}"),
                    });
                }
            }
        }
    }

    Ok(())
}

struct AndroidObjectDelegation<'a> {
    header: &'a str,
    obj_label: &'a str,
    gen_obj: &'a str,
    decl_prefix: &'a str,
    syms: &'a [&'a str],
}

fn check_android_object_delegations(
    content: &str,
    spec: AndroidObjectDelegation<'_>,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) {
    let Some(block) = extract_braced_block(content, spec.header) else {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: ANDROID_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: format!("missing {} block", spec.header),
            });
        }
        return;
    };
    for &sym in spec.syms {
        let expected_primary = format!("{} {sym} = {}.{sym}", spec.decl_prefix, spec.gen_obj);
        let expected_val = format!("val {sym} = {}.{sym}", spec.gen_obj);
        let has_match = block.lines().any(|line| {
            let norm = normalize_ws(line);
            norm == expected_primary || (spec.decl_prefix == "const val" && norm == expected_val)
        });
        if !has_match {
            drift.push(TokenDriftEntry {
                path: ANDROID_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: format!(
                    "{}.{sym} must delegate to {}.{sym}",
                    spec.obj_label, spec.gen_obj
                ),
            });
        }
    }
}

fn check_ios_wiring(
    repo_root: &Path,
    bundle: &DesignTokensBundle,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) -> Result<(), String> {
    let Some(content) = read_regular_utf8_no_follow(&repo_root.join(IOS_WIRING_REL))? else {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: IOS_WIRING_REL.to_string(),
                kind: TokenDriftKind::Missing,
                detail: "ios wiring file is missing".to_string(),
            });
        }
        return Ok(());
    };
    let wired = [
        "GeneratedAgentFlowRadius",
        "GeneratedAgentFlowBorder",
        "GeneratedAgentFlowDuration",
        "GeneratedAgentFlowMotion",
        "GeneratedAgentFlowOpacity",
        "GeneratedAgentFlowComponentSize",
        "GeneratedAgentFlowTypeSize",
        "GeneratedAgentFlowDarkColors",
        "GeneratedAgentFlowLightColors",
    ]
    .iter()
    .any(|marker| content.contains(marker));
    if !wired {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: IOS_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "missing GeneratedAgentFlow* delegation in Theme.swift".to_string(),
            });
        }
        return Ok(());
    }

    let radius_syms: Vec<&str> = bundle
        .primitives
        .radii
        .iter()
        .map(|t| t.symbols.swift.as_str())
        .collect();
    check_ios_enum_delegations(
        &content,
        IosEnumDelegation {
            header: "public enum AgentFlowRadius",
            enum_label: "AgentFlowRadius",
            gen_enum: "GeneratedAgentFlowRadius",
            swift_type: "CGFloat",
            syms: &radius_syms,
        },
        strict_wiring,
        drift,
    );

    let border_syms: Vec<&str> = bundle
        .primitives
        .borders
        .iter()
        .map(|t| t.symbols.swift.as_str())
        .collect();
    check_ios_enum_delegations(
        &content,
        IosEnumDelegation {
            header: "public enum AgentFlowBorder",
            enum_label: "AgentFlowBorder",
            gen_enum: "GeneratedAgentFlowBorder",
            swift_type: "CGFloat",
            syms: &border_syms,
        },
        strict_wiring,
        drift,
    );

    let duration_syms: Vec<&str> = bundle
        .primitives
        .mobile_durations()
        .map(|t| t.symbols.swift.as_str())
        .collect();
    check_ios_enum_delegations(
        &content,
        IosEnumDelegation {
            header: "public enum AgentFlowDuration",
            enum_label: "AgentFlowDuration",
            gen_enum: "GeneratedAgentFlowDuration",
            swift_type: "TimeInterval",
            syms: &duration_syms,
        },
        strict_wiring,
        drift,
    );

    let motion_syms = [bundle.primitives.motion.press_scale.symbols.swift.as_str()];
    check_ios_enum_delegations(
        &content,
        IosEnumDelegation {
            header: "public enum AgentFlowMotion",
            enum_label: "AgentFlowMotion",
            gen_enum: "GeneratedAgentFlowMotion",
            swift_type: "CGFloat",
            syms: &motion_syms,
        },
        strict_wiring,
        drift,
    );

    let opacity_syms: Vec<&str> = bundle
        .primitives
        .opacity
        .iter()
        .map(|t| t.symbols.swift.as_str())
        .collect();
    check_ios_enum_delegations(
        &content,
        IosEnumDelegation {
            header: "public enum AgentFlowOpacity",
            enum_label: "AgentFlowOpacity",
            gen_enum: "GeneratedAgentFlowOpacity",
            swift_type: "Double",
            syms: &opacity_syms,
        },
        strict_wiring,
        drift,
    );

    let size_syms: Vec<&str> = bundle
        .primitives
        .mobile_component_sizes()
        .map(|t| t.symbols.swift.as_str())
        .collect();
    check_ios_enum_delegations(
        &content,
        IosEnumDelegation {
            header: "public enum AgentFlowComponentSize",
            enum_label: "AgentFlowComponentSize",
            gen_enum: "GeneratedAgentFlowComponentSize",
            swift_type: "CGFloat",
            syms: &size_syms,
        },
        strict_wiring,
        drift,
    );

    let type_syms: Vec<&str> = bundle
        .primitives
        .mobile_typography()
        .map(|t| t.symbols.swift.as_str())
        .collect();
    check_ios_enum_delegations(
        &content,
        IosEnumDelegation {
            header: "public enum AgentFlowTypeSize",
            enum_label: "AgentFlowTypeSize",
            gen_enum: "GeneratedAgentFlowTypeSize",
            swift_type: "CGFloat",
            syms: &type_syms,
        },
        strict_wiring,
        drift,
    );

    match extract_braced_block(&content, "public enum AgentFlowFont") {
        Some(block) => {
            for token in bundle.primitives.mobile_typography() {
                let sym = token.symbols.swift.as_str();
                let decl_prefix = format!("public static let {sym} =");
                let expected_ref = format!("GeneratedAgentFlowTypeSize.{sym}");
                let has_delegation = block.lines().any(|line| {
                    let norm = normalize_ws(line);
                    norm.starts_with(&decl_prefix) && norm.contains(&expected_ref)
                });
                if !has_delegation {
                    drift.push(TokenDriftEntry {
                        path: IOS_WIRING_REL.to_string(),
                        kind: TokenDriftKind::WiringDrift,
                        detail: format!("AgentFlowFont.{sym} must delegate to {expected_ref}"),
                    });
                }
            }
        }
        None if strict_wiring => {
            drift.push(TokenDriftEntry {
                path: IOS_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: "missing public enum AgentFlowFont block".to_string(),
            });
        }
        None => {}
    }

    for (palette_header, palette_label, gen_enum) in [
        (
            "public static let dark = AgentFlowPalette",
            "AgentFlowPalette.dark",
            "GeneratedAgentFlowDarkColors",
        ),
        (
            "public static let light = AgentFlowPalette",
            "AgentFlowPalette.light",
            "GeneratedAgentFlowLightColors",
        ),
    ] {
        let Some(block) = extract_paren_block(&content, palette_header) else {
            if strict_wiring {
                drift.push(TokenDriftEntry {
                    path: IOS_WIRING_REL.to_string(),
                    kind: TokenDriftKind::WiringDrift,
                    detail: format!("missing {palette_label} block"),
                });
            }
            continue;
        };
        for token in bundle.colors.tokens.iter().filter(|t| t.group != "agent") {
            let sym = token.symbols.swift.as_str();
            let expected = format!("{gen_enum}.{sym}");
            match extract_colon_field_rhs(block, sym) {
                Some(rhs) if normalize_ws(rhs) == expected => {}
                _ => {
                    drift.push(TokenDriftEntry {
                        path: IOS_WIRING_REL.to_string(),
                        kind: TokenDriftKind::WiringDrift,
                        detail: format!("{palette_label}.{sym} must delegate to {expected}"),
                    });
                }
            }
        }
        let agents_rhs = extract_colon_field_rhs(block, "agents");
        let agent_tokens: Vec<&ColorToken> = bundle
            .colors
            .tokens
            .iter()
            .filter(|t| t.group == "agent")
            .collect();
        match agents_rhs {
            Some(rhs) => {
                if rhs.contains("Color(") {
                    drift.push(TokenDriftEntry {
                        path: IOS_WIRING_REL.to_string(),
                        kind: TokenDriftKind::WiringDrift,
                        detail: format!(
                            "{palette_label}.agents must not define raw Color(...) literals"
                        ),
                    });
                }
                for token in agent_tokens {
                    let expected = format!("{gen_enum}.{}", token.symbols.swift);
                    if !rhs.contains(&expected) {
                        drift.push(TokenDriftEntry {
                            path: IOS_WIRING_REL.to_string(),
                            kind: TokenDriftKind::WiringDrift,
                            detail: format!("{palette_label}.agents must delegate to {expected}"),
                        });
                    }
                }
            }
            None => {
                drift.push(TokenDriftEntry {
                    path: IOS_WIRING_REL.to_string(),
                    kind: TokenDriftKind::WiringDrift,
                    detail: format!("{palette_label} missing agents delegation to {gen_enum}"),
                });
            }
        }
    }

    Ok(())
}

const ANDROID_MATERIAL_TYPE_ROLES: [(&str, &str); 8] = [
    ("hero", "displayLarge"),
    ("display", "displaySmall"),
    ("h2", "headlineSmall"),
    ("title", "titleMedium"),
    ("body", "bodyLarge"),
    ("ui", "labelLarge"),
    ("xs2", "labelMedium"),
    ("xs3", "labelSmall"),
];

fn android_drift(detail: String) -> TokenDriftEntry {
    TokenDriftEntry {
        path: ANDROID_WIRING_REL.to_string(),
        kind: TokenDriftKind::WiringDrift,
        detail,
    }
}

fn check_android_type_scale(
    content: &str,
    bundle: &DesignTokensBundle,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) {
    let Some(block) = extract_braced_block(content, "object AgentFlowTypeScale") else {
        if strict_wiring {
            drift.push(android_drift(
                "missing object AgentFlowTypeScale block".to_string(),
            ));
        }
        return;
    };
    let declarations = normalize_ws(block);
    for token in bundle.primitives.mobile_typography() {
        let k = token.symbols.kotlin.as_str();
        for suffix in ["Size", "LineHeight"] {
            let expected = format!("{k}{suffix} = GeneratedAgentFlowTypeScale.{k}{suffix}");
            if !declarations
                .split("val ")
                .skip(1)
                .any(|decl| decl.trim() == expected)
            {
                drift.push(android_drift(format!(
                    "AgentFlowTypeScale.{k}{suffix} must delegate to GeneratedAgentFlowTypeScale.{k}{suffix}"
                )));
            }
        }
    }
}

fn check_android_material_typography(
    content: &str,
    bundle: &DesignTokensBundle,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) {
    let Some(block) = extract_paren_block(content, "val AgentFlowTypography = Typography") else {
        if strict_wiring {
            drift.push(android_drift(
                "missing val AgentFlowTypography = Typography block".to_string(),
            ));
        }
        return;
    };
    for token in bundle.primitives.mobile_typography() {
        let k = token.symbols.kotlin.as_str();
        let Some((_, role)) = ANDROID_MATERIAL_TYPE_ROLES
            .iter()
            .find(|(sym, _)| *sym == k)
        else {
            drift.push(android_drift(format!(
                "typography {k} has no Material role in AgentFlowTypography"
            )));
            continue;
        };
        let args = extract_equals_arg_rhs(block, role)
            .map(str::trim)
            .and_then(|rhs| rhs.strip_prefix("TextStyle"))
            .map(str::trim_start)
            .and_then(|call| {
                let args = extract_paren_block(call, "")?;
                (call.len() == args.len() + 2).then_some(args)
            });
        let arg_is = |args: &str, field: &str, expected: String| {
            extract_equals_arg_rhs(args, field).map(normalize_ws) == Some(expected)
        };
        let wired = args.is_some_and(|args| {
            arg_is(
                args,
                "fontSize",
                format!("GeneratedAgentFlowTypeScale.{k}Size"),
            ) && arg_is(
                args,
                "lineHeight",
                format!("GeneratedAgentFlowTypeScale.{k}LineHeight"),
            )
        });
        if !wired {
            drift.push(android_drift(format!(
                "AgentFlowTypography.{role} must use exactly GeneratedAgentFlowTypeScale.{k}Size and {k}LineHeight"
            )));
        }
    }
}

struct IosEnumDelegation<'a> {
    header: &'a str,
    enum_label: &'a str,
    gen_enum: &'a str,
    swift_type: &'a str,
    syms: &'a [&'a str],
}

fn check_ios_enum_delegations(
    content: &str,
    spec: IosEnumDelegation<'_>,
    strict_wiring: bool,
    drift: &mut Vec<TokenDriftEntry>,
) {
    let Some(block) = extract_braced_block(content, spec.header) else {
        if strict_wiring {
            drift.push(TokenDriftEntry {
                path: IOS_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: format!("missing {} block", spec.header),
            });
        }
        return;
    };
    for &sym in spec.syms {
        let expected_typed = format!(
            "public static let {sym}: {} = {}.{sym}",
            spec.swift_type, spec.gen_enum
        );
        let expected_inferred = format!("public static let {sym} = {}.{sym}", spec.gen_enum);
        let has_match = block.lines().any(|line| {
            let norm = normalize_ws(line);
            norm == expected_typed || norm == expected_inferred
        });
        if !has_match {
            drift.push(TokenDriftEntry {
                path: IOS_WIRING_REL.to_string(),
                kind: TokenDriftKind::WiringDrift,
                detail: format!(
                    "{}.{sym} must delegate to {}.{sym}",
                    spec.enum_label, spec.gen_enum
                ),
            });
        }
    }
}

fn find_rust_pub_const_rhs<'a>(block: &'a str, sym: &str) -> Option<&'a str> {
    let bytes = block.as_bytes();
    let sbytes = sym.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if block[i..].starts_with("pub const ") && is_ident_boundary_before(bytes, i) {
            let mut cur = i + "pub const ".len();
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if cur + sbytes.len() <= bytes.len()
                && &bytes[cur..cur + sbytes.len()] == sbytes
                && is_ident_boundary_after(bytes, cur + sbytes.len())
            {
                let mut after_sym = cur + sbytes.len();
                while after_sym < bytes.len() && bytes[after_sym].is_ascii_whitespace() {
                    after_sym += 1;
                }
                if after_sym < bytes.len() && bytes[after_sym] == b':' {
                    let rest = &block[after_sym + 1..];
                    if let Some(eq_rel) = rest.find('=') {
                        let rhs_start = after_sym + 1 + eq_rel + 1;
                        let rhs_end = block[rhs_start..]
                            .find(';')
                            .map(|rel| rhs_start + rel)
                            .unwrap_or(block.len());
                        return Some(&block[rhs_start..rhs_end]);
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn extract_paren_block<'a>(source: &'a str, header: &str) -> Option<&'a str> {
    let start = source.find(header)?;
    let after = &source[start + header.len()..];
    let open_rel = after.find('(')?;
    let body_start = start + header.len() + open_rel + 1;
    let bytes = source.as_bytes();
    let mut depth = 1usize;
    let mut i = body_start;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&source[body_start..i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn extract_colon_field_rhs<'a>(block: &'a str, field: &str) -> Option<&'a str> {
    extract_top_level_key_rhs(block, field, b':')
}

fn extract_equals_arg_rhs<'a>(block: &'a str, field: &str) -> Option<&'a str> {
    extract_top_level_key_rhs(block, field, b'=')
}

fn extract_top_level_key_rhs<'a>(block: &'a str, field: &str, sep: u8) -> Option<&'a str> {
    let bytes = block.as_bytes();
    let fbytes = field.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if paren == 0
            && bracket == 0
            && brace == 0
            && i + fbytes.len() <= bytes.len()
            && &bytes[i..i + fbytes.len()] == fbytes
            && is_ident_boundary_before(bytes, i)
            && is_ident_boundary_after(bytes, i + fbytes.len())
        {
            let mut before = i;
            while before > 0 && bytes[before - 1].is_ascii_whitespace() {
                before -= 1;
            }
            let preceded_by_dot = before > 0 && bytes[before - 1] == b'.';
            if !preceded_by_dot {
                let mut after = i + fbytes.len();
                while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                    after += 1;
                }
                if after < bytes.len() && bytes[after] == sep && bytes.get(after + 1) != Some(&sep)
                {
                    let rhs_start = after + 1;
                    let mut p = 0usize;
                    let mut br = 0usize;
                    let mut bc = 0usize;
                    let mut j = rhs_start;
                    while j < bytes.len() {
                        match bytes[j] {
                            b'(' => p += 1,
                            b')' => p = p.saturating_sub(1),
                            b'[' => br += 1,
                            b']' => br = br.saturating_sub(1),
                            b'{' => bc += 1,
                            b'}' => bc = bc.saturating_sub(1),
                            b',' if p == 0 && br == 0 && bc == 0 => break,
                            _ => {}
                        }
                        j += 1;
                    }
                    return Some(&block[rhs_start..j]);
                }
            }
        }
        match bytes[i] {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    None
}

fn is_ident_boundary_before(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_')
}

fn is_ident_boundary_after(bytes: &[u8], pos: usize) -> bool {
    pos >= bytes.len() || !(bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_')
}

fn strip_css_block_comments(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let bytes = content.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                out.push('\\');
                i += 1;
                if let Some(ch) = content[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                }
                continue;
            }
            if b == q {
                quote = None;
            }
            if let Some(ch) = content[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if let Some(ch) = content[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn extract_braced_block<'a>(source: &'a str, header: &str) -> Option<&'a str> {
    let start = source.find(header)?;
    let after = &source[start + header.len()..];
    let open_rel = after.find('{')?;
    let body_start = start + header.len() + open_rel + 1;
    let bytes = source.as_bytes();
    let mut depth = 1usize;
    let mut i = body_start;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&source[body_start..i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn strip_nested_block(source: &str, header: &str) -> String {
    let Some(start) = source.find(header) else {
        return source.to_string();
    };
    let after = &source[start + header.len()..];
    let Some(open_rel) = after.find('{') else {
        return source.to_string();
    };
    let body_start = start + header.len() + open_rel + 1;
    let bytes = source.as_bytes();
    let mut depth = 1usize;
    let mut i = body_start;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return format!("{}{}", &source[..start], &source[i + 1..]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    source.to_string()
}

fn normalize_ws(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn run_cli<W1: Write + ?Sized, W2: Write + ?Sized>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> i32 {
    let mut repo_root = PathBuf::from(".");
    let mut colors_override: Option<PathBuf> = None;
    let mut primitives_override: Option<PathBuf> = None;
    let mut targets_sel = TargetSelection::Present;
    let mut write_mode = false;
    let mut check_mode = false;
    let mut strict_wiring = false;
    let mut idx = 0usize;

    while idx < args.len() {
        match args[idx].as_str() {
            "--write" => write_mode = true,
            "--check" => check_mode = true,
            "--strict-wiring" => strict_wiring = true,
            "--repo-root" => {
                idx += 1;
                if idx >= args.len() || args[idx].is_empty() {
                    let _ = writeln!(stderr, "gen-design-tokens: --repo-root requires a path");
                    return 2;
                }
                repo_root = PathBuf::from(&args[idx]);
            }
            "--colors-source" => {
                idx += 1;
                if idx >= args.len() || args[idx].is_empty() {
                    let _ = writeln!(stderr, "gen-design-tokens: --colors-source requires a path");
                    return 2;
                }
                colors_override = Some(PathBuf::from(&args[idx]));
            }
            "--primitives-source" => {
                idx += 1;
                if idx >= args.len() || args[idx].is_empty() {
                    let _ = writeln!(
                        stderr,
                        "gen-design-tokens: --primitives-source requires a path"
                    );
                    return 2;
                }
                primitives_override = Some(PathBuf::from(&args[idx]));
            }
            "--targets" => {
                idx += 1;
                if idx >= args.len() || args[idx].is_empty() {
                    let _ = writeln!(stderr, "gen-design-tokens: --targets requires a value");
                    return 2;
                }
                match TargetSelection::parse(&args[idx]) {
                    Ok(sel) => targets_sel = sel,
                    Err(err) => {
                        let _ = writeln!(stderr, "gen-design-tokens: {err}");
                        return 2;
                    }
                }
            }
            "-h" | "--help" => {
                let _ = writeln!(
                    stdout,
                    "Usage: af-desk-tools gen-design-tokens (--write | --check) [--repo-root <DIR>] [--targets <present|all|web,gpui,android,ios>] [--strict-wiring] [--colors-source <FILE>] [--primitives-source <FILE>]"
                );
                return 0;
            }
            other => {
                let _ = writeln!(stderr, "gen-design-tokens: unknown argument: {other}");
                return 2;
            }
        }
        idx += 1;
    }

    if write_mode == check_mode {
        let _ = writeln!(
            stderr,
            "gen-design-tokens: specify exactly one of --write or --check"
        );
        return 2;
    }

    let colors_path = colors_override.unwrap_or_else(|| repo_root.join(COLORS_SOURCE_REL));
    let primitives_path =
        primitives_override.unwrap_or_else(|| repo_root.join(PRIMITIVES_SOURCE_REL));
    let bundle = match load_bundle(&colors_path, &primitives_path) {
        Ok(bundle) => bundle,
        Err(err) => {
            let _ = writeln!(stderr, "gen-design-tokens: {err}");
            return 1;
        }
    };

    if write_mode {
        let targets = targets_sel.resolve_for_write(&repo_root);
        match write_design_tokens(&repo_root, &bundle, &targets) {
            Ok(count) => {
                let names: Vec<&str> = targets.iter().map(|t| t.name()).collect();
                let _ = writeln!(
                    stdout,
                    "gen-design-tokens: wrote {count} files ({}; {} colors, {} radii, {} typography, {} borders, {} durations, {} opacity, {} component_sizes)",
                    names.join(","),
                    bundle.colors.tokens.len(),
                    bundle.primitives.radii.len(),
                    bundle.primitives.typography.len(),
                    bundle.primitives.borders.len(),
                    bundle.primitives.durations.len(),
                    bundle.primitives.opacity.len(),
                    bundle.primitives.component_sizes.len()
                );
                0
            }
            Err(err) => {
                let _ = writeln!(stderr, "gen-design-tokens: {err}");
                1
            }
        }
    } else {
        let targets = targets_sel.resolve_for_check(&repo_root);
        let options = CheckOptions {
            strict_wiring,
            check_wiring: true,
        };
        match check_design_tokens(&repo_root, &bundle, &targets, options) {
            Ok(drift) if drift.is_empty() => {
                let names: Vec<&str> = targets.iter().map(|t| t.name()).collect();
                let _ = writeln!(
                    stdout,
                    "gen-design-tokens: OK ({} files [{}], {} colors, {} radii, {} typography, {} borders, {} durations, {} opacity, {} component_sizes)",
                    targets.len(),
                    names.join(","),
                    bundle.colors.tokens.len(),
                    bundle.primitives.radii.len(),
                    bundle.primitives.typography.len(),
                    bundle.primitives.borders.len(),
                    bundle.primitives.durations.len(),
                    bundle.primitives.opacity.len(),
                    bundle.primitives.component_sizes.len()
                );
                0
            }
            Ok(drift) => {
                for entry in &drift {
                    let _ = writeln!(
                        stderr,
                        "gen-design-tokens: {:?} {}: {}",
                        entry.kind, entry.path, entry.detail
                    );
                }
                1
            }
            Err(err) => {
                let _ = writeln!(stderr, "gen-design-tokens: {err}");
                1
            }
        }
    }
}
