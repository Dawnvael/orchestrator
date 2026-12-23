use super::*;
#[derive(Deserialize, schemars::JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Role,
    Playbook,
    Policy,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::Playbook => "playbook",
            Self::Policy => "policy",
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct List {
    kind: Kind,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Inspect {
    kind: Kind,
    ids: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Read {
    kind: Kind,
    id: String,
    section: Option<String>,
}

impl Server {
    fn resource(
        &self,
        operation: impl FnOnce(&mut Index, crate::pack::CatalogReader<'_>) -> Result<String>,
    ) -> CallToolResult {
        let result = (|| {
            let store = self
                .store
                .lock()
                .map_err(|_| anyhow::anyhow!("工作库不可用"))?;
            self.verify(&store)?;
            let mut index = self
                .index
                .lock()
                .map_err(|_| anyhow::anyhow!("索引不可用"))?;
            operation(&mut index, store.catalog())
        })();
        match result {
            Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Err(error) => failure(error),
        }
    }
}

#[tool_router(router = resource_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "列出已启用包中的角色、方法或规则候选，每项只含 ID 和适用场景。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn list_resources(&self, Parameters(args): Parameters<List>) -> CallToolResult {
        self.resource(|index, db| {
            let items = index.list(db, args.kind.name())?;
            if items.is_empty() {
                return Ok("暂无可用资源".into());
            }
            Ok(items
                .into_iter()
                .map(|item| {
                    let summary = if item.description.is_empty() {
                        item.title
                    } else {
                        item.description
                    };
                    format!("- {} · {} · {summary}", item.id, item.source)
                })
                .collect::<Vec<_>>()
                .join("\n"))
        })
    }

    #[tool(
        description = "按 ID 顺序批量比较候选的章节目录和摘要。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn inspect_resources(&self, Parameters(args): Parameters<Inspect>) -> CallToolResult {
        self.resource(|index, db| index.inspect(db, args.kind.name(), &args.ids))
    }

    #[tool(
        description = "读取包名/资源名的 Markdown。section 可选标题或从 1 开始的编号字符串。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn read_resource(&self, Parameters(args): Parameters<Read>) -> CallToolResult {
        self.resource(|index, db| {
            index.markdown(db, args.kind.name(), &args.id, args.section.as_deref())
        })
    }

    #[tool(
        description = "读取项目当前的 Policy 和 Lint 配置快照。已运行会话的实际保护范围取决于启动方式和启动时的配置。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_context(&self) -> CallToolResult {
        self.with_store(|store| Ok(serde_json::to_value(store.context()?)?))
    }
}
