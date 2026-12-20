# Agent 安装指引

在用户指定的本机安装。先核实宿主、路径和用户授权，使用可信的本地会话。

1. 用 `orch --version` 和 `orch install --help` 确认当前程序支持全局入口。需要从源码构建时，在仓库运行 `cargo build --release --locked`，核对 `target/release/orch` 可在宿主的 PATH 中找到。长期使用时选用稳定的可执行文件路径。
2. 执行 `orch install --dry-run`。默认检查 PATH 上的 codex 和 claude，也可指定 `--host codex`、`--host claude` 或两者。说明将要写入的用户目录、指引区块和链接。用户只需要系统入口时加 `--without-basic`。在具有对应授权后，用相同选项去掉 `--dry-run` 执行。
3. 使用相同宿主参数执行 `orch doctor`。路径冲突时核对原有来源。指引标记冲突或已修改的系统文件需先与用户确认保留方式。Codex 报告全局覆盖文件时核对实际加载的指引。
4. 在新会话检查两个入口能否发现。用「这次先复现」验证日常入口，用「分析以后是否都先复现，暂时只给建议」验证维护入口。分别核对实际加载的 Skill 与 `orch context` 返回的规则。
5. 用户需要接入具体项目的 MCP 和原生技能时，再在目标仓库根目录按授权执行 `orch init --host codex,claude`，只选择实际使用的宿主。重开会话核对项目和 MCP 上下文。

## 选择安装范围

| 需要的能力 | 命令 | 检查方式 |
| --- | --- | --- |
| 在指定宿主提供两个系统入口 | `orch install --host codex,claude` | `orch doctor --host codex,claude` 检查两个宿主。默认检测只看当前 PATH。 |
| 只安装系统入口，跳过首次模板复制 | `orch install --without-basic` | 从用户作用域检查 `orch pack list --user`。已有用户包继续保留。 |
| 在当前项目提供 MCP 和包内原生技能 | `orch init --host codex` | 在新会话检查项目选择、MCP 的 `get_context` 和有效技能。 |
| 已初始化项目的包内技能增删或切换来源 | `orch --as user pack sync` | 在受影响的项目分别检查原生技能链接目标。 |

全局安装使用 `ORCH_HOME` 和当前宿主配置目录。自定义目录时，安装、诊断、升级和解除接入应指向同一组路径。全局操作需要有权的本地会话，托管进程不能代办安装。

## 升级和排查

升级程序后运行 `orch install` 更新系统入口。用 `orch install --repair` 只修复入口。用 `orch uninstall --host 宿主名` 解除指定宿主接入。解除接入只移除该宿主的指引区块和匹配的链接。共享系统文件、项目配置、用户 Pack 和工作历史会保留。

- `doctor` 通过但会话未触发时，核对宿主实际加载的全局指引、覆盖文件与可见的 Skill 名称。按[真实宿主场景](discussion-roadmap.md#d01-用户体验与产品形态)区分入口发现和模型行为。
- 跳过模板、删除模板或已有同名用户包后，再次安装会尊重首次选择。需要重新引入 basic 时按[资源包说明](../orchestrator-packs/README.md#规则来源与排查)处理。
- 系统入口正常但项目规则有差异时，在实际工作目录比对 `orch context` 和 MCP 的 `get_context`，核对项目、来源及固定快照。
