use super::*;
use crate::pack::{CatalogReader, Kind};

// Only document resources are available through the Agent reading tools.
#[derive(Deserialize, schemars::JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum DocumentKind {
    Role,
    Playbook,
    Strategy,
    Policy,
}

impl DocumentKind {
    fn resource_kind(self) -> Kind {
        match self {
            Self::Role => Kind::Role,
            Self::Playbook => Kind::Playbook,
            Self::Strategy => Kind::Strategy,
            Self::Policy => Kind::Policy,
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct List {
    /// 按用途选择 role 角色、playbook 方法、strategy 策略或 policy 行为规则。
    kind: DocumentKind,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Inspect {
    /// 所有待比较资源共用的类型。
    kind: DocumentKind,
    /// 同类型资源 ID 列表，顺序与返回结果一致。
    ids: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Read {
    /// 与查询候选时相同的资源类型。
    kind: DocumentKind,
    /// list_resources 返回的包名/资源名。
    id: String,
    /// 章节标题或 inspect_resources 中从 1 开始的编号字符串，省略时读取全文。
    section: Option<String>,
}

impl Server {
    fn resource(
        &self,
        operation: impl FnOnce(&mut Index, CatalogReader<'_>) -> Result<(String, Value)>,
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
            Ok((text, metadata)) => {
                let mut result = CallToolResult::success(vec![ContentBlock::text(text)]);
                result.structured_content = Some(metadata);
                result
            }
            Err(error) => failure(error),
        }
    }
}

#[tool_router(router = resource_tools, vis="pub(super)")]
impl Server {
    #[tool(
        description = "选择角色、方法、策略或查找行为规则时，按类型列出已启用的候选 ID、来源、版本和摘要。多项相近时可用 inspect_resources 比较。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn list_resources(&self, Parameters(args): Parameters<List>) -> CallToolResult {
        self.resource(|index, catalog| {
            let items = catalog.discover(args.kind.resource_kind(), index)?;
            let text = if items.is_empty() {
                "暂无可用资源".to_owned()
            } else {
                items
                    .iter()
                    .map(|item| {
                        let summary = if item.description.is_empty() {
                            &item.title
                        } else {
                            &item.description
                        };
                        format!("- {} · {} · {summary}", item.id, item.source)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Ok((text, json!({"resources":items})))
        })
    }

    #[tool(
        description = "已有多个同类候选时，按传入的 ID 顺序比较摘要和章节目录，再用 read_resource 读取相关章节。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn inspect_resources(&self, Parameters(args): Parameters<Inspect>) -> CallToolResult {
        self.resource(|index, catalog| {
            let items = catalog.inspect(args.kind.resource_kind(), &args.ids, index)?;
            let mut output = Vec::new();
            for item in &items {
                let summary = &item.summary;
                let mut lines = vec![format!("## {} · {}", summary.id, summary.title)];
                if !summary.description.is_empty() {
                    lines.push(summary.description.clone());
                }
                for (number, title) in item.sections.iter().enumerate() {
                    lines.push(format!("{}. {title}", number + 1));
                }
                output.push(lines.join("\n"));
            }
            Ok((output.join("\n\n"), json!({"resources":items})))
        })
    }

    #[tool(
        description = "需要方法步骤、角色职责、策略或规则原文时，按资源 ID 读取当前 Markdown 正文或指定章节。核对目标选用时的版本用 get_goal_resources。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn read_resource(&self, Parameters(args): Parameters<Read>) -> CallToolResult {
        self.resource(|index, catalog| {
            let kind = args.kind.resource_kind();
            let resource = catalog.resolve(kind.reference(&args.id))?;
            let metadata = json!({
                "kind": kind, "id": resource.reference, "source": resource.source,
                "pack_version": resource.pack_version, "hash": resource.version,
                "section": args.section
            });
            let text = match args.section {
                Some(selector) => index.section(kind, &resource, &selector)?,
                None => resource.content,
            };
            Ok((text, metadata))
        })
    }

    #[tool(
        description = "开始工作、登记项目或规则变更后，核对当前默认策略、Policy 和 Lint。已有目标的策略见 get_goal_resources，运行中的保护范围取决于启动配置。",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    fn get_context(&self) -> CallToolResult {
        self.with_store(|store| {
            let mut context = serde_json::to_value(store.context()?)?;
            context["strategy"] = json!(store.catalog().default_strategy()?);
            Ok(context)
        })
    }
}
