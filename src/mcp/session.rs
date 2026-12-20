//! A trusted interactive connection may act on user decisions and acquire
//! one participant identity. A managed connection can never change its role.
use super::*;
use crate::{herdr, project};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Register {
    /// Absolute workspace root. Defaults to the server working directory.
    root: Option<PathBuf>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Bind {
    target: Id,
    address: String,
    role: Option<String>,
}

impl Server {
    pub(super) fn routes_for(actor: Option<&Actor>, interactive: bool) -> ToolRouter<Self> {
        let mut routes = Self::tool_router() + Self::session_tools();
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
                "stop_playbook",
                "send_message",
            ] {
                routes.remove_route(name);
            }
        }
        routes
    }

    pub(super) fn verify(&self, store: &Store) -> Result<()> {
        if self.actor.as_ref().is_some_and(|a| a.ticket.is_some()) {
            store.verify_ticket()?;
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

    pub(super) fn owner(&self) -> Result<&Actor> {
        if self.interactive {
            return self
                .participant
                .get()
                .context("请先通过 claim_goal 或 resume 建立参与身份");
        }
        self.actor()
    }

    pub(super) fn participant_for(&self, store: &mut Store, id: Id) -> Result<Actor> {
        if !self.interactive {
            return Ok(self.actor()?.clone());
        }
        let goal = store.goal(id)?;
        if let Some(actor) = self.participant.get() {
            ensure!(actor.name == goal.owner, "会话已绑定其他承担者");
            return Ok(actor.clone());
        }
        Ok(Actor {
            name: goal.owner,
            ticket: None,
            address: std::env::var("HC_TERMINAL_ID").ok(),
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
        Ok(json!({
            "mode":mode,"actor":actor.map(|a|&a.name),"target":target,
            "project":{"registered":!scope.user(),"standalone":scope.home.is_none(),
                "id":(scope.id>0).then_some(scope.id),"name":name,"root":scope.root,"cwd":std::env::current_dir()?},
            "capabilities":{"register_project":admin && scope.user(),"list_projects":admin && scope.home.is_some(),
                "create_goal":admin,"control_goals":admin,"manage_pack":admin,
                "claim_goal":!managed && (self.interactive || (self.actor.is_some() && !admin)) && !scope.user(),
                "launch_agent":self.actor.is_some() && !scope.user() && herdr::executable().is_ok(),
                "directory_protection":crate::sandbox::available()}
        }))
    }
}

#[tool_router(router = session_tools)]
impl Server {
    #[tool(
        description = "首先核对当前会话模式、项目、工作目录、参与者及可用能力。",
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
            project::bind_project(store, args.root.as_deref())?;
            self.describe(store)
        })
    }

    #[tool(description = "核实启动回执丢失的目标，恢复对应终端绑定，避免重复启动。")]
    fn recover_launch(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let target=self.target(args.target)?;
            let recovered=runtime::recover(store,self.actor()?,target)?;
            Ok(json!({"target":target,"recovered":recovered.is_some(),"terminal":recovered.map(|(_,address)|address)}))
        })
    }

    #[tool(description = "提醒已有目标的负责人查看工作记录，等待终端空闲时投递。")]
    fn notify_agent(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let target = self.target(args.target)?;
            delivery::notify(store, self.actor()?, target)?;
            Ok(json!({"target":target,"saved":true}))
        })
    }

    #[tool(description = "经授权将本地现有终端绑定到本人目标。")]
    fn bind_terminal(&self, Parameters(args): Parameters<Bind>) -> CallToolResult {
        self.query(|store| {
            let actor = self.participant_for(store, args.target)?;
            runtime::bind(store, &actor, args.target, &args.address, args.role, None)?;
            self.enroll(actor, args.target);
            delivery::kick(store, args.target);
            Ok(json!({"target":args.target,"terminal":args.address}))
        })
    }

    #[tool(
        description = "仅按需读取有完整访问权的目标最近 50 行终端输出。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn read_terminal(&self, Parameters(args): Parameters<Target>) -> CallToolResult {
        self.query(|store| {
            let target = self.target(args.target)?;
            let view = View::load(store, self.actor.as_ref())?;
            let goal = view.private(target)?;
            let binding = goal.binding.as_ref().context("没有关联终端")?;
            Ok(json!({"target":target,"text":herdr::read_screen(binding)?}))
        })
    }
}
