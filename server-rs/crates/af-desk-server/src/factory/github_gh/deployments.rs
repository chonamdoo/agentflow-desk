use af_factory_core::{Deployment, DeploymentStatus};
use serde_json::Value;

use super::revert::{checked_sha, text, unreadable};
use super::{GhCli, parse_timestamp_value};
use crate::auth::encode_uri_component;
use crate::factory::deployment_port::DeploymentPort;
use crate::factory::ports::{PortError, PortFuture, RepoRef};

fn id(row: &Value) -> Result<u64, PortError> {
    row["id"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or_else(|| unreadable("deployment id"))
}

fn deployment(row: &Value, sha: &str) -> Result<Deployment, PortError> {
    if !text(&row["sha"], "deployment commit")?.eq_ignore_ascii_case(sha) {
        return Err(unreadable("deployment commit"));
    }
    Ok(Deployment {
        id: id(row)?,
        created_at: parse_timestamp_value(&row["created_at"], "created_at")?,
        environment: text(&row["environment"], "deployment environment")?,
        statuses: None,
    })
}

fn deployment_status(row: &Value) -> Result<DeploymentStatus, PortError> {
    Ok(DeploymentStatus {
        id: id(row)?,
        created_at: parse_timestamp_value(&row["created_at"], "created_at")?,
        state: text(&row["state"], "deployment state")?,
    })
}

impl DeploymentPort for GhCli {
    fn deployments<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
    ) -> PortFuture<'a, Result<Vec<Deployment>, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            let sha = checked_sha(sha.to_string())?;
            let path = format!("repos/{}/deployments?sha={sha}", repo.slug());
            let rows = self.api_rows(&path, "deployment list").await?;
            rows.iter().map(|row| deployment(row, &sha)).collect()
        })
    }

    fn deployment_statuses<'a>(
        &'a self,
        repo: &'a RepoRef,
        deployment: u64,
    ) -> PortFuture<'a, Result<Vec<DeploymentStatus>, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            let path = format!("repos/{}/deployments/{deployment}/statuses", repo.slug());
            let rows = self.api_rows(&path, "deployment status list").await?;
            rows.iter().map(deployment_status).collect()
        })
    }

    fn environment_has_deployment<'a>(
        &'a self,
        repo: &'a RepoRef,
        environment: &'a str,
    ) -> PortFuture<'a, Result<bool, PortError>> {
        Box::pin(async move {
            repo.validate()?;
            let path = format!(
                "repos/{}/deployments?environment={}&per_page=1",
                repo.slug(),
                encode_uri_component(environment)
            );
            let raw = self.run_gh_json(&["api", &path], "deployment list").await?;
            raw.as_array()
                .map(|rows| !rows.is_empty())
                .ok_or_else(|| unreadable("deployment list"))
        })
    }
}
