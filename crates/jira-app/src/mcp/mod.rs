//! MCP surface: stdio server exposing Jira tools (launched via `jira mcp`).
//!
//! Configuration comes from the environment or the config file written by
//! `jira auth login` (see `jira_core::config`). Tool logic lives in
//! `crate::ops` and is shared with the CLI surface; so is the compact view
//! of the read results (`crate::compact`). Whatever the view, a result is
//! one line of JSON: its only reader is a model.

use rmcp::ServiceExt;
use rmcp::transport::stdio;
use rmcp::{
    ErrorData as McpError, ServerHandler,
    handler::server::router::tool::ToolRouter,
    handler::server::wrapper::Parameters,
    model::{
        CallToolResult, ContentBlock, ErrorCode, Implementation, ProtocolVersion,
        ServerCapabilities, ServerConfig,
    },
    schemars,
    tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use jira_core::{Error, JiraClient, JiraConfig};

use crate::{compact::{self, Only, Projection, View}, ops};

// ---------------------------------------------------------------------------
// Tool argument structs (field docs become the schema descriptions agents see)
// ---------------------------------------------------------------------------

/// The `fields` argument of the write tools: a JSON object of what to set.
///
/// The schema says "object", which tells a client what to send. What arrives
/// is checked all the same. A client that sends the object as a string of
/// JSON, or wrapped the way Jira's own API takes it, is understood; anything
/// else is an error. Dropping what was not an object — what used to happen —
/// made an update say there was nothing to do, and created an issue without
/// the fields it was meant to carry.
#[derive(Debug, schemars::JsonSchema)]
// Spelled out where a client reads it, not behind a `$ref`: not every client follows those.
#[schemars(with = "std::collections::BTreeMap<String, serde_json::Value>", inline)]
pub struct Fields(Map<String, Value>);

impl Fields {
    fn value(&self) -> Value {
        Value::Object(self.0.clone())
    }
}

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> serde::de::Visitor<'de> for Read {
            type Value = Fields;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a JSON object of the fields to set, e.g. {\"labels\":[\"x\"]}")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Fields, A::Error> {
                let fields = Map::<String, Value>::deserialize(serde::de::value::MapAccessDeserializer::new(map))?;
                Ok(Fields(inner(fields)))
            }

            // A client that sends the object as a string of JSON means the object.
            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Fields, E> {
                match serde_json::from_str::<Value>(text) {
                    Ok(Value::Object(fields)) => Ok(Fields(inner(fields))),
                    _ => Err(E::invalid_value(serde::de::Unexpected::Str(text), &self)),
                }
            }
        }
        deserializer.deserialize_any(Read)
    }
}

/// Jira's own API takes `{"fields":{…}}`: a client that copies that shape
/// means the inner object.
fn inner(mut fields: Map<String, Value>) -> Map<String, Value> {
    match (fields.len(), fields.get("fields")) {
        (1, Some(Value::Object(_))) => match fields.remove("fields") {
            Some(Value::Object(fields)) => fields,
            _ => unreachable!("just checked"),
        },
        _ => fields,
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SearchArgs {
    /// JQL query expression, e.g. "project = PRJ AND status = Open"
    pub jql: String,
    /// Maximum results to return (default 20)
    pub max_results: Option<u32>,
    /// Page offset for paging through large result sets
    pub start_at: Option<u32>,
    /// Return the complete Jira response (all fields, ids, user accounts) instead of the compact view (default false)
    pub full: Option<bool>,
    /// Show only these fields of the compact view: comma-separated view keys, field ids or names, e.g. "key,summary,测试结果". A named field is shown even where it is empty (null). Not together with full
    pub only: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct KeyArgs {
    /// Issue key, e.g. PRJ-123
    pub key: String,
    /// Return the complete Jira response (all fields, ids, user accounts) instead of the compact view (default false)
    pub full: Option<bool>,
    /// Show only these fields of the compact view: comma-separated view keys, field ids or names, e.g. "key,summary,测试结果". A named field is shown even where it is empty (null). Not together with full
    pub only: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CommentsArgs {
    /// Issue key
    pub key: String,
    /// Page offset
    pub start_at: Option<u32>,
    /// Comments per page (default 20, newest first)
    pub max_results: Option<u32>,
    /// Return the complete Jira response (all fields, ids, user accounts) instead of the compact view (default false)
    pub full: Option<bool>,
    /// Show only these fields of the compact view: comma-separated view keys, field ids or names, e.g. "key,summary,测试结果". A named field is shown even where it is empty (null). Not together with full
    pub only: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct LogArgs {
    /// Issue key
    pub key: String,
    /// Entries per page (default 20, newest first)
    pub max_results: Option<u32>,
    /// Skip this many entries, counting from the newest
    pub start_at: Option<u32>,
    /// Return the complete Jira response (all fields, ids, user accounts) instead of the compact view (default false)
    pub full: Option<bool>,
    /// Show only these fields of the compact view: comma-separated view keys, field ids or names, e.g. "key,summary,测试结果". A named field is shown even where it is empty (null). Not together with full
    pub only: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ProjectArgs {
    /// Project key or id
    pub project: String,
    /// Return the complete Jira response (all fields, ids, user accounts) instead of the compact view (default false)
    pub full: Option<bool>,
    /// Show only these fields of the compact view: comma-separated view keys, field ids or names, e.g. "key,summary,测试结果". A named field is shown even where it is empty (null). Not together with full
    pub only: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct IssueTypeMetaArgs {
    /// Project key or id
    pub project: String,
    /// Issue type id or name (name is resolved via the project config)
    pub issue_type: String,
    /// Return the complete Jira response (all fields, ids, user accounts) instead of the compact view (default false)
    pub full: Option<bool>,
    /// Show only these fields of the compact view: comma-separated view keys, field ids or names, e.g. "key,summary,测试结果". A named field is shown even where it is empty (null). Not together with full
    pub only: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct FieldsArgs {
    /// Keep only the fields whose id or name contains this text; all fields when omitted
    pub query: Option<String>,
    /// Return the complete Jira response (all fields, ids, user accounts) instead of the compact view (default false)
    pub full: Option<bool>,
    /// Show only these fields of the compact view: comma-separated view keys, field ids or names, e.g. "key,summary,测试结果". A named field is shown even where it is empty (null). Not together with full
    pub only: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CreateArgs {
    /// Project key or id
    pub project: String,
    /// Issue type id or name
    pub issue_type: String,
    /// Issue summary (title)
    pub summary: String,
    /// Description in Markdown (converted to ADF)
    pub description_md: Option<String>,
    /// Extra/override fields as a JSON object, e.g. {"labels":["x"],"priority":{"name":"High"},"customfield_10001":3}
    pub fields: Option<Fields>,
    /// Preview the exact request body without sending (default false)
    pub dry_run: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UpdateArgs {
    /// Issue key
    pub key: String,
    /// New summary
    pub summary: Option<String>,
    /// New description in Markdown (replaces the old one)
    pub description_md: Option<String>,
    /// Fields to set as a JSON object (assignee, priority, labels, custom fields by id)
    pub fields: Option<Fields>,
    /// Preview the exact request body without sending (default false)
    pub dry_run: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct TransitionArgs {
    /// Issue key
    pub key: String,
    /// Transition id or name (from get_transitions)
    pub transition: String,
    /// Optional comment added with the transition (Markdown)
    pub comment_md: Option<String>,
    /// Preview the exact request body without sending (default false)
    pub dry_run: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CommentArgs {
    /// Issue key
    pub key: String,
    /// Comment body in Markdown (converted to ADF)
    pub body_md: String,
    /// Preview the exact request body without sending (default false)
    pub dry_run: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AttachArgs {
    /// Issue key
    pub key: String,
    /// Path of the file to attach, on the machine running the jira binary
    pub file_path: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DownloadArgs {
    /// Issue key
    pub key: String,
    /// Attachment id (from get_issue's attachment list)
    pub attachment_id: String,
    /// Destination directory on the local machine (default: current directory)
    pub dest_dir: Option<String>,
}

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct JiraMcp {
    /// Read by the `#[tool_handler]`-generated dispatch; not referenced directly.
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

fn err(msg: impl Into<String>) -> McpError {
    McpError::internal_error(msg.into(), None)
}

/// Map a jira-core error to a structured MCP error. `data` carries
/// `category` (config|auth|not_found|api|http|parse|io) and, when known,
/// the HTTP status, so agents can decide between retry / re-configure /
/// ask-the-user.
fn mcp_error(e: &Error) -> McpError {
    let (category, status) = match e {
        Error::Unauthorized(m) => {
            return McpError::new(
                ErrorCode::INVALID_PARAMS,
                format!("authentication failed: {m}"),
                Some(json!({ "category": "auth" })),
            )
        }
        Error::NotFound(m) => {
            return McpError::new(
                ErrorCode::INVALID_PARAMS,
                m.clone(),
                Some(json!({ "category": "not_found" })),
            )
        }
        Error::Api { status, .. } => ("api", Some(status.as_u16())),
        Error::Http(_) => ("http", None),
        Error::InvalidInput(m) => {
            return McpError::new(ErrorCode::INVALID_PARAMS, m.clone(), Some(json!({ "category": "invalid_params" })));
        }
        Error::Parse(_) => ("parse", None),
        Error::Io(_) => ("io", None),
    };
    McpError::new(
        ErrorCode::INTERNAL_ERROR,
        e.to_string(),
        Some(json!({ "category": category, "status": status })),
    )
}

/// A problem with the setup rather than with the call: nothing to retry.
fn config_error(message: String) -> McpError {
    McpError::new(ErrorCode::INVALID_PARAMS, message, Some(json!({ "category": "config" })))
}

/// `value` as a tool result. One line of JSON: the reader is a model, and
/// indentation only costs tokens.
fn ok_json(value: serde_json::Value) -> Result<CallToolResult, McpError> {
    let text = serde_json::to_string(&value).map_err(|e| err(e.to_string()))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

fn client() -> Result<(JiraConfig, JiraClient), McpError> {
    let cfg = JiraConfig::load().map_err(config_error)?;
    let client = JiraClient::new(&cfg).map_err(|e| err(e.to_string()))?;
    Ok((cfg, client))
}

/// Run an ops call and map errors to structured MCP errors.
async fn call_ops<F, Fut>(f: F) -> Result<CallToolResult, McpError>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<serde_json::Value, Error>>,
{
    ok_json(f().await.map_err(|e| mcp_error(&e))?)
}

/// A call that cannot be answered as made, whatever the setup: the caller
/// has to change it.
fn invalid_params(message: String) -> McpError {
    McpError::new(ErrorCode::INVALID_PARAMS, message, Some(json!({ "category": "invalid_params" })))
}

/// `call_ops` for a read, whose result is shown in the view asked for: the
/// complete structure with `full=true`, the compact view cut down to the
/// fields of `only`, or all of it.
async fn call_read<F, Fut>(full: Option<bool>, only: Option<&str>, compact: Projection, f: F) -> Result<CallToolResult, McpError>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<serde_json::Value, Error>>,
{
    if full.unwrap_or(false) && only.is_some() {
        return Err(invalid_params("full and only exclude each other: full is everything, only a choice of it".to_string()));
    }
    let view = View::resolve(full.unwrap_or(false)).map_err(config_error)?;
    let only = only.and_then(Only::parse);
    call_ops(|| async {
        f().await.and_then(|value| match view {
            View::Compact => compact(&value, only.as_ref()),
            View::Full => Ok(compact::complete(value)),
        })
    })
    .await
}

#[tool_router]
impl JiraMcp {
    pub fn new() -> Self {
        Self { tool_router: Self::tool_router() }
    }

    // ------------------------------------------------------------------
    // Auth / server
    // ------------------------------------------------------------------

    #[tool(description = "Verify Jira credentials and connectivity; returns server version, deployment type, current user and the active config source. Run this first to validate configuration.")]
    async fn test_auth(&self) -> Result<CallToolResult, McpError> {
        let (cfg, c) = client()?;
        let info = c.server_info().await.map_err(|e| mcp_error(&e))?;
        let me = c.myself().await.map_err(|e| mcp_error(&e))?;
        ok_json(json!({
            "ok": true,
            "configSource": cfg.source.label(),
            "server": info,
            "user": {
                "displayName": me.display_name,
                "email": me.email_address,
                "accountId": me.account_id,
                "name": me.name,
                "active": me.active,
            },
        }))
    }

    #[tool(description = "Get Jira server info: version, deployment type (Cloud/Server), base URL.")]
    async fn server_info(&self) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        let info = c.server_info().await.map_err(|e| mcp_error(&e))?;
        ok_json(json!(info))
    }

    // ------------------------------------------------------------------
    // Reads
    // ------------------------------------------------------------------

    #[tool(description = r#"Search issues with JQL, e.g. "project = PRJ AND status = Open". Each issue carries key, summary, status, type, priority, assignee, labels, created, updated, description (Markdown), fixVersions, customFields by display name and commentCount (where Jira reports one), plus startAt/maxResults/total for manual paging (pass start_at to fetch the next page)."#)]
    async fn search_issues(&self, Parameters(a): Parameters<SearchArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::search, || ops::search(&c, &a.jql, a.start_at, a.max_results.unwrap_or(20))).await
    }

    #[tool(description = r#"Get one issue by key: summary, status, type, priority, assignee and reporter (with their account names), description as Markdown, attachments with ids (use download_attachment with those ids), fixVersions, customFields by display name with their ids (an id is what update_issue writes), commentCount, worklogCount, linked issues (links) and subtasks. Comments come from get_comments, the history from get_history."#)]
    async fn get_issue(&self, Parameters(a): Parameters<KeyArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::get_issue, || ops::get_issue(&c, &a.key)).await
    }

    #[tool(description = "List comments on an issue, newest first: author, created, updated and the body rendered to Markdown. Paginated via start_at/max_results (20 per page).")]
    async fn get_comments(&self, Parameters(a): Parameters<CommentsArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::comments, || ops::comments(&c, &a.key, a.start_at, a.max_results)).await
    }

    #[tool(description = "Show who changed which fields of an issue, from what to what, newest first. Paginated via start_at/max_results (20 per page).")]
    async fn get_history(&self, Parameters(a): Parameters<LogArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::history, || ops::history(&c, &a.key, a.start_at, a.max_results)).await
    }

    #[tool(description = "Show the time booked against an issue (author, started, time spent, comment), newest first. Paginated via start_at/max_results (20 per page).")]
    async fn get_worklog(&self, Parameters(a): Parameters<LogArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::worklog, || ops::worklog(&c, &a.key, a.start_at, a.max_results)).await
    }

    #[tool(description = "List available workflow transitions (id, name, target status) for an issue. Use before transition_issue; transition_issue also accepts names.")]
    async fn get_transitions(&self, Parameters(a): Parameters<KeyArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::transitions, || ops::transitions(&c, &a.key)).await
    }

    #[tool(description = "Get a project's vocabulary: issue types (id + name), versions, components, statuses per issue type, priorities and resolutions. Use to resolve issue type ids for create_issue and to write JQL.")]
    async fn get_project_config(&self, Parameters(a): Parameters<ProjectArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::project, || ops::project_config(&c, &a.project)).await
    }

    #[tool(description = r#"Get create-metadata for a project + issue type (accepts type id or name): each field with its type, whether it is required and up to 20 allowed values (only their number beyond that: name the field in only to list them all). ALWAYS call this before create_issue instead of guessing field formats."#)]
    async fn get_issue_type_metadata(&self, Parameters(a): Parameters<IssueTypeMetaArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::issue_type_metadata, || ops::issue_type_metadata(&c, &a.project, &a.issue_type)).await
    }

    #[tool(description = "List all fields including custom fields with their ids, names and types; query keeps only the fields whose id or name contain it. Prefer field ids (customfield_100xx) in create/update fields payloads.")]
    async fn get_custom_fields(&self, Parameters(a): Parameters<FieldsArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_read(a.full, a.only.as_deref(), compact::custom_fields, || ops::custom_fields(&c, a.query.as_deref())).await
    }

    // ------------------------------------------------------------------
    // Writes (dry_run-aware)
    // ------------------------------------------------------------------

    #[tool(description = "Create an issue. description_md is Markdown (converted to Jira's markup). fields: a JSON object, not a string, merged over the defaults — labels, assignee {name|accountId}, priority {name}, custom fields by id. Set dry_run=true to see the exact request body without sending.")]
    async fn create_issue(&self, Parameters(a): Parameters<CreateArgs>) -> Result<CallToolResult, McpError> {
        let (cfg, c) = client()?;
        let fields = a.fields.as_ref().map(Fields::value);
        call_ops(|| {
            ops::create_issue(
                &c,
                &cfg.url,
                &a.project,
                &a.issue_type,
                &a.summary,
                a.description_md.as_deref(),
                fields.as_ref(),
                a.dry_run.unwrap_or(false),
            )
        })
        .await
    }

    #[tool(description = "Update an issue: change summary/description (Markdown) and/or set fields, a JSON object and not a string (assignee, priority, labels, custom fields by id). At least one change is required. Set dry_run=true to preview the request body.")]
    async fn update_issue(&self, Parameters(a): Parameters<UpdateArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        let fields = a.fields.as_ref().map(Fields::value);
        call_ops(|| {
            ops::update_issue(
                &c,
                &a.key,
                a.summary.as_deref(),
                a.description_md.as_deref(),
                fields.as_ref(),
                a.dry_run.unwrap_or(false),
            )
        })
        .await
    }

    #[tool(description = "Transition (move) an issue to another status. transition accepts the id or name from get_transitions; optional comment_md is added with the transition. Set dry_run=true to preview.")]
    async fn transition_issue(&self, Parameters(a): Parameters<TransitionArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_ops(|| {
            ops::transition_issue(&c, &a.key, &a.transition, a.comment_md.as_deref(), a.dry_run.unwrap_or(false))
        })
        .await
    }

    #[tool(description = "Add a comment to an issue. body_md is Markdown (converted to ADF). Set dry_run=true to preview the request body.")]
    async fn add_comment(&self, Parameters(a): Parameters<CommentArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_ops(|| ops::add_comment(&c, &a.key, &a.body_md, a.dry_run.unwrap_or(false))).await
    }

    #[tool(description = "Attach a local file to an issue. file_path is a path on the machine running the jira binary (in stdio MCP mode: the user's machine).")]
    async fn attach_file(&self, Parameters(a): Parameters<AttachArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        call_ops(|| ops::attach_file(&c, &a.key, &a.file_path)).await
    }

    #[tool(description = "Download an attachment by id (ids come from get_issue's attachment list) into dest_dir (default: current directory). Returns the saved path; the file can then be read/analyzed locally.")]
    async fn download_attachment(&self, Parameters(a): Parameters<DownloadArgs>) -> Result<CallToolResult, McpError> {
        let (_, c) = client()?;
        let dir = a.dest_dir.unwrap_or_else(|| ".".to_string());
        call_ops(|| ops::download_attachment(&c, &a.key, &a.attachment_id, &dir)).await
    }
}

#[tool_handler]
impl ServerHandler for JiraMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "jira",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_protocol_version(ProtocolVersion::V_2024_11_05)
            .with_instructions(
                "Jira tools. Configure via `jira auth login` (config file) or \
                 JIRA_URL / JIRA_USER (or JIRA_EMAIL) / JIRA_API_TOKEN / \
                 JIRA_AUTH_TYPE=bearer env vars. Start with test_auth. \
                 Before create/update, use get_issue_type_metadata and \
                 get_custom_fields instead of guessing field formats; \
                 prefer field ids. Writes support dry_run=true to preview \
                 the exact request. Read tools return a compact view; pass \
                 full=true for the complete response, or only=key,summary,... for fewer fields. Errors carry \
                 data.category (config|auth|not_found|api|http|parse|io) \
                 to guide retries."
                    .to_string(),
            )
    }
}

/// Serve the MCP protocol over stdio until the client disconnects.
pub async fn serve() -> anyhow::Result<()> {
    let service = JiraMcp::new()
        .serve(stdio())
        .await
        .inspect_err(|e| eprintln!("jira mcp: failed to start: {e}"))?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_an_object_however_the_client_sends_them() {
        let read = |text: &str| serde_json::from_str::<Fields>(text).map(|fields| fields.value()).map_err(|e| e.to_string());
        assert_eq!(read(r#"{"labels":["x"],"customfield_10001":3}"#), Ok(json!({"labels":["x"],"customfield_10001":3})));
        assert_eq!(read(r#""{\"labels\":[\"x\"]}""#), Ok(json!({"labels":["x"]})), "sent as a string of JSON");
        // Wrapped the way Jira's own API takes it — unwrapped only like this, around an object.
        assert_eq!(read(r#"{"fields":{"labels":["x"]}}"#), Ok(json!({"labels":["x"]})));
        assert_eq!(read(r#"{"fields":{"labels":["x"]},"priority":{"name":"High"}}"#), Ok(json!({"fields":{"labels":["x"]},"priority":{"name":"High"}})));
        assert_eq!(read(r#"{"fields":"x"}"#), Ok(json!({"fields":"x"})));
        // An object is an object: what Jira makes of it is Jira's to say.
        assert_eq!(read(r#"{"name":"labels","value":["x"]}"#), Ok(json!({"name":"labels","value":["x"]})));
        for wrong in [r#"["labels"]"#, r#"[{"name":"labels","value":["x"]}]"#, r#""labels""#, r#""[\"labels\"]""#, "7", "true", r#"{"#] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_schema_tells_a_client_that_fields_is_an_object() {
        for schema in [schemars::schema_for!(CreateArgs), schemars::schema_for!(UpdateArgs)] {
            let fields = schema.to_value()["properties"]["fields"].clone();
            let text = fields.to_string();
            assert!(!text.contains("$ref"), "behind a reference: {text}");
            let types: Vec<&str> = fields["type"].as_array().map(|types| types.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            assert!(types.contains(&"object") && types.contains(&"null"), "{text}");
            assert_eq!(fields["additionalProperties"], true, "{text}");
        }
    }

    #[test]
    fn a_result_is_one_line_of_json() {
        let result = ok_json(json!({ "key": "X-1", "labels": ["登录"], "nested": { "id": "1" } })).unwrap();
        let wire = serde_json::to_value(&result).unwrap();
        assert_eq!(wire["content"][0]["text"], r#"{"key":"X-1","labels":["登录"],"nested":{"id":"1"}}"#);
    }
}
