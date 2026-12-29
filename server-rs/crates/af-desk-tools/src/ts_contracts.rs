use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use af_protocol::bots::{BotDirectWriteScope, BotEffectiveWriteScope, BotWriteScopeReason};
use af_protocol::capabilities::{
    CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE, Capabilities, CapabilityId, CapabilityState,
    CapabilityUnavailableError, CapabilityUnavailableErrorBody, CapabilityUnavailableReason,
};
use af_protocol::delegation::AF_DELEGATION_REQUEST_ID_NAMESPACE;
use af_protocol::feature_discovery::{
    DEVICE_DISCOVERY_SCHEMA, DeviceDiscoveryRequest, DeviceDiscoveryResponse, DeviceQueryKind,
    FEATURE_STATUS_SCHEMA, FeatureSettingReason, FeatureSettingSource, FeatureSettingStatus,
    FeatureStatusResponse, LspInstallMode, LspServerAvailability, LspUnavailableCode,
};
use af_protocol::host_mode::{
    HostLocalServer, HostMode, HostModeChangedPayload, HostPressureKind,
    HostResourcesChangedPayload, HostResourcesSnapshot, HostResumeResponse, HostServerSource,
    HostStatusResponse,
};
use af_protocol::project_improvement::{
    CoverageRetention, CreateImprovementReportRequest, CreateImprovementReportResponse,
    GetImprovementReportResponse, ImprovementCandidateRisk, ImprovementCandidateSummary,
    ImprovementFinding, ImprovementGap, ImprovementMeasurementRecord, ImprovementMessageReportRef,
    ImprovementReport, ImprovementReportSource, ImprovementReportStatus, Observation,
    RefutationVerdict, RefuteImprovementCandidateRequest, RefuteImprovementCandidateResponse,
    SelectImprovementCandidateRequest, SelectImprovementCandidateResponse, SourceCoverage, Span,
};
use af_protocol::settings::{
    AfAttachBackoffSettings, AfProgressSettings, ImageEngineSetting, MAX_ATTACHMENTS_PER_MESSAGE,
    MAX_FACTORY_FIX_ATTEMPTS, MAX_REVIEW_ROUNDS, READ_ALOUD_FULL_MAX_CHARS,
    READ_ALOUD_SUMMARY_MAX_CHARS, RESPONSE_STYLE_DEFAULT_PRESET, RESPONSE_STYLE_MAX_CUSTOM_CHARS,
    RESPONSE_STYLE_PRESETS, ReadAloudContent, ResponseStylePreset, UiLanguage,
};
use ts_rs::{Config, TS, TypeVisitor};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum DriftKind {
    Missing,
    Modified,
    Unexpected,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DriftEntry {
    pub file: String,
    pub kind: DriftKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstValue {
    UInt(u64),
    Str(&'static str),
    StrArray(&'static [&'static str]),
}

struct RegisteredType {
    type_id: TypeId,
    ts_name: String,
    decl: String,
    deps: Vec<TypeId>,
}

struct DepCollector(Vec<TypeId>);

impl TypeVisitor for DepCollector {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        self.0.push(TypeId::of::<T>());
    }
}

pub struct ContractRegistry {
    cfg: Config,
    modules: BTreeMap<String, Vec<RegisteredType>>,
    type_locations: BTreeMap<TypeId, (String, String)>,
    constants: BTreeMap<String, ConstValue>,
}

impl Default for ContractRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ContractRegistry {
    pub fn new() -> Self {
        Self {
            cfg: Config::default(),
            modules: BTreeMap::new(),
            type_locations: BTreeMap::new(),
            constants: BTreeMap::new(),
        }
    }

    pub fn register_type<T: TS + 'static>(&mut self, module_file: &str) {
        assert!(
            validate_generated_filename(module_file).is_ok(),
            "invalid filename: {module_file}"
        );
        assert!(
            module_file != "index.ts" && module_file != "constants.ts",
            "reserved generated filename: {module_file}"
        );
        let type_id = TypeId::of::<T>();
        let ts_name = T::ident(&self.cfg);
        assert!(!self.type_locations.contains_key(&type_id));
        assert!(!self.type_locations.values().any(|(_, n)| n == &ts_name));
        let mut collector = DepCollector(Vec::new());
        T::visit_dependencies(&mut collector);
        self.type_locations
            .insert(type_id, (module_file.to_string(), ts_name.clone()));
        self.modules
            .entry(module_file.to_string())
            .or_default()
            .push(RegisteredType {
                type_id,
                ts_name,
                decl: T::decl(&self.cfg),
                deps: collector.0,
            });
    }

    pub fn register_const(&mut self, name: &str, value: ConstValue) {
        assert!(!self.constants.contains_key(name));
        self.constants.insert(name.to_string(), value);
    }

    pub fn render_files(&self) -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        let mut barrel_types: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

        for (module_file, entries) in &self.modules {
            let mut sorted: Vec<&RegisteredType> = entries.iter().collect();
            sorted.sort_by(|a, b| a.ts_name.cmp(&b.ts_name));
            let mut imports: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            let mut exports = BTreeSet::new();

            for entry in &sorted {
                exports.insert(entry.ts_name.clone());
                for dep_id in &entry.deps {
                    if *dep_id != entry.type_id
                        && let Some((dep_file, dep_name)) = self.type_locations.get(dep_id)
                        && dep_file != module_file
                    {
                        imports
                            .entry(dep_file.clone())
                            .or_default()
                            .insert(dep_name.clone());
                    }
                }
            }

            let mut body = String::new();
            for (dep_file, names) in &imports {
                let stem = ts_stem(dep_file);
                let joined = join_strings(names.iter());
                body.push_str(&format!("import type {{ {joined} }} from \"./{stem}\";\n"));
            }
            if !imports.is_empty() {
                body.push('\n');
            }
            for (idx, entry) in sorted.iter().enumerate() {
                if idx > 0 {
                    body.push('\n');
                }
                body.push_str("export ");
                body.push_str(entry.decl.trim());
                body.push('\n');
            }
            files.insert(module_file.clone(), body);
            barrel_types.insert(module_file.clone(), exports);
        }

        if !self.constants.is_empty() {
            let body: String = self
                .constants
                .iter()
                .map(|(k, v)| format!("export const {k} = {} as const;\n", format_const(v)))
                .collect();
            files.insert("constants.ts".to_string(), body);
        }

        let mut index = String::new();
        for (module_file, names) in &barrel_types {
            let stem = ts_stem(module_file);
            let joined = join_strings(names.iter());
            index.push_str(&format!("export type {{ {joined} }} from \"./{stem}\";\n"));
        }
        if !self.constants.is_empty() {
            let joined = join_strings(self.constants.keys());
            index.push_str(&format!("export {{ {joined} }} from \"./constants\";\n"));
        }
        files.insert("index.ts".to_string(), index);
        files
    }
}

fn ts_stem(file: &str) -> &str {
    file.strip_suffix(".ts").unwrap_or(file)
}

fn join_strings<'a>(iter: impl Iterator<Item = &'a String>) -> String {
    iter.map(String::as_str).collect::<Vec<_>>().join(", ")
}

fn quote_ts_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

fn format_const(value: &ConstValue) -> String {
    match value {
        ConstValue::UInt(n) => n.to_string(),
        ConstValue::Str(s) => quote_ts_str(s),
        ConstValue::StrArray(items) => {
            let encoded: Vec<String> = items.iter().map(|s| quote_ts_str(s)).collect();
            format!("[{}]", encoded.join(", "))
        }
    }
}

pub fn build_default_registry() -> ContractRegistry {
    let mut r = ContractRegistry::new();
    r.register_type::<BotDirectWriteScope>("bots.ts");
    r.register_type::<BotEffectiveWriteScope>("bots.ts");
    r.register_type::<BotWriteScopeReason>("bots.ts");
    r.register_type::<CoverageRetention>("bots.ts");
    r.register_type::<CreateImprovementReportRequest>("bots.ts");
    r.register_type::<CreateImprovementReportResponse>("bots.ts");
    r.register_type::<GetImprovementReportResponse>("bots.ts");
    r.register_type::<ImprovementCandidateRisk>("bots.ts");
    r.register_type::<ImprovementCandidateSummary>("bots.ts");
    r.register_type::<ImprovementFinding>("bots.ts");
    r.register_type::<ImprovementGap>("bots.ts");
    r.register_type::<ImprovementMeasurementRecord>("bots.ts");
    r.register_type::<ImprovementMessageReportRef>("bots.ts");
    r.register_type::<ImprovementReport>("bots.ts");
    r.register_type::<ImprovementReportSource>("bots.ts");
    r.register_type::<ImprovementReportStatus>("bots.ts");
    r.register_type::<Observation>("bots.ts");
    r.register_type::<RefutationVerdict>("bots.ts");
    r.register_type::<RefuteImprovementCandidateRequest>("bots.ts");
    r.register_type::<RefuteImprovementCandidateResponse>("bots.ts");
    r.register_type::<SelectImprovementCandidateRequest>("bots.ts");
    r.register_type::<SelectImprovementCandidateResponse>("bots.ts");
    r.register_type::<SourceCoverage>("bots.ts");
    r.register_type::<Span>("bots.ts");
    r.register_type::<Capabilities>("capabilities.ts");
    r.register_type::<CapabilityId>("capabilities.ts");
    r.register_type::<CapabilityState>("capabilities.ts");
    r.register_type::<CapabilityUnavailableError>("capabilities.ts");
    r.register_type::<CapabilityUnavailableErrorBody>("capabilities.ts");
    r.register_type::<CapabilityUnavailableReason>("capabilities.ts");
    r.register_type::<DeviceDiscoveryRequest>("feature-discovery.ts");
    r.register_type::<DeviceDiscoveryResponse>("feature-discovery.ts");
    r.register_type::<DeviceQueryKind>("feature-discovery.ts");
    r.register_type::<FeatureSettingReason>("feature-discovery.ts");
    r.register_type::<FeatureSettingSource>("feature-discovery.ts");
    r.register_type::<FeatureSettingStatus>("feature-discovery.ts");
    r.register_type::<FeatureStatusResponse>("feature-discovery.ts");
    r.register_type::<LspInstallMode>("feature-discovery.ts");
    r.register_type::<LspServerAvailability>("feature-discovery.ts");
    r.register_type::<LspUnavailableCode>("feature-discovery.ts");
    r.register_type::<HostLocalServer>("host-mode.ts");
    r.register_type::<HostMode>("host-mode.ts");
    r.register_type::<HostModeChangedPayload>("host-mode.ts");
    r.register_type::<HostPressureKind>("host-mode.ts");
    r.register_type::<HostResourcesChangedPayload>("host-mode.ts");
    r.register_type::<HostResourcesSnapshot>("host-mode.ts");
    r.register_type::<HostResumeResponse>("host-mode.ts");
    r.register_type::<HostServerSource>("host-mode.ts");
    r.register_type::<HostStatusResponse>("host-mode.ts");
    r.register_type::<AfAttachBackoffSettings>("settings.ts");
    r.register_type::<AfProgressSettings>("settings.ts");
    r.register_type::<ImageEngineSetting>("settings.ts");
    r.register_type::<ReadAloudContent>("settings.ts");
    r.register_type::<ResponseStylePreset>("settings.ts");
    r.register_type::<UiLanguage>("settings.ts");
    let uint_consts: [(&str, u64); 9] = [
        ("CAPABILITIES_SCHEMA", CAPABILITIES_SCHEMA.into()),
        ("DEVICE_DISCOVERY_SCHEMA", DEVICE_DISCOVERY_SCHEMA.into()),
        ("FEATURE_STATUS_SCHEMA", FEATURE_STATUS_SCHEMA.into()),
        (
            "MAX_ATTACHMENTS_PER_MESSAGE",
            MAX_ATTACHMENTS_PER_MESSAGE as u64,
        ),
        ("MAX_FACTORY_FIX_ATTEMPTS", MAX_FACTORY_FIX_ATTEMPTS.into()),
        ("MAX_REVIEW_ROUNDS", MAX_REVIEW_ROUNDS.into()),
        (
            "READ_ALOUD_FULL_MAX_CHARS",
            READ_ALOUD_FULL_MAX_CHARS as u64,
        ),
        (
            "READ_ALOUD_SUMMARY_MAX_CHARS",
            READ_ALOUD_SUMMARY_MAX_CHARS as u64,
        ),
        (
            "RESPONSE_STYLE_MAX_CUSTOM_CHARS",
            RESPONSE_STYLE_MAX_CUSTOM_CHARS as u64,
        ),
    ];
    for (name, val) in uint_consts {
        r.register_const(name, ConstValue::UInt(val));
    }
    r.register_const(
        "AF_DELEGATION_REQUEST_ID_NAMESPACE",
        ConstValue::Str(AF_DELEGATION_REQUEST_ID_NAMESPACE),
    );
    r.register_const(
        "CAPABILITY_UNAVAILABLE_CODE",
        ConstValue::Str(CAPABILITY_UNAVAILABLE_CODE),
    );
    r.register_const(
        "RESPONSE_STYLE_DEFAULT_PRESET",
        ConstValue::Str(RESPONSE_STYLE_DEFAULT_PRESET),
    );
    r.register_const(
        "RESPONSE_STYLE_PRESETS",
        ConstValue::StrArray(RESPONSE_STYLE_PRESETS),
    );
    r
}

pub fn render_default_contracts() -> BTreeMap<String, String> {
    build_default_registry().render_files()
}

pub fn validate_generated_filename(name: &str) -> Result<(), String> {
    let Some(stem) = name.strip_suffix(".ts") else {
        return Err(format!("invalid generated filename: {name}"));
    };
    let valid_stem = !stem.is_empty()
        && !stem.starts_with('.')
        && !stem.ends_with('.')
        && !stem.contains("..")
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !valid_stem {
        return Err(format!("invalid generated filename: {name}"));
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(format!("invalid generated filename: {name}")),
    }
}

fn normalize_out_dir(out_dir: &Path) -> Result<PathBuf, String> {
    let normalized: PathBuf = out_dir.components().collect();
    if normalized.as_os_str().is_empty() {
        return Err("output directory path must not be empty".to_string());
    }
    Ok(normalized)
}

fn ensure_non_symlink_dir(out_dir: &Path, create_if_missing: bool) -> Result<bool, String> {
    match fs::symlink_metadata(out_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "refusing symlink output directory: {}",
                    out_dir.display()
                ));
            }
            if !meta.file_type().is_dir() {
                return Err(format!(
                    "output path is not a directory: {}",
                    out_dir.display()
                ));
            }
            Ok(true)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            if !create_if_missing {
                return Ok(false);
            }
            fs::create_dir_all(out_dir)
                .map_err(|e| format!("create {}: {e}", out_dir.display()))?;
            let meta = fs::symlink_metadata(out_dir)
                .map_err(|e| format!("stat {}: {e}", out_dir.display()))?;
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(format!(
                    "output path is not a real directory: {}",
                    out_dir.display()
                ));
            }
            Ok(false)
        }
        Err(err) => Err(format!("stat {}: {err}", out_dir.display())),
    }
}

struct ScannedEntry {
    name: String,
    is_regular_file: bool,
}

fn scan_dir_no_symlinks(out_dir: &Path) -> Result<Vec<ScannedEntry>, String> {
    let mut out = Vec::new();
    for entry in fs::read_dir(out_dir).map_err(|e| format!("read {}: {e}", out_dir.display()))? {
        let entry = entry.map_err(|e| format!("read dir entry: {e}"))?;
        let ft = entry
            .file_type()
            .map_err(|e| format!("file_type {}: {e}", entry.path().display()))?;
        if ft.is_symlink() {
            return Err(format!(
                "refusing symlink entry: {}",
                entry.path().display()
            ));
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| format!("non-UTF-8 entry in {}", out_dir.display()))?;
        out.push(ScannedEntry {
            name,
            is_regular_file: ft.is_file(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn read_regular_utf8_no_follow(path: &Path) -> Result<Option<String>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("stat {}: {err}", path.display())),
    };
    if meta.file_type().is_symlink() {
        return Err(format!("refusing symlink file: {}", path.display()));
    }
    if !meta.file_type().is_file() {
        return Err(format!("expected regular file: {}", path.display()));
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let mut file = match opts.open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("open {}: {err}", path.display())),
    };
    let open_meta = file
        .metadata()
        .map_err(|e| format!("fstat {}: {e}", path.display()))?;
    if !open_meta.is_file() {
        return Err(format!("expected regular file: {}", path.display()));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| format!("invalid UTF-8 in {}: {e}", path.display()))
}

fn write_regular_no_follow(path: &Path, content: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_file() => {
            return Err(format!("refusing non-regular target: {}", path.display()));
        }
        Err(err) if err.kind() != ErrorKind::NotFound => {
            return Err(format!("stat {}: {err}", path.display()));
        }
        _ => {}
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let mut file = opts
        .open(path)
        .map_err(|e| format!("open {} for write: {e}", path.display()))?;
    file.write_all(content.as_bytes())
        .map_err(|e| format!("write {}: {e}", path.display()))
}

fn is_valid_ts_ident(ident: &str) -> bool {
    let mut bytes = ident.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
            bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
        }
        _ => false,
    }
}

fn parse_owned_barrel_files(index_content: &str) -> Option<BTreeSet<String>> {
    let mut owned = BTreeSet::new();
    for line in index_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (is_type_export, rest) = if let Some(r) = trimmed.strip_prefix("export type { ") {
            (true, r)
        } else {
            let r = trimmed.strip_prefix("export { ")?;
            (false, r)
        };
        let (idents, from_part) = rest.split_once(" } from \"./")?;
        if idents.is_empty() || !idents.split(", ").all(is_valid_ts_ident) {
            return None;
        }
        let stem = from_part.strip_suffix("\";")?;
        let file_name = format!("{stem}.ts");
        if file_name == "index.ts" || validate_generated_filename(&file_name).is_err() {
            return None;
        }
        if is_type_export && file_name == "constants.ts" {
            return None;
        }
        if !is_type_export && file_name != "constants.ts" {
            return None;
        }
        owned.insert(file_name);
    }
    if owned.is_empty() {
        return None;
    }
    owned.insert("index.ts".to_string());
    Some(owned)
}

pub fn write_contracts(out_dir: &Path, files: &BTreeMap<String, String>) -> Result<usize, String> {
    let out_dir = normalize_out_dir(out_dir)?;
    for name in files.keys() {
        validate_generated_filename(name)?;
    }
    let existed = ensure_non_symlink_dir(&out_dir, true)?;
    let owned_before = if existed {
        let entries = scan_dir_no_symlinks(&out_dir)?;
        for entry in &entries {
            if files.contains_key(&entry.name) && !entry.is_regular_file {
                return Err(format!(
                    "refusing non-regular target: {}",
                    out_dir.join(&entry.name).display()
                ));
            }
        }
        if entries.is_empty() {
            BTreeSet::new()
        } else {
            let idx = read_regular_utf8_no_follow(&out_dir.join("index.ts"))?.ok_or_else(|| {
                format!(
                    "refusing to write into non-empty unowned directory {}",
                    out_dir.display()
                )
            })?;
            parse_owned_barrel_files(&idx).ok_or_else(|| {
                format!(
                    "refusing to write into non-empty unowned directory {}",
                    out_dir.display()
                )
            })?
        }
    } else {
        BTreeSet::new()
    };

    for (name, content) in files {
        if name != "index.ts" {
            write_regular_no_follow(&out_dir.join(name), content)?;
        }
    }
    if let Some(index_content) = files.get("index.ts") {
        write_regular_no_follow(&out_dir.join("index.ts"), index_content)?;
    }

    for stale in owned_before {
        if !files.contains_key(&stale) {
            let stale_path = out_dir.join(&stale);
            match fs::symlink_metadata(&stale_path) {
                Ok(meta) if meta.file_type().is_file() && !meta.file_type().is_symlink() => {
                    fs::remove_file(&stale_path)
                        .map_err(|e| format!("remove {}: {e}", stale_path.display()))?;
                }
                Ok(_) => {
                    return Err(format!(
                        "refusing to remove non-regular stale path: {}",
                        stale_path.display()
                    ));
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => return Err(format!("stat {}: {err}", stale_path.display())),
            }
        }
    }
    Ok(files.len())
}

pub fn check_contracts(
    out_dir: &Path,
    files: &BTreeMap<String, String>,
) -> Result<Vec<DriftEntry>, String> {
    let out_dir = normalize_out_dir(out_dir)?;
    for name in files.keys() {
        validate_generated_filename(name)?;
    }
    if !ensure_non_symlink_dir(&out_dir, false)? {
        return Ok(files
            .keys()
            .map(|file| DriftEntry {
                file: file.clone(),
                kind: DriftKind::Missing,
            })
            .collect());
    }

    let mut drift = Vec::new();
    for entry in scan_dir_no_symlinks(&out_dir)? {
        if !entry.is_regular_file || !files.contains_key(&entry.name) {
            drift.push(DriftEntry {
                file: entry.name,
                kind: DriftKind::Unexpected,
            });
        }
    }

    for (name, expected) in files {
        match read_regular_utf8_no_follow(&out_dir.join(name))? {
            Some(actual) if actual != *expected => drift.push(DriftEntry {
                file: name.clone(),
                kind: DriftKind::Modified,
            }),
            Some(_) => {}
            None => drift.push(DriftEntry {
                file: name.clone(),
                kind: DriftKind::Missing,
            }),
        }
    }
    drift.sort();
    Ok(drift)
}

pub fn run_cli<W1: Write + ?Sized, W2: Write + ?Sized>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> i32 {
    let mut out_dir: Option<PathBuf> = None;
    let mut check_only = false;
    let mut idx = 0usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "--out" => {
                idx += 1;
                if idx >= args.len() || args[idx].is_empty() {
                    let _ = writeln!(stderr, "gen-ts-contracts: --out requires a directory path");
                    return 2;
                }
                out_dir = Some(PathBuf::from(&args[idx]));
            }
            "--check" => check_only = true,
            "-h" | "--help" => {
                let _ = writeln!(
                    stdout,
                    "Usage: af-desk-tools gen-ts-contracts --out <DIR> [--check]"
                );
                return 0;
            }
            other => {
                let _ = writeln!(stderr, "gen-ts-contracts: unknown argument: {other}");
                return 2;
            }
        }
        idx += 1;
    }
    let Some(out_dir) = out_dir else {
        let _ = writeln!(stderr, "gen-ts-contracts: --out <DIR> is required");
        return 2;
    };
    let files = render_default_contracts();
    if check_only {
        return match check_contracts(&out_dir, &files) {
            Ok(drift) if drift.is_empty() => {
                let _ = writeln!(stdout, "gen-ts-contracts: OK ({} files)", files.len());
                0
            }
            Ok(drift) => {
                for e in &drift {
                    let _ = writeln!(stderr, "gen-ts-contracts: drift ({:?}): {}", e.kind, e.file);
                }
                1
            }
            Err(err) => {
                let _ = writeln!(stderr, "gen-ts-contracts: {err}");
                1
            }
        };
    }
    match write_contracts(&out_dir, &files) {
        Ok(n) => {
            let _ = writeln!(stdout, "gen-ts-contracts: wrote {n} files");
            0
        }
        Err(err) => {
            let _ = writeln!(stderr, "gen-ts-contracts: {err}");
            1
        }
    }
}
