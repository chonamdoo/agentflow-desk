use super::workflow_modal::WorkflowSavePayload;
use crate::backend::BackendController;

impl BackendController {
    pub(crate) fn save_bot_workflow(&self, payload: WorkflowSavePayload) {
        match payload {
            WorkflowSavePayload::Create { bot_id, request } => {
                self.create_bot_workflow(bot_id, request);
            }
            WorkflowSavePayload::Patch {
                bot_id,
                workflow_id,
                patch,
            } => self.patch_bot_workflow(bot_id, workflow_id, patch),
        }
    }
}
