# 操作参考

具体参数、返回值和权限见当前 orch MCP 工具定义。核对会话与规则用 `get_session`，接续已有工作用 `open_goal`。

直属委托由 herdr-core 托管。获准立即启动时在 `delegate` 中传 `launch`。已建立的子目标需单独启动时用 `launch_agent`。按需查阅[异常与接续](exceptions.md)。

交付时用 `submit` 留下结果与证据。独立复查后用 `review_goal` 对当前请求作出决定。根目标由用户验收。
