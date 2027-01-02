use std::fs;
use std::path::Path;

use af_desk_db::memory_scope::MemorySourceKind;

use crate::agent_instructions::{
    MAX_INSTRUCTIONS_BYTES, RepoInstructionFile, RepoInstructionFiles, read_regular_utf8_guarded,
};
use crate::mcp_schema_compat::is_class_b_off;
use crate::providers::{InstructionPolicy, SupportedProvider};

pub const UNSHIP_TRIGGER: &str = "Remove once every provider CLI reads the same root instruction file by itself in both session and bot turns: root_instruction_fallback.rs and its export in lib.rs; RepoInstructionFile, RepoInstructionFiles::Single and its branch in agent_instructions.rs; the for_session call in session_runner.rs and the for_bot call in bot_chat_runner.rs; InstructionPolicy.session_self_read_root_files and bot_self_read_root_files with their provider values; MemorySourceKind::ProjectGeminiMd; tests/root_instruction_fallback/ with its mod line in c48_project_agents_hooks_compaction_e2e.rs. After removal the behavior must equal AFDESK_B_OFF=1.";

const ROOT_FILES: [(&str, MemorySourceKind); 3] = [
    ("AGENTS.md", MemorySourceKind::ProjectAgentsMd),
    ("CLAUDE.md", MemorySourceKind::ProjectClaudeMd),
    ("GEMINI.md", MemorySourceKind::ProjectGeminiMd),
];

pub struct SessionCheckout<'a> {
    pub worktree_path: Option<&'a str>,
    pub project_dir: Option<&'a Path>,
    pub cwd: &'a str,
}

impl<'a> SessionCheckout<'a> {
    fn root(&self) -> Option<&'a Path> {
        [
            self.worktree_path,
            self.project_dir.and_then(|dir| dir.to_str()),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
        .find(|dir| af_desk_db::worktree_path_covers_cwd(dir, self.cwd))
        .map(Path::new)
    }
}

pub fn for_session(
    policy: &InstructionPolicy,
    checkout: &SessionCheckout<'_>,
) -> RepoInstructionFiles {
    unread_by_cli(
        checkout.root(),
        policy.session_self_read_root_files,
        is_class_b_off(),
    )
}

pub fn for_bot(provider: &str, project_dir: &Path) -> RepoInstructionFiles {
    match SupportedProvider::from_id(provider) {
        Ok(provider) => unread_by_cli(
            Some(project_dir),
            provider.descriptor().instructions.bot_self_read_root_files,
            is_class_b_off(),
        ),
        Err(_) => RepoInstructionFiles::Omitted,
    }
}

fn unread_by_cli(
    dir: Option<&Path>,
    self_read_files: &[&str],
    class_b_off: bool,
) -> RepoInstructionFiles {
    match dir {
        Some(dir) if !class_b_off => {
            first_unread_file(dir, self_read_files, MAX_INSTRUCTIONS_BYTES)
                .map_or(RepoInstructionFiles::Omitted, RepoInstructionFiles::Single)
        }
        _ => RepoInstructionFiles::Omitted,
    }
}

fn first_unread_file(
    dir: &Path,
    self_read_files: &[&str],
    max_bytes: u64,
) -> Option<RepoInstructionFile> {
    let cli_reads_one = self_read_files
        .iter()
        .any(|name| fs::metadata(dir.join(name)).is_ok_and(|meta| meta.is_file()));
    if cli_reads_one || !fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return None;
    }
    ROOT_FILES.into_iter().find_map(|(name, source)| {
        let path = dir.join(name);
        let text = if is_regular_file_over(&path, max_bytes) {
            format!(
                "{name} 파일이 지침 상한({max_bytes}바이트)을 넘어 내용을 넣지 않았다. 필요한 부분은 파일을 직접 읽는다."
            )
        } else {
            read_regular_utf8_guarded(&path, Some(dir))?.trim().to_string()
        };
        (!text.is_empty()).then_some(RepoInstructionFile { name, source, text })
    })
}

fn is_regular_file_over(path: &Path, max_bytes: u64) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > max_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_instructions::load_core_instructions_for_session;
    use crate::providers::InstructionChannel;
    use std::path::PathBuf;

    const MADE_UP_POLICY: InstructionPolicy = InstructionPolicy {
        channel: InstructionChannel::FirstTurnPrompt,
        handoff_on_resume: false,
        reports_compaction: crate::providers::CompactionReporting::Unsupported,
        session_self_read_root_files: &["LOCAL.md"],
        bot_self_read_root_files: &[],
    };

    struct Fixture {
        root: PathBuf,
        data_dir: PathBuf,
        project: PathBuf,
    }

    impl Fixture {
        pub fn new(files: &[&str]) -> Self {
            let root = std::env::temp_dir().join(format!("af-root-inst-{}", uuid::Uuid::new_v4()));
            let data_dir = root.join("data");
            let project = root.join("project");
            fs::create_dir_all(&data_dir).expect("data dir");
            fs::create_dir_all(&project).expect("project dir");
            for name in files {
                fs::write(project.join(name), format!("RULE {name}\n")).expect("root file");
            }
            Self {
                root,
                data_dir,
                project,
            }
        }

        fn load(&self, files: RepoInstructionFiles) -> Option<String> {
            load_core_instructions_for_session(&self.data_dir, Some(&self.project), false, &files)
        }

        fn load_unread(&self, self_read: &'static [&'static str]) -> Option<String> {
            self.load(unread_by_cli(Some(&self.project), self_read, false))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn section(name: &str) -> String {
        format!("[Project {name}]\nRULE {name}")
    }

    #[test]
    fn every_file_combination_inserts_only_the_first_file_the_cli_cannot_read() {
        const A: &str = "AGENTS.md";
        const C: &str = "CLAUDE.md";
        const G: &str = "GEMINI.md";
        type Expected = Option<&'static str>;
        let rows: [(&[&str], [Expected; 5]); 8] = [
            (&[], [None, None, None, None, None]),
            (&[A], [None, None, None, Some(A), Some(A)]),
            (&[C], [None, Some(C), Some(C), Some(C), Some(C)]),
            (&[G], [Some(G), Some(G), None, Some(G), Some(G)]),
            (&[A, C], [None, None, None, Some(A), Some(A)]),
            (&[A, G], [None, None, None, Some(A), Some(A)]),
            (&[C, G], [None, Some(C), None, Some(C), Some(C)]),
            (&[A, C, G], [None, None, None, Some(A), Some(A)]),
        ];
        let policy = |provider: SupportedProvider| provider.descriptor().instructions;
        let self_read = [
            policy(SupportedProvider::Claude).session_self_read_root_files,
            policy(SupportedProvider::Codex).session_self_read_root_files,
            policy(SupportedProvider::Agy).session_self_read_root_files,
            policy(SupportedProvider::Claude).bot_self_read_root_files,
            MADE_UP_POLICY.session_self_read_root_files,
        ];
        for (files, expected) in rows {
            let fixture = Fixture::new(files);
            for (names, want) in self_read.into_iter().zip(expected) {
                assert_eq!(
                    fixture.load_unread(names),
                    want.map(section),
                    "files {files:?}, self-read {names:?}"
                );
            }
        }
    }

    #[test]
    fn bot_list_is_the_session_list_or_empty_for_every_provider() {
        for provider in SupportedProvider::ALL {
            let policy = provider.descriptor().instructions;
            assert!(
                policy.bot_self_read_root_files.is_empty()
                    || policy.bot_self_read_root_files == policy.session_self_read_root_files,
                "{provider:?}"
            );
        }
    }

    #[test]
    fn claude_project_instructions_under_its_own_folder_count_as_self_read() {
        let policy = SupportedProvider::Claude.descriptor().instructions;
        for name in [".claude/CLAUDE.md", ".claude/AGENTS.md"] {
            let fixture = Fixture::new(&["GEMINI.md"]);
            fs::create_dir_all(fixture.project.join(".claude")).expect("folder");
            fs::write(fixture.project.join(name), "OWN RULE").expect("own file");
            assert_eq!(
                fixture.load_unread(policy.session_self_read_root_files),
                None,
                "{name}"
            );
            assert_eq!(
                fixture.load_unread(policy.bot_self_read_root_files),
                Some(section("GEMINI.md")),
                "{name}"
            );
        }
    }

    #[test]
    fn made_up_provider_that_reads_its_own_file_gets_nothing_inserted() {
        let fixture = Fixture::new(&["AGENTS.md", "LOCAL.md"]);
        let cwd = fixture.project.to_string_lossy().into_owned();
        let checkout = SessionCheckout {
            worktree_path: None,
            project_dir: Some(&fixture.project),
            cwd: &cwd,
        };
        assert_eq!(fixture.load(for_session(&MADE_UP_POLICY, &checkout)), None);
        fs::remove_file(fixture.project.join("LOCAL.md")).expect("remove local");
        assert_eq!(
            fixture.load(for_session(&MADE_UP_POLICY, &checkout)),
            Some(section("AGENTS.md"))
        );
    }

    #[test]
    fn class_b_off_and_missing_root_insert_nothing() {
        let fixture = Fixture::new(&["AGENTS.md", "CLAUDE.md", "GEMINI.md"]);
        assert_eq!(
            fixture.load(unread_by_cli(Some(&fixture.project), &[], true)),
            None
        );
        assert_eq!(fixture.load(unread_by_cli(None, &[], false)), None);
        assert_eq!(
            fixture.load(for_bot("no-such-provider", &fixture.project)),
            None
        );
    }

    #[test]
    fn session_root_is_the_worktree_then_the_project_that_contains_the_cwd() {
        let fixture = Fixture::new(&["GEMINI.md"]);
        let worktree = fixture.root.join("worktree");
        let nested = worktree.join("packages/sub");
        let elsewhere = fixture.root.join("elsewhere");
        fs::create_dir_all(&nested).expect("nested");
        fs::create_dir_all(&elsewhere).expect("elsewhere");
        fs::write(worktree.join("GEMINI.md"), "WORKTREE RULE\n").expect("worktree file");
        let worktree_text = worktree.to_string_lossy().into_owned();
        let policy = SupportedProvider::Claude.descriptor().instructions;
        for (cwd, want) in [
            (
                &nested,
                Some("[Project GEMINI.md]\nWORKTREE RULE".to_string()),
            ),
            (&fixture.project, Some(section("GEMINI.md"))),
            (&elsewhere, None),
        ] {
            let cwd = cwd.to_string_lossy().into_owned();
            let files = for_session(
                &policy,
                &SessionCheckout {
                    worktree_path: Some(&worktree_text),
                    project_dir: Some(&fixture.project),
                    cwd: &cwd,
                },
            );
            assert_eq!(fixture.load(files), want, "cwd {cwd}");
        }
    }

    #[test]
    fn empty_file_is_skipped_and_at_file_lines_stay_as_written() {
        let fixture = Fixture::new(&["AGENTS.md", "CLAUDE.md"]);
        fs::write(fixture.project.join("AGENTS.md"), " \n").expect("blank agents");
        fs::write(fixture.project.join("CLAUDE.md"), "Head\n@docs/EXTRA.md\n").expect("claude");
        fs::create_dir_all(fixture.project.join("docs")).expect("docs");
        fs::write(fixture.project.join("docs/EXTRA.md"), "EXPANDED").expect("extra");
        assert_eq!(
            fixture.load_unread(&[]).as_deref(),
            Some("[Project CLAUDE.md]\nHead\n@docs/EXTRA.md")
        );
    }

    #[test]
    fn file_over_the_cap_is_replaced_by_a_notice() {
        let fixture = Fixture::new(&["AGENTS.md"]);
        let exact = first_unread_file(&fixture.project, &[], 15).expect("file at the cap");
        assert_eq!(exact.text, "RULE AGENTS.md");
        let over = first_unread_file(&fixture.project, &[], 14).expect("notice over the cap");
        assert_eq!(over.name, "AGENTS.md");
        assert!(over.text.contains("상한(14바이트)"), "{}", over.text);
        assert!(!over.text.contains("RULE"), "{}", over.text);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_file_is_never_read_but_counts_as_self_read() {
        use std::os::unix::fs::symlink;

        let fixture = Fixture::new(&["GEMINI.md"]);
        let secret = fixture.root.join("secret.md");
        fs::write(&secret, "OUTSIDE SECRET").expect("secret");
        symlink(&secret, fixture.project.join("AGENTS.md")).expect("link");
        assert_eq!(fixture.load_unread(&[]), Some(section("GEMINI.md")));
        assert_eq!(fixture.load_unread(&["AGENTS.md"]), None);
        fs::remove_file(&secret).expect("break link");
        assert_eq!(
            fixture.load_unread(&["AGENTS.md"]),
            Some(section("GEMINI.md"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_folder_gives_neither_content_nor_the_cap_notice() {
        let fixture = Fixture::new(&["GEMINI.md"]);
        let link = fixture.root.join("link");
        std::os::unix::fs::symlink(&fixture.project, &link).expect("link");
        assert_eq!(first_unread_file(&link, &[], u64::MAX), None);
        assert_eq!(first_unread_file(&link, &[], 1), None);
    }

    #[test]
    fn loading_never_changes_the_project_folder() {
        let fixture = Fixture::new(&["CLAUDE.md"]);
        assert!(fixture.load_unread(&[]).is_some());
        let names: Vec<_> = fs::read_dir(&fixture.project)
            .expect("list project")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["CLAUDE.md"]);
        assert_eq!(
            fs::read_to_string(fixture.project.join("CLAUDE.md")).expect("read"),
            "RULE CLAUDE.md\n"
        );
    }
}
