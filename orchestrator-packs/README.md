# Orchestrator 本地资源包

本目录可独立复制、维护和分发。每个子目录是一份包。[basic](basic/pack.toml) 提供工程师、调研员以及功能开发、缺陷修复、调研方法和可选的验证规则与样本目录保护。

```toml
[pack]
name = "personal"
version = "0.1.0"
schema = 1
description = "个人工作方法"
```

在清单同级按需创建 `roles/<名称>.md`、`playbooks/<名称>.md` 或 `skills/<名称>/SKILL.md`。至少提供一个非空 UTF-8 资源。名称使用字母、数字、短横线或下划线。原生 Skill 按宿主规范编写，脚本和参考资料放在同一 Skill 目录中。

## 共享与项目定制

系统自动发现 `~/.orchestrator/packs/` 和 `<项目>/.orchestrator/packs/` 下含 `pack.toml` 的直接子目录。外部目录可按需要登记到用户或项目。下面示例从本仓库根目录登记共享包，再初始化当前项目。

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

在包内使用 `policies/<名称>.md` 编写有正文的行为规则，支持 Markdown 摘要和章节查询。用 `lints/<名称>.toml` 声明受保护目录。

```toml
description = "保留原始测试样本"
deny_write = ["tests/fixtures"]
```

路径相对于启用规则的项目根目录。TOML 配置按当前定义加载，CLI 显式启用时固定项目快照，具体适用范围见[项目规则与目录保护](../README.md#项目规则与目录保护)。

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
