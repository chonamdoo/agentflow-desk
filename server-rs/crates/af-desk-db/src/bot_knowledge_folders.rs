use af_desk_db_core::DbError;

pub use af_desk_db_bots::bot_knowledge_folders::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn list_knowledge_folders(&self) -> Result<Vec<KnowledgeFolderRecord>, DbError> {
        self.bots().list_knowledge_folders()
    }

    pub fn get_knowledge_folder(&self, folder_id: &str) -> Result<KnowledgeFolderRecord, DbError> {
        self.bots().get_knowledge_folder(folder_id)
    }

    pub fn create_knowledge_folder(
        &self,
        input: CreateKnowledgeFolderInput<'_>,
    ) -> Result<KnowledgeFolderRecord, DbError> {
        self.bots().create_knowledge_folder(input)
    }

    pub fn update_knowledge_folder(
        &self,
        input: UpdateKnowledgeFolderInput<'_>,
    ) -> Result<KnowledgeFolderRecord, DbError> {
        self.bots().update_knowledge_folder(input)
    }

    pub fn delete_knowledge_folder(
        &self,
        folder_id: &str,
        owner_confirmed: bool,
        actor: &str,
    ) -> Result<(), DbError> {
        self.bots()
            .delete_knowledge_folder(folder_id, owner_confirmed, actor)
    }

    pub fn upsert_knowledge_folder_binding(
        &self,
        input: UpsertKnowledgeFolderBindingInput<'_>,
    ) -> Result<KnowledgeFolderBindingRecord, DbError> {
        self.bots().upsert_knowledge_folder_binding(input)
    }

    pub fn delete_knowledge_folder_binding(
        &self,
        folder_id: &str,
        bot_id: &str,
        owner_confirmed: bool,
        actor: &str,
    ) -> Result<String, DbError> {
        self.bots()
            .delete_knowledge_folder_binding(folder_id, bot_id, owner_confirmed, actor)
    }

    pub fn list_bot_knowledge_folders(
        &self,
        bot_id: &str,
    ) -> Result<(String, Vec<BotKnowledgeFolderView>), DbError> {
        self.bots().list_bot_knowledge_folders(bot_id)
    }

    pub fn resolve_bot_knowledge_folder_access(
        &self,
        bot_id: &str,
        folder_id: &str,
    ) -> Result<BotKnowledgeFolderView, DbError> {
        self.bots()
            .resolve_bot_knowledge_folder_access(bot_id, folder_id)
    }

    pub fn record_knowledge_folder_write_event(
        &self,
        input: RecordKnowledgeFolderWriteEventInput<'_>,
    ) -> Result<(), DbError> {
        self.bots().record_knowledge_folder_write_event(input)
    }
}
