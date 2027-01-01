# Orchestrator

面向个人、在单机上协调多个 Agent 的长期工作系统。用户可以从一个模糊的想法开始，也可以带着已有仓库直接提出修复要求。每次工作围绕一个可检查的结果展开，后续参与者能沿历史事实接手。

**Agent 通过用户级 MCP 执行业务，CLI 负责安装、诊断、终端接管与人工干预。** 系统用 SQLite 保存目标、委托、反馈与验收，借助 herdr-core 运行独立终端。用户可以从目标树进入工作现场，Owner 根据反馈继续推进。[系统设计 PRD](docs/orchestrator-prd.md) 定义完整产品。

## 通过 Agent 使用

用户把原始目标交给当前对话的 Agent，由它认领并负责交付。Owner 可以自己完成，也可以把可独立验收的结果委托给直属 Agent。子目标由直接上级复查，根目标由用户验收。Orchestrator 负责记录、启动和投递，目标由对应 Owner 解释和推进。

显式调用 `$orchestrator` 时，Agent 直接按意图操作。自动发现 Skill 时，Agent 优先匹配已有工作，简单需求直接处理。值得长期追踪的新工作先给出建议目标和验收条件，收到确认后再建立。

### 一次修复如何变成长期经验

下面演示安装 [basic](orchestrator-packs/basic/pack.toml) 后的一次对话。用户可以直接说出需求。命令和编号供 Agent 操作及排查时使用。

| 用户原话 | Agent 如何处理 |
| --- | --- |
| 「登录超时后一直转圈，帮我查明原因并修复。」 | 查找相关工作和规则。根据当前信息建议复现条件、修复范围和验证方式，依据用户决定建立或继续目标。 |
| 「这次也测一下断网重连。」 | 判断新增条件对当前交付的影响，核对是否需要变更范围。临时要求留在本次工作。 |
| 「这次修复验收通过。以后这类问题都要测断网重连，先给我建议。」 | 核对当前送审请求并代办验收。再进入维护入口，检查已有方法和历史证据，给出调整建议，等待用户决定长期变更。 |
| 「只加到这个项目的缺陷修复方法里。」 | 检查已有项目覆盖，按授权修改并校验，说明该项目实际选用的版本和适用范围。 |

[系统入口与可编辑经验](docs/orchestrator-prd.md#两个全局入口与可编辑经验)说明哪些做法可以调整。当前版本的根目标操作依赖有权的本地会话，契约改版仍在设计中。手动演练见[手动协作](#手动协作)。

### Agent 查询入口

| 用户要判断的事 | Agent 从哪里看 |
| --- | --- |
| 当前身份与项目 | `get_session` 核对会话模式、项目、目标和能力 |
| 这类工作通常怎么做 | `list_resources` 发现建议方法，`inspect_resources` 比较目录，`read_resource` 按需读取 |
| 哪些规则在生效 | `get_context` 查询 Policy 和 Lint，覆盖范围见[项目规则与目录保护](#项目规则与目录保护) |
| 当前用的哪一版 | `explain_resource` 查看解析来源，`get_goal_resources` 查看选用时的原文 |
| 工作做到哪里 | `get_tree`、`get_goal` 查看交付与证据，`get_runtime` 查询实际终端状态 |

Agent 各自保有会话上下文。接手时以当前代码、配置和实际运行结果判断现状，用项目工作记录核对历史。宿主保存的对话可供参考，缺少信息时重新核实和推理，必要时由用户另立目标。用户可以要求 Agent 将经验整理为候选修改，决定范围后再写入相应资源。[设计决定](docs/orchestrator-prd.md#1-已经作出的取舍)

## 立即试用

从项目根目录构建 Rust 单程序。源码构建使用 Rust、Node.js 24 和 pnpm 10。前端产物编译进可执行文件，最终用户可直接运行。演示使用内存数据库和模拟参与者。

```sh
pnpm --dir web install --frozen-lockfile
pnpm --dir web build
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
orch demo
orch -h
```

Windows 用户可在 PowerShell 中构建并运行。

```powershell
pnpm --dir web install --frozen-lockfile
pnpm --dir web build
cargo build --release --locked
$env:Path = "$PWD\target\release;$env:Path"
orch demo
orch host list
```

macOS、Linux 生成 `target/release/orch`，Windows 生成 `target\release\orch.exe`。程序内嵌 SQLite。可单独运行，也可以导入[独立基础包](orchestrator-packs/README.md)。终端功能需要支持 `hc connect` 的本机 Herdr CLI，模型运行需要对应宿主。

| 能力 | macOS | Linux | Windows |
| --- | --- | --- | --- |
| Skill 目录链接 | 符号链接 | 符号链接 | 目录符号链接，缺少权限时尝试 Junction |
| 工作区权限 | 目录 0700、文件 0600 | 目录 0700、文件 0600 | 私有目录 DACL，子文件继承 |
| 用户登录服务 | LaunchAgent | systemd --user | 当前用户计划任务 |
| 打开页面和目录 | open | xdg-open | ShellExecuteW |
| Lint 强制写保护 | 需要 sandbox-exec | 拒绝启用及受保护启动 | 拒绝启用及受保护启动 |

三平台原生 CI 覆盖默认测试。真实 Herdr 联测需要本机安装 `hc`，可用 `cargo test --locked -- --include-ignored` 执行。

### 全局安装与升级

可以直接让 Agent 阅读[安装指引](docs/install-for-agents.md)办理安装。以下命令假定 `orch` 已在 PATH 中。

```sh
orch install --dry-run
orch install
orch doctor
```

默认用户目录安装时，系统支持用户服务就注册登录启动，并在异常退出后尝试恢复。首次安装会打开追踪页并授权当前浏览器。缺少桌面时输出本机授权链接，追踪页可复制工作区路径。缺少用户服务管理器或使用自定义 `ORCH_HOME` 时，由 MCP 请求头助手或 `orch track` 按需启动。可用 `orch install --dry-run` 预览变更。

自行托管时执行 `orch install --service external`，由外部管理器以同一用户运行前台命令 `orch serve`，设置相同的 `ORCH_HOME` 和 `ORCH_PORT`。MCP 与追踪页面只连接现有实例，启停和重启交给外部管理器。升级和修复保留此选择。需要切回内置管理时，先停止外部服务，再执行 `orch install --service auto`。

默认检测 PATH 中的 Codex 和 Claude Code，也可指定 `--host codex,claude`。安装程序将两个内置入口写入用户工作目录的 `skills/`，链接到 Codex 的 `~/.agents/skills/` 和 Claude Code 的 `~/.claude/skills/`。全局指引只维护 `~/.codex/AGENTS.md` 与 `~/.claude/CLAUDE.md` 中带 orchestrator 标记的区块。安装同时向 Codex 的 `~/.codex/config.toml` 和 Claude Code 的 `~/.claude.json` 按所选宿主注册共享 HTTP MCP 地址和请求头助手。支持自定义 CODEX_HOME 和 CLAUDE_CONFIG_DIR。重开会话后通过自然语言使用。

- 「这次先复现再修」由 [orchestrator](skills/orchestrator/SKILL.md) 消费当前经验。「以后修复都先复现」触发 [orchestrator-pack](skills/orchestrator-pack/SKILL.md) 维护长期经验。
- 首次安装默认复制一份可编辑的 [basic](orchestrator-packs/basic/pack.toml)，可用 `--without-basic` 跳过并记住选择。已有同名用户包优先。首次提供模板后，用户删除或修改的内容在升级时保留。
- 升级程序后重跑 `orch install`。仅修复系统入口用 `orch install --repair`。遇到本地改动或同名冲突时检查报告的路径。`orch uninstall --host codex` 解除该宿主的托管 MCP、链接和指引，共享源文件及用户工作库保留。
- `orch doctor` 报告平台、模型宿主、hc 版本与 connect 子命令、目录保护和安装锁，并核对全局文件、链接和指引。在宿主新会话中调用 `get_session` 确认实际连接和项目。项目外的 `orch context` 仅返回用户行为规则，项目路径限制在登记后解析。

### 用户工作库与项目选择

每个用户目录共用一个 SQLite 工作库，默认为 `~/.orchestrator/orchestrator.sqlite3`。CLI、MCP 和后台投递共用该库，SQLite 附属文件和操作锁随库保存。可用绝对路径 `ORCH_HOME` 更换整个用户目录。`--db` 和 `ORCH_DB` 仅校验当前用户库路径，指向其他文件时会报错。项目按规范化根路径登记，各自从 G1 开始，独立保存事件、消息、终端绑定、规则快照和工作区记录。Agent 的运行目录保存在对应项目内。

```sh
orch project add . --name app
orch project list
orch status
orch status --all
orch --project app tree
```

`--project` 放在子命令前，可填数字编号、项目名或根路径。重名时使用编号或路径。未指定时先采用继承的 `ORCH_PROJECT_ID`，再从当前目录向上查找最近的已登记项目。`init` 使用当前目录登记项目。首次 `new` 或项目级 `pack add` 在没有所属项目时也会登记当前目录。嵌套项目可以先执行 `project add .`。在项目外仍可浏览用户级资源。

### 旧项目迁移

先结束旧库上的写入和托管会话，在原项目根目录使用新构建的 `orch`。如果当前会话设置了指向旧库的 `ORCH_DB`，请在没有该变量的会话中执行以下命令。

```sh
orch project import
orch project list
orch status
```

默认从 `.orchestrator/work.sqlite3` 导入，也可用 `orch project import <旧库路径>` 指定源文件。导入会重放事件、保留原编号、登记、快照、工作区记录和源库，按已有宿主登记同步原生 Skill。已有目标、重复导入、待确认启动、项目根目录不符或 Skill 冲突会导致导入回滚。

导入后运行 `orch doctor` 检查旧项目 MCP 入口。若有同名入口，按下节说明单独迁移，再重启宿主会话。

### 项目初始化与原生 Skill

用户级 MCP 安装一次即可在新项目使用。需要显式登记项目或同步包内原生 Skill 时才使用 `init`。也可以选择在本仓库登记外部来源，替代首次安装时的模板。

```sh
# 可选，仅在尚无同名用户包时执行
# orch --as user pack add --user ./orchestrator-packs/basic
orch init --host codex,claude
orch pack list
orch role list
orch playbook outline basic/bug-fix
orch playbook node basic/bug-fix 复现
```

`orch init` 仅登记当前目录。指定 `--host codex,claude` 还会登记宿主并同步原生 Skill，分别使用 `.agents/skills/` 与 `.claude/skills/`。所有项目通过用户级入口连接。

升级后先运行 `orch install` 和 `orch doctor`。旧项目可能有同名 `.codex/config.toml` 或 `.mcp.json` 入口。核对后在项目根执行 `orch init --host codex,claude --migrate-mcp`，只指定已完成用户级安装的宿主。迁移仅移除当前程序生成且指向本项目的旧入口，识别用户库加项目编号、已导入的旧库绝对路径两种形式；遇到自定义配置时报告冲突并回滚。重启宿主后核对 `get_session`。

新开会话时按宿主提示确认项目信任和服务启用。Skill 目录通过软链接关联整个 `skills/<名称>/`，脚本和参考资料随目录一起提供。宿主负责发现及执行。用户级 basic 通过清单默认启用五条 Policy，样本目录保护 Lint 需单独启用。

- `orch pack add ./my-pack` 登记目录、校验文档并启用。独立 CLI 可直接执行，已指定身份时由 user 管理。托管 Agent 无权修改登记。
- Role、Playbook、Strategy 编辑后下次查询直接读取文件，MCP 按需在内存缓存解析结果。已认领角色、已选方法和策略的原文保存在工作记录中，恢复时可用 `get_goal_resources` 读取。
- `orch pack diff my-pack` 对比上次登记或刷新时的指纹。新增或删除 Skill 后执行 `orch --as user pack refresh my-pack` 校验资源并同步链接。修改原生 Skill 的内容后按宿主需要重新加载。
- `orch --as user pack disable my-pack` 停用当前项目的来源并重新计算链接，`enable` 恢复，`remove` 解除登记。用户级包管理在命令中加 `--user`。用户自行替换的链接和 Pack 源文件保留。
- 导入后继续支持已有工作快照和历史版本的 CLI `--revision` 查询。新登记的包只存目录、清单与内容指纹。请保留源目录。

### Pack 逐资源覆盖

自动发现 `~/.orchestrator/packs/<目录>/pack.toml` 与 `<项目>/.orchestrator/packs/<目录>/pack.toml`。包名来自清单。也可通过 `pack add --user <路径>` 或 `pack add --project <路径>` 登记外部目录。`pack list` 展示两层来源，`--user` 与 `--project` 放在 Pack 子命令后时筛选管理范围。登记到同一层的同名包只能有一个来源。

按 **包名、资源类型、资源名** 选择完整定义，项目优先。例如项目 basic 只提供 `playbooks/bug-fix.md`，就只替换这一项，`roles/engineer.md`、其他方法、Policy、Lint 和 Skill 继续从用户 basic 读取。删除项目覆盖文件后下次读取自动回退。`user:` 和 `project:` 指定精确来源，找不到该项时返回错误。项目同名文件内容为空或读取失败时会报错，便于发现损坏的覆盖。已选用的角色、方法和策略保留当时的来源、版本、哈希和全文。

```sh
orch playbook explain basic/bug-fix
orch playbook show user:basic/bug-fix
orch --as user playbook customize basic/bug-fix
# 编辑项目版本，再检查差异
orch playbook show project:basic/bug-fix
orch playbook diff basic/bug-fix
orch --as user playbook promote basic/bug-fix --expected "替换为 diff 中的用户版哈希"
```

`customize` 只复制所选方法。`promote` 写入用户包，已有定义时须提供 `diff` 输出的用户版哈希，新增方法可省略 `--expected`。提升前检查同包资源引用在用户层可用。提升后保留项目文件，当前项目仍优先读它。要让项目继续跟随用户版本，核对差异后移走该覆盖文件。`customize`、`diff` 和 `promote` 这组单项操作目前只提供给 Playbook。登记外部目录时，编辑目标就是该目录中的文件。

原生 Skill 以整个技能目录为单位覆盖。用户层变动、手工增删目录或修改筛选配置后，在需要更新的已初始化项目中执行 `orch --as user pack sync`。若不同包争用同一个宿主技能名，同步会报告冲突。自动发现目录解除登记后仍可被扫描，停用请使用 `disable`。

### 参与工作区与宿主适配

在项目根目录运行 `orch host list` 查看内置适配器、可执行文件和支持的配置。用 `orch host inspect codex` 或 `orch host inspect claude` 查询本机版本。Console 是内置练习终端。

每次托管启动都会分配独立的运行目录。一次认领对应同一个参与工作区。默认从项目根目录启动，沿用现有项目配置和开发命令。工作区位于所选项目根目录下。

以下示例假设已导入 basic，项目从 G1 开始。

```sh
orch --as user new A '调查同步协议的兼容性' '给出可核实的版本依据' --slug 同步调查
orch --as user launch 1 console --role basic/researcher
orch workspace list
orch workspace show 1
orch workspace path 1
orch workspace open 1
```

`new` 和 `delegate` 都支持可选的 `--slug`。未指定时从标题提取，保留中英文和数字，分隔符统一成短横线，按 UTF-8 字节边界截断。工作区在首次托管启动时创建。每次重启或切换宿主新增一个运行目录，沿用原角色快照和 scratch。

```text
.orchestrator/
├── project.toml
├── packs/
└── workspaces/
    └── g001-researcher-同步调查-e01/
        ├── workspace.toml
        ├── scratch/
        └── runs/
            ├── r01-console/
            ├── r02-codex/
            └── r03-claude/
```

平铺目录名包含目标编号、角色简称、工作短名称和参与序号。参与从认领事件关联，工作区及运行序号由 SQLite 在启动预留事务中分配。绑定已有终端时记录外部路径。可以用 `workspace show` 读取各次启动的配置、路径、终端和运行状态。Core 无法核实时会显示 `unknown`。

#### 选择模型和工作目录

用户默认值在 `~/.orchestrator/config.toml`，项目覆盖在 `.orchestrator/project.toml`。`defaults` 逐字段选择，项目同名 profile 整项替换用户定义。启动时可显式指定宿主和 `--profile`，省略宿主时优先采用所选 profile 的 host，再使用 defaults.host。以下配置支持 `orch --as user launch 1`。

以下配置名由项目定义，`model` 可填写本机宿主支持的模型，省略时使用宿主默认值。

```toml
[defaults]
profile = "research"

[profiles.research]
host = "codex"
mode = "workspace"
access = "read-only"
reasoning_effort = "high"
# model = "填写可用模型"

[profiles.review]
host = "claude"
mode = "workspace"
reasoning_effort = "medium"
```

原终端退出后，执行 `orch --as user launch 1 codex --profile research`。下次可用 `orch --as user launch 1 claude --profile review`。显式 `--profile` 优先。显式指定宿主时会跳过不匹配的默认 profile，显式启动 `console` 时也会跳过默认 profile。未知配置、宿主不匹配或无法表达的权限会在启动前报错。模型与推理强度组合最终由对应宿主验证。

MCP 的 `launch_agent` 可以直接指定本次启动的模型和推理强度。下面的示例使用子目标 2，调用时按本机宿主支持的模型和项目可用角色填写。

```json
{
  "target": 2,
  "host": "codex",
  "model": "cpa/gpt-6.3-astra",
  "reasoning_effort": "high",
  "role": "basic/engineer"
}
```

`model` 和 `reasoning_effort` 均可单独指定。每项优先使用调用参数，其次采用所选 profile 的值，最后由宿主决定。角色可省略。原终端退出后用 `launch_agent({"target":2,"restart":true})` 恢复，程序沿用显式参数并核对其余生效配置。需要改用其他模型时，按新配置发起一次普通启动。

| 模式 | Codex | Claude Code |
| --- | --- | --- |
| `project`（默认） | 项目目录启动，通过首条消息传入角色和规则 | 已初始化时通过附加指令文件加载，其他情况使用首条消息 |
| `workspace` | 从运行目录读取 `AGENTS.md`、`.codex/config.toml`、`.agents/skills/` | 从运行目录读取 `CLAUDE.md`、`.claude/settings.json`、`.mcp.json`、`.claude/skills/` |

两个模型宿主均生成专属指令、MCP 配置及已由该宿主管理的 Skill 链接。修改 Skill 源目录会影响链接内容。Playbook 继续通过 MCP 按需发现。宿主实际加载受本机版本、项目发现和信任设置影响。

Codex 的 `access` 支持 `read-only` 和 `workspace-write`。专属目录模式下只有显式指定 `workspace-write` 才会将项目作为额外可写目录。Claude 的专属目录模式通过 `--add-dir` 提供项目访问，权限由 Claude 自己的配置管理。项目和运行目录共享本机文件系统，目录分离用于组织配置。强制写入限制见下节。

托管模型进程可通过 `ORCH_DB`、`ORCH_PROJECT_ID` 确认工作库及项目编号，通过 `ORCH_PROJECT`、`ORCH_WORKSPACE`、`ORCH_RUN`、`ORCH_SCRATCH` 定位路径。启动凭据只在受托进程启动时注入，工作区配置中只引用环境变量名。

#### 清理

使用 `orch workspace gc --dry-run` 预览，或用 `orch --as user workspace gc --target 1` 清理指定目标。实际清理要求目标已验收、没有启动预留、可核实各次托管终端已经退出或移除。检查发现额外文件、修改过的配置、非空 scratch 或异常链接时会保留目录并说明原因。清理只移除核对过的托管文件、链接和空目录。外部绑定目录、原始 Skill、工作事件和运行元数据由各自的所有者保留。

### 项目规则与目录保护

以下片段适合放入项目的 `.orchestrator/project.toml`，示例 Lint 要求该项目存在 `tests/fixtures`。放入用户配置的 Lint 会应用到每个项目，需确保各项目都具备相应目录。`packs.disabled` 隐藏指定用户包，项目同名定义仍可用。`policies.enabled` 按当前有效资源解析，项目可用 `policies.disabled` 排除用户默认项。两层 `lints.enabled` 叠加，用户层限制固定从用户包解析，适用于每个项目的根目录。配置文件启用项在读取上下文时解析，CLI 明确固定的同引用 Policy 快照优先。`policy disable`、`lint disable` 只移除 CLI 固定的快照。若规则还来自包清单或用户、项目配置，按[规则来源与排查](orchestrator-packs/README.md#规则来源与排查)调整，再用 `orch context` 核对。

```toml
[packs]
disabled = ["optional"]

[policies]
disabled = ["basic/decision"]

[lints]
enabled = ["basic/fixtures"]
```

导入 basic 后，用 `list` 查看候选，`show` 查看磁盘上的当前定义。只有以 user 身份执行 `enable` 才会在本项目固定规则快照。编辑源文件后再次执行 `enable` 更新快照。可以用 `active` 核对已启用的原文，用 `orch context` 或 MCP `get_context` 查两类配置及版本。移除固定快照时执行 `orch --as user policy disable basic/verification` 或相应的 `lint disable`。移除后可能重新读到默认规则。停用或移除包前，核对固定快照和配置对该包的引用。

```sh
orch policy list
orch policy show basic/verification
orch --as user policy enable basic/verification
orch policy active
orch context
```

**Policy** 由 Agent 阅读。托管模型启动时收到正文，手动会话可在认领和恢复回执中查看。项目配置更新后，新启动的进程加载新快照。运行中的会话可查询最新配置。

**Lint** 首版支持 macOS 目录写保护。下面的示例要求当前项目根目录存在真实目录 `tests/fixtures`，用读取目录验证受限命令的正常路径。

```sh
orch lint show basic/fixtures
orch --as user lint enable basic/fixtures
orch lint active
orch lint run -- /bin/ls tests/fixtures
```

- 启用时固定项目根目录，受保护路径必须是其中已存在的真实目录。路径越界、目录丢失、受保护路径含软链接或平台缺少 `/usr/bin/sandbox-exec` 时拒绝启用或启动。更新失败保留此前的快照。
- `lint run` 和新启动的 `launch codex`、`launch claude` 使用系统路径限制，作用于本次启动的进程及继承限制的子进程。拒绝写入时由系统返回权限错误，启动提示或 `lint active` 列出规则 ID 和受保护路径。运行中的限制随进程结束而失效。
- 既有窗口的 `bind`、手动会话、console 和独立外部服务不自动获得这层保护。工作库记录的是当前项目选择，实际覆盖取决于启动入口。此能力只限制指定目录的文件写入，适用于可信本机协作。

### 通过 MCP 按需读取 Pack

宿主只需连接一个服务。手动运行可用 `orch --project /absolute/project --as A mcp`。资源工具返回 Markdown。可直接读取已知 ID，也可比较后再选择。

```text
list_resources({"kind":"playbook"})
inspect_resources({"kind":"playbook","ids":["basic/bug-fix","basic/investigation"]})
read_resource({"kind":"playbook","id":"basic/bug-fix","section":"复现"})
```

`kind` 支持 `role`、`playbook`、`strategy` 和 `policy`。渐进式披露由 Agent 调用工具触发。启动指引提示按需发现方法，`list_resources` 返回逐项覆盖后的 ID、来源和摘要，缺少摘要时使用标题。`inspect_resources` 提供章节目录，`read_resource` 按需载入内容。概览保留传入顺序，正文可按章节标题或从 1 开始的编号字符串截取。省略 `section` 时提供全文。Skill 由宿主原生入口使用。

### 编写项目级 Playbook

在已登记项目中，`get_session` 的 `capabilities.write_playbook` 为真时，Agent 可按需创建或修改项目方法。传入 `包名/方法名` 和完整 Markdown。一级标题为方法名，二级标题为节点。可用 YAML 头部的 `description` 提供摘要。

```text
write_playbook({"id":"engineering/migration","content":"# 数据迁移\n\n## 验证\n核对迁移前后的记录数。","operation_id":"write-01"})
read_resource({"kind":"playbook","id":"engineering/migration","section":"验证"})
use_playbook({"id":"engineering/migration","reason":"核对历史数据兼容性","operation_id":"use-01"})
```

缺少项目包时自动在 `.orchestrator/packs/` 下创建。已有项目包须位于当前项目目录内。仅有同名用户方法时，写入会创建项目覆盖。更新前用 `read_resource` 读取原文，再提交完整正文。写入回执包含 `id`、`source`、`action`（`created` 或 `updated`）、`title` 和 `sections`。新正文立即可查。已认领目标的 Owner 决定采用新版时，再次调用 `use_playbook` 更新快照。

### 使用 MCP 推进工作

每个 `ORCH_HOME` 运行一个用户级后端。Codex、Claude Code 的请求头助手和 `orch track` 都能按需启动或复用它。一个进程在本机分别监听 Streamable HTTP MCP 和只读 Web。MCP 默认地址为 `127.0.0.1:18765/mcp`，自定义端口时请在安装和启动时设置相同的 `ORCH_PORT`。手动调试可用 `orch mcp` 的 stdio 入口访问同一用户库。

| 命令 | 用途 |
| --- | --- |
| `orch serve` | 前台运行两个入口。可用 `--web-port 18800` 指定 Web 端口 |
| `orch serve status` | 查看管理方式、实际启动来源、后端发现的程序和监听端口 |
| `orch serve stop` | 停止接收新请求，等待在途请求结束。下次调用可按需启动 |
| `orch serve restart` | 按原管理方式重启登录服务或按需启动的实例，默认沿用当前端口。可用 `--web-port` 更换 Web 端口 |

HTTP 交互会话在 `get_session` 中传入绝对工作目录 `cwd`，绑定后可省略项目编号 `project`。服务按请求核对已绑定的项目和承担者。用户凭据由宿主读取，托管进程由启动器注入独立的参与凭据。服务重启或宿主重新获取请求头时，交互会话重新核对项目和身份，按需恢复已有工作。

`get_session` 可用 `include: ["context", "hosts"]` 一次核对项目、身份、规则、默认策略和可用宿主。未登记会话可浏览用户资源，查询本身不会登记项目。确认需要追踪工作后，若工作目录就是项目根，首次创建目标会自动登记。若工作目录与期望不符，先调用 `register_project` 指定绝对根路径。已绑定的会话固定项目，换项目请另开会话。

| 模式 | 权限和用途 |
| --- | --- |
| `interactive` | 用户级注册的可信交互会话。用户通过对话决定创建、反馈、暂停或验收。首次认领或恢复后绑定一名承担者，按目标关系处理计划、委托、送审和子目标复查。 |
| `managed` | 启动进程传入 Ticket 并核对工作库、目标及终端。HTTP 由宿主携带参与凭据，stdio 使用 `--managed`，缺失或失效凭据时拒绝操作。 |
| `fixed` | 手动指定 `--as` 或 `ORCH_ACTOR` 的固定身份，沿用原权限。 |
| `read_only` | 直接运行 `orch mcp` 且未提供身份。可信本机操作员可查询项目完整工作记录，终端读取与写入需有身份。 |

`--interactive` 是可信启动选项。服务按工具和目标关系判定执行身份，用户是否明确同意由交互宿主核实。认领后查询默认沿用承担者视图。可信用户明确要求查看项目全貌或代办运行操作时，可以在支持的工具上传 `as_user: true`，仅对该次请求生效。固定 Agent 和托管身份会被拒绝。Agent 业务优先使用 MCP，原有业务 CLI 命令保留兼容，下面的 Shell 示例可用于人工演练。

```text
get_session({"cwd":"/Users/example/app","include":["context","hosts"]})
create_goal({"owner":"A","title":"调查登录超时","check":"给出复现条件和证据","claim":{"session":"当前会话"},"operation_id":"login-1"})
```

普通交互会话显式传 `claim` 时，项目登记、规则检查、目标创建与认领在同一事务中完成。可在 `claim` 内指定角色资源 `role`。任一步失败会回滚本次登记。省略 `claim` 时等待负责人认领。在 hc 终端内采用分步认领以关联现场。

已获准委托并启动时，可以按以下示例分别指定交付要求和启动配置。示例编号以实际回执为准。

```text
delegate({"owner":"B","title":"复现超时","why":"独立核对网络条件","check":"提供最小样例","launch":{"host":"codex","reasoning_effort":"high"},"operation_id":"repro-1"})
```

省略 `launch` 只建立委托。提供时支持 `host`、`profile`、`role`、`model` 和 `reasoning_effort`。程序先提交子目标和待核实回执，再启动 Herdr。已创建子目标但启动受阻时返回 `status: "partial"` 和该子目标的 `target`。复用同一操作编号只读取回执，启动仍在处理或进程中断时可得到待核实状态。先查该子目标，获准后用 `launch_agent` 单独补启动。

Owner 也可在 `write_playbook` 中附带 `"use":{"target":1,"reason":"按本次约定验证"}`，保存项目文件并选用。选用失败时回滚本次文件改动。成功回执包含选用记录 `selection`。

A 可以通过 `claim_goal` 认领，传入会话说明 `session` 和可选 `role`。在 hc 终端内 MCP 会尝试自动绑定现场。托管会话启动后已经认领，自动继承身份、目标和绑定凭据。对自己的操作可省略 `target`，对子目标操作使用实际编号。根目标由用户创建和验收。

| 工具 | 功能 |
| --- | --- |
| `get_session`、`list_projects`、`register_project` | 查询会话，按权限查看项目或登记根目录 |
| `restore_participation` | 在可信交互连接上重新关联已有参与，核对目标、最近参与事件及终端绑定 |
| `open_goal`、`bind_terminal`、`recover_launch` | 接续已有目标，绑定现有终端，核实未确认启动 |
| `notify_agent`、`read_terminal` | 投递提醒，按权限核对终端最近 50 行 |
| `list_packs`、`get_pack`、`explain_resource` | 查看包、资源位置和覆盖关系 |
| `diff_playbook`、`manage_pack`、`maintain_playbook` | 只读比较方法，按用户决定管理包、定制或推广单项方法 |
| `validate_pack`、`diff_pack`、`refresh_pack`、`sync_skills` | 校验与同步，修改用户层显式传 `user: true` |
| `get_tree`、`get_goal`、`get_history`、`get_goal_resources` | 按身份读取目标树、工作现场、历史、固定快照 |
| `get_context` | 当前项目的默认策略、Policy、Lint 和适用路径 |
| `analyze_work` | 已认领的 Owner 按需记录范围、工作项、依赖和独立验证机会，返回目标策略快照。用 `get_history` 查阅分析明细 |
| `use_strategy` | 已认领的 Owner 按用户决定选用、切换或清除本目标的策略，记录理由 |
| `list_resources`、`inspect_resources`、`read_resource` | 按需发现、比较和读取 Role、Playbook、Strategy、Policy |
| `write_playbook` | 在当前项目目录内创建或替换项目级 Playbook 全文 |
| `get_runtime` | 批量读取指定目标和直属子目标的 Herdr 运行状态 |
| `list_hosts`、`get_workspace` | 查询适配器能力、本人目标的工作区与历次运行 |
| `create_goal`、`delegate` 的 `slug`，`launch_agent` 的 `profile`、`model`、`reasoning_effort` | 可选工作短名称、运行配置、模型和推理强度 |
| `create_goal`、`claim_goal`、`resume` | 用户指定目标、承担者认领和恢复 |
| `pause_goal`、`continue_goal`、`close_goal`、`replace_goal` | 用户控制工作，指定 `target`。继续时可传 `owner_only`，关闭需 `reason`，替代另需 `owner`、`title`、`check` |
| `use_playbook`、`stop_playbook`、`update_plan` | 选用方法、记录计划 |
| `delegate`、`launch_agent`、`send_message` | 委托、启动或恢复终端、上下级通信 |
| `feedback`、`reply` | 用户反馈并提醒负责人，负责人答复。验收通过时关闭剩余待答复项，历史保留原文 |
| `submit`、`review_goal` | 送审和逐级复查，送审与退回自动提醒 |

### 重连、分页与写入重试

用户要求接续时调用 `open_goal({"target":12})`。省略目标编号时依次检查当前会话目标、已核实的终端和唯一可接续目标。多个候选用 `get_tree` 核对。只读查询用 `get_goal`，按需附加 `runtime`、`resources`、`workspace` 或 `history`（最近 30 条）。

`open_goal` 核实手动参与与终端绑定，符合条件时恢复原身份。可传 `participation_id` 检查原记录是否过期。交互会话打开可推进目标时将它设为当前目标。返回 `ready` 可继续，`action_required` 需核对后续动作，`decision_required` 需核对用户决定，`in_review` 等待复查，`blocked` 表示现场受阻，`ended` 表示目标已结束。解除暂停、启动终端和验收分别办理。

`continuation` 提供接续建议。恢复参与需核对已有参与编号。经用户授权后，可用 `launch_agent({"target":12,"restart":true})` 检查原绑定及配置并恢复已退出的托管终端。收到 `LAUNCH_PENDING` 时先核实启动结果。目标已送审时保留验收请求。

`get_session` 返回连接主体 `principal`、承担者 `participant`、默认读取身份 `read_as`、可见范围 `read_scope` 和可认领的承担者 `claim_owner`。能力标志描述入口条件，每次操作还要检查目标关系和状态。服务重启或交互凭据更新后，先核对项目，可用 `open_goal` 接续，或使用上次的 `target` 和 `participation_id` 调用 `restore_participation`。该编号取自最近一次认领或恢复事件，原参与者及终端绑定必须匹配。开启新的业务会话仍使用 `resume`。

`get_history` 可传 `limit`（1 到 500）和 `after`（上一页返回的 `next_after`）。`next_after` 为空时本轮已读完。省略分页参数时保留原有完整历史。

下列工具支持在顶层传入可选的 `operation_id`（非空，最长 128 字节）。每次业务意图生成新编号，重试时沿用原编号、参数、项目和有效身份。多目标会话显式指定目标或消息来源。

- 建立与委托用 `create_goal`、`delegate`。
- 计划、策略与方法用 `update_plan`、`use_strategy`、`write_playbook`、`use_playbook`、`stop_playbook`。
- 沟通与复查用 `feedback`、`reply`、`submit`、`review_goal`、`send_message`、`notify_agent`。

同一编号与请求返回首次提交的结果。首次建目标的回执包含当时的规则，查询当前规则用 `get_context`。回放回执只返回原结果，重连后的身份恢复需要单独核对。编号冲突返回 `OPERATION_CONFLICT`。省略编号的每次调用按独立意图处理。消息去重范围为数据库入队。终端启动回执丢失时使用 `recover_launch`。

关键操作回执按需附带 `next_actions` 和 `blockers`。建议中 `arguments` 是已知参数，`required` 列出仍需补齐的字段，`requires_authorization` 提示核对授权。已有明确授权时沿用该决定。

`submit` 返回 `request`、`reviewer`、结果和证据。复查后用 `review_goal({"target":2,"request":87,"decision":"reject","reason":"缺少断网复测结果"})` 退回，通过时用 `decision: "accept"`。根目标由用户决定。旧调用 `start_goal`、`accept`、`reject` 继续兼容，`tools/list` 只展示合并后的入口。

工具业务错误保留文字说明，`structuredContent` 提供 `code`、`message`、`retryable` 和可选的 `recovery_tool`。例如，复查请求失效时根据 `REVIEW_REQUEST_STALE` 重新调用 `get_goal` 核对当前请求。

### 组合和停用工作方法

```sh
orch --as A use 1 basic/bug-fix '复现旧版本异常'
orch --as A use 1 basic/investigation '调查历史格式'
orch --as A stop 1 basic/investigation '格式已核实'
```

### 可选的工作策略

即使没有安装 Pack，Owner 也会根据实际目标考虑如何规划、协作和验证。需要表达特定偏好时，可在 Pack 的 `strategies/名称.md` 中写明何时优先并行调查、怎样权衡交接成本与独立验证。例如，安装 basic 后，可在用户 `ORCH_HOME/config.toml` 或项目 `.orchestrator/project.toml` 中设置默认策略。

```toml
[strategy]
default = "basic/balanced"
```

新根目标优先采用项目设置，其次采用用户设置。项目可在 `[strategy]` 下写 `enabled = false` 关闭默认策略。未配置或关闭时，`strategy` 为 `null`。默认策略缺失、已停用或正文无效时，`get_context` 和创建回执会返回 `strategy_warning`，目标可继续按无策略推进。

MCP 的 `list_resources`、`inspect_resources`、`read_resource` 和 `explain_resource` 支持 `kind: "strategy"`。`get_context` 返回当前默认策略，认领回执和 `get_goal_resources` 返回目标实际选用的快照。旧目标沿用原有快照，缺少快照时按无策略处理。新子目标继承委托时父目标的选择，包括无策略的情况。

Owner 按用户决定调用 `use_strategy({"id":"basic/balanced","reason":"兼顾交付时间和独立验证","operation_id":"pick-balanced-1"})` 选用策略，或调用 `use_strategy({"action":"clear","reason":"按本次任务现场判断","operation_id":"clear-1"})` 清除本目标的策略。选用无效资源会返回错误并保留原选择。启动权限仍由实际授权决定。

例如「增加 Windows 支持」可能同时涉及安装、权限和终端恢复。初步探索后或范围扩大时，Owner 可用 `analyze_work` 记录可分别检查的成果，依据实际依赖、授权和可选策略决定自行推进、分阶段处理或委托。分析是可选的历史记录。确定计划用 `update_plan`，实际委托用 `delegate`。日常问答、进度查询和明确的小改动通常可跳过分析。

`use` 和 MCP `use_playbook` 可同时选用多个方法。重复选用同一 ID 时更新该方法的快照和理由。用 `stop` 或 `stop_playbook` 停用指定 ID。停用后历史仍可查。MCP 的 `playbooks` 依选用顺序返回当前方法，兼容字段 `playbook` 返回最近选用且仍有效的一项。旧事件按当时的单方法语义重放。读取方法、跳过建议步骤均不改变验收条件。

### 驱动边界

同一个 `orch` 处理用户命令和受托工作进程。每次命令按需运行，herdr-core 维持终端。

| 变化 | 负责的代码 | 核心约束 |
| --- | --- | --- |
| 全局入口 | [安装与诊断](src/install.rs)、[文件变更与回滚](src/changes.rs) | 分发系统 Skill、维护宿主指引及链接，首次按选择提供用户模板。用户 MCP 由全局安装维护，项目初始化负责包内 Skill |
| 项目与存储 | [项目选择](src/project.rs)、[数据库隔离](src/store/scoped.rs) | 每个连接绑定一个作用域，跨项目总览由用户入口汇总 |
| 资源优先级 | [解析器](src/pack/resolver.rs)、[方法编辑](src/pack/edit.rs) | 查询按资源选来源，定制和提升由用户显式发起 |
| 运行配置 | [配置层](src/config.rs)、[宿主选择](src/host.rs) | 合并默认偏好，核对指定宿主、模型和权限能力 |
| 资源定义 | [pack.rs](src/pack.rs) | 管理本地包，调用[编译器](src/pack/compiler.rs)校验文档和关联，通过[宿主适配](src/pack/hosts.rs)管理原生技能链接 |
| 资源协议 | [协议类型](src/pack/protocol.rs)、[目录查询](src/pack/service.rs)、[上下文](src/pack/context.rs) | CLI 和 MCP 共用资源发现、引用解析和上下文组装，维护入口单独核验用户身份 |
| 共享操作与查询 | [workflow.rs](src/workflow.rs)、[query.rs](src/query.rs) | 跨入口复用工作变更与查询范围 |
| 项目规则 | [context.rs](src/context.rs)、[项目快照](src/store/rules.rs) | 按项目启用，管理规则原文、版本和适用根目录 |
| 宿主适配 | [注册与启动计划](src/host.rs)、[Codex](src/host/codex.rs)、[Claude](src/host/claude.rs)、[Console](src/host/console.rs) | 将本次上下文映射为参数和原生文件。运行时由 [Lint](src/lint.rs) 施加目录写入限制 |
| 参与工作区 | [布局](src/workspace/mod.rs)、[文件管理](src/workspace/files.rs)、[持久化](src/store/workspace.rs) | 按参与分配目录，按启动固定配置，核实目录归属后清理 |
| 工作规则 | [目标](src/work.rs)、[事实](src/work/fact.rs)、[操作校验](src/work/rules.rs) | 从目标、身份和事实判断能否操作，独立于 SQL 和进程 |
| 本地事务 | [工作库](src/store.rs)、[事件与投影](src/store/events.rs) | 追加事实与更新当前视图同事务提交。兼容旧 events 表，按增量补齐当前视图 |
| 会话协调 | [runtime.rs](src/runtime.rs) | 先登记唯一启动请求，释放写锁后创建终端，再核对凭据并确认绑定。工作进程核对绑定后认领或恢复 |
| 消息投递 | [delivery.rs](src/delivery.rs) | 消息按目标暂存，监听终端空闲事件，恢复绑定后补发 |
| 本地通信 | [rpc.rs](src/herdr/rpc.rs)、[连接池](src/herdr/pool.rs) | hc connect、JSON-RPC 握手、响应校验与事件订阅 |
| 终端交互 | [herdr.rs](src/herdr.rs) | 以 hc 实例、终端地址、创建时间及托管标签核实现场 |
| 用户级后端 | [服务入口](src/service.rs)、[实例管理](src/service/instance.rs)、[登录服务](src/service/manager.rs) | 统一启动、发现和停止两个监听器，MCP 与 Web 分别鉴权和限制并发 |
| 可视化追踪 | [Web 服务](src/track.rs)、[浏览器界面](web/src/App.tsx) | 按项目读取一致的业务快照，释放数据库事务后批量观察终端。 |
| 运行观察 | [状态解析](src/herdr/observation.rs)、[终端展示](src/live.rs) | Herdr 提供宿主报告，查询模块按身份裁剪，CLI 和 MCP 共用状态语义 |
| 命令入口 | [main.rs](src/main.rs) | 解析命令、显示结果、加载模板。console 和 CLI 共用写入校验 |

启动回执丢失时执行 `orch --as A recover 2`，用启动标识查找已有终端并补齐绑定。若原实例确认没有匹配终端，旧凭据作废，可重新 launch。终端退出只影响现场，验收请求和责任从 SQLite 恢复。

### 可视化追踪

日常从浏览器书签进入。通过 `orch track` 打开页面时，优先定位当前终端唯一绑定的目标，再按工作目录匹配最内层项目。项目外只有一个项目时直接进入，多个项目时显示选择器。支持搜索名称或路径，以及在新标签页打开项目。

默认 Web 地址优先使用 `http://127.0.0.1:18766/`。端口占用时自动选择可用端口，记录在用户目录供下次启动复用。`orch serve status` 显示实际地址。浏览器授权有效期 30 天。可用 `orch track` 重新授权。本机授权链接由 `orch track --no-open` 输出，请仅在本机使用。页面内「复制链接」提供普通目标地址，访问时仍要核验浏览器会话。

- 直达目标可用 `orch track --project 12 --target 35` 或在已授权浏览器中访问 `/projects/12/goals/35`。运行页签可定位在线的 Herdr 终端，或打开目标所属的托管工作区。
- 点击左栏「目标概览」的状态条或图例筛选项目目标，选择根目标查看委托关系。完成数按整棵树统计，包含根目标。点击「需要关注」集中查看当前树的待验收、待认领、反馈、暂停和运行异常。
- 拖动画布、滚轮缩放，点击分支按钮折叠子树。用 `⌘ K`、`Ctrl K` 或 `/` 搜索目标编号、标题、负责人或角色，点击节点查看验收、运行、历史与消息。
- 目标树按需观察终端，详情、运行、历史与消息随页签加载。每页展示 30 条历史或消息。手动刷新保留当前画布和选中目标，高亮与上次快照相比有变化的节点。可一键折叠已结束分支。

### 前端开发

[web/](web/) 使用 React、TypeScript 和 Vite。先按[立即试用](#立即试用)安装依赖。以下命令在仓库根目录执行。

| 命令 | 用途 |
| --- | --- |
| `pnpm --dir web dev:mock` | 在独立的本地开发服务中使用示例项目。数据来自 `web/mocks/`，仅在开发模式加载 |
| `pnpm --dir web dev` | 通过本地代理连接实际工作库。先用同一浏览器打开 `orch track` 授权，再访问 Vite 显示的 127.0.0.1 地址。Web 服务端口默认 18766，可用环境变量 `ORCH_WEB_PORT` 覆盖 |
| `pnpm --dir web test` | 运行 Vitest 数据与布局测试 |
| `pnpm --dir web test:e2e` | 运行 Playwright 交互测试，自动在 5189 端口启动示例服务。先关闭同项目的 Vite 开发服务。首次执行前运行 `pnpm --dir web exec playwright install chromium`，或设置 `ORCH_TEST_BROWSER=chrome` 使用已安装的 Chrome |
| `pnpm --dir web build` | 类型检查并生成 `web/dist/`，由 Cargo 编译进程序 |

Cargo 在前端源码更新或构建目录缺失时调用已安装的 Vite。发布前执行完整的前端构建和测试。浏览器通过同源的 `/assets/` 加载脚本、样式和字体，通过工作库专属的 `/api/` 路径读取数据。入口 HTML 按请求填入工作库标识，带内容哈希的资源可以长期缓存。

### 直属终端与运行状态

`orch launch` 和 MCP `launch_agent` 启动子目标时，优先使用直属父目标在同一 Herdr 实例中的在线绑定。根目标、父目标未绑定或原终端已退出时独立启动。当前调用窗口仅参与工作空间选择。父终端身份核验失败时，先核对绑定再启动。

Herdr 在创建终端时固定 `parent`。父终端退出后子终端继续运行，父目标重新绑定后，既有子终端仍记录启动时的父地址。下一次启动子终端时重新确定父地址。已有窗口的 `bind` 沿用现场关系。工作委托、权限和验收始终依据 SQLite 目标树，业务提醒由 orch 投递，关闭 Herdr 自动输入的父级通知以避免重复。

用 `orch --as A live` 查看 A 的目标及直属下级。MCP 调用 `get_runtime({"target":1})` 返回 `goals` 数组，首项是指定目标，其余为直属下级。托管会话可省略自己的目标编号。单独查询直属下级时只返回该项摘要。摘要隐藏前台进程名、报告标题和正文。终端票据、命令参数和屏幕内容不进入此接口。

| 字段 | 如何解读 |
| --- | --- |
| `parent` | Herdr 记录的启动时父终端地址，已有绑定可能没有此值 |
| `work_status` | 工作库中的认领、送审与验收进度 |
| `state` | `live` 在线，`finished` 已退出，`unbound` 未绑定，`removed` 已移除，`unavailable` 无法查询 Core，`unknown` 身份或状态无法核实 |
| `status` | 宿主通过 OSC 7501 报告的 `working`、`idle`、`done`、`blocked`、`error`。空值表示当前无报告，`done` 只表示本轮结束 |
| `reported`、`turn`、`status_ms` | 是否曾报告、离开 working 的次数、状态最后变化的时间戳（毫秒） |
| `kind`、`progress` | 宿主提供时显示阻塞原因（授权、提问或登录）及进度 |

### 本地通信与事件订阅

`orch live` 用一条 `hc connect` 连接完成 `hello` 握手和一次 `terminal.list` 批量查询，再按 SQLite 中的关联展示状态。`orch live --watch` 先显示当前快照，再持续输出当前项目关联终端的事件序号、目标、终端地址和事件类型。按 Ctrl+C 结束观察。可在另一窗口退出已绑定的 console，观察 `finished` 事件，再用 `orch show` 核对业务进展。

- 订阅按事件更新内存中的终端快照。每条变化显示对应的运行摘要。MCP `get_runtime` 在终端连接不可用时保留工作状态。
- 默认从 PATH 查找 `hc`。可设置 `ORCH_HC` 为其绝对路径。Herdr 解析 `HC_SESSION`、`HC_SOCKET` 和本机配置。连接可能自动启动 Core。显式指定的 Unix Socket 缺失时，后台检查和被动查询直接报告离线。同一个服务使用固定的 Herdr 实例。更换实例时，在对应环境中重启服务并重新连接宿主。
- 使用第 1 代 JSON-RPC 行协议。普通调用在同一 orch 进程内复用至多四个代理，交互接管使用 `hc attach`。`live --watch` 独占一个订阅。断线、心跳超时或漏报后按 1 至 8 秒退避重新订阅并刷新快照。
- 同一工作库和 Core 的待投递目标共享一个按需启动的 Dispatcher，包括不同项目中编号相同的目标。它单独订阅一次事件，限制普通连接最多四条。SQLite 保存消息和确认进度。后台每 500 毫秒补查新任务，终端变空闲后重新核实绑定、暂停状态及待投递内容。进程异常结束后，下一次有效入队、重新绑定或启动可唤醒积压消息。

### 用真实 herdr-core 终端走一遍

先按上节导入 basic，再在项目根目录执行。需要 PATH 上的 `hc` 或已配置 `ORCH_HC`，已用 macOS 和 hc 0.1.23 验证。`console` 是交互练习终端，手动扮演 B，无需模型账号。以下按新项目的编号演示，已有数据时用实际返回的编号。

```sh
hc -V
orch --as user new A '核查入门流程' '覆盖空库和已有目标的情况'
orch --as A claim 1 '当前对话' --role basic/engineer
orch --as A use 1 basic/investigation '检查命令是否可复现'
orch --as A delegate 1 B '核对编号说明' '用户可能复用旧库' '非空库也能找到正确目标'
orch --as A launch 2 console --role basic/researcher
orch live
orch attach 2
```

在 `G2 >` 提示符输入 `plan 只检查空库`。按 `Ctrl+\` 脱离，B 仍在运行。在原终端查看方案并纠偏。

```sh
orch live
orch --as user feedback 2 '也请检查非空库' --notify
orch read 2
orch attach 2
```

在 `G2 >` 中输入以下命令，反馈号用 `show` 中 `#` 后的数字。参数有空格时加引号。

```text
show
reply 8 已补充非空库
plan 对照已有目标和新建时返回的编号
submit 使用实际编号 'README 的编号说明及 new 命令回执'
exit
```

`exit` 结束终端。`live` 同时显示终端退出和业务待验收。A 复核后用实际请求号验收，用户最后复核根目标。需返工时用 `reject` 替换 `accept` 并写明原因，旧终端已退出时重新 `launch`，相同承担者可从历史继续。

```sh
orch show 2
orch --as A accept 2 11 '已对照非空库的实际编号'
orch --as A submit 1 '两种场景都可定位' '见 G2 复查及 README 操作步骤'
orch --as user accept 1 13 '已复核操作步骤'
```

### 接入已有会话或启动 Agent

同一项目启动的终端共用一个 Herdr Space，每个承担者使用一个 Tab。首次绑定带 Space 标签的终端时沿用它的 Space 和 Tab。直接启动时优先沿用发起终端的 Space，否则自动生成。工作库保存这些 ID，后续从其他窗口启动也沿用原分组。同一承担者负责多个目标时，多个终端可以共用一个 Tab。新建空间和标签页由 Herdr 命名。

- **当前对话直接负责**。在 hc 终端内用 `orch --as A bind 1 "$HC_TERMINAL_ID"` 代替 `claim`。也可从 `hc ls` 找到地址，用 `bind 1 t3` 关联。普通对话继续使用 `claim`。
- **启动独立承担者**。对新委托的 G2，用 `orch --as A launch 2 codex --role 核查员` 或 `launch 2 claude` 代替 `console`。使用本机已安装且已登录的 CLI。宿主收到身份、目标、验收要求和数据库操作指引。启动后用 `live`、`read 2` 或 `attach 2` 检查登录和交互提示。
- **联系上下级**。托管 Agent 可用 `orch send parent '需要旧版样本'` 联系直属上级，或 `orch send 2 '样本已就绪'` 联系直属子目标。手动会话加 `--as B`，有多个可能的来源时用 `orch --as B send parent '消息' --from 2`。消息在接收目标的 `show` 中可查。
- **提醒**。`feedback`、`reject` 加 `--notify` 提醒负责人，子目标 `submit --notify` 提醒直属上级。也可用 `orch --as user notify 2` 单独提醒。
- **延迟投递**。消息和提醒先存入 SQLite。按需启动的后台进程等待托管或已绑定的模型终端报告 `idle`，发送时再次检查空闲条件。忙碌、等待授权或状态未知时保留消息。终端退出后，重新 `launch` 或 `bind` 会继续投递。练习用的 console 只接收 `show`。队列清空后约 60 秒回收后台进程。发送回执丢失时可能重复提醒，实际答复和验收以工作记录为准。
- **恢复与隔离**。`tree` 和 `show` 只读工作库。`live` 另查当前 hc 实例。启动时先写入带唯一标识的终端关联，工作进程核实已提交的绑定后认领或恢复。原终端在线时拒绝重复启动。退出后重新 `launch` 会创建新会话，沿用角色并读取工作记录。切换 hc 实例时需先恢复原实例配置。

### 暂停、继续和更换目标

可以直接说「前端先停一下」「按刚才讨论的方案继续」。如当前 Agent 正忙，用户可以从同一项目的另一个终端直接操作。先用 `orch live` 确认编号。下表各行是独立示例。

| 用户命令 | 效果 |
| --- | --- |
| `orch --as user pause 1 '我要调整数据结构'` | 暂停 G1 和未结束的下级。重复执行可重试中断并核对结果 |
| `orch --as user continue 1` | 解除 G1 发出的暂停，保留其他来源的暂停 |
| `orch --as user continue 1 --owner-only` | 仅恢复负责人，原下级按直属分支保持暂停。核对现场后对各分支分别 continue |
| `orch --as user close 2 '撤销邀请链接需求'` | 用户撤销 G2 及其未完成下级的交付要求，保留文件和已验收的结果 |
| `orch --as user replace 1 A '单组织管理' '每人最多属于一个组织' '取消多组织模式'` | 关闭原根目标及其未完成的下级，建立由 A 承接的新根目标。核对回执后按新编号认领 |

**暂停回执。** 系统先冻结相关目标的工作操作、启动和消息投递，再向核实为 working 的 Herdr 终端请求中断。暂停期间仍可查阅现场、与用户讨论及记录反馈。终端会话、文件和待验收请求保留。逐项查看回执中的手动会话、共享终端、在途投递和中断未确认项。独立后台命令的执行结果需另外核实。

**恢复现场。** 在线的模型会话在空闲时接收提醒。已退出的托管会话在原配置匹配时重新启动，待验收目标保留原请求。手动会话可直接继续，换窗口用 `resume`，外部终端退出后重新 `bind`。原 Herdr 实例不可用或配置变化时，核实现场后手动恢复。用户修改过代码时先让负责人检查实际版本和反馈。

**多轮验收。** 同一轮提出的局部修正由负责人逐项核对、统一送审。明确要求返工时对有效请求执行 `reject`。若原交付要求已被取代，Agent 先说明新目标、检查方式、可复用成果和取消范围，用户确认后执行 `replace`。可从新旧目标双向查找承接关系，回执丢失时先查 `show`。核实旧现场已停止后再推进新目标。

### 手动协作

下例用于逐步核对用户身份与承担者身份的权限及命令。正常使用时，用户在对话中表达决定，Agent 在有权会话内执行相应操作。演练从已有 basic 且尚未创建目标的项目开始。各会话在同一个已登记项目内执行命令，或用 `--project` 选择同一项目。`G1` 表示目标 1，`#7` 表示事件 7，命令只填数字，以实际输出为准。

**用户** 指定当前对话的 Agent 为 A，交给它一件只读调研工作。

```sh
orch --as user new A '评估首次试用体验' '列出可复现的操作障碍和改进建议'
```

**给当前会话的提示词**

> 你是 A。请用 `orch --as A claim 1 '主会话'` 认领，执行 `orch --as A use 1 basic/investigation '核对首次试用路径'`。独立检查帮助信息。用 delegate 把 README 命令核对委托给 B，说明理由和检查条件，告诉我子目标编号。用 tree 检查反馈与下级送审，独立复查后再 accept 或 reject。综合结果后 submit 给我。只读调研，使用 `orch -h` 查命令。

**给另一会话的提示词**（将 2 换成实际子目标编号）

> 你是 B。执行 `orch --as B claim 2 '核对会话'`，按契约独立核对文档和 CLI 帮助。用 plan 写一句方案。查 `orch show 2`，用 reply 答复反馈。用 submit 提交结果和可核查的文件位置、命令及观察结果。只读调研。

**用户** 通过目标树定位会话，必要时直接在该会话发言，或留下可追溯的反馈。

```sh
orch tree
orch show 2
orch --as user feedback 2 '也请核对非空库的编号提示'
```

反馈和送审需要会话主动读取。会话已停下时，提示它再次查看 `tree` 和 `show`。同一承担者换窗口可执行 `orch --as B resume 2 '新窗口'`。A 送审后查看 `show 1`，核对依据，再用实际送审编号和复查结论执行 `orch --as user accept 1 送审编号 '复查结论'` 或 `reject`。

### 试用边界

每个项目独立维护目标树，仍需交付的直属子目标均须通过，每个目标使用一条文本验收约定。用户和未指定身份的本地查询保留完整视图。显式 Agent 身份可看自身目标与直属子目标交付摘要。复查时，`show`、`tree` 和 MCP 的 `get_goal`、`get_tree` 会提示待答用户反馈数量（`pending_feedback_count`）。直属上级仅能看到数量，可据此决定是否先联系负责人。验收通过会关闭剩余待答项。反馈正文、工作历史、原文快照、消息和终端访问限本人及用户。托管会话另核验绑定凭据。身份由可信本机会话提供，所有能直接访问工作库的人仍可读取数据库。工作目录默认共享，写入分工及证据复查由使用者负责。契约改版和换人仍在设计范围内。

## 验证

运行 `cargo test --release --locked` 检查旧事件重建、事务回滚及资源包管理。安装 `hc` 后运行以下命令覆盖全部测试。

```sh
cargo test --release --locked -- --include-ignored
```

[多项目回归](tests/common/projects.rs) 在临时用户目录验证并发编号、跨项目凭据、单项回退、方法提升、配置优先级、原生链接及旧库迁移。需要终端的联测使用独立 hc 实例。模型启动参数由本地替身检查，真实终端交互由 `console` 验证。

## 从这里接手

| 你要解决的问题 | 先读 | 再看 |
| --- | --- | --- |
| 安装、升级或诊断全局入口 | [Agent 安装指引](docs/install-for-agents.md) | [全局安装状态](docs/data-model.md#全局安装状态与用户资产) |
| 决定一条新要求放在哪里 | [入口与经验的分工](docs/design-notes.md#为什么分开日常工作和经验维护) | [规则来源与排查](orchestrator-packs/README.md#规则来源与排查) |
| 从旧库切换到用户工作库 | [旧项目迁移](#旧项目迁移) | [当前存储结构](docs/data-model.md#当前存储结构) |
| 定制项目方法并跨项目复用 | [Pack 逐资源覆盖](#pack-逐资源覆盖) | [资源包编写说明](orchestrator-packs/README.md) |
| 第一次了解系统 | [整体关系](docs/orchestrator-prd.md#整体关系) | [不变量](docs/orchestrator-prd.md#3-不变量)与[模块权限](docs/orchestrator-prd.md#6-模块) |
| 从目标拆分或成果发现偏差 | [用户从目标和结果了解工作](docs/orchestrator-prd.md#用户从目标和结果了解工作) | [用户直接指正工作](docs/orchestrator-prd.md#用户直接指正工作) |
| 讨论 Owner 如何同时执行、委托和管理 | [委托与并行](docs/orchestrator-prd.md#委托与并行) | [目标类型的取舍](docs/design-notes.md#为什么移除互斥的目标类型) |
| 设计角色或组合多个 Playbook | [角色与工作方法](docs/orchestrator-prd.md#角色与工作方法) | [节点与宿主 Skill](docs/orchestrator-prd.md#playbook-节点与宿主-skill)和[告知](docs/orchestrator-prd.md#8-告知) |
| 中途改选方法或丢失宿主待办 | [方法组合与执行计划](docs/orchestrator-prd.md#方法组合与执行计划) | [从缺陷修复转入数据迁移](docs/design-notes.md#从缺陷修复转入数据迁移) |
| 编写或改进 Playbook | [节点示例](docs/design-notes.md#playbook-节点示例) | [缺陷修复基础模板与改进示例](docs/design-notes.md#从基础模板逐步改进) |
| 判断谁能决定、谁能执行 | [授权与规则来源](docs/orchestrator-prd.md#授权与规则来源) | [动作与决定权](docs/orchestrator-prd.md#动作与决定权) |
| 讨论 Policy、Lint 和方法迁移 | [规则与阻断](docs/orchestrator-prd.md#policy-与-lint)和[方法改进与迁移](docs/orchestrator-prd.md#方法改进与迁移) | [代码边界建议](docs/design-notes.md#代码边界建议)和[并行工作与项目限制示例](docs/data-model.md#并行工作与项目限制示例) |
| 处理认领、中断、换人、验收 | [目标进展](docs/orchestrator-prd.md#5-目标有哪些进展)和[权限](docs/orchestrator-prd.md#9-工作与参与的权限) | [跨会话接替示例](docs/data-model.md#连贯示例) |
| 追溯决定、设计存储或接入宿主 | [历史依据](docs/orchestrator-prd.md#决策和历史依据)、[告知](docs/orchestrator-prd.md#8-告知)和[数据保留](docs/orchestrator-prd.md#11-数据保留与恢复) | [数据模型草案](docs/data-model.md) |
| 继续产品设计或准备实现 | [后续讨论与跟踪](docs/discussion-roadmap.md) | [实现与验证依据](docs/design-notes.md#实现与验证依据)和[设计检验场景](docs/orchestrator-prd.md#10-设计检验场景) |

## 如何维护

1. 先定位这次要改变的行为、谁有权决定，以及受影响的 PRD 条款。
2. 已确认的业务规则只改 PRD。设计理由放在[设计笔记](docs/design-notes.md)，待决问题和进度统一在[讨论跟踪表](docs/discussion-roadmap.md)维护，字段和数据样例放在[数据模型草案](docs/data-model.md)。出现差异时按 PRD 校正示例。
3. 用受影响的场景检查正常路径、失败路径和换人后的结果。若发现规则不足，明确写下待决问题以及不同答案会影响什么。
4. 交接时说明本轮确认了什么、依据在哪里、哪些仍未验证。在跟踪表中勾选已解决的问题，附上结论或验证记录的链接。
