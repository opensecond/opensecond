//! Canonical unified Thread HTTP endpoints (`/api/threads/*`).

use opensecond_api::canonical_threads::{
    AssignThreadRequest, AssignThreadResponse, CreateThreadRequest, SendThreadMessageReply,
    SendThreadMessageRequest, ThreadDetail, ThreadListQuery, ThreadListResponse,
    UpdateThreadRequest, UpdateThreadWorkRequest,
};
use opensecond_api::delegation::{
    CancelDelegationRequest, CancelDelegationResponse, DelegateThreadRequest,
    DelegateThreadResponse, DelegationGroupListResponse,
};
use opensecond_api::paths;

use crate::exchange;
use crate::{Client, Error};

impl Client {
    /// Lists unified Threads matching `query` (`GET /api/threads`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`], [`Error::Status`], the transport's and decoding errors.
    pub fn list_threads(&self, query: &ThreadListQuery) -> Result<ThreadListResponse, Error> {
        exchange::json(self.get(paths::THREADS, &query.to_query())?)
    }

    /// Opens a unified Thread anchored to a Channel/Space (`POST /api/threads`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`], [`Error::Status`], the transport's and decoding errors.
    pub fn create_thread(&self, request: &CreateThreadRequest) -> Result<ThreadDetail, Error> {
        exchange::json(self.post(paths::THREADS, request)?)
    }

    /// Reads one unified Thread with its messages, plan, approvals, artifacts, links, runs, and
    /// sub-threads (`GET /api/threads/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 403/404; [`Error::SignInRequired`], the transport's and decoding errors.
    pub fn get_thread(&self, id: &str) -> Result<ThreadDetail, Error> {
        exchange::json(self.get(&paths::thread(id), "")?)
    }

    /// Updates a unified Thread's title, status, pin, parked date, brief, or execution state
    /// (`PATCH /api/threads/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 400/403/404; [`Error::SignInRequired`], the transport's and decoding
    /// errors.
    pub fn update_thread(
        &self,
        id: &str,
        request: &UpdateThreadRequest,
    ) -> Result<ThreadDetail, Error> {
        exchange::json(self.patch(&paths::thread(id), request)?)
    }

    /// Sends a message or steering instruction to a unified Thread (`POST /api/threads/{id}/messages`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 400/403/404; [`Error::SignInRequired`], the transport's and decoding
    /// errors.
    pub fn send_thread_message(
        &self,
        id: &str,
        request: &SendThreadMessageRequest,
    ) -> Result<SendThreadMessageReply, Error> {
        exchange::json(self.post(&paths::thread_messages(id), request)?)
    }

    /// Updates a unified Thread's attached work facet (`PATCH /api/threads/{id}/work`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 400/403/404; [`Error::SignInRequired`], the transport's and decoding
    /// errors.
    pub fn update_thread_work(
        &self,
        id: &str,
        request: &UpdateThreadWorkRequest,
    ) -> Result<ThreadDetail, Error> {
        exchange::json(self.patch(&paths::thread_work(id), request)?)
    }

    /// Explicitly transfers accountable ownership of a bounded Thread (`POST /api/threads/{id}/assign`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 400/403/404/422; [`Error::SignInRequired`], the transport's and decoding
    /// errors.
    pub fn thread_assign(
        &self,
        id: &str,
        request: &AssignThreadRequest,
    ) -> Result<AssignThreadResponse, Error> {
        exchange::json(self.post(&paths::thread_assign(id), request)?)
    }

    /// Fans out delegated child Threads under `id` (`POST /api/threads/{id}/delegate`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 400/403/404/409/422; [`Error::SignInRequired`], the transport's and
    /// decoding errors.
    pub fn thread_delegate(
        &self,
        id: &str,
        request: &DelegateThreadRequest,
    ) -> Result<DelegateThreadResponse, Error> {
        exchange::json(self.post(&paths::thread_delegate(id), request)?)
    }

    /// Lists delegation groups created under `id` (`GET /api/threads/{id}/delegations`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 400/404; [`Error::SignInRequired`], the transport's and decoding errors.
    pub fn list_delegations(&self, id: &str) -> Result<DelegationGroupListResponse, Error> {
        exchange::json(self.get(&paths::thread_delegations(id), "")?)
    }

    /// Cancels delegated work under `id` (`POST /api/threads/{id}/delegation/cancel`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 400/404; [`Error::SignInRequired`], the transport's and decoding errors.
    pub fn cancel_delegation(
        &self,
        id: &str,
        request: &CancelDelegationRequest,
    ) -> Result<CancelDelegationResponse, Error> {
        exchange::json(self.post(&paths::thread_cancel_delegation(id), request)?)
    }
}
