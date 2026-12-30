# 工作操作参考

使用 orch MCP 返回的项目、目标和事件编号。用户通过对话决定根目标及验收结果。会话权限由服务核实，角色和经验只提供工作指导。

## 共享 HTTP 入口

- 交互会话首次传 `get_session({"cwd":"/实际工作目录"})`。按返回的项目编号调用 `get_tree({"project":12})`、`get_goal({"project":12,"target":1})` 等。只使用当前项目的编号。
- 尚未登记时可以先查询个人资源。确定追踪后，在 `create_goal` 或 `start_goal` 顶层提供项目根目录 `cwd`，或先 `register_project({"root":"/项目根目录"})`。首次登记后重新核对 `get_session` 和规则。
- 受托 Agent 使用 `get_session({})`，连接凭据由宿主提供。服务重启或宿主刷新凭据后，交互会话应重新核对工作目录和承担者，必要时恢复原工作。禁止读取或输出凭据文件和认证头。
- 旧版 stdio 入口沿用原参数，省略 `cwd` 和 `project`。

## 建立和接手

- `get_session` 返回交互、固定身份、只读或托管模式。核对 `project.root` 和 `project.cwd`。已受托时直接读取 `get_goal`、`get_goal_resources` 和 `get_context`，使用现有身份。只读会话只查询。
- 可信交互会话可以根据用户决定，调用 `create_goal` 指定 owner、title、check，再用 `claim_goal` 传入 target、session 和可选 role。普通交互会话自行负责时，也可用 `start_goal` 一次创建和认领，传入 goal 对象及 session。hc 终端内分步操作，认领时自动关联现场。
- 核对 `principal`、`participant`、`read_as` 和 `read_scope`。认领后按承担者范围读取，用户明确要求全项目查询或代办运行操作时才在支持的工具中传 `as_user: true`。交互连接刷新时，按原项目、`target` 和 `participation_id` 调用 `restore_participation`，再核对会话。
- 对声明 `operation_id` 的写入，在顶层传入本次操作唯一编号。同一意图重试保持编号、参数和有效身份一致。按业务错误的 `code`、`retryable` 和 `recovery_tool` 核对现场。编号冲突时先确认原操作结果。
- 继续前用 `get_goal({"include":["runtime"]})` 核对 `phase`、`paused_by`、`continuation`。可再附加 `history`、`resources`、`workspace`。用户要查看现场时可提供 `tracking_url`。中断后用 `resume` 恢复同一承担者的手动会话。一个交互会话固定一名承担者，多目标操作显式传 target。用 `get_history` 核对历史，用 `get_runtime` 核实终端。需要绑定现有终端时用 `bind_terminal`。
- 用 `get_goal_resources` 核对 `strategy` 的正文、来源、版本和理由。用 `list_resources({"kind":"strategy"})` 发现策略，按需比较、读取。已认领的 Owner 可用 `use_strategy({"id":"basic/balanced","reason":"按用户要求兼顾速度和独立验证","operation_id":"strategy-01"})` 切换，再读取快照。每个目标采用一个策略。新子目标继承委托时的快照，已有子目标沿用原策略。
- 用 `use_playbook` 保存选用理由和快照，`update_plan` 记录方案，`stop_playbook` 停用某项方法。计划变更不能改变验收条件。
- 工作范围难以判断时，可用 `analyze_work({"scope":"增加 Windows 支持，涉及安装与终端运行","work_items":[{"result":"安装与升级兼容","check":"在干净环境安装后升级"},{"result":"托管终端可恢复"}],"opportunities":"安装验证可独立准备","operation_id":"windows-scope-1"})`。分析写入历史，`get_history` 可查明细。按回执中的 `strategy` 决定组织方式。

## 协作与交付

在 Orchestrator 目标中，获准协作后统一通过 herdr-core 运行下级 Agent。以下示例假设当前 Owner 要委托一次调研，示例中的 12 来自本次回执，操作编号按实际请求生成。

1. 用 `list_hosts` 核对已安装的模型宿主和能力。选择 `codex` 或 `claude`，`console` 仅供人工练习。
2. 调用 `delegate({"owner":"inbound","title":"只读核查入库流程","why":"独立核对入库链路","check":"列出入口、状态变化与代码位置","operation_id":"inbound-review-01"})`。此处省略的 `target` 是当前父目标，返回的 `target` 是新子目标。已有委托直接使用原编号。
3. 调用 `get_goal({"target":12,"include":["runtime"]})`。按当前 `continuation` 行动。待启动时调用 `launch_agent({"target":12,"host":"codex"})`。并行任务逐项使用各自的子目标编号。已有现场、暂停、待复查或已结束时按原状态处理。
4. 调用 `get_runtime({"target":12})` 查看终端和宿主报告。终端在线只说明进程仍在运行。宿主要求信任、登录或授权时，报告需要操作的终端。启动回执不明先用 `recover_launch({"target":12})` 核实，已退出的托管终端经授权用 `restart:true` 恢复。受阻时保留目标并报告，禁止改用宿主原生子 Agent。

### 复查与交付

- `send_message` 联系 parent 或直属子目标，`notify_agent` 提醒查看记录。用户反馈用 `feedback`，负责人通过 `reply` 答复对应反馈编号。
- 用 `submit` 提交结果与证据。直属上级复查子目标，用 `get_goal` 核对当前 request 后调用 `accept` 或 `reject`。根目标的验收和退回需用户明确决定。沉默、建议或过期决定不能代替验收。

## 用户控制

- 用户要求暂停时优先用 `pause_goal`，核对手动会话、共享终端、在途投递和未确认的中断。托管 Agent 立即停止工作并向用户报告需要由交互入口办理的动作。
- `continue_goal` 解除指定来源的暂停，`owner_only: true` 仅恢复负责人。其他来源暂停仍然有效。
- `close_goal` 关闭目标及未结束的下级。`replace_goal` 根据用户决定替代根目标，核对新编号和旧现场。回执丢失时先查原目标的替代关系。
