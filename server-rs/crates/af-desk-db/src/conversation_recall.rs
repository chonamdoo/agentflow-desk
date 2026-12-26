use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_core::validation::SearchQueryMatcher;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::conversation_recall::*;

impl DeskDb {
    pub fn search_owner_transcripts(
        &self,
        query: &str,
        scope: OwnerTranscriptSearchScope<'_>,
        limit: usize,
        cursor: Option<i64>,
    ) -> Result<OwnerTranscriptSearchResponse, DbError> {
        self.search_owner_transcripts_scoped(query, scope, limit, cursor, |_| true)
    }

    pub fn search_owner_transcripts_scoped(
        &self,
        query: &str,
        scope: OwnerTranscriptSearchScope<'_>,
        limit: usize,
        cursor: Option<i64>,
        project_visible: impl FnMut(Option<&str>) -> bool,
    ) -> Result<OwnerTranscriptSearchResponse, DbError> {
        let q = query.trim().to_string();
        let clamped = af_desk_db_core::clamp_page_limit(limit);
        let matcher = SearchQueryMatcher::new(&q);
        if matcher.is_empty() {
            return Ok(OwnerTranscriptSearchResponse {
                query: q,
                hits: Vec::new(),
                next_cursor: None,
            });
        }
        self.with_search_conn(|conn| {
            SessionsDb(&self.handle).search_owner_transcripts_on_conn(
                conn,
                &q,
                scope,
                clamped,
                cursor,
                project_visible,
            )
        })
    }

    pub fn get_owner_item_source(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<OwnerItemSourceRecord, DbError> {
        SessionsDb(&self.handle).get_owner_item_source(session_id, item_id)
    }

    pub fn resolve_one_shot_quotes_for_scope(
        &self,
        target_session_id: Option<&str>,
        target_project_id: Option<&str>,
        refs: &[QuoteRef],
    ) -> Result<Vec<ResolvedOneShotQuote>, DbError> {
        SessionsDb(&self.handle).resolve_one_shot_quotes_for_scope(
            target_session_id,
            target_project_id,
            refs,
        )
    }

    pub fn resolve_one_shot_quotes_for_session(
        &self,
        target_session_id: &str,
        refs: &[QuoteRef],
    ) -> Result<Vec<ResolvedOneShotQuote>, DbError> {
        SessionsDb(&self.handle).resolve_one_shot_quotes_for_session(target_session_id, refs)
    }

    pub fn find_existing_client_message_data(
        &self,
        session_id: &str,
        client_message_id: &str,
    ) -> Result<Option<String>, DbError> {
        SessionsDb(&self.handle).find_existing_client_message_data(session_id, client_message_id)
    }

    pub fn load_turn_quote_refs(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Vec<QuoteRef>, DbError> {
        SessionsDb(&self.handle).load_turn_quote_refs(session_id, turn_id)
    }

    pub fn record_recall_audit(&self, entry: &RecallAuditEntry) -> Result<(), DbError> {
        SessionsDb(&self.handle).record_recall_audit(entry)
    }

    pub fn list_recall_audit(&self, limit: usize) -> Result<Vec<RecallAuditEntry>, DbError> {
        SessionsDb(&self.handle).list_recall_audit(limit)
    }

    pub fn list_recall_audit_in_projects(
        &self,
        allowed_project_ids: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<RecallAuditEntry>, DbError> {
        SessionsDb(&self.handle).list_recall_audit_in_projects(allowed_project_ids, limit)
    }
}
