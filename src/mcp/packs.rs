//! Maintenance routes are registered only for trusted user sessions.
use super::*;
use crate::pack::Maintenance;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct NamedPack {
    /// 要查询或刷新的包名。
    name: String,
    /// 仅操作用户层时设为 true。
    #[serde(default)]
    user: bool,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct PackChange {
    /// init 创建骨架，add 登记已有目录，enable 启用，disable 停用，remove 解除登记。
    action: crate::pack::Operation,
    /// init、add 时仅传包目录的绝对路径。
    path: Option<PathBuf>,
    /// enable、disable、remove 时仅传包名。
    name: Option<String>,
    /// 操作用户层时设为 true，默认项目层。
    #[serde(default)]
    user: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct PackPath {
    /// 包含 pack.toml 的目录绝对路径。
    path: PathBuf,
    /// 仅按用户层检查资源引用时设为 true。
    #[serde(default)]
    user: bool,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Resource {
    /// 资源类型，可选 role、playbook、strategy、skill、policy 或 lint。
    #[schemars(with = "String")]
    kind: crate::pack::Kind,
    /// 包名/资源名，可加 user: 或 project: 前缀核对指定来源。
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
    /// 要比较的包名/方法名，例如 basic/bug-fix。
    id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Playbook {
    /// 包名/方法名，例如 basic/bug-fix。
    id: String,
    /// customize 定制项目版本，diff 只读比较，promote 提升到用户层。
    action: Edit,
    /// 覆盖用户版时传入比较所得的用户版哈希。
    expected: Option<String>,
}

impl Server {
    fn maintenance(
        &self,
        user: bool,
        f: impl FnOnce(Maintenance<'_>) -> Result<Value>,
    ) -> CallToolResult {
        self.with_store(|store| Maintenance::with_scope(store, self.actor()?, user, f))
    }
}

#[tool_router(router = pack_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "用户决定创建、登记、启停或解除登记 Pack 时，按 action 传 path 或 name。默认操作项目层，用户层传 user=true。remove 解除登记并保留源文件。"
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
        description = "排查包是否可用或查找来源时，列出用户与当前项目的包名、路径、版本及启用状态。查看某包资源用 get_pack。",
        annotations(read_only_hint = true)
    )]
    fn list_packs(&self) -> CallToolResult {
        self.maintenance(false, |catalog| catalog.packs(None))
    }

    #[tool(
        description = "核对一个 Pack 提供了哪些资源时，按包名读取清单。同名包可用 user:包名 或 project:包名 指定来源。",
        annotations(read_only_hint = true)
    )]
    fn get_pack(&self, Parameters(args): Parameters<NamedPack>) -> CallToolResult {
        self.maintenance(args.user, |catalog| catalog.packs(Some(&args.name)))
    }

    #[tool(
        description = "资源内容与预期不符或准备定制时，核对当前生效文件、覆盖关系和哈希。目标采用的历史版本用 get_goal_resources。",
        annotations(read_only_hint = true)
    )]
    fn explain_resource(&self, Parameters(args): Parameters<Resource>) -> CallToolResult {
        self.maintenance(false, |catalog| {
            catalog.explain(args.kind.reference(&args.id))
        })
    }

    #[tool(
        description = "登记或刷新前，按绝对路径检查 Pack 的结构、内容及资源引用。独立校验用户层时传 user=true。",
        annotations(read_only_hint = true)
    )]
    fn validate_pack(&self, Parameters(args): Parameters<PackPath>) -> CallToolResult {
        self.maintenance(args.user, |catalog| {
            ensure!(args.path.is_absolute(), "请使用绝对路径");
            catalog.check_pack(&args.path)
        })
    }

    #[tool(
        description = "检查已登记 Pack 自上次登记或刷新后的文件变化，按保存的指纹只读比较。用户包传 user=true，确认更新基线用 refresh_pack。",
        annotations(read_only_hint = true)
    )]
    fn diff_pack(&self, Parameters(args): Parameters<NamedPack>) -> CallToolResult {
        self.maintenance(args.user, |catalog| catalog.diff_pack(&args.name, false))
    }

    #[tool(
        description = "用户确认采纳已登记 Pack 的目录变化后，刷新指纹并同步相关原生 Skill 链接。预览变化用 diff_pack，用户包传 user=true。"
    )]
    fn refresh_pack(&self, Parameters(args): Parameters<NamedPack>) -> CallToolResult {
        self.maintenance(args.user, |catalog| {
            ensure!(
                args.user || !catalog.user_scope()?,
                "用户层变更需明确 user=true"
            );
            catalog.diff_pack(&args.name, true)
        })
    }

    #[tool(
        description = "用户要求同步或宿主缺少包内 Skill 时，按当前生效的 Pack 更新本项目已初始化宿主的原生 Skill 链接。"
    )]
    fn sync_skills(&self) -> CallToolResult {
        self.maintenance(false, |catalog| {
            catalog.sync_skills()?;
            Ok(json!({"synced":true}))
        })
    }

    #[tool(
        description = "核对已有项目定制或准备跨项目推广时，只读比较同一方法的用户版和项目版，取得覆盖用户版时所需的哈希。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn diff_playbook(&self, Parameters(args): Parameters<PlaybookId>) -> CallToolResult {
        self.maintenance(false, |catalog| catalog.playbook_diff(&args.id))
    }

    #[tool(
        description = "用户决定定制单个方法时用 customize 复制到项目层，确认推广时用 promote 写入用户层。覆盖已有用户版需传 diff_playbook 核对的 expected 哈希。"
    )]
    fn maintain_playbook(&self, Parameters(args): Parameters<Playbook>) -> CallToolResult {
        self.maintenance(false, |catalog| match args.action {
            Edit::Diff => catalog.playbook_diff(&args.id),
            Edit::Customize => catalog.playbook_copy(&args.id, false, None),
            Edit::Promote => catalog.playbook_copy(&args.id, true, args.expected),
        })
    }
}
