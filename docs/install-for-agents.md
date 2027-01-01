# Agent 安装指引

在用户指定的本机安装。先核实宿主、路径和用户授权，使用可信的本地会话。

1. 用 `orch --version` 和 `orch install --help` 确认当前程序支持全局入口。从源码构建时，按[构建说明](../README.md#立即试用)准备 Node.js 和 pnpm，在仓库根目录依次运行 `pnpm --dir web install --frozen-lockfile`、`pnpm --dir web build` 和 `cargo build --release --locked`，核对 `target/release/orch` 可在宿主的 PATH 中找到。长期使用时选用稳定的可执行文件路径。
2. 执行 `orch install --dry-run`。默认检查 PATH 上的 codex 和 claude，也可指定 `--host codex`、`--host claude` 或两者。说明用户级 MCP 配置、指引区块和 Skill 链接。共享服务默认使用本机端口 18765。需要自定义时将 `ORCH_PORT` 用于安装和诊断，确认宿主支持 HTTP 请求头助手。检查 Codex 的 `~/.codex/config.toml` 和 Claude Code 的 `~/.claude.json` 是否有同名入口。用户只需要系统入口时加 `--without-basic`。在具有对应授权后，用相同选项去掉 `--dry-run` 执行。
3. 使用相同宿主参数执行 `orch doctor`。路径冲突时核对原有来源。指引标记冲突或已修改的系统文件需先与用户确认保留方式。Codex 报告全局覆盖文件时核对实际加载的指引。
4. 在新会话检查两个入口能否发现。用「这次先复现」验证日常入口，用「分析以后是否都先复现，暂时只给建议」验证维护入口。分别核对实际加载的 Skill 与 `orch context` 返回的规则。
5. 默认安装会尝试打开浏览器，缺少桌面时输出本机授权链接。默认用户目录会按环境注册 macOS LaunchAgent、Windows 当前用户计划任务或 Linux systemd 用户服务。新开会话，宿主请求头助手会复用本机 `orch serve` 或按需启动。用 `get_session({"cwd":"/项目的实际绝对路径"})` 检查用户级 MCP 和项目定位。新项目可直接查询用户规则，首次创建目标时登记。同步包内原生 Skill 才需要 `orch init --host codex,claude`。
6. 若 `doctor` 提示旧项目同名入口，核实项目与用户授权后运行 `orch init --host codex,claude --migrate-mcp`。只选择已安装的宿主。重开会话确认 `interactive` 模式。

服务按用户工作库互斥。已有外部管理器时使用 `orch install --service external`，由该管理器负责启停 `orch serve`，修复和升级保留选择。切回自动管理时先停用外部服务，再执行 `orch install --service auto`。手动前台启动可运行 `orch serve`，排查端口占用或启动失败时可查看错误。stdio 调试入口共用用户工作库。遇到旧项目库时，先按[旧项目迁移](../README.md#旧项目迁移)导入数据，再迁移旧 MCP 入口。安装按登记记录迁移用户级旧入口，保留自定义配置冲突供用户决定。请求头助手由宿主执行，不要在聊天或日志中输出其结果。服务和交互终端须使用同一个 Herdr 实例。

## 平台与终端环境

Windows 使用 `target\release\orch.exe`，默认工作目录位于 `%USERPROFILE%\.orchestrator`。Windows 上 Skill 使用目录符号链接，缺少创建权限时尝试 Junction。macOS 和 Linux 使用用户主目录下的 `.orchestrator`。在 WSL 内运行时使用同一 Linux 环境中的宿主和 hc。

终端管理要求能执行 `hc connect`。通过 `hc --version` 和 `hc connect --help` 检查，已联测版本为 0.1.23。PATH 不一致时用 `ORCH_HC` 指定绝对路径，重开宿主会话。通过 `orch doctor` 检查平台能力，使用 `orch live` 核对实际绑定。Linux 和 Windows 支持普通启动，要求强制目录写保护时会报错。

## 选择安装范围

| 需要的能力 | 命令 | 检查方式 |
| --- | --- | --- |
| 在指定宿主提供两个系统入口 | `orch install --host codex,claude` | `orch doctor --host codex,claude` 检查两个宿主。默认检测只看当前 PATH。 |
| 只安装系统入口，跳过首次模板复制 | `orch install --without-basic` | 从用户作用域检查 `orch pack list --user`。已有用户包继续保留。 |
| 在当前项目同步包内原生技能 | `orch init --host codex` | 在新会话检查项目选择、MCP 的 `get_context` 和有效技能。 |
| 已初始化项目的包内技能增删或切换来源 | `orch --as user pack sync` | 在受影响的项目分别检查原生技能链接目标。 |

全局安装使用 `ORCH_HOME` 和当前宿主配置目录。自定义目录时，安装、诊断、升级和解除接入应指向同一组路径。全局操作需要有权的本地会话，托管进程不能代办安装。

## 升级和排查

升级程序后运行 `orch install` 更新系统入口。用 `orch install --repair` 修复入口和登录服务。升级宿主或更换可执行程序位置后，用 `orch doctor` 核对当前终端与运行中后端发现的程序。用 `orch uninstall --host 宿主名` 解除指定宿主接入。解除接入时移除匹配安装记录的 MCP 注册、指引区块和链接。共享系统文件、项目配置、用户 Pack 和工作历史会保留。

- `doctor` 通过但会话未触发时，核对宿主实际加载的全局指引、覆盖文件与可见的 Skill 名称。按[真实宿主场景](discussion-roadmap.md#d01-用户体验与产品形态)区分入口发现和模型行为。
- 跳过模板、删除模板或已有同名用户包后，再次安装会尊重首次选择。需要重新引入 basic 时按[资源包说明](../orchestrator-packs/README.md#规则来源与排查)处理。
- 系统入口正常但项目规则有差异时，在实际工作目录比对 `orch context` 和 MCP 的 `get_context`，核对项目、来源及固定快照。
