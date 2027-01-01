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
struct Adopt {
    /// 当前承担的目标，默认当前目标。
    target: Option<Id>,
    /// 本次采用该方法的理由。
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct WritePlaybook {
    /// Owner 同时选用时提供 use 对象，包含 reason 和可选的 target。
    #[serde(rename = "use")]
    adopt: Option<Adopt>,
    /// 包名/方法名，例如 engineering/database-migration。两段均使用字母、数字、短横线或下划线，省略作用域和 .md。
    id: String,
    /// 提交完整 Markdown，例如「# 数据迁移\n\n## 验证\n对比迁移前后的记录数。」可在开头用 YAML 的 description 提供摘要。
    content: String,
    /// 同一次写入重试时复用，修改内容或发起新写入时使用新编号。
    operation_id: Option<String>,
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
    pub(super) fn current_context(store: &Store) -> Result<Value> {
        let mut context = serde_json::to_value(store.context()?)?;
        let default = store.catalog().default_strategy()?;
        context["strategy"] = json!(default.resource);
        if let Some(warning) = default.warning {
            context["strategy_warning"] = json!(warning);
        }
        Ok(context)
    }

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
        description = "在已登记的当前项目目录内创建或修改 Playbook。已有方法不适用或执行中需要调整时，传入 id（包名/方法名）和完整 Markdown 正文 content。一级标题为方法名，二级标题为可单独读取的节点。缺少项目包时自动创建。更新前用 read_resource 读取原文，写入会替换该方法的项目版全文。仅有同名用户方法时创建项目覆盖，用户层由用户管理。返回 id、source、action（created 或 updated）、title 和 sections。写入后可立即用 list_resources、inspect_resources、read_resource 查询。Owner 可传 use 同时选用并返回 selection，或稍后用 use_playbook 单独选用。",
        annotations(read_only_hint = false, open_world_hint = false)
    )]
    fn write_playbook(&self, Parameters(args): Parameters<WritePlaybook>) -> CallToolResult {
        self.query(|store| {
            let selection = args
                .adopt
                .map(|adopt| {
                    ensure!(!adopt.reason.trim().is_empty(), "请说明选用理由");
                    Ok::<_, anyhow::Error>((self.target(adopt.target)?, adopt.reason))
                })
                .transpose()?;
            let actor = if selection.is_some() {
                self.owner()?
            } else {
                self.operator(false)?
            };
            let mut request = json!(["write_playbook", &args.id, &args.content]);
            if let Some((target, reason)) = &selection {
                request = json!(["write_and_use", &args.id, &args.content, target, reason]);
            }
            let mut changes = crate::changes::Changes::default();
            let result = store.project_write(None, |tx| {
                if actor.ticket.is_some() {
                    let goal = crate::store::read_one(tx, self.target(None)?)?;
                    actor.authorize(&goal.owner, Some(&goal))?;
                    goal.ensure_running()?;
                }
                crate::store::once(tx, actor, args.operation_id.as_deref(), &request, || {
                    if let Some((target, _)) = &selection {
                        let goal = crate::store::read_one(tx, *target)?;
                        actor.authorize(&goal.owner, Some(&goal))?;
                        goal.ensure_running()?;
                        ensure!(
                            goal.session.is_some() && goal.request().is_none(),
                            "仅进行中的 Owner 可选用方法"
                        );
                    }
                    let mut output =
                        crate::pack::write_playbook(tx, &mut changes, &args.id, &args.content)?;
                    if let Some((target, reason)) = selection {
                        let resource =
                            CatalogReader::new(tx).resolve(Kind::Playbook.reference(&args.id))?;
                        ensure!(
                            resource.source.as_deref() == Some("project")
                                && resource.content == args.content,
                            "项目方法已变化，请重新核对"
                        );
                        let receipt = workflow::apply_selection(
                            tx,
                            actor,
                            target,
                            Kind::Playbook,
                            resource,
                            &reason,
                        )?;
                        output["selection"] = receipt_value(receipt);
                        output["status"] = json!("success");
                    }
                    Ok(output)
                })
            })?;
            changes.commit();
            Ok(result)
        })
    }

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
        self.with_store(|store| Self::current_context(store))
    }
}
