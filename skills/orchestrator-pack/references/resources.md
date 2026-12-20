# 资源维护

`orch pack list --user` 查询用户来源。用 `orch playbook explain 包/方法` 核对覆盖和实际文件路径，role、policy、skill 也支持 explain。自动发现目录为用户工作目录的 packs/ 和项目的 .orchestrator/packs/。用 `orch pack init 路径` 创建新包骨架，检查 pack.toml 中包名、版本和 schema。

| 相对路径 | 用途 |
| --- | --- |
| roles/名称.md | 角色职责 |
| playbooks/名称.md | 建议流程，二级标题为节点 |
| policies/名称.md | 行为规则 |
| skills/名称/SKILL.md | 宿主原生技能，整个目录一起同步 |
| lints/名称.toml | 受控入口的路径限制，可用 deny_write 数组 |

Markdown 可用 YAML 头部的 description 提供摘要。包内相对链接引用同包资源。用户包清单 [pack] 的 default_policies 数组列出本包默认启用的 Policy 短名，用户或项目配置的 [policies].disabled 用 包/名称 排除。项目同名资源覆盖用户版本。

- 仅改当前项目的方法可用 `orch --as user playbook customize 包/方法`。用 `orch playbook diff 包/方法` 检查差异。提升到用户级用 `orch --as user playbook promote 包/方法`，覆盖已有内容需要 --expected 和原内容哈希。
- 用 `orch pack validate 路径` 校验项目合并引用，独立用户包加 --user。已登记的外部包用 `orch pack diff 包名` 和 `orch pack refresh 包名`，用户级加 --user。
- 自动发现的包直接编辑实际来源。原生技能变化后在受影响的已初始化项目执行 `orch --as user pack sync`。用 explain、show 和 context 核对实际生效内容。
