## 安装

Windows（PowerShell）：

```powershell
irm https://raw.githubusercontent.com/wuyan19/jira-rs/main/scripts/install.ps1 | iex
```

Linux / macOS：

```sh
sh -c "$(curl -fsSL https://raw.githubusercontent.com/wuyan19/jira-rs/main/scripts/install.sh)"
```

已安装用户执行 `jira upgrade` 升级。国内网络（加速站 / 代理）、手工下载与校验见 [README](https://github.com/wuyan19/jira-rs#安装)。

## 0.2.1 修复

MCP 的 `create_issue` / `update_issue` 里 `fields` 传成字符串时被悄悄忽略——表现为 `nothing to update`，或者工单建了、字段没写。现在 schema 明确它是对象，字符串形式也能识别，其他形状明确报错（`invalid_params`）。CLI 的 `--fields` 同样校验。

## 从 0.1.x 升级

**破坏性变更（0.2.0）**：读命令（`get / search / comments / transitions / project / issue-type-meta / fields`）默认改为输出**精简视图**——只含 Agent 用得上的字段，不输出 null 与空值，正文为 Markdown，被管道或重定向接走时是单行 JSON。MCP 的读工具同理，且所有工具结果都改为单行。描述、附件 id、类型/版本/流转 id 都保留，体积通常只有原来的几分之一。

依赖旧结构的脚本加 `--full`（MCP 传 `full=true`），或设置环境变量 `JIRA_OUTPUT=full`，即恢复原来的完整输出。写命令、`auth`、`upgrade` 的输出结构不变。

**自定义字段（0.2.0 补上的旧缺口）**：0.1 的 `get` / `search` 不输出自定义字段（如测试步骤、预期结果、测试结果），也不输出 `fixVersions`、`components`、`duedate` 等标准字段。现在它们在精简视图里按显示名收在 `customFields` 下，有值才出现；`--full` 的 `issue.fields` 里按字段 id 原样保留。

**0.2.0 新增**：

- `--only key,summary,字段名`（MCP：`only`）：只取要的字段，比默认更省；点名的字段即使为空也出现，值为 `null`。
- `jira history` / `get_history`：变更历史——谁在什么时候把哪个字段从什么改成什么。
- `jira worklog` / `get_worklog`：工时日志。
- `get` 带上关联工单（`links`）、子任务和 `worklogCount`。
- 评论、历史、工时默认一页 20 条、最新在前（`-n`、`--start-at` 翻页）。**行为变更**：0.1 的 `comments` 一次返回全部、最早在前。
- 创建元数据里超过 20 个可选值的字段只给数量，`--only <字段>` 取完整列表；`fields` 支持按名称过滤（`jira fields 功能` / `query`）。
- `project` 扩成项目词汇表：各工单类型的状态、优先级、解决结果。
- CLI 的 JSON 排版随输出去向：直接在终端里查看时缩进，被管道或重定向接走时单行（`--full` 也一样）；`JIRA_OUTPUT_FORMAT=compact|pretty` 可强制。
- 读 Jira 文本时有序列表和表格正确转成 Markdown（`# 步骤` 不再被当成标题）。**行为变更**：写回时 Markdown 的有序列表和表格现在转成 Jira 格式，原先原样发送。
