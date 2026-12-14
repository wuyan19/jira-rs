# jira tools 参考

`jira mcp` 提供 17 个工具，与 CLI 子命令一一对应（见文末对照表）。配置与启动方式见 README，本文只写调用细节。

## 通用约定

**三档范围**：每个读工具（查询、元数据两组）都能按需要给多或给少。

| 档 | MCP | CLI | 给什么 |
|---|---|---|---|
| 默认 | — | — | 精简视图：单行 JSON，只含 Agent 用得上的字段 |
| 更窄 | `only="key,summary,测试结果"` | `--only key,summary,测试结果` | 精简视图里点名的字段 |
| 完整 | `full=true` | `--full` | 完整结构：全部字段与 id、原始正文 |

- `only` 可以写视图里的键名、字段 id（`customfield_10803`）或显示名（`测试结果`），逗号分隔。`key` 和 `summary` 始终保留；写 `customFields` 表示全部自定义字段。点名的字段即使在这条工单上为空也会出现，值为 `null`——有没有值一目了然，例如 `only="key,description"`。名字写错（既不是视图里的键，也不是服务器上的字段）会报 `not_found` 错误并列出可用的字段，改一次即可。
- `full` 与 `only` 互斥。环境变量 `JIRA_OUTPUT=full` 可全局回到完整结构。

**精简视图**：只改编码、不丢信息。描述、附件 id、类型/版本/流转 id 都保留；自定义字段有值才出现，按**显示名**收在 `customFields` 里（选项收成值、用户收成显示名、文本转成 Markdown；名字查不到或有重名时用字段 id）。去掉的是缩进、`{id, name}` 包装、用户详情，以及值只是 Jira 内部句柄的字段（如 Rank）。空列表照常输出（如 `"issues": []`），用来区分“没有结果”和调用失败。

**分页**：`search_issues`、`get_comments`、`get_history`、`get_worklog` 返回 `startAt`、`maxResults`、`total`，用 `start_at` 翻页，不做自动聚合。评论、历史、工时默认一页 20 条、**最新在前**，`start_at` 从最新的那条数起；分页在本程序里做，因为 Jira 7 的评论和历史接口不分页。`search_issues` 默认 20 条，按 JQL 的排序。

**写操作预演**：`create_issue`、`update_issue`、`transition_issue`、`add_comment` 支持 `dry_run`。置 `true` 时不发送请求，返回将提交的确切内容（`method`、`path`、`body`），用于发送前确认。

**错误结构**：调用失败返回结构化错误，`data.category` 取值与含义：

| category | 含义 | 建议处置 |
|---|---|---|
| `config` | 未登录或配置缺失 | 引导运行 `jira auth login` |
| `auth` | 凭据无效（401/403） | 停止重试，问用户 |
| `not_found` | 工单、项目、字段或流转不存在；`only` 里有对不上的名字 | 按错误消息里列出的可用值修正 |
| `invalid_params` | 参数无效：`full` 与 `only` 同传、`fields` 不是 JSON 对象、没有任何可更新的内容 | 按错误消息改参数后重试 |
| `api` | Jira 拒绝请求（含字段校验失败），附 `status` | 按错误消息修正后重试 |
| `http` / `io` / `parse` | 网络、文件或响应异常 | 可重试 |

**字段逃生舱**：`create_issue` / `update_issue` 的 `fields` 接受任意 JSON 对象，直接合并进请求（优先级高于专用参数）。`fields` 要传**对象本身**，如 `{"labels":["x"],"priority":{"name":"High"}}`，不要传成字符串；传成了 JSON 字符串、或照 Jira API 的样子包了一层 `{"fields":{…}}` 的也能识别。其他形状（数组、普通字符串）报 `invalid_params`，不会被悄悄忽略。自定义字段用字段 id（`customfield_100xx`，从 `get_custom_fields` 查，`get_issue` 的 `customFields` 里也带）。assignee 的写法按部署类型：Data Center 用 `{"name": "账号"}`，Cloud 用 `{"accountId": "..."}`。

**文本格式**：`description_md`、`body_md`、`comment_md` 收 Markdown，自动转为 Jira 所需格式，标题、有序/无序列表、表格、代码块都会转换。读方向的描述、评论和文本类自定义字段也以 Markdown 返回（精简视图里的字段名是 `description`、`body`）。

## 连接

### test_auth

验证凭据与连通性，返回服务端版本、部署类型、当前用户、配置来源（`configSource`，值为 `env` 或 `file(路径)`）。首次接入先调它。

无参数。

### server_info

返回 `version`、`deploymentType`、`baseUrl`。Jira 7.x 上 `deploymentType` 为 `null` 属正常。

## 查询

### search_issues

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `jql` | string | 是 | JQL 表达式，如 `project = X AND status = Open` |
| `max_results` | number | 否 | 页大小，默认 20 |
| `start_at` | number | 否 | 页偏移 |
| `only`、`full` | | 否 | 见“三档范围” |

返回 `issues` 数组与分页三元组。每条 issue：`key`、`summary`、`status`、`type`、`priority`、`assignee`（显示名）、`labels`、`created`、`updated`、`description`（Markdown）、`fixVersions`、`versions`、`components`、`duedate`、`resolution`、`parent`、`customFields`；为空的字段不出现。每条约 1.5–2 KB，只要列表时传 `only="key,summary,status,assignee"`。JQL 含项目条件时优先于任何项目过滤。

### get_issue

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `only`、`full` | | 否 | 见“三档范围” |

返回：

- 工单本身：`key`、`summary`、`status`、`type`、`priority`、`assignee` 与 `reporter`（各含 `name` 或 `accountId` 和 `displayName`，写 assignee 字段时可直接用）、`labels`、`created`、`updated`、`description`（Markdown）、`fixVersions`、`versions`、`components`、`duedate`、`resolution`、`parent`
- `attachments`：每项 `id`、`filename`、`size`、`mimeType`——下载附件要用这个 `id`
- `customFields`：按显示名分组，每项 `{id, value}`，`id` 就是 `update_issue` 的 `fields` 里要写的键
- 周围的工单：`links`（按 Jira 对链接的描述分组，如 `{"blocks":[{"key","summary","status"}]}`）、`parent`、`subtasks`（`key`、`summary`、`status`）
- 还有什么：`commentCount`、`worklogCount`

评论正文不在这里，用 `get_comments`；变更历史用 `get_history`。

`full=true` 得到带全部字段与 id 的 `issue`（附件在 `issue.fields.attachment`，注意是单数）与 `descriptionMarkdown`；自定义字段按字段 id 放在 `issue.fields` 里（值为 null 的不出现），`names` 给出这些字段的显示名，`schema` 给出字段类型。

### get_comments

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `start_at` | number | 否 | 从最新的那条数起跳过几条 |
| `max_results` | number | 否 | 每页条数，默认 20 |
| `only`、`full` | | 否 | 见“三档范围” |

返回 `comments` 数组与分页三元组，最新在前。每条评论：`id`、`author`（显示名）、`created`、`updated`、`body`（Markdown）。

### get_history

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `start_at` | number | 否 | 从最新的那条数起跳过几条 |
| `max_results` | number | 否 | 每页条数，默认 20 |
| `only`、`full` | | 否 | 见“三档范围” |

返回 `history` 数组与分页三元组，最新在前。每条：`author`（显示名）、`created`、`changes`，每项变更 `{field, from, to}`（取 Jira 显示的值，原值为空时省略）。例：`{"field":"status","from":"Open","to":"In progress"}`。

### get_worklog

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `start_at` | number | 否 | 从最新的那条数起跳过几条 |
| `max_results` | number | 否 | 每页条数，默认 20 |
| `only`、`full` | | 否 | 见“三档范围” |

返回 `worklogs` 数组与分页三元组，最新在前。每条：`id`、`author`（显示名）、`started`、`timeSpent`（如 `2h`）、`seconds`、`comment`（Markdown）。

### get_transitions

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `only`、`full` | | 否 | 见“三档范围” |

返回当前状态下可用的 `transitions`（`id`、`name`、目标状态 `to`）。流转前先查它；可用流转随当前状态变化。

## 元数据

创建、更新前先查这三类，不要猜字段格式与取值。

### get_project_config

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `project` | string | 是 | 项目 key 或 id |
| `only`、`full` | | 否 | 见“三档范围” |

一个项目的词汇表：`key`、`name`、`issueTypes`（`id`、`name`、`subtask`；`id` 是创建工单要用的类型标识）、`versions`（`id`、`name`、`released`）、`components`、`statuses`（各工单类型可处的状态名，写 JQL 用）、`priorities`、`resolutions`。服务器不提供的项不出现。

### get_issue_type_metadata

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `project` | string | 是 | 项目 key 或 id |
| `issue_type` | string | 是 | 类型 id 或名称（名称自动解析） |
| `only`、`full` | | 否 | 点名的字段（id 或名称）给出全部可选值 |

返回 `issueType` 与 `fields`：按字段 id 列出 `name`、`type`（如 `string`、`array[option]`）、`required`（只有必填字段带）和 `allowedValues`（选项值或名称，原样填进请求即可；级联字段每项为 `{value, children}`）。

可选值不超过 20 个的字段照常给全；超过的只给 `allowedValuesCount`，要完整列表就在 `only` 里点名这个字段，例如 `only="customfield_11017"`（按 id）或 `only="TC/Bug Feature"`（按名称）。`project` 与 `issuetype` 的可选值默认不附带——调用方自己传了这两项。

注意个别字段标记为必填但服务端有默认值，实际以创建报错为准。

### get_custom_fields

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `query` | string | 否 | 只保留 id 或名称包含这段文字的字段；省略为全部 |
| `only`、`full` | | 否 | 见“三档范围” |

返回字段数组，每项 `id`、`name`、`type`（如 `option`、`array[string]`）。大实例上有几百个字段，按名称查（如 `query="Severity"`）比列全部省得多。

## 写操作

均支持 `dry_run`。

### create_issue

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `project` | string | 是 | 项目 key 或 id |
| `issue_type` | string | 是 | 类型 id 或名称 |
| `summary` | string | 是 | 标题 |
| `description_md` | string | 否 | 描述，Markdown |
| `fields` | object | 否 | 额外字段，见"字段逃生舱" |
| `dry_run` | boolean | 否 | 默认 `false` |

返回 `created`、`key`、`url`（可直接给用户的浏览链接）。

### update_issue

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `summary` | string | 否 | 新标题 |
| `description_md` | string | 否 | 新描述，**整体替换**非追加 |
| `fields` | object | 否 | 要设置的字段（assignee、priority、labels 等） |
| `dry_run` | boolean | 否 | 默认 `false` |

至少提供一项变更，否则报错。清空字段传 `null`，如 `{"assignee": null}`。

### transition_issue

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `transition` | string | 是 | 流转 id 或名称 |
| `comment_md` | string | 否 | 随流转附带的评论，Markdown |
| `dry_run` | boolean | 否 | 默认 `false` |

名称不匹配时报错并列出全部可用流转，可直接自纠。返回 `transitioned`、实际执行的流转名。

### add_comment

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `body_md` | string | 是 | 评论正文，Markdown |
| `dry_run` | boolean | 否 | 默认 `false` |

返回 `added`、`commentId`。

## 附件

### attach_file

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `file_path` | string | 是 | 本机文件路径（stdio 模式即用户机器） |

返回 `attached` 与附件元数据（`id`、`filename`、`size`）。

### download_attachment

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `key` | string | 是 | 工单 key |
| `attachment_id` | string | 是 | 附件 id，来自 `get_issue` |
| `dest_dir` | string | 否 | 目标目录，默认当前目录，不存在则创建 |

返回 `downloaded`、`savedTo`（实际落盘路径，以它为准定位文件）。

## CLI 对照

读命令都接受 `[--only 字段,…] [--full]`，二者互斥；下表不再重复。

| MCP tool | CLI 子命令 |
|---|---|
| `test_auth` | `jira auth status --verify` |
| `server_info` | `jira server-info` |
| `search_issues` | `jira search <jql> [-n N] [--start-at N]` |
| `get_issue` | `jira get <key>` |
| `get_comments` | `jira comments <key> [-n N] [--start-at N]` |
| `get_history` | `jira history <key> [-n N] [--start-at N]` |
| `get_worklog` | `jira worklog <key> [-n N] [--start-at N]` |
| `get_transitions` | `jira transitions <key>` |
| `get_project_config` | `jira project <project>` |
| `get_issue_type_metadata` | `jira issue-type-meta <project> <type>` |
| `get_custom_fields` | `jira fields [查询]` |
| `create_issue` | `jira create <project> <type> <summary> [-d 描述] [--fields JSON] [--dry-run]` |
| `update_issue` | `jira update <key> [--summary S] [-d 描述] [--fields JSON] [--dry-run]` |
| `transition_issue` | `jira move <key> <transition> [-c 评论] [--dry-run]` |
| `add_comment` | `jira comment <key> <body> [--dry-run]` |
| `attach_file` | `jira attach <key> <file>` |
| `download_attachment` | `jira download <key> <attachment_id> [-o 目录]` |

CLI 侧 `--dry-run` 对应 MCP 的 `dry_run`，`--only` 对应 `only`，`--full` 对应 `full=true`；退出码 `1=config 2=auth 3=api 4=not found` 对应上表的错误分类（`invalid_params` 在 CLI 里：`--only` 与 `--full` 同用由参数解析拦截，退出码 2；`--fields` 不是对象、没有可更新的内容，退出码 1）。

**排版**：MCP 的结果始终是单行 JSON。CLI 的排版随输出去向：在终端里直接查看时缩进，被管道或重定向接走（程序、脚本、Agent 在读）时单行，`--full` 也一样；`JIRA_OUTPUT_FORMAT=compact|pretty` 可强制指定。Git Bash 的独立窗口（mintty）里程序看到的是管道，想在窗口里看缩进输出，在 `~/.bashrc` 里设 `JIRA_OUTPUT_FORMAT=pretty`。
