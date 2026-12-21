//! Which engine a worker runs on: the agent CLI (Claude, on the server's accounts) or the ACP
//! agent ([`crate::services::acp::worker`], Gemini, on the owner's plan), from its task's model,
//! else the default tasks model (the `tasksModel` setting), else the workers' configured model.
//! A task on neither runs on the agent CLI, as it always has.
//!
//! A configured agent's task and an ultra run stay on the agent CLI whatever their model: the
//! ACP agent doesn't ask before every step their rules have to see
//! ([`crate::services::acp::worker`]).

use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_core::RoomId;
use opensecond_core::compute::DriverKind;
use opensecond_core::task::{Task, TaskId};
use opensecond_db::DbError;
use serde_json::Value;

use super::WorkerService;
use crate::services::acp::worker::{AcpWorkerSession, AcpWorkers, WorkerGate, acp_session};
use crate::services::claude::worker::{AgentWorker, WorkerSession};
use crate::services::ember_model::Provider;

/// The engine a worker runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// The agent CLI, on `model` (none: its configured one) and `account` (none: the first).
    Cli {
        model: Option<String>,
        account: Option<String>,
    },
    /// The ACP agent, on `model` (none: its default).
    Acp { model: Option<String> },
}

/// Parses a hut-hosted worker session string stored in `tasks.session` (`hut:<machine>:<id>`).
pub(crate) fn hut_session(kept: &str) -> Option<(&str, &str)> {
    kept.strip_prefix("hut:")?.split_once(':')
}

impl Route {
    /// Whether a session kept as `kept` is this engine's, so it can be resumed.
    pub(crate) fn resumes(&self, kept: &str) -> bool {
        if hut_session(kept).is_some() {
            return false;
        }
        match self {
            Self::Cli { .. } => acp_session(kept).is_none(),
            Self::Acp { .. } => acp_session(kept).is_some(),
        }
    }
}

/// Where a model a worker should run on comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// Nothing names one.
    Nothing,
    /// The ACP agent's model.
    Acp(Option<String>),
    /// The agent CLI's model, and the account named with it.
    Cli(Option<String>, Option<String>),
}

/// The engine for a task wanting `wanted`: `Err` with why when it wants the ACP agent and this
/// server has none. A configured agent's task (`agent`) and an ultra run stay on the agent CLI.
pub(crate) fn route(
    wanted: Wanted,
    acp: Option<&AcpWorkers>,
    agent: Option<AgentWorker>,
    ultra: bool,
) -> Result<Route, String> {
    match wanted {
        Wanted::Nothing => Ok(Route::Cli {
            model: None,
            account: None,
        }),
        Wanted::Cli(model, account) => Ok(Route::Cli { model, account }),
        Wanted::Acp(_) if agent.is_some() || ultra => Ok(Route::Cli {
            model: None,
            account: None,
        }),
        Wanted::Acp(model) => match acp {
            Some(_) => Ok(Route::Acp { model }),
            None => Err(format!(
                "{} runs on the ACP agent (Gemini), which isn't set up on this server: give the \
                 task a Claude model, or set up the ACP agent",
                model.as_deref().unwrap_or("Its model")
            )),
        },
    }
}

/// A worker's running session, on either engine.
#[derive(Debug)]
pub(crate) enum WorkerRun {
    /// The agent CLI's.
    Cli(WorkerSession),
    /// The ACP agent's.
    Acp(Box<AcpWorkerSession>),
}

impl WorkerRun {
    /// The next line it writes (the agent CLI's stream-json), or none once it has ended.
    pub(crate) async fn line(&mut self) -> Option<String> {
        match self {
            Self::Cli(cli) => cli.line().await,
            Self::Acp(acp) => acp.line().await,
        }
    }

    /// Stops it, and resolves once it has exited.
    pub(crate) async fn close(self) {
        match self {
            Self::Cli(cli) => cli.close().await,
            Self::Acp(acp) => acp.close().await,
        }
    }
}

/// The gate an ACP worker's steps go through: the same as the agent CLI's hook reaches
/// (`POST /ultra/gate`), for its task.
#[derive(Debug)]
pub(crate) struct TaskGate {
    pub(crate) workers: WorkerService,
    pub(crate) task: TaskId,
}

impl WorkerGate for TaskGate {
    fn check(&self, hook: Value) -> BoxFuture<'_, Option<String>> {
        Box::pin(async move {
            match self.workers.gate(self.task, &hook).await {
                Ok(held) => held,
                Err(error) => {
                    tracing::warn!(%error, "the gate failed");
                    Some(
                        "The server couldn't check this step; wait a minute and try again."
                            .to_owned(),
                    )
                }
            }
        })
    }
}

impl WorkerService {
    /// The model task `t` wants, and on which engine: its own, else its thread room's inherited
    /// model, else the default tasks model, else the workers' configured one.
    pub(crate) async fn wanted_for(
        &self,
        t: &Task,
        thread_room: Option<RoomId>,
        models: Option<&crate::services::ember_model::EmberModels>,
    ) -> Result<Wanted, DbError> {
        let acp = self.inner.parts.acp.as_ref();
        if let Some(model) = t.model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            let on_acp = acp.map_or_else(
                || crate::services::providers::runs_on_acp(model, &[]),
                |acp| acp.config.runs(model),
            );
            return Ok(if on_acp {
                Wanted::Acp(Some(model.to_owned()))
            } else {
                Wanted::Cli(Some(model.to_owned()), None)
            });
        }
        if let Some(compute) = self.inner.compute.get()
            && let Ok(owner_agent) = compute.task_agent(t).await
            && let Ok(crate::services::compute::roles::WorkResolution::Target(work)) = compute
                .resolve_agent_work(
                    &owner_agent,
                    t.room,
                    crate::services::providers::SERVER_DEVICE,
                )
                .await
        {
            let account = work.account();
            let model = Some(work.target.model).filter(|m| !m.trim().is_empty());
            return Ok(match work.target.driver {
                DriverKind::Acp => Wanted::Acp(model),
                DriverKind::Claude
                | DriverKind::Codex
                | DriverKind::OpenCode
                | DriverKind::Http => Wanted::Cli(model, account),
            });
        }
        if let (Some(room), Some(models)) = (thread_room, models)
            && let Some((choice, _)) = models.of(room).await?
        {
            let model = Some(choice.model).filter(|m| !m.trim().is_empty());
            return Ok(match choice.provider {
                Provider::Gemini => Wanted::Acp(model),
                Provider::Claude => Wanted::Cli(model, choice.account),
            });
        }
        if let Some(compute) = self.inner.compute.get() {
            match compute.personal_coding_primary().await {
                Ok(Some(target)) => {
                    let model = Some(target.model).filter(|m| !m.trim().is_empty());
                    let on_acp = matches!(target.driver, DriverKind::Acp)
                        || model.as_deref().is_some_and(|m| {
                            acp.map_or_else(
                                || crate::services::providers::runs_on_acp(m, &[]),
                                |acp| acp.config.runs(m),
                            )
                        });
                    return Ok(if on_acp {
                        Wanted::Acp(model)
                    } else {
                        Wanted::Cli(model, Some(target.instance_id))
                    });
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, "could not read personal coding primary target");
                }
            }
        }
        Ok(match acp.and_then(|acp| acp.config.worker_model.clone()) {
            Some(model) => Wanted::Acp(Some(model)),
            None => Wanted::Nothing,
        })
    }

    /// The model task `t` wants, and on which engine: its own, else the default tasks model,
    /// else the workers' configured one.
    pub(crate) async fn wanted(&self, t: &Task) -> Result<Wanted, DbError> {
        self.wanted_for(t, None, None).await
    }

    /// Whether task `t`'s worker would run on the ACP agent.
    pub(crate) async fn on_acp(&self, t: &Task) -> Result<bool, DbError> {
        if self.inner.parts.acp.is_none() || t.ultra {
            return Ok(false);
        }
        if !matches!(self.wanted(t).await?, Wanted::Acp(_)) {
            return Ok(false);
        }
        Ok(matches!(
            self.guard().task_owner(t.id).await?,
            crate::services::agents::scope::TaskOwner::Owner
        ))
    }

    /// The gate for task `task`'s ACP worker.
    pub(crate) fn gate_for(&self, task: TaskId) -> Arc<dyn WorkerGate> {
        Arc::new(TaskGate {
            workers: self.clone(),
            task,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::acp::worker::AcpWorkerConfig;

    fn acp() -> AcpWorkers {
        AcpWorkers {
            spawner: Arc::new(crate::services::claude::ProcessSpawner::default()),
            config: AcpWorkerConfig {
                command: "agy".into(),
                args: vec!["acp".to_owned()],
                models: vec!["gemini-pro-orchestrator-neon".to_owned()],
                worker_model: None,
                mcp_url: String::new(),
                workdir: None,
                permission_mode: None,
            },
        }
    }

    #[test]
    fn a_gemini_task_runs_on_the_acp_agent_and_a_claude_one_on_the_cli() {
        let neon = Wanted::Acp(Some("gemini-pro-orchestrator-neon".to_owned()));
        assert_eq!(
            route(neon.clone(), Some(&acp()), None, false),
            Ok(Route::Acp {
                model: Some("gemini-pro-orchestrator-neon".to_owned())
            })
        );
        assert_eq!(
            route(
                Wanted::Cli(Some("claude-opus-5-5".to_owned()), None),
                Some(&acp()),
                None,
                false
            ),
            Ok(Route::Cli {
                model: Some("claude-opus-5-5".to_owned()),
                account: None
            })
        );
        assert_eq!(
            route(Wanted::Nothing, Some(&acp()), None, false),
            Ok(Route::Cli {
                model: None,
                account: None
            })
        );
        let err = route(neon, None, None, false).unwrap_err();
        assert!(err.contains("isn't set up"), "{err}");
    }

    #[test]
    fn an_agents_task_and_an_ultra_run_stay_on_the_cli() {
        let neon = Wanted::Acp(Some("gemini-pro-orchestrator-neon".to_owned()));
        let cli = Ok(Route::Cli {
            model: None,
            account: None,
        });
        assert_eq!(
            route(
                neon.clone(),
                Some(&acp()),
                Some(AgentWorker { shell: false }),
                false
            ),
            cli
        );
        assert_eq!(route(neon, Some(&acp()), None, true), cli);
    }

    #[test]
    fn a_kept_session_is_resumed_only_by_its_own_engine() {
        let cli = Route::Cli {
            model: None,
            account: None,
        };
        let acp = Route::Acp { model: None };
        assert!(cli.resumes("5f0c") && !cli.resumes("acp:5f0c"));
        assert!(acp.resumes("acp:5f0c") && !acp.resumes("5f0c"));
    }
}
