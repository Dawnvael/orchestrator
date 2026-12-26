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
    kind: DocumentKind,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Inspect {
    kind: DocumentKind,
    ids: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Read {
    kind: DocumentKind,
    id: String,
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
        description = "列出已启用包中的角色、方法、策略或规则候选，返回 ID、来源、版本和摘要。",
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
        description = "按 ID 顺序批量比较候选的章节目录和摘要。",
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
        description = "读取包名/资源名的 Markdown。section 可选标题或从 1 开始的编号字符串。",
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
        description = "读取项目当前的 默认策略、Policy 和 Lint 配置快照。已运行会话的实际保护范围取决于启动方式和启动时的配置。",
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
