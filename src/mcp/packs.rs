//! Maintenance routes are registered only for trusted user sessions.
use super::*;
use crate::pack::CatalogReader;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct NamedPack {
    name: String,
    #[serde(default)]
    user: bool,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct PackChange {
    action: crate::pack::maintenance::Operation,
    path: Option<PathBuf>,
    name: Option<String>,
    #[serde(default)]
    user: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct PackPath {
    path: PathBuf,
    #[serde(default)]
    user: bool,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Resource {
    /// role, playbook, skill, policy or lint
    kind: String,
    id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Edit {
    Customize,
    Diff,
    Promote,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlaybookId {
    id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Playbook {
    id: String,
    action: Edit,
    expected: Option<String>,
}

impl Server {
    fn maintenance(
        &self,
        user: bool,
        f: impl FnOnce(CatalogReader<'_>) -> Result<Value>,
    ) -> CallToolResult {
        self.with_store(|store| {
            self.user()?;
            let scope = store.scope()?;
            if user && !scope.user() {
                let home = scope.home.context("缺少用户工作目录")?;
                let db = Store::open_existing(
                    std::path::Path::new(store.path()?),
                    &crate::project::Scope {
                        home: Some(home),
                        ..Default::default()
                    },
                )?;
                return f(db.catalog());
            }
            f(store.catalog())
        })
    }
}

#[tool_router(router = pack_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "按用户明确决定创建包骨架或登记外部包（init/add + path），启停或解除登记（enable/disable/remove + name）。用户层设 user=true。"
    )]
    fn manage_pack(&self, Parameters(args): Parameters<PackChange>) -> CallToolResult {
        self.maintenance(args.user, |catalog| {
            ensure!(
                args.user || !catalog.user_scope()?,
                "请先登记项目，用户层变更需明确 user=true"
            );
            catalog.manage(args.action, args.name, args.path)
        })
    }

    #[tool(
        description = "列出用户及当前项目的 Pack 路径、版本、启用状态与来源。",
        annotations(read_only_hint = true)
    )]
    fn list_packs(&self) -> CallToolResult {
        self.maintenance(false, |catalog| catalog.packs(None))
    }

    #[tool(
        description = "读取指定 Pack 的资源清单。可用 user:包名、project:包名。",
        annotations(read_only_hint = true)
    )]
    fn get_pack(&self, Parameters(args): Parameters<NamedPack>) -> CallToolResult {
        self.maintenance(args.user, |catalog| catalog.packs(Some(&args.name)))
    }

    #[tool(
        description = "核对资源生效路径、覆盖关系及当前哈希。",
        annotations(read_only_hint = true)
    )]
    fn explain_resource(&self, Parameters(args): Parameters<Resource>) -> CallToolResult {
        self.maintenance(false, |catalog| catalog.explain(&args.kind, &args.id))
    }

    #[tool(
        description = "校验指定绝对路径的 Pack；独立校验用户层时设置 user=true。",
        annotations(read_only_hint = true)
    )]
    fn validate_pack(&self, Parameters(args): Parameters<PackPath>) -> CallToolResult {
        self.maintenance(args.user, |catalog| {
            ensure!(args.path.is_absolute(), "请使用绝对路径");
            catalog.check_pack(&args.path)
        })
    }

    #[tool(
        description = "与上次登记或刷新时的指纹比较，用户层设 user=true。",
        annotations(read_only_hint = true)
    )]
    fn diff_pack(&self, Parameters(args): Parameters<NamedPack>) -> CallToolResult {
        self.maintenance(args.user, |catalog| catalog.diff_pack(&args.name, false))
    }

    #[tool(description = "按用户决定刷新已登记包的指纹及原生 Skill 链接，用户层设 user=true。")]
    fn refresh_pack(&self, Parameters(args): Parameters<NamedPack>) -> CallToolResult {
        self.maintenance(args.user, |catalog| {
            ensure!(
                args.user || !catalog.user_scope()?,
                "用户层变更需明确 user=true"
            );
            catalog.diff_pack(&args.name, true)
        })
    }

    #[tool(description = "将生效的原生 Skill 同步到当前已初始化的宿主。")]
    fn sync_skills(&self) -> CallToolResult {
        self.maintenance(false, |catalog| {
            catalog.sync_skills()?;
            Ok(json!({"synced":true}))
        })
    }

    #[tool(
        description = "只读比较用户与项目方法，返回提升时需要核对的版本。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn diff_playbook(&self, Parameters(args): Parameters<PlaybookId>) -> CallToolResult {
        self.maintenance(false, |catalog| catalog.playbook_diff(&args.id))
    }

    #[tool(
        description = "对单项方法执行 customize、diff 或 promote。提升覆盖用户定义时必须传 expected 哈希。"
    )]
    fn maintain_playbook(&self, Parameters(args): Parameters<Playbook>) -> CallToolResult {
        self.maintenance(false, |catalog| match args.action {
            Edit::Diff => catalog.playbook_diff(&args.id),
            Edit::Customize => catalog.playbook_copy(self.user()?, &args.id, false, None),
            Edit::Promote => catalog.playbook_copy(self.user()?, &args.id, true, args.expected),
        })
    }
}
