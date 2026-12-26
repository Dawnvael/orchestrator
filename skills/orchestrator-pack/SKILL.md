---
name: orchestrator-pack
description: 用户明确要求提炼长期经验、改变今后的工作习惯、创建或维护 Orchestrator Pack 及其资源时使用。单次采用方法和临时纠正属于日常工作。
---

# 维护 Orchestrator Pack

用户主动触发维护后，通过 orch MCP 调用 `get_session` 核实项目与 manage_pack 权限，HTTP 交互入口的 `get_session` 传入当前工作目录绝对路径 `cwd`，后续按返回编号传 `project`。再调用 `get_context`、`list_packs` 和 `list_resources`。按需读取生效的经验维护方法、相关目标记录和待改资源。空目录可以从新包开始。用户决定持久变更内容和范围，已有明确授权时按授权执行。托管参与者没有目录管理权。

维护工作组织偏好时，使用 `strategies/名称.md` 表达如何权衡交付时间、成本和独立验证。用 `list_resources({"kind":"strategy"})` 查看候选。用户决定默认策略及生效范围后，按资源维护说明配置并验证。单次目标改选由 `orchestrator` 的 `use_strategy` 办理。

定位资源类型、有效来源和维护工具见 [资源维护](references/resources.md)。系统自带的两个入口由安装程序管理。
