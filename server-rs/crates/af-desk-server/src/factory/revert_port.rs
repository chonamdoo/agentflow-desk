use af_factory_core::{ChangedFile, TreeListing};

use crate::factory::ports::{PortError, PortFuture, RepoRef};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub title: String,
    pub body: String,
    pub base_branch: String,
    pub changed_files: usize,
    pub commits: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub message: String,
    pub parents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrLink {
    pub number: u64,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftRevert {
    pub pr: u64,
    pub title: String,
    pub body: String,
}

pub trait RevertPort: Send + Sync {
    fn pull_request<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<PullRequest, PortError>>;

    fn pull_request_files<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<Vec<ChangedFile>, PortError>>;

    fn pull_request_messages<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<Vec<String>, PortError>>;

    fn commit<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
    ) -> PortFuture<'a, Result<Commit, PortError>>;

    fn commit_files<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
    ) -> PortFuture<'a, Result<Vec<ChangedFile>, PortError>>;

    fn branch_tip<'a>(
        &'a self,
        repo: &'a RepoRef,
        branch: &'a str,
    ) -> PortFuture<'a, Result<String, PortError>>;

    fn tree<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
    ) -> PortFuture<'a, Result<TreeListing, PortError>>;

    fn find_by_marker<'a>(
        &'a self,
        repo: &'a RepoRef,
        marker: &'a str,
        newer_than: u64,
    ) -> PortFuture<'a, Result<Option<PrLink>, PortError>>;

    fn create_draft_revert<'a>(
        &'a self,
        repo: &'a RepoRef,
        draft: &'a DraftRevert,
    ) -> PortFuture<'a, Result<PrLink, PortError>>;
}

#[cfg(any(test, feature = "test-support"))]
mod fakes {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use af_factory_core::{ChangedFile, TreeListing};

    use super::{Commit, DraftRevert, PrLink, PullRequest, RevertPort};
    use crate::factory::ports::{PortError, PortFuture, RepoRef};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum RevertCall {
        PullRequest(u64),
        PullRequestFiles(u64),
        PullRequestMessages(u64),
        Commit(String),
        CommitFiles(String),
        BranchTip(String),
        Tree(String),
        Find { marker: String, newer_than: u64 },
        Create(DraftRevert),
    }

    #[derive(Debug, Clone)]
    pub enum CreateOutcome {
        Created(u64),
        CreatedUnseen(u64, PortError),
        NotCreated(PortError),
    }

    type Hook = Box<dyn FnMut(&FakeReverts, &RevertCall) + Send>;

    #[derive(Default)]
    struct FakeState {
        pulls: BTreeMap<u64, (PullRequest, Vec<ChangedFile>, Vec<String>)>,
        commits: BTreeMap<String, (Commit, Vec<ChangedFile>)>,
        tips: BTreeMap<String, String>,
        trees: BTreeMap<String, TreeListing>,
        listed: BTreeMap<u64, String>,
        find_error: Option<PortError>,
        create: Option<CreateOutcome>,
        calls: Vec<RevertCall>,
        hook: Option<Hook>,
    }

    #[derive(Default)]
    pub struct FakeReverts {
        state: Mutex<FakeState>,
    }

    fn found<T: Clone>(value: Option<&T>, what: &str) -> Result<T, PortError> {
        value
            .cloned()
            .ok_or_else(|| PortError::NotFound(what.to_string()))
    }

    fn link(repo: &RepoRef, number: u64) -> PrLink {
        PrLink {
            number,
            url: format!("https://github.com/{}/pull/{number}", repo.slug()),
        }
    }

    impl FakeReverts {
        fn state(&self) -> MutexGuard<'_, FakeState> {
            self.state.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn record(&self, call: RevertCall) -> MutexGuard<'_, FakeState> {
            let hook = self.state().hook.take();
            if let Some(mut hook) = hook {
                hook(self, &call);
                self.state().hook = Some(hook);
            }
            let mut state = self.state();
            state.calls.push(call);
            state
        }

        pub fn set_pull(
            &self,
            number: u64,
            pull: PullRequest,
            files: Vec<ChangedFile>,
            messages: Vec<String>,
        ) {
            self.state().pulls.insert(number, (pull, files, messages));
        }

        pub fn set_commit(&self, sha: &str, commit: Commit, files: Vec<ChangedFile>) {
            self.state()
                .commits
                .insert(sha.to_string(), (commit, files));
        }

        pub fn drop_commit(&self, sha: &str) {
            self.state().commits.remove(sha);
        }

        pub fn set_tip(&self, branch: &str, sha: &str) {
            self.state()
                .tips
                .insert(branch.to_string(), sha.to_string());
        }

        pub fn set_tree(&self, sha: &str, tree: TreeListing) {
            self.state().trees.insert(sha.to_string(), tree);
        }

        pub fn drop_tree(&self, sha: &str) {
            self.state().trees.remove(sha);
        }

        pub fn list_pull(&self, number: u64, body: &str) {
            self.state().listed.insert(number, body.to_string());
        }

        pub fn set_find_error(&self, err: Option<PortError>) {
            self.state().find_error = err;
        }

        pub fn set_create(&self, outcome: CreateOutcome) {
            self.state().create = Some(outcome);
        }

        pub fn on_call(&self, hook: impl FnMut(&FakeReverts, &RevertCall) + Send + 'static) {
            self.state().hook = Some(Box::new(hook));
        }

        pub fn calls(&self) -> Vec<RevertCall> {
            self.state().calls.clone()
        }

        pub fn clear_calls(&self) {
            self.state().calls.clear();
        }
    }

    impl RevertPort for FakeReverts {
        fn pull_request<'a>(
            &'a self,
            _repo: &'a RepoRef,
            number: u64,
        ) -> PortFuture<'a, Result<PullRequest, PortError>> {
            Box::pin(async move {
                let state = self.record(RevertCall::PullRequest(number));
                found(state.pulls.get(&number), "pull request").map(|(pull, _, _)| pull)
            })
        }

        fn pull_request_files<'a>(
            &'a self,
            _repo: &'a RepoRef,
            number: u64,
        ) -> PortFuture<'a, Result<Vec<ChangedFile>, PortError>> {
            Box::pin(async move {
                let state = self.record(RevertCall::PullRequestFiles(number));
                found(state.pulls.get(&number), "pull request").map(|(_, files, _)| files)
            })
        }

        fn pull_request_messages<'a>(
            &'a self,
            _repo: &'a RepoRef,
            number: u64,
        ) -> PortFuture<'a, Result<Vec<String>, PortError>> {
            Box::pin(async move {
                let state = self.record(RevertCall::PullRequestMessages(number));
                found(state.pulls.get(&number), "pull request").map(|(_, _, messages)| messages)
            })
        }

        fn commit<'a>(
            &'a self,
            _repo: &'a RepoRef,
            sha: &'a str,
        ) -> PortFuture<'a, Result<Commit, PortError>> {
            Box::pin(async move {
                let state = self.record(RevertCall::Commit(sha.to_string()));
                found(state.commits.get(sha), "commit").map(|(commit, _)| commit)
            })
        }

        fn commit_files<'a>(
            &'a self,
            _repo: &'a RepoRef,
            sha: &'a str,
        ) -> PortFuture<'a, Result<Vec<ChangedFile>, PortError>> {
            Box::pin(async move {
                let state = self.record(RevertCall::CommitFiles(sha.to_string()));
                found(state.commits.get(sha), "commit").map(|(_, files)| files)
            })
        }

        fn branch_tip<'a>(
            &'a self,
            _repo: &'a RepoRef,
            branch: &'a str,
        ) -> PortFuture<'a, Result<String, PortError>> {
            Box::pin(async move {
                let state = self.record(RevertCall::BranchTip(branch.to_string()));
                found(state.tips.get(branch), "branch")
            })
        }

        fn tree<'a>(
            &'a self,
            _repo: &'a RepoRef,
            sha: &'a str,
        ) -> PortFuture<'a, Result<TreeListing, PortError>> {
            Box::pin(async move {
                let state = self.record(RevertCall::Tree(sha.to_string()));
                found(state.trees.get(sha), "file list")
            })
        }

        fn find_by_marker<'a>(
            &'a self,
            repo: &'a RepoRef,
            marker: &'a str,
            newer_than: u64,
        ) -> PortFuture<'a, Result<Option<PrLink>, PortError>> {
            Box::pin(async move {
                let state = self.record(RevertCall::Find {
                    marker: marker.to_string(),
                    newer_than,
                });
                if let Some(err) = &state.find_error {
                    return Err(err.clone());
                }
                let oldest = state
                    .listed
                    .iter()
                    .find(|(number, body)| **number > newer_than && body.contains(marker));
                Ok(oldest.map(|(number, _)| link(repo, *number)))
            })
        }

        fn create_draft_revert<'a>(
            &'a self,
            repo: &'a RepoRef,
            draft: &'a DraftRevert,
        ) -> PortFuture<'a, Result<PrLink, PortError>> {
            Box::pin(async move {
                let mut state = self.record(RevertCall::Create(draft.clone()));
                match state.create.clone() {
                    Some(CreateOutcome::Created(number)) => {
                        state.listed.insert(number, draft.body.clone());
                        Ok(link(repo, number))
                    }
                    Some(CreateOutcome::CreatedUnseen(number, err)) => {
                        state.listed.insert(number, draft.body.clone());
                        Err(err)
                    }
                    Some(CreateOutcome::NotCreated(err)) => Err(err),
                    None => Err(PortError::TimedOut("gh pr".to_string())),
                }
            })
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use fakes::{CreateOutcome, FakeReverts, RevertCall};
