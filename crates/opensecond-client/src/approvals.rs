//! Agents and approvals: the agents, the approval requests, and the owner's answers on them.

use opensecond_api::agents::{
    AgentChange, AgentDmRequest, AgentDmResponse, AgentList, AgentPage,
    AgentSupervisionActionRequest, AgentSupervisionActionResponse, AgentSupervisionChange,
    AgentsPage, Approver, ApproverChange, ApproversPage, NewAgent, PoliciesRequest,
    TrustedRequestersPage,
};
use opensecond_api::approvals::{
    ApprovalReply, ApprovalsPage, ApprovalsQuery, DecisionRequest, WithdrawRequest,
};
use opensecond_api::ids::{ApprovalId, ApproverId, ConfiguredAgentId};
use opensecond_api::paths;

use crate::exchange;
use crate::{Client, Error};

impl Client {
    /// Every agent, the default agent first, with how many of its requests wait on an answer
    /// (`GET /api/agents`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 404 from a server without agents; [`Error::SignInRequired`], the
    /// transport's and decoding errors.
    pub fn agents(&self) -> Result<AgentsPage, Error> {
        exchange::json(self.get(paths::AGENTS, "")?)
    }

    /// The approval requests `query` names, newest first (`GET /api/approvals`).
    ///
    /// # Errors
    ///
    /// As [`Client::agents`].
    pub fn approvals(&self, query: &ApprovalsQuery) -> Result<ApprovalsPage, Error> {
        exchange::json(self.get(paths::APPROVALS, &query.to_query())?)
    }

    /// Request `id` as it is now, with its whole payload (`GET /api/approvals/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 404 for a request the server doesn't have; as [`Client::agents`].
    pub fn approval(&self, id: ApprovalId) -> Result<ApprovalReply, Error> {
        exchange::json(self.get(&paths::approval(id), "")?)
    }

    /// The owner's answer on request `id`, on the payload hash they were shown
    /// (`POST /api/approvals/{id}/decision`); the request as it is after.
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 404 for a request the server doesn't have, 409 for one that is no
    /// longer pending or whose payload hash isn't the one given, each with the server's words;
    /// as [`Client::agents`].
    pub fn decide(
        &self,
        id: ApprovalId,
        request: &DecisionRequest,
    ) -> Result<ApprovalReply, Error> {
        exchange::json(self.post(&paths::approval_decision(id), request)?)
    }

    /// Withdraws request `id` (`POST /api/approvals/{id}/withdraw`); the request as it is after.
    ///
    /// # Errors
    ///
    /// As [`Client::decide`].
    pub fn withdraw(
        &self,
        id: ApprovalId,
        request: &WithdrawRequest,
    ) -> Result<ApprovalReply, Error> {
        exchange::json(self.post(&paths::approval_withdraw(id), request)?)
    }

    /// Reads one agent's full settings (`GET /api/agents/{id}`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn agent(&self, id: &ConfiguredAgentId) -> Result<AgentPage, Error> {
        exchange::json(self.get(&paths::agent(id), "")?)
    }

    /// Creates a new configured agent (`POST /api/agents`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn create_agent(&self, agent: &NewAgent) -> Result<AgentPage, Error> {
        exchange::json(self.post(paths::AGENTS, agent)?)
    }

    /// Updates a configured agent (`PATCH /api/agents/{id}`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn update_agent(
        &self,
        id: &ConfiguredAgentId,
        change: &AgentChange,
    ) -> Result<AgentPage, Error> {
        exchange::json(self.patch(&paths::agent(id), change)?)
    }

    /// Deletes a configured agent (`DELETE /api/agents/{id}`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn delete_agent(&self, id: &ConfiguredAgentId) -> Result<AgentsPage, Error> {
        exchange::json(self.delete(&paths::agent(id))?)
    }

    /// Replaces an agent's approval policies (`PUT /api/agents/{id}/policies`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn replace_agent_policies(
        &self,
        id: &ConfiguredAgentId,
        policies: &PoliciesRequest,
    ) -> Result<AgentPage, Error> {
        exchange::json(self.put(&paths::agent_list(id, AgentList::Policies), policies)?)
    }

    /// Updates an agent's supervision hierarchy, budget, visibility, and escalation policy
    /// (`PATCH /api/agents/{id}/supervision`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn update_agent_supervision(
        &self,
        id: &ConfiguredAgentId,
        change: &AgentSupervisionChange,
    ) -> Result<AgentPage, Error> {
        exchange::json(self.patch(&paths::agent_supervision(id), change)?)
    }

    /// Executes a supervision action on an agent (`POST /api/agents/{id}/supervision/action`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn agent_supervision_action(
        &self,
        id: &ConfiguredAgentId,
        request: &AgentSupervisionActionRequest,
    ) -> Result<AgentSupervisionActionResponse, Error> {
        exchange::json(self.post(&paths::agent_supervision_action(id), request)?)
    }

    /// Returns an agent's current 1:1 `direct` DM room if one exists (`GET /api/agents/{id}/dm`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn get_agent_dm(&self, id: &ConfiguredAgentId) -> Result<AgentDmResponse, Error> {
        exchange::json(self.get(&paths::agent_dm(id), "")?)
    }

    /// Lazily opens (and optionally messages or spins out a Thread from) an agent's 1:1 `direct`
    /// DM room (`POST /api/agents/{id}/dm`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn agent_dm(
        &self,
        id: &ConfiguredAgentId,
        request: &AgentDmRequest,
    ) -> Result<AgentDmResponse, Error> {
        exchange::json(self.post(&paths::agent_dm(id), request)?)
    }

    /// Lists all configured external approvers (`GET /api/approvers`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn approvers(&self) -> Result<ApproversPage, Error> {
        exchange::json(self.get(paths::APPROVERS, "")?)
    }

    /// Creates an external approver (`POST /api/approvers`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn create_approver(&self, approver: &Approver) -> Result<Approver, Error> {
        exchange::json(self.post(paths::APPROVERS, approver)?)
    }

    /// Updates an external approver (`PATCH /api/approvers/{id}`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn update_approver(
        &self,
        id: &ApproverId,
        change: &ApproverChange,
    ) -> Result<Approver, Error> {
        exchange::json(self.patch(&paths::approver(id), change)?)
    }

    /// Deletes an external approver (`DELETE /api/approvers/{id}`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn delete_approver(&self, id: &ApproverId) -> Result<ApproversPage, Error> {
        exchange::json(self.delete(&paths::approver(id))?)
    }

    /// Lists all configured trusted requesters (`GET /api/trusted-requesters`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn trusted_requesters(&self) -> Result<TrustedRequestersPage, Error> {
        exchange::json(self.get(paths::TRUSTED_REQUESTERS, "")?)
    }

    /// Replaces the trusted requesters list (`PUT /api/trusted-requesters`).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the transport fails or the server refuses the request.
    pub fn replace_trusted_requesters(
        &self,
        requesters: &TrustedRequestersPage,
    ) -> Result<TrustedRequestersPage, Error> {
        exchange::json(self.put(paths::TRUSTED_REQUESTERS, requesters)?)
    }
}
