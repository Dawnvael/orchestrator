//! A trusted interactive connection may act on user decisions and acquire
//! one participant identity. A managed connection can never change its role.
use super::*;
use crate::{herdr, project};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Register {
    /// Absolute workspace root. Defaults to the verified caller directory.
    root: Option<PathBuf>,
}

impl Server {
    pub(super) fn routes_for(actor: Option<&Actor>, interactive: bool) -> ToolRouter<Self> {
        let mut routes = Self::session_tools()
            + Self::goal_tools()
            + Self::query_tools()
            + Self::execution_tools()
            + Self::resource_tools()
            + Self::collaboration_tools();
        let admin = actor.is_some_and(|a| a.authorize("user", None).is_ok());
        if admin {
            routes += Self::pack_tools();
        }
        if !admin {
            for name in ["register_project", "list_projects"] {
                routes.remove_route(name);
            }
        }
        if actor.is_none() {
            routes.remove_route("read_terminal");
            for tool in routes.list_all() {
                if !tool
                    .annotations
                    .as_ref()
                    .is_some_and(|a| a.read_only_hint == Some(true))
                {
                    routes.remove_route(&tool.name);
                }
            }
        } else if actor.is_some_and(|a| a.ticket.is_some()) {
            for name in [
                "register_project",
                "create_goal",
                "pause_goal",
                "continue_goal",
                "replace_goal",
                "close_goal",
                "feedback",
                "claim_goal",
                "resume",
                "bind_terminal",
            ] {
                routes.remove_route(name);
            }
        }
        if !interactive {
            routes.remove_route("restore_participation");
            routes.remove_route("start_goal");
        }
        if !interactive && admin {
            for name in [
                "claim_goal",
                "resume",
                "bind_terminal",
                "update_plan",
                "delegate",
                "reply",
                "submit",
                "use_playbook",
                "use_strategy",
                "stop_playbook",
                "send_message",
            ] {
                routes.remove_route(name);
            }
        }
        routes
    }

    pub(super) fn verify(&self, store: &Store) -> Result<()> {
        if let Some(ticket) = self.actor.as_ref().and_then(|a| a.ticket.as_deref()) {
            store.verify_ticket(ticket)?;
        }
        Ok(())
    }

    pub(super) fn default_target(&self) -> Option<Id> {
        self.target
            .or_else(|| Some(self.active.load(Ordering::Relaxed)).filter(|id| *id > 0))
    }

    pub(super) fn user(&self) -> Result<&Actor> {
        let actor = self.actor()?;
        actor.authorize("user", None)?;
        Ok(actor)
    }

    /// Interactive access defaults to the enrolled participant. A user
    /// decision may explicitly request the trusted operator view.
    pub(super) fn reader(&self, as_user: bool) -> Result<Option<&Actor>> {
        if as_user {
            return Ok(Some(
                self.user()
                    .context(Fault::new("PERMISSION_DENIED", "需要用户身份"))?,
            ));
        }
        Ok(self.participant.get().or(self.actor.as_ref()))
    }

    pub(super) fn operator(&self, as_user: bool) -> Result<&Actor> {
        self.reader(as_user)?.context("需要操作身份")
    }

    pub(super) fn owner(&self) -> Result<&Actor> {
        if self.interactive {
            return self.participant.get().context(Fault::new(
                "PARTICIPATION_REQUIRED",
                "请先通过 claim_goal 或 resume 建立参与身份",
            ));
        }
        self.actor()
    }

    pub(super) fn participant_for(&self, store: &mut Store, id: Id) -> Result<Actor> {
        if !self.interactive {
            return Ok(self.actor()?.clone());
        }
        let goal = store.goal(id)?;
        if let Some(actor) = self.participant.get() {
            ensure!(
                actor.name == goal.owner,
                Fault::new("PARTICIPANT_MISMATCH", "会话已绑定其他承担者")
            );
            return Ok(actor.clone());
        }
        Ok(Actor {
            name: goal.owner,
            ticket: None,
            address: self.terminal.clone(),
        })
    }

    pub(super) fn enroll(&self, actor: Actor, id: Id) {
        if self.interactive {
            self.participant.get_or_init(|| actor);
            self.active.store(id, Ordering::Relaxed);
        }
    }

    pub(super) fn for_change(&self, store: &mut Store, id: Id, fact: &Fact) -> Result<&Actor> {
        if !self.interactive {
            return self.actor();
        }
        match fact {
            Fact::Feedback { .. } => self.user(),
            Fact::Accept { .. } | Fact::Reject { .. } if store.goal(id)?.parent == 0 => self.user(),
            _ => self.owner(),
        }
    }

    fn describe(&self, store: &Store) -> Result<Value> {
        let scope = store.scope()?;
        let managed = self.actor.as_ref().is_some_and(|a| a.ticket.is_some());
        let admin = self.user().is_ok();
        let mode = if managed {
            "managed"
        } else if self.interactive {
            "interactive"
        } else if self.actor.is_none() {
            "read_only"
        } else {
            "fixed"
        };
        let actor = self
            .participant
            .get()
            .or(self.actor.as_ref().filter(|_| !self.interactive));
        let target = self.default_target();
        let name = store.project_name()?;
        let participation_id = target
            .map(|id| store.participation_id(id))
            .transpose()?
            .flatten();
        let reader = self
            .reader(false)?
            .map_or("local_read_only", |a| a.name.as_str());
        let mut session = json!({
            "mode":mode,"actor":actor.map(|a|&a.name),"target":target,
            "principal":self.actor.as_ref().map(|a|&a.name),
            "participant":actor.filter(|a|a.name!="user").map(|a|&a.name),
            "participation_id":participation_id,
            "read_as":reader,
            "read_scope":if reader=="user" || self.actor.is_none() {"project"} else {"own_and_direct_reports"},
            "can_read_as_user":admin,
            "claim_owner":actor.filter(|a|a.name!="user").map(|a|&a.name),
            "project":{"registered":!scope.user(),"standalone":false,
                "id":(scope.id>0).then_some(scope.id),"name":name,"root":scope.root,"cwd":self.cwd,"terminal":self.terminal},
            "capabilities":{"register_project":admin && scope.user(),"list_projects":admin && scope.home.is_some(),
                "start_goal":self.interactive && self.terminal.is_none(),
                "create_goal":admin,"control_goals":admin,"manage_pack":admin,
                "restore_participation":self.interactive && !scope.user(),
                "claim_goal":!managed && (self.interactive || (self.actor.is_some() && !admin)) && !scope.user(),
                "launch_agent":self.actor.is_some() && !scope.user() && herdr::executable().is_ok(),
                "desktop":crate::platform::desktop_available(),
                "directory_protection":crate::sandbox::available()}
        });
        if self.routes.has_route("delegate") {
            session["agent_orchestration"] = json!({
                "runtime":"herdr-core", "native_subagents_allowed":false,
                "workflow":["list_hosts","delegate","get_goal","launch_agent","get_runtime"],
                "guidance":"认领后核对能力和目标策略，主动评估分工。获准委托时用 delegate 返回的子目标 target 查看 continuation，需启动时传该编号给 launch_agent。回执不明用 recover_launch，受阻时报告。"
            });
        }
        Ok(session)
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Restore {
    target: Id,
    /// 上次 get_session 返回的参与事件编号，需与目标当前的认领或恢复记录匹配。
    participation_id: Id,
}

#[tool_router(router = session_tools)]
impl Server {
    #[tool(
        description = "首先核对会话、项目、身份及多 Agent 调度流程。首次登记或认领后重新核对 capabilities，托管 Agent 沿用绑定身份。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_session(&self) -> CallToolResult {
        self.with_store(|store| self.describe(store))
    }

    #[tool(
        description = "查询用户工作库已登记的项目，不改变本会话。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn list_projects(&self) -> CallToolResult {
        self.with_store(|store| {
            self.user()?;
            Ok(json!({"projects":project::list(store)?}))
        })
    }

    #[tool(
        description = "根据用户决定将未登记会话绑定至核实过的项目根目录，已绑定的会话不能切换。"
    )]
    fn register_project(&self, Parameters(args): Parameters<Register>) -> CallToolResult {
        self.with_store(|store| {
            self.user()?;
            project::bind_project(
                store,
                args.root
                    .as_deref()
                    .or(self.cwd.as_deref())
                    .context("请提供项目根目录 root")?,
            )?;
            self.describe(store)
        })
    }

    #[tool(
        description = "可信交互会话重连后，按目标和参与事件编号恢复本次身份。沿用原有业务记录。"
    )]
    fn restore_participation(&self, Parameters(args): Parameters<Restore>) -> CallToolResult {
        self.query(|store| {
            self.user()?;
            ensure!(self.interactive, "需要交互会话");
            let actor = self.participant_for(store, args.target)?;
            let goal = store.goal(args.target)?;
            goal.ensure_open()?;
            ensure!(
                goal.session.is_some()
                    && store.participation_id(args.target)? == Some(args.participation_id),
                Fault::new(
                    "PARTICIPATION_STALE",
                    "参与记录已变化，请核对目标和当前参与身份"
                )
            );
            if let Some(binding) = &goal.binding {
                ensure!(
                    binding.ticket.is_none() && Some(&binding.address) == self.terminal.as_ref(),
                    Fault::new("PERMISSION_DENIED", "请从原绑定终端恢复")
                );
            } else {
                ensure!(self.terminal.is_none(), "使用 bind_terminal 关联当前终端");
            }
            self.enroll(actor, args.target);
            let mut session = self.describe(store)?;
            session["strategy"] = json!(goal.effective_strategy());
            Ok(session)
        })
    }
}
