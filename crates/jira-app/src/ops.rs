//! Shared operations used by both the CLI and MCP surfaces.
//!
//! `dry_run` is implemented here: write operations build the exact request
//! body, then either return it (dry run) or send it. Both surfaces get
//! identical behavior for free.

use std::collections::{BTreeMap, BTreeSet};

use crate::compact::KNOWN_FIELDS;
use jira_core::{
    build_create_fields, build_update_fields, markdown_to_wiki, resolve_issue_type_id,
    resolve_transition_id, to_markdown, Error, JiraClient,
};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

/// How many comments, history entries or worklogs a page holds unless asked
/// otherwise. Cut here, not by Jira: servers disagree on paging these.
pub const PAGE: u32 = 20;

/// Display names of every field the server knows. The names the response
/// carried come first; for a field it did not cover — a server that ignores
/// `expand=names`, or a field it left out — all fields are looked up. A
/// field that stays nameless is simply absent: a read must not fail over
/// its names.
async fn field_names(c: &JiraClient, from_response: Option<BTreeMap<String, String>>, ids: &[String]) -> BTreeMap<String, String> {
    let mut names = from_response.unwrap_or_default();
    if ids.iter().any(|id| !names.contains_key(id)) {
        names.extend(all_field_names(c).await);
    }
    names
}

/// Id → display name of every field, for a response that named too few.
async fn all_field_names(c: &JiraClient) -> BTreeMap<String, String> {
    c.get_fields()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|field| Some((field.id?, field.name?)))
        .collect()
}

/// What the response said about the fields with these ids, and nothing about
/// the other three hundred.
fn kept<T>(map: Option<BTreeMap<String, T>>, ids: &[String]) -> BTreeMap<String, T> {
    let ids: BTreeSet<&String> = ids.iter().collect();
    map.unwrap_or_default().into_iter().filter(|(id, _)| ids.contains(id)).collect()
}

/// Newest first: by the moment Jira gives, then by id where two share one.
fn newest<T>(list: &mut [T], moment: impl Fn(&T) -> Option<String>, id: impl Fn(&T) -> Option<String>) {
    list.sort_by_key(|item| {
        let id = id(item).and_then(|id| id.parse::<u64>().ok()).unwrap_or(0);
        (std::cmp::Reverse(moment(item)), std::cmp::Reverse(id))
    });
}

/// A page cut here from a list that is already newest first.
fn window(key: &str, all: Vec<Value>, start_at: Option<u32>, max_results: u32) -> Value {
    let start = start_at.unwrap_or(0);
    json!({
        "startAt": start,
        "maxResults": max_results,
        "total": all.len(),
        key: all.into_iter().skip(start as usize).take(max_results as usize).collect::<Vec<_>>(),
    })
}

pub async fn search(c: &JiraClient, jql: &str, start_at: Option<u32>, max_results: u32) -> Result<Value, Error> {
    let mut page = c.search(jql, start_at, max_results).await?;
    let ids: Vec<String> = page.issues.iter().flat_map(|issue| issue.extra_field_ids().map(str::to_string)).collect();
    let known = field_names(c, page.names.take(), &ids).await;
    let names = kept(Some(known.clone()), &ids);
    let schema = kept(page.schema.take(), &ids);
    let mut full = json!({
        "startAt": page.start_at,
        "maxResults": page.max_results,
        "total": page.total,
        "issues": page.issues,
    });
    if !names.is_empty() {
        full["names"] = json!(names);
    }
    if !schema.is_empty() {
        full["schema"] = json!(schema);
    }
    // For `--only`: a field of this server that the page leaves empty is still a field.
    full[KNOWN_FIELDS] = json!(known);
    Ok(full)
}

pub async fn get_issue(c: &JiraClient, key: &str) -> Result<Value, Error> {
    let mut issue = c.get_issue(key).await?;
    let ids: Vec<String> = issue.extra_field_ids().map(str::to_string).collect();
    let known = field_names(c, issue.names.take(), &ids).await;
    let names = kept(Some(known.clone()), &ids);
    let schema = kept(issue.schema.take(), &ids);
    let desc = issue.description_markdown();
    let mut full = json!({ "issue": issue, "descriptionMarkdown": desc });
    if !names.is_empty() {
        full["names"] = json!(names);
    }
    if !schema.is_empty() {
        full["schema"] = json!(schema);
    }
    // For `--only`: a field of this server that the issue leaves empty is still a field.
    full[KNOWN_FIELDS] = json!(known);
    Ok(full)
}

/// The comments on an issue, newest first. Every comment is fetched — Jira 7
/// ignores `maxResults` here — and the page is cut from them.
pub async fn comments(c: &JiraClient, key: &str, start_at: Option<u32>, max_results: Option<u32>) -> Result<Value, Error> {
    let mut comments = c.get_comments(key, None, None).await?.comments;
    newest(&mut comments, |comment| comment.created.clone(), |comment| comment.id.clone());
    let all = comments
        .iter()
        .map(|comment| {
            json!({
                "id": comment.id,
                "author": comment.author.as_ref().and_then(|author| author.display_name.clone()),
                "created": comment.created,
                "updated": comment.updated,
                "bodyMarkdown": comment.body.as_ref().map(to_markdown),
            })
        })
        .collect();
    Ok(window("comments", all, start_at, max_results.unwrap_or(PAGE)))
}

/// Who changed which field of an issue from what to what, newest first.
/// Jira only hands the history over as a whole; the page is cut from it.
pub async fn history(c: &JiraClient, key: &str, start_at: Option<u32>, max_results: Option<u32>) -> Result<Value, Error> {
    let mut histories = c.get_history(key).await?;
    newest(&mut histories, |entry| entry.created.clone(), |entry| entry.id.clone());
    let all = histories
        .iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "author": entry.author.as_ref().and_then(|author| author.display_name.clone()),
                "created": entry.created,
                // What Jira shows for the value, when it shows more than the id.
                "changes": entry.items.iter().map(|item| json!({
                    "field": item.field,
                    "from": item.from_string.as_ref().or(item.from.as_ref()),
                    "to": item.to_string.as_ref().or(item.to.as_ref()),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(window("history", all, start_at, max_results.unwrap_or(PAGE)))
}

/// The time booked against an issue, newest first.
pub async fn worklog(c: &JiraClient, key: &str, start_at: Option<u32>, max_results: Option<u32>) -> Result<Value, Error> {
    let mut logs = c.get_worklog(key).await?;
    newest(&mut logs, |log| log.started.clone(), |log| log.id.clone());
    let all = logs
        .iter()
        .map(|log| {
            json!({
                "id": log.id,
                "author": log.author.as_ref().and_then(|author| author.display_name.clone()),
                "created": log.created,
                "updated": log.updated,
                "started": log.started,
                "timeSpent": log.time_spent,
                "timeSpentSeconds": log.time_spent_seconds,
                "comment": log.comment.as_ref().map(|text| to_markdown(&json!(text))),
            })
        })
        .collect();
    Ok(window("worklogs", all, start_at, max_results.unwrap_or(PAGE)))
}

pub async fn transitions(c: &JiraClient, key: &str) -> Result<Value, Error> {
    Ok(json!(c.get_transitions(key).await?))
}

/// What an issue of a project can be, and the vocabulary a write needs:
/// statuses by issue type, priorities, resolutions. A server that lacks one
/// of these answers 404; that list is left out and the read still succeeds.
pub async fn project_config(c: &JiraClient, project: &str) -> Result<Value, Error> {
    let p = c.get_project(project).await?;
    let (statuses, priorities, resolutions) = tokio::join!(c.get_project_statuses(project), c.get_priorities(), c.get_resolutions());
    let mut full = json!({
        "key": p.key,
        "name": p.name,
        "description": p.description,
        "issueTypes": p.issue_types,
        "versions": p.versions,
        "components": p.components,
    });
    if let Ok(statuses) = statuses {
        let view = statuses_by_type(&statuses, &full["issueTypes"]);
        if view.as_object().is_some_and(|view| !view.is_empty()) {
            full["statuses"] = view;
        }
    }
    for (key, list) in [("priorities", priorities), ("resolutions", resolutions)] {
        if let Ok(list) = list {
            full[key] = json!(list);
        }
    }
    Ok(full)
}

/// Statuses by issue type, from whichever shape a server answers with: a
/// list of issue types on Jira 7, a map keyed by issue type id on newer ones.
fn statuses_by_type(statuses: &Value, issue_types: &Value) -> Value {
    let name_of = |id: &str| {
        issue_types
            .as_array()
            .and_then(|types| types.iter().find(|t| t["id"].as_str() == Some(id)))
            .and_then(|t| t["name"].as_str())
            .unwrap_or(id)
            .to_string()
    };
    let entries: Vec<(String, &Value)> = match statuses.as_array() {
        Some(types) => types.iter().filter_map(|t| Some((t["name"].as_str()?.to_string(), &t["statuses"]))).collect(),
        None => statuses.as_object().into_iter().flatten().map(|(id, list)| (name_of(id), list)).collect(),
    };
    json!(entries.into_iter().map(|(name, list)| (name, names(list))).collect::<BTreeMap<String, Value>>())
}

fn names(list: &Value) -> Value {
    list.as_array().map(|list| Value::Array(list.iter().filter_map(|item| item.get("name").cloned()).collect())).unwrap_or(Value::Null)
}

pub async fn issue_type_metadata(c: &JiraClient, project: &str, issue_type: &str) -> Result<Value, Error> {
    let id = resolve_issue_type_id(c, project, issue_type).await?;
    let meta = c.get_issue_type_meta(project, &id).await?;
    Ok(json!({ "project": project, "issueTypeId": id, "metadata": meta }))
}

/// Every field, or those whose id or name contains `query`.
pub async fn custom_fields(c: &JiraClient, query: Option<&str>) -> Result<Value, Error> {
    let fields = c.get_fields().await?;
    let needle = query.map(str::trim).filter(|query| !query.is_empty()).map(str::to_lowercase);
    Ok(json!(
        fields
            .into_iter()
            .filter(|field| {
                needle.as_ref().is_none_or(|needle| [field.id.as_deref(), field.name.as_deref()].into_iter().flatten().any(|text| text.to_lowercase().contains(needle)))
            })
            .collect::<Vec<_>>()
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_page_is_cut_from_the_newest_end() {
        let all: Vec<Value> = (1..=25).map(|n| json!(n)).collect();
        assert_eq!(
            window("comments", all, Some(20), 20),
            json!({ "startAt": 20, "maxResults": 20, "total": 25, "comments": [21, 22, 23, 24, 25] })
        );
        assert_eq!(window("comments", vec![], None, PAGE), json!({ "startAt": 0, "maxResults": 20, "total": 0, "comments": [] }));
    }

    #[test]
    fn newest_first_goes_by_the_moment_then_the_id() {
        let mut entries = vec![
            json!({ "id": "9", "created": "2026-11-02T10:00:00.000+0800" }),
            json!({ "id": "10", "created": "2026-11-03T10:00:00.000+0800" }),
            json!({ "id": "12", "created": "2026-11-02T10:00:00.000+0800" }),
            json!({ "id": "1", "created": null }),
        ];
        newest(&mut entries, |entry| entry["created"].as_str().map(str::to_string), |entry| entry["id"].as_str().map(str::to_string));
        assert_eq!(entries.iter().map(|entry| entry["id"].as_str().unwrap()).collect::<Vec<_>>(), ["10", "12", "9", "1"]);
    }

    #[test]
    fn statuses_come_from_either_shape_a_server_answers_in() {
        let types = json!([{ "id": "1", "name": "Bug" }, { "id": "3", "name": "Task" }]);
        let list = json!([{ "id": "1", "name": "Bug", "statuses": [{ "name": "OPEN" }, { "name": "Closed" }] }]);
        let map = json!({ "3": [{ "name": "To Do" }] });
        assert_eq!(statuses_by_type(&list, &types), json!({ "Bug": ["OPEN", "Closed"] }));
        assert_eq!(statuses_by_type(&map, &types), json!({ "Task": ["To Do"] }));
    }
}

// ---------------------------------------------------------------------------
// Writes (dry_run-aware)
// ---------------------------------------------------------------------------

/// `fields` has to be an object. Anything else used to be dropped without a
/// word: an update then said there was nothing to do, and an issue was
/// created without the fields it was meant to carry.
fn fields_object(fields: Option<&Value>) -> Result<(), Error> {
    let kind = match fields {
        None | Some(Value::Object(_)) => return Ok(()),
        Some(Value::String(_)) => "a string",
        Some(Value::Array(_)) => "an array",
        Some(Value::Number(_)) => "a number",
        Some(Value::Bool(_)) => "a boolean",
        Some(Value::Null) => "null",
    };
    Err(Error::InvalidInput(format!(
        "`fields` must be a JSON object, e.g. {{\"labels\":[\"x\"]}}, not {kind}"
    )))
}

pub async fn create_issue(
    c: &JiraClient,
    base_url: &str,
    project: &str,
    issue_type: &str,
    summary: &str,
    description_md: Option<&str>,
    fields: Option<&Value>,
    dry_run: bool,
) -> Result<Value, Error> {
    fields_object(fields)?;
    let f = build_create_fields(project, issue_type, summary, description_md, fields);
    if dry_run {
        return Ok(json!({ "dryRun": true, "method": "POST", "path": "/rest/api/2/issue", "body": { "fields": f } }));
    }
    let created = c.create_issue(f).await?;
    let key = created.key.clone().unwrap_or_default();
    Ok(json!({
        "created": true,
        "key": key,
        "id": created.id,
        "self": created.self_url,
        "url": format!("{base_url}/browse/{key}"),
    }))
}

pub async fn update_issue(
    c: &JiraClient,
    key: &str,
    summary: Option<&str>,
    description_md: Option<&str>,
    fields: Option<&Value>,
    dry_run: bool,
) -> Result<Value, Error> {
    fields_object(fields)?;
    let f = build_update_fields(summary, description_md, fields);
    if f.as_object().is_none_or(|o| o.is_empty()) {
        return Err(Error::InvalidInput("nothing to update: provide summary / description-md / fields".into()));
    }
    if dry_run {
        return Ok(json!({ "dryRun": true, "method": "PUT", "path": format!("/rest/api/2/issue/{key}"), "body": { "fields": f } }));
    }
    c.update_issue(key, f).await?;
    Ok(json!({ "updated": true, "key": key }))
}

pub async fn transition_issue(
    c: &JiraClient,
    key: &str,
    id_or_name: &str,
    comment_md: Option<&str>,
    dry_run: bool,
) -> Result<Value, Error> {
    let (id, name) = resolve_transition_id(c, key, id_or_name).await?;
    let comment_text = comment_md
        .filter(|s| !s.is_empty())
        .map(markdown_to_wiki);
    if dry_run {
        return Ok(json!({
            "dryRun": true,
            "method": "POST",
            "path": format!("/rest/api/2/issue/{key}/transitions"),
            "body": { "transition": { "id": id, "name": name }, "commentMarkdown": comment_md },
        }));
    }
    c.transition_issue(key, &id, comment_text).await?;
    Ok(json!({ "transitioned": true, "key": key, "transition": name }))
}

pub async fn add_comment(c: &JiraClient, key: &str, body_md: &str, dry_run: bool) -> Result<Value, Error> {
    let text = markdown_to_wiki(body_md);
    if dry_run {
        return Ok(json!({ "dryRun": true, "method": "POST", "path": format!("/rest/api/2/issue/{key}/comment"), "body": { "body": text } }));
    }
    let cm = c.add_comment(key, text).await?;
    Ok(json!({ "added": true, "key": key, "commentId": cm.id }))
}

pub async fn attach_file(c: &JiraClient, key: &str, file_path: &str) -> Result<Value, Error> {
    let att = c.attach_file(key, file_path).await?;
    Ok(json!({ "attached": true, "key": key, "attachment": att }))
}

pub async fn download_attachment(c: &JiraClient, key: &str, attachment_id: &str, dest_dir: &str) -> Result<Value, Error> {
    let path = c.download_attachment(key, attachment_id, dest_dir).await?;
    Ok(json!({ "downloaded": true, "key": key, "attachmentId": attachment_id, "savedTo": path }))
}
