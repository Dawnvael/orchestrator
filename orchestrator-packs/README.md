# Orchestrator 本地资源包

本目录可独立复制、维护和分发。每个子目录是一份包。[basic](basic/pack.toml) 提供工程师、调研员、开发与协作方法、默认行为规则和可选的样本目录保护。系统入口随程序升级，用户可以独立改写自己的工作方式。

```toml
[pack]
name = "personal"
version = "0.1.0"
schema = 1
description = "个人工作方法"
```

在清单同级按需创建 `roles/<名称>.md`、`playbooks/<名称>.md` 或 `skills/<名称>/SKILL.md`。至少提供一个非空 UTF-8 资源。名称使用字母、数字、短横线或下划线。原生 Skill 按宿主规范编写，脚本和参考资料放在同一 Skill 目录中。

## 共享与项目定制

系统自动发现 `~/.orchestrator/packs/` 和 `<项目>/.orchestrator/packs/` 下含 `pack.toml` 的直接子目录。默认安装复制的 basic 可直接编辑。只有尚无同名用户包时，才需要按下面的例子登记外部来源。

```sh
orch --as user pack add --user ./orchestrator-packs/basic
orch init --host codex,claude
orch pack list
orch playbook explain basic/bug-fix
```

若要把外部目录仅用于当前项目，使用 `orch pack add --project /path/to/personal`。登记保留原目录路径。`pack diff` 和 `pack refresh` 操作已登记来源，管理用户级登记时追加 `--user`。

项目覆盖一个方法时，只需同名清单和该文件。例如在已登记项目内运行 `orch --as user playbook customize basic/bug-fix`，若项目尚无 basic，会生成以下内容。

```text
.orchestrator/packs/basic/
├── pack.toml
└── playbooks/bug-fix.md
```

项目内可通过相对链接引用从用户 basic 继承的角色。用 `orch pack validate .orchestrator/packs/basic` 在项目中校验合并后的引用。准备独立分发的包可用 `orch pack validate --user /path/to/personal` 检查自身引用。提升方法时检查通用依赖和项目私有内容，操作见[逐资源覆盖](../README.md#pack-逐资源覆盖)。

Skill 会把整个 `skills/<名称>/` 链接到已初始化宿主。用户包变化或手工增删 Skill 后，在各目标项目执行 `orch --as user pack sync`。项目包停用时同名用户技能可以重新生效。不同包的同名技能会争用同一宿主路径，需先解决冲突。

## 添加项目规则

用户包可在 `pack.toml` 的 `[pack]` 中声明 `default_policies = ["decision", "verification"]`。每项对应本包的一个 Policy 文件。省略或使用空数组即可取消包默认项。项目级清单只提供资源，按项目启用规则请用项目配置。删除被引用的 Policy 前先移除清单中的对应项。

例如希望某项目沿用 basic 的验证规范，自行决定如何提出建议，可在该项目 `.orchestrator/project.toml` 中加入以下配置。

```toml
[policies]
disabled = ["basic/decision"]
```

清单默认规则只适用于 Policy。Lint 单独启用，用户层限制绑定用户定义，项目可追加限制。

在包内使用 `policies/<名称>.md` 编写有正文的行为规则，支持 Markdown 摘要和章节查询。用 `lints/<名称>.toml` 声明受保护目录。

```toml
description = "保留原始测试样本"
deny_write = ["tests/fixtures"]
```

路径相对于启用规则的项目根目录。TOML 配置按当前定义加载，CLI 显式启用时固定项目快照，具体适用范围见[项目规则与目录保护](../README.md#项目规则与目录保护)。

## 规则来源与排查

以 `basic/decision` 为例。先区分「是否启用」和「读哪个文件」。已登记项目按以下顺序确定生效项，配置中的排除按完整引用匹配。

1. 从启用的用户包收集 `default_policies`。用户 `config.toml` 的 `policies.disabled` 排除其中的默认项，再加入用户 `policies.enabled`。
2. 在项目 `.orchestrator/project.toml` 中用 `policies.disabled` 排除上一步的项，再加入项目 `policies.enabled`。同一层显式启用优先。
3. 同一引用有项目 CLI 固定快照时使用快照。其余引用读取当前定义，未指定来源时项目同名文件优先。项目可以只覆盖 `policies/decision.md`，沿用用户包的启用选择。

在目标项目目录依次查询。以下命令均为只读查询。

```sh
orch pack list
orch policy explain basic/decision
orch policy show basic/decision
orch context
```

例如，先在项目固定用户版 `basic/decision`，随后增加同名项目文件。下表假设该用户包保持启用，项目未额外显式启用此规则。

| 项目状态 | `policy explain` 和 `policy show` 对应的定义 | `context` 中的正文 |
| --- | --- | --- |
| 已增加项目文件，仍有固定快照 | 项目文件 | 固定时的用户版 |
| 移除固定快照 | 项目文件 | 项目版，沿用用户包的默认启用项 |
| 再用项目配置排除这条默认项 | 项目文件 | 该规则不再列出 |

- **文件改了，结果没变。** `explain` 显示候选来源，`show` 显示当前定义，`context` 显示实际生效正文。若发现旧快照，按授权重新固定，或移除快照后跟随当前定义。
- **执行 disable 后仍然生效。** `orch --as user policy disable basic/decision` 仅移除已存在的固定快照。若希望只在当前项目排除默认建议，使用上节的项目配置，并核对项目是否又显式启用同一项。
- **找不到 basic。** 在有权的本地会话用 `orch pack list --user` 核对用户来源，再检查两层 `packs.disabled`。如果首次安装跳过了模板，可将所需版本复制到用户 `packs/` 下，或[登记外部目录](#共享与项目定制)。已有同名来源时先确认希望维护的版本。
- **希望调整长期偏好。** 用户可以直接说「以后给建议时只说推荐方案和主要风险，仅限当前项目」。维护入口根据授权修改项目 Policy，随后用上面的命令核对实际选择。单次要求如「这次简短一点」只影响当前答复。

## 编写可按节点读取的工作方法

以 `playbooks/fix.md` 为例，假设同包存在 `roles/engineer.md`。

```markdown
---
description: 定位已有功能异常并验证修复。
---

# 缺陷修复

## 复现

记录复现条件和实际现象。

## 验证

可请[工程师](../roles/engineer.md)复核变更，在原始环境复测。
```

- 文件路径决定资源类型和 ID。可选 YAML 头部的 `title` 优先于一级标题，缺省时使用文件名。摘要优先取 `description`，否则取首个二级标题前的首段文字。摘要最多 240 个字符，自动摘取最多 120 个字符。
- 每个顶层二级标题开始一个节点。更深层标题、代码块和列表保留在正文中。没有二级标题的文档仍可直接读取全文。
- Markdown 相对链接指向同包的 `roles/*.md`、`playbooks/*.md`、`policies/*.md` 或 `skills/*/SKILL.md` 时，编译器检查目标并记录引用。支持行内链接和引用式链接。外部链接保持原文。节点顺序只反映文档顺序。
- 用 `orch pack validate ./personal` 校验文档。`orch pack diff personal` 查看与上次登记或刷新时的差异。工作记录只在选用时保存角色和方法的原文。

通过 `orch playbook outline personal/fix` 查看目录，或 `orch playbook node personal/fix 验证` 只读指定节点。更多示例见 [CLI 和 MCP 接口](../README.md#通过-mcp-按需读取-pack)。
