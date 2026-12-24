use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

use crate::capability::{CAPABILITY_UNAVAILABLE_CODE, Capability, Reason, unavailable_response};
use crate::features::read_api::registry::Registry;
use crate::routes_wave0::json_error_opts;

#[derive(Debug, Clone)]
pub struct RecallError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub capability: Option<(Capability, Reason)>,
}

impl RecallError {
    pub fn capability(capability: Capability, reason: Reason) -> Self {
        Self {
            status: crate::capability::reason_status(reason),
            code: CAPABILITY_UNAVAILABLE_CODE,
            message: "This feature is turned off.".to_string(),
            capability: Some((capability, reason)),
        }
    }

    pub fn into_response(self, csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
        if let Some((capability, reason)) = self.capability {
            return unavailable_response(capability, reason, csp_host, skip_csp);
        }
        json_error_opts(self.status, self.code, &self.message, csp_host, skip_csp)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecallProjectScope {
    Unrestricted,
    Projects(Vec<String>),
}

impl RecallProjectScope {
    pub fn from_allowed(allowed: Option<Vec<String>>) -> Self {
        match allowed {
            Some(list) if !list.is_empty() => Self::Projects(list),
            _ => Self::Unrestricted,
        }
    }

    pub(crate) fn nothing() -> Self {
        Self::Projects(Vec::new())
    }

    pub(crate) fn is_restricted(&self) -> bool {
        matches!(self, Self::Projects(_))
    }

    pub(crate) fn allows(&self, project_id: Option<&str>, aliases: &Registry) -> bool {
        match self {
            Self::Unrestricted => true,
            Self::Projects(allowed) => project_id.is_some_and(|raw| {
                let mut stored = raw.to_string();
                aliases.storage_id(&mut stored);
                let mut public = stored.clone();
                aliases.public_id(&mut public);
                allowed.iter().any(|candidate| {
                    let mut candidate_stored = candidate.clone();
                    aliases.storage_id(&mut candidate_stored);
                    let mut candidate_public = candidate_stored.clone();
                    aliases.public_id(&mut candidate_public);
                    candidate == raw
                        || candidate == &stored
                        || candidate == &public
                        || candidate_stored == stored
                        || candidate_public == public
                })
            }),
        }
    }

    pub(crate) fn allows_projectless(&self) -> bool {
        match self {
            Self::Unrestricted => true,
            Self::Projects(allowed) => !allowed.is_empty(),
        }
    }

    pub(crate) fn allows_or_projectless(
        &self,
        project_id: Option<&str>,
        aliases: &Registry,
    ) -> bool {
        match project_id.map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => self.allows(Some(id), aliases),
            None => self.allows_projectless(),
        }
    }

    pub(crate) fn same_project_id(a: &str, b: &str, aliases: &Registry) -> bool {
        if a == b {
            return true;
        }
        let mut a_stored = a.to_string();
        aliases.storage_id(&mut a_stored);
        let mut b_stored = b.to_string();
        aliases.storage_id(&mut b_stored);
        a_stored == b_stored
    }

    pub(crate) fn allows_requested(
        &self,
        requested: Option<&str>,
        project_id: Option<&str>,
        aliases: &Registry,
    ) -> bool {
        if !self.is_restricted() {
            return requested.is_none_or(|wanted| project_id == Some(wanted));
        }
        self.allows_or_projectless(project_id, aliases)
            && requested.is_none_or(|wanted| {
                project_id.is_some_and(|id| Self::same_project_id(wanted, id, aliases))
            })
    }

    pub(crate) fn allowed_ids(
        &self,
        requested: Option<&str>,
        aliases: &Registry,
    ) -> Option<Vec<String>> {
        let mut ids = self.owned_ids(requested, aliases)?;
        if requested.is_none() && self.allows_projectless() {
            ids.push(String::new());
        }
        Some(ids)
    }

    pub(crate) fn owned_ids(
        &self,
        requested: Option<&str>,
        aliases: &Registry,
    ) -> Option<Vec<String>> {
        let Self::Projects(allowed) = self else {
            return None;
        };
        let visible: Vec<&str> = match requested {
            Some(id) if self.allows(Some(id), aliases) => vec![id],
            Some(_) => Vec::new(),
            None => allowed.iter().map(String::as_str).collect(),
        };
        let mut ids = std::collections::BTreeSet::new();
        for id in visible {
            let mut stored = id.to_string();
            aliases.storage_id(&mut stored);
            let mut public = stored.clone();
            aliases.public_id(&mut public);
            ids.extend([id.to_string(), stored, public]);
        }
        Some(ids.into_iter().collect())
    }

    pub(crate) fn aliases_in(&self, db: &DeskDb) -> Result<Registry, DbError> {
        if self.is_restricted() {
            Registry::aliases(db)
        } else {
            Ok(Registry::default())
        }
    }

    pub(crate) fn allowed_in(&self, db: &DeskDb) -> Result<Option<Vec<String>>, DbError> {
        if !self.is_restricted() {
            return Ok(None);
        }
        Ok(self.allowed_ids(None, &Registry::aliases(db)?))
    }

    pub(crate) fn owned_in(&self, db: &DeskDb) -> Result<Option<Vec<String>>, DbError> {
        if !self.is_restricted() {
            return Ok(None);
        }
        Ok(self.owned_ids(None, &Registry::aliases(db)?))
    }

    pub(crate) fn project_filter(
        self,
        db: &DeskDb,
    ) -> Result<impl Fn(&str) -> bool + use<>, DbError> {
        let aliases = match self {
            Self::Unrestricted => Registry::default(),
            Self::Projects(_) => Registry::aliases(db)?,
        };
        Ok(move |project_id: &str| self.allows(Some(project_id), &aliases))
    }
}

pub type RecallScope = Result<RecallProjectScope, RecallError>;

pub(crate) fn recall_error(status: StatusCode, code: &'static str, message: &str) -> RecallError {
    RecallError {
        status,
        code,
        message: message.to_string(),
        capability: None,
    }
}

pub fn recall_scope_unverified() -> RecallScope {
    Err(recall_error(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Missing or invalid token",
    ))
}

tokio::task_local! {
    pub(crate) static REQUEST_SCOPE: RecallProjectScope;
}

pub(crate) fn read_scope(fallback: &RecallScope) -> RecallProjectScope {
    REQUEST_SCOPE.try_with(Clone::clone).unwrap_or_else(|_| {
        fallback
            .clone()
            .unwrap_or_else(|_| RecallProjectScope::nothing())
    })
}
