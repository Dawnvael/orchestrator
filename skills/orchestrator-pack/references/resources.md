# 资源维护

先用 `list_packs` 查看两层来源，再用 `get_pack` 查询清单。用 `explain_resource` 核对 role、playbook、strategy、policy、skill 或 lint 的实际生效路径和哈希。自动发现用户与项目 packs 目录下的资源包。用宿主文件工具编辑用户授权的具体文件。

| 相对路径 | 用途 |
| --- | --- |
| strategies/名称.md | 组织工作和决策取舍，正文说明判断依据 |
| roles/名称.md | 角色职责 |
| playbooks/名称.md | 建议流程，二级标题为节点 |
| policies/名称.md | 行为规则 |
| skills/名称/SKILL.md | 宿主原生技能，整个目录一起同步 |
| lints/名称.toml | 受控入口的路径限制，可用 deny_write 数组 |

策略可选。在项目 `.orchestrator/project.toml` 或用户 `ORCH_HOME/config.toml` 的 `[strategy]` 下设置 `default = "包名/策略名"`。项目设置优先，项目可用 `enabled = false` 关闭默认策略。缺省时新根目标的 `strategy` 为 `null`。用 `explain_resource` 核对来源，`get_context` 核对默认值和可能的 `strategy_warning`，`get_goal_resources` 核对已有目标的快照。

Markdown 可用 YAML 头部的 description 提供摘要。包内相对链接引用同包资源。用户包清单 [pack] 的 default_policies 数组列出本包默认启用的 Policy 短名，用户或项目配置的 [policies].disabled 用 包/名称 排除。项目同名资源覆盖用户版本。

- `manage_pack` 的 init、add 接受绝对 path，enable、disable、remove 接受 name。修改用户层明确传 `user: true`。解除登记后自动发现仍可能生效，需要停用时用 disable。
- 用 `diff_playbook` 只读比较两层。`maintain_playbook` 通过 customize 建立项目覆盖，promote 提升至用户层。覆盖用户定义前先核对来源与哈希，将原哈希作为 expected 传入。
- `validate_pack` 校验包目录；用户层独立校验传 `user: true`。登记包用 `diff_pack` 查看变化，确认后用 `refresh_pack` 刷新。
- 新增、删除原生 Skill 或修改筛选后，在受影响的已初始化项目调用 `sync_skills`。最后用 `explain_resource` 和 `get_context` 核对实际生效内容。遇到权限错误时报告给用户，禁止通过 CLI 切换身份。
