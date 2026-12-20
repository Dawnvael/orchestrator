# 工作操作参考

使用 orch MCP 返回的项目、目标和事件编号。用户通过对话决定根目标及验收结果。会话权限由服务核实，角色和经验只提供工作指导。

## 建立和接手

- `get_session` 返回交互、固定身份、只读或托管模式。核对 `project.root` 和 `project.cwd`。已受托时直接读取 `get_goal`、`get_goal_resources` 和 `get_context`，使用现有身份。只读会话只查询。
- 可信交互会话可以根据用户决定，调用 `create_goal` 指定 owner、title、check，再用 `claim_goal` 传入 target、session 和可选 role。普通交互会话自行负责时，也可用 `start_goal` 一次创建和认领，传入 goal 对象及 session。hc 终端内分步操作，认领时自动关联现场。
- 中断后用 `resume` 恢复同一承担者的手动会话。一个交互会话固定一名承担者，多目标操作显式传 target。用 `get_history` 核对历史，用 `get_runtime` 核实终端。需要绑定现有终端时用 `bind_terminal`。
- 用 `use_playbook` 保存选用理由和快照，`update_plan` 记录方案，`stop_playbook` 停用某项方法。计划变更不能改变验收条件。

## 协作与交付

- 获得授权后用 `delegate` 委托独立结果，`list_hosts` 检查宿主，`launch_agent` 启动或恢复托管目标。启动回执丢失时先用 `recover_launch` 核实。按需使用 `get_workspace`、`read_terminal`。
- `send_message` 联系 parent 或直属子目标，`notify_agent` 提醒查看记录。用户反馈用 `feedback`，负责人通过 `reply` 答复对应反馈编号。
- 用 `submit` 提交结果与证据。直属上级复查子目标，用 `get_goal` 核对当前 request 后调用 `accept` 或 `reject`。根目标的验收和退回需用户明确决定。沉默、建议或过期决定不能代替验收。

## 用户控制

- 用户要求暂停时优先用 `pause_goal`，核对手动会话、共享终端、在途投递和未确认的中断。托管 Agent 立即停止工作并向用户报告需要由交互入口办理的动作。
- `continue_goal` 解除指定来源的暂停，`owner_only: true` 仅恢复负责人。其他来源暂停仍然有效。
- `close_goal` 关闭目标及未结束的下级。`replace_goal` 根据用户决定替代根目标，核对新编号和旧现场。回执丢失时先查原目标的替代关系。
