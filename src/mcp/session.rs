//! A trusted interactive connection may act on user decisions and acquire
//! one participant identity. A managed connection can never change its role.
use super::*;
use crate::{herdr, project};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Register {
    /// 项目根目录的绝对路径，默认使用已核实的当前工作目录。
    root: Option<PathBuf>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
enum SessionField {
    Hosts,
    Context,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SessionQuery {
    /// hosts 附带宿主能力，context 附带生效规则和默认策略。
    #[serde(default)]
    include: Vec<SessionField>,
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
                "analyze_work",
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

    pub(super) fn capabilities(&self, scope: &crate::project::Scope) -> Value {
        let admin = self.user().is_ok();
        let managed = self.actor.as_ref().is_some_and(|a| a.ticket.is_some());
        json!({"register_project":admin && scope.user(),"list_projects":admin && scope.home.is_some(),
                "start_goal":self.interactive && self.terminal.is_none(),
                "create_and_claim":self.interactive && self.terminal.is_none(),
                "open_goal":self.actor.is_some() && !scope.user(),
                "review_goal":self.actor.is_some() && !scope.user(),
                "create_goal":admin,"control_goals":admin,"manage_pack":admin,
                "write_playbook":self.actor.is_some() && !scope.user(),
                "restore_participation":self.interactive && !scope.user(),
                "claim_goal":!managed && (self.interactive || (self.actor.is_some() && !admin)) && !scope.user(),
                "launch_agent":self.actor.is_some() && !scope.user() && herdr::executable().is_ok(),
                "desktop":crate::platform::desktop_available(),
                "directory_protection":crate::sandbox::available()})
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
            "capabilities":self.capabilities(&scope)
        });
        if self.routes.has_route("delegate") {
            session["agent_orchestration"] = json!({
                "runtime":"herdr-core", "native_subagents_allowed":false,
                "guidance":"获准后用 delegate 委托，传 launch 可一并启动。已有目标沿用原编号，按回执核实现场。"
            });
        }
        Ok(session)
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Restore {
    /// 原会话参与的目标编号。
    target: Id,
    /// 上次 get_session 返回的参与事件编号，需与目标当前的认领或恢复记录匹配。
    participation_id: Id,
}

#[tool_router(router = session_tools)]
impl Server {
    #[tool(
        description = "开始处理 Orchestrator 工作或重连时，核对目录、项目、身份、当前目标和可用权限。登记项目或认领后可再次检查 capabilities。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_session(&self, Parameters(args): Parameters<SessionQuery>) -> CallToolResult {
        self.with_store(|store| {
            let mut session = self.describe(store)?;
            for field in args.include {
                match field {
                    SessionField::Hosts => session["hosts"] = json!(crate::host::list()),
                    SessionField::Context => session["context"] = Self::current_context(store)?,
                }
            }
            Ok(session)
        })
    }

    #[tool(
        description = "需要确认工作属于哪个项目时，列出已登记项目，按根目录核对项目编号。当前连接的绑定信息见 get_session。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn list_projects(&self) -> CallToolResult {
        self.with_store(|store| {
            self.user()?;
            Ok(json!({"projects":project::list(store)?}))
        })
    }

    #[tool(
        description = "用户决定追踪且项目根目录与当前目录不同时，登记并绑定核实过的根目录。已绑定其他项目时另开会话。登记后用 get_context 读取项目规则。"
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
        description = "服务重启或交互连接刷新后，凭原 target 和 participation_id 重新关联同一次参与。需要原承担者和终端匹配。换手动会话继续工作用 resume。"
    )]
    fn restore_participation(&self, Parameters(args): Parameters<Restore>) -> CallToolResult {
        self.query_at(Some(args.target), |store| {
            let goal = self.restore(store, args.target, args.participation_id)?;
            let mut session = self.describe(store)?;
            session["strategy"] = json!(goal.strategy);
            Ok(session)
        })
    }
}

impl Server {
    pub(super) fn restore(
        &self,
        store: &mut Store,
        target: Id,
        participation_id: Id,
    ) -> Result<crate::work::Goal> {
        self.user()?;
        ensure!(self.interactive, "需要交互会话");
        let actor = self.participant_for(store, target)?;
        let goal = store.goal(target)?;
        goal.ensure_open()?;
        ensure!(
            goal.session.is_some() && store.participation_id(target)? == Some(participation_id),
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
        self.enroll(actor, target);
        Ok(goal)
    }
}
