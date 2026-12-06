use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use af_protocol::capabilities::{
    CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE, Capabilities, CapabilityId, CapabilityState,
    CapabilityUnavailableError, CapabilityUnavailableErrorBody, CapabilityUnavailableReason,
};
use af_protocol::host_mode::{
    HostMode, HostModeChangedPayload, HostResumeResponse, HostStatusResponse,
};
use af_protocol::settings::{
    AfAttachBackoffSettings, AfProgressSettings, ImageEngineSetting, MAX_ATTACHMENTS_PER_MESSAGE,
    MAX_FACTORY_FIX_ATTEMPTS, MAX_REVIEW_ROUNDS, READ_ALOUD_FULL_MAX_CHARS,
    READ_ALOUD_SUMMARY_MAX_CHARS, RESPONSE_STYLE_DEFAULT_PRESET, RESPONSE_STYLE_MAX_CUSTOM_CHARS,
    RESPONSE_STYLE_PRESETS, ReadAloudContent, ResponseStylePreset, UiLanguage,
};
use ts_rs::{Config, TS, TypeVisitor};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriftKind {
    Missing,
    Modified,
    Unexpected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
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
        assert!(validate_generated_filename(module_file).is_ok());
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
    r.register_type::<Capabilities>("capabilities.ts");
    r.register_type::<CapabilityId>("capabilities.ts");
    r.register_type::<CapabilityState>("capabilities.ts");
    r.register_type::<CapabilityUnavailableError>("capabilities.ts");
    r.register_type::<CapabilityUnavailableErrorBody>("capabilities.ts");
    r.register_type::<CapabilityUnavailableReason>("capabilities.ts");
    r.register_type::<HostMode>("host-mode.ts");
    r.register_type::<HostModeChangedPayload>("host-mode.ts");
    r.register_type::<HostResumeResponse>("host-mode.ts");
    r.register_type::<HostStatusResponse>("host-mode.ts");
    r.register_type::<AfAttachBackoffSettings>("settings.ts");
    r.register_type::<AfProgressSettings>("settings.ts");
    r.register_type::<ImageEngineSetting>("settings.ts");
    r.register_type::<ReadAloudContent>("settings.ts");
    r.register_type::<ResponseStylePreset>("settings.ts");
    r.register_type::<UiLanguage>("settings.ts");
    let uint_consts: [(&str, u64); 7] = [
        ("CAPABILITIES_SCHEMA", CAPABILITIES_SCHEMA.into()),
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

fn list_existing_ts_files(out_dir: &Path) -> Result<BTreeSet<String>, String> {
    let mut existing = BTreeSet::new();
    if !out_dir.is_dir() {
        return Ok(existing);
    }
    for entry in fs::read_dir(out_dir).map_err(|e| format!("read {}: {e}", out_dir.display()))? {
        let path = entry.map_err(|e| format!("read dir entry: {e}"))?.path();
        if path.is_file()
            && path.extension().and_then(|e| e.to_str()) == Some("ts")
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            existing.insert(name.to_string());
        }
    }
    Ok(existing)
}

pub fn write_contracts(out_dir: &Path, files: &BTreeMap<String, String>) -> Result<usize, String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("create {}: {e}", out_dir.display()))?;
    for stale in list_existing_ts_files(out_dir)? {
        if !files.contains_key(&stale) {
            let p = out_dir.join(&stale);
            fs::remove_file(&p).map_err(|e| format!("remove {}: {e}", p.display()))?;
        }
    }
    for (name, content) in files {
        validate_generated_filename(name)?;
        let target = out_dir.join(name);
        fs::write(&target, content).map_err(|e| format!("write {}: {e}", target.display()))?;
    }
    Ok(files.len())
}

pub fn check_contracts(
    out_dir: &Path,
    files: &BTreeMap<String, String>,
) -> Result<Vec<DriftEntry>, String> {
    let mut drift = Vec::new();
    let existing = list_existing_ts_files(out_dir)?;
    for (name, expected) in files {
        validate_generated_filename(name)?;
        let kind = match fs::read_to_string(out_dir.join(name)) {
            Ok(actual) if actual != *expected => Some(DriftKind::Modified),
            Ok(_) => None,
            Err(_) => Some(DriftKind::Missing),
        };
        if let Some(kind) = kind {
            drift.push(DriftEntry {
                file: name.clone(),
                kind,
            });
        }
    }
    for extra in existing {
        if !files.contains_key(&extra) {
            drift.push(DriftEntry {
                file: extra,
                kind: DriftKind::Unexpected,
            });
        }
    }
    Ok(drift)
}

fn validate_generated_filename(name: &str) -> Result<(), String> {
    let invalid = name.is_empty()
        || !name.ends_with(".ts")
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..");
    if invalid {
        return Err(format!("invalid generated filename: {name}"));
    }
    Ok(())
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
