//! REST response types (API v2). Optional fields are `Option` so partial
//! responses never fail a decode. Unknown fields of an issue are kept in
//! [`IssueFields::extra`] instead of being dropped.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub deployment_type: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub build_date: Option<String>,
    #[serde(default)]
    pub server_title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub email_address: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub active: Option<bool>,
    #[serde(default)]
    pub time_zone: Option<String>,
}

/// Generic `{id, name}` shape used by status, priority, issuetype, ...
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedValue {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueComment {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub author: Option<UserInfo>,
    /// ADF document; render with [`crate::adf::to_markdown`].
    #[serde(default)]
    pub body: Option<Value>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub updated: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentsWrapper {
    #[serde(default)]
    pub comments: Vec<IssueComment>,
    #[serde(default)]
    pub total: Option<u32>,
    #[serde(default)]
    pub max_results: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueFields {
    #[serde(default)]
    pub summary: Option<String>,
    /// ADF document (`{"version":..,"type":"doc",..}`).
    #[serde(default)]
    pub description: Option<Value>,
    #[serde(default)]
    pub status: Option<NamedValue>,
    #[serde(default)]
    pub issuetype: Option<NamedValue>,
    #[serde(default)]
    pub priority: Option<NamedValue>,
    #[serde(default)]
    pub assignee: Option<UserInfo>,
    #[serde(default)]
    pub reporter: Option<UserInfo>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Jira's field name is singular `attachment`.
    #[serde(default, rename = "attachment")]
    pub attachments: Vec<AttachmentMeta>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub updated: Option<String>,
    #[serde(default)]
    pub comment: Option<CommentsWrapper>,
    /// Every other field Jira returned, by field id — the custom fields
    /// (`customfield_*`) first of all. A model this narrow cannot name them,
    /// and they are most of what an issue *is* on an instance that relies on
    /// them; silently dropping them hid them from every view. Fields that
    /// are `null` are not kept.
    #[serde(flatten, deserialize_with = "non_null")]
    pub extra: BTreeMap<String, Value>,
}

/// Deserialize a map without its `null` entries.
fn non_null<'de, D>(deserializer: D) -> Result<BTreeMap<String, Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let map = BTreeMap::<String, Value>::deserialize(deserializer)?;
    Ok(map.into_iter().filter(|(_, value)| !value.is_null()).collect())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub fields: Option<IssueFields>,
    /// Field id → display name, when the response was asked for it with
    /// `expand=names`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<BTreeMap<String, String>>,
    /// Field id → schema, when the response was asked for it with
    /// `expand=schema`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<BTreeMap<String, FieldSchema>>,
    /// The change history, when the response was asked for it with
    /// `expand=changelog`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog: Option<ChangelogWrapper>,
}

impl Issue {
    /// Description rendered as Markdown (empty string when absent).
    pub fn description_markdown(&self) -> String {
        self.fields
            .as_ref()
            .and_then(|f| f.description.as_ref())
            .map(crate::adf::to_markdown)
            .unwrap_or_default()
    }

    /// Ids of the fields kept in [`IssueFields::extra`].
    pub fn extra_field_ids(&self) -> impl Iterator<Item = &str> {
        self.fields.iter().flat_map(|f| f.extra.keys()).map(String::as_str)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    #[serde(default)]
    pub start_at: Option<u32>,
    #[serde(default)]
    pub max_results: Option<u32>,
    #[serde(default)]
    pub total: Option<u32>,
    #[serde(default)]
    pub issues: Vec<Issue>,
    /// Field id → display name, when the response carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<BTreeMap<String, String>>,
    /// Field id → schema, when the response carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<BTreeMap<String, FieldSchema>>,
}

// ---------------------------------------------------------------------------
// Comments / transitions / attachments
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentsPage {
    #[serde(default)]
    pub comments: Vec<IssueComment>,
    #[serde(default)]
    pub start_at: Option<u32>,
    #[serde(default)]
    pub max_results: Option<u32>,
    #[serde(default)]
    pub total: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transition {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Target status.
    #[serde(default)]
    pub to: Option<NamedValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionsWrapper {
    #[serde(default)]
    pub transitions: Vec<Transition>,
}

/// Attachment entry as returned inside `fields.attachment`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentMeta {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    /// Absolute download URL (requires the same auth).
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub author: Option<UserInfo>,
}

// ---------------------------------------------------------------------------
// Project / metadata
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfig {
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub issue_types: Vec<IssueTypeRef>,
    #[serde(default)]
    pub versions: Vec<VersionRef>,
    #[serde(default)]
    pub components: Vec<NamedValue>,
}

/// A version as listed on a project.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionRef {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub released: Option<bool>,
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub release_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTypeRef {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub subtask: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldSchema {
    #[serde(default)]
    pub r#type: Option<String>,
    // A kind of field has only the details that apply to it; the rest are not printed as `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldMeta {
    #[serde(default)]
    pub required: Option<bool>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub schema: Option<FieldSchema>,
    /// Allowed values for select-type fields.
    #[serde(default)]
    pub allowed_values: Option<Vec<Value>>,
}

/// createmeta response for one issue type: which fields exist and their shapes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueTypeMeta {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub subtask: Option<bool>,
    /// Field key (`summary`, `customfield_10001`, ...) → metadata.
    /// BTreeMap keeps the serialized output deterministic.
    #[serde(default)]
    pub fields: Option<std::collections::BTreeMap<String, FieldMeta>>,
}

/// Wrapper for the aggregated createmeta endpoint
/// (`GET /issue/createmeta?...&expand=projects.issuetypes.fields`),
/// the only shape available on Jira 7.x (the flat per-type endpoint is 8.4+).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatemetaWrapper {
    #[serde(default)]
    pub projects: Vec<CreatemetaProject>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatemetaProject {
    #[serde(default)]
    pub key: Option<String>,
    /// Jira 7.x spells this `issuetypes` (all lowercase); newer versions
    /// use camelCase. Accept both.
    #[serde(default, alias = "issuetypes")]
    pub issue_types: Vec<IssueTypeMeta>,
}

/// Entry of `GET /field`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomField {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub custom: Option<bool>,
    #[serde(default)]
    pub schema: Option<FieldSchema>,
}

// ---------------------------------------------------------------------------
// Change history / worklog
// ---------------------------------------------------------------------------

/// One change: who, when, and which fields took which values.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeHistory {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub author: Option<UserInfo>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub items: Vec<ChangeItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeItem {
    /// The display name of a custom field, the id of a system field.
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default)]
    pub fieldtype: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    /// What `from` shows as, when it is an id.
    #[serde(default)]
    pub from_string: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub to_string: Option<String>,
}

/// The history inside an issue asked for with `expand=changelog`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogWrapper {
    #[serde(default)]
    pub start_at: Option<u32>,
    #[serde(default)]
    pub max_results: Option<u32>,
    #[serde(default)]
    pub total: Option<u32>,
    #[serde(default)]
    pub histories: Vec<ChangeHistory>,
}

/// Entry of `GET /issue/{key}/worklog`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Worklog {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub author: Option<UserInfo>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub updated: Option<String>,
    #[serde(default)]
    pub started: Option<String>,
    #[serde(default)]
    pub time_spent: Option<String>,
    #[serde(default)]
    pub time_spent_seconds: Option<u32>,
    /// Wiki markup.
    #[serde(default)]
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorklogPage {
    #[serde(default)]
    pub start_at: Option<u32>,
    #[serde(default)]
    pub max_results: Option<u32>,
    #[serde(default)]
    pub total: Option<u32>,
    #[serde(default)]
    pub worklogs: Vec<Worklog>,
}

/// Response of `POST /issue` (issue created).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedIssue {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub self_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_issue_keeps_the_fields_the_model_does_not_name() {
        let issue: Issue = serde_json::from_value(json!({
            "id": "1", "key": "X-1",
            "names": { "customfield_10800": "测试环境描述", "summary": "Summary" },
            "fields": {
                "assignee": null, "summary": "登录偶发 500",
                "customfield_10800": "预发环境", "customfield_10801": null,
                "fixVersions": [{ "id": "1", "name": "2.4.0" }],
            },
        }))
        .unwrap();
        assert_eq!(
            issue.fields.unwrap().extra,
            BTreeMap::from([
                ("customfield_10800".to_string(), json!("预发环境")),
                ("fixVersions".to_string(), json!([{ "id": "1", "name": "2.4.0" }])),
            ])
        );
        assert_eq!(issue.names.unwrap()["customfield_10800"], json!("测试环境描述"));
    }

    #[test]
    fn the_extra_fields_are_written_back_where_jira_had_them() {
        let issue: Issue = serde_json::from_value(json!({ "key": "X-1", "fields": { "summary": "s", "customfield_10800": "预发环境" } })).unwrap();
        let value = serde_json::to_value(&issue).unwrap();
        assert_eq!(value["fields"]["customfield_10800"], json!("预发环境"));
        assert_eq!(value["fields"]["summary"], json!("s"));
        assert!(value.get("names").is_none(), "nothing was asked for: {value}");
    }

    #[test]
    fn a_search_page_carries_its_names_and_an_issue_its_ids() {
        let page: SearchResults = serde_json::from_value(json!({
            "names": { "customfield_10800": "测试环境描述" }, "total": 1,
            "issues": [{ "key": "X-1", "fields": { "customfield_10800": "预发环境" } }],
        }))
        .unwrap();
        assert_eq!(page.names.unwrap()["customfield_10800"], json!("测试环境描述"));
        assert_eq!(page.issues[0].extra_field_ids().collect::<Vec<_>>(), ["customfield_10800"]);
    }
}
