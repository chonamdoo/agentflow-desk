use af_factory_core::{Deployment, DeploymentStatus};

use crate::factory::ports::{PortError, PortFuture, RepoRef};

pub trait DeploymentPort: Send + Sync {
    fn deployments<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
    ) -> PortFuture<'a, Result<Vec<Deployment>, PortError>>;

    fn deployment_statuses<'a>(
        &'a self,
        repo: &'a RepoRef,
        deployment: u64,
    ) -> PortFuture<'a, Result<Vec<DeploymentStatus>, PortError>>;

    fn environment_has_deployment<'a>(
        &'a self,
        repo: &'a RepoRef,
        environment: &'a str,
    ) -> PortFuture<'a, Result<bool, PortError>>;
}

#[cfg(any(test, feature = "test-support"))]
mod fakes {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use af_factory_core::{Deployment, DeploymentStatus};

    use super::DeploymentPort;
    use crate::factory::ports::{PortError, PortFuture, RepoRef};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum DeploymentCall {
        List(String),
        Statuses(u64),
        Environment(String),
    }

    #[derive(Default)]
    struct FakeState {
        deployments: BTreeMap<String, Vec<Deployment>>,
        list_error: Option<PortError>,
        environment_error: Option<PortError>,
        calls: Vec<DeploymentCall>,
    }

    #[derive(Default)]
    pub struct FakeDeployments {
        state: Mutex<FakeState>,
    }

    impl FakeDeployments {
        fn state(&self) -> MutexGuard<'_, FakeState> {
            self.state.lock().unwrap_or_else(PoisonError::into_inner)
        }

        pub fn set(&self, sha: &str, deployments: Vec<Deployment>) {
            self.state()
                .deployments
                .insert(sha.to_string(), deployments);
        }

        pub fn set_list_error(&self, err: Option<PortError>) {
            self.state().list_error = err;
        }

        pub fn set_environment_error(&self, err: Option<PortError>) {
            self.state().environment_error = err;
        }

        pub fn calls(&self) -> Vec<DeploymentCall> {
            self.state().calls.clone()
        }
    }

    impl DeploymentPort for FakeDeployments {
        fn deployments<'a>(
            &'a self,
            _repo: &'a RepoRef,
            sha: &'a str,
        ) -> PortFuture<'a, Result<Vec<Deployment>, PortError>> {
            Box::pin(async move {
                let mut state = self.state();
                state.calls.push(DeploymentCall::List(sha.to_string()));
                if let Some(err) = &state.list_error {
                    return Err(err.clone());
                }
                let listed = state.deployments.get(sha).into_iter().flatten();
                Ok(listed
                    .map(|deployment| Deployment {
                        statuses: None,
                        ..deployment.clone()
                    })
                    .collect())
            })
        }

        fn deployment_statuses<'a>(
            &'a self,
            _repo: &'a RepoRef,
            deployment: u64,
        ) -> PortFuture<'a, Result<Vec<DeploymentStatus>, PortError>> {
            Box::pin(async move {
                let mut state = self.state();
                state.calls.push(DeploymentCall::Statuses(deployment));
                state
                    .deployments
                    .values()
                    .flatten()
                    .find(|listed| listed.id == deployment)
                    .and_then(|listed| listed.statuses.clone())
                    .ok_or_else(|| PortError::NotFound("deployment statuses".to_string()))
            })
        }

        fn environment_has_deployment<'a>(
            &'a self,
            _repo: &'a RepoRef,
            environment: &'a str,
        ) -> PortFuture<'a, Result<bool, PortError>> {
            Box::pin(async move {
                let mut state = self.state();
                state
                    .calls
                    .push(DeploymentCall::Environment(environment.to_string()));
                if let Some(err) = &state.environment_error {
                    return Err(err.clone());
                }
                Ok(state
                    .deployments
                    .values()
                    .flatten()
                    .any(|listed| listed.environment.eq_ignore_ascii_case(environment)))
            })
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use fakes::{DeploymentCall, FakeDeployments};
