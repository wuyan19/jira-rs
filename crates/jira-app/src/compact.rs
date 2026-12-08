//! What the read commands return.
//!
//! Every read used to print the complete result as indented JSON, `null`s
//! and all. Most of that is structure an agent never needs: a search page of
//! 20 issues came to 28 KB — a third of it indentation — and the issue type
//! metadata, requested before every create, to 43 KB. Reads now return a
//! *compact view*: one line holding what an agent works with.
//!
//! - Nothing informative is left out. Bodies (as Markdown), attachment ids,
//!   issue type, version and transition ids are all there, and so are the
//!   custom fields, by display name. What goes is what repeats or can be
//!   inferred: indentation, `null` and empty values, the `{id, name}` around
//!   a status, the account details behind a display name, a field whose value
//!   is a handle for Jira's own use, such as a rank.
//! - A list stays visible when empty (`"issues": []`), so "nothing found" is
//!   not mistaken for a broken call.
//! - Comments, history and worklog come a page at a time, newest first — cut
//!   here, since servers disagree on where to cut them.
//! - The complete structure stays one flag away (`--full`, `full=true`,
//!   `JIRA_OUTPUT=full`), and so does less of the view (`--only`, `only=…`).
//!   That is what lets the views stay this small.
//!
//! Each function takes the result as `crate::ops` returns it, so both views
//! come from the same data and the CLI and MCP show the same thing.

use std::collections::BTreeMap;

use jira_core::{to_markdown, Error};
use serde_json::{json, Map, Value};

/// What the CLI and the MCP server show for a read: the complete result as
/// `crate::ops` returns it, and the fields asked for with `--only` / `only`.
pub type Projection = fn(&Value, Option<&Only>) -> Result<Value, Error>;

/// The fields a read was asked for with `--only` / `only`: view keys, field
/// ids or display names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Only(Vec<String>);

impl Only {
    /// A comma-separated list; anything blank is dropped. `None` asks for
    /// nothing, which is everything.
    pub fn parse(list: &str) -> Option<Self> {
        let names: Vec<String> = list.split(',').map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).collect();
        (!names.is_empty()).then_some(Self(names))
    }

    fn hit(&self, name: &str) -> Option<usize> {
        self.0.iter().position(|wanted| wanted.eq_ignore_ascii_case(name))
    }
}

/// Which of the two views a read returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// One line with the fields an agent works with.
    Compact,
    /// The complete structure, as the operations return it.
    Full,
}

impl View {
    /// The view asked for with `--full` / `full=true`. Without it,
    /// `JIRA_OUTPUT` decides; a value that names neither view is an error.
    pub fn resolve(asked_for_full: bool) -> Result<Self, String> {
        if asked_for_full {
            return Ok(Self::Full);
        }
        Self::from_setting(std::env::var("JIRA_OUTPUT").ok().as_deref())
    }

    fn from_setting(setting: Option<&str>) -> Result<Self, String> {
        match setting.map(str::trim) {
            None | Some("") => Ok(Self::Compact),
            Some(s) if s.eq_ignore_ascii_case("compact") => Ok(Self::Compact),
            Some(s) if s.eq_ignore_ascii_case("full") => Ok(Self::Full),
            Some(s) => Err(format!("JIRA_OUTPUT must be \"full\" or \"compact\", not \"{s}\"")),
        }
    }
}

/// Key of a read result that carries the display name of every field the
/// server knows, for `--only` to tell a field that is empty on this issue
/// from a name that matches nothing. It is not part of what `--full` shows.
pub const KNOWN_FIELDS: &str = "knownFields";

/// The complete structure as it is shown: without what only the compact
/// view needs.
pub fn complete(mut value: Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.remove(KNOWN_FIELDS);
    }
    value
}

/// What `--only` can name in a view.
#[derive(Clone, Copy)]
struct Vocab {
    /// The keys of what the view lists: issues, comments, changes.
    entries: &'static [&'static str],
    /// The keys inside those, and the paging of a page.
    nested: &'static [&'static str],
    /// Whether a custom field is shown with its id (one issue) or by its
    /// value alone (a list).
    ids: bool,
}

const PAGE: [&str; 3] = ["startAt", "maxResults", "total"];
const ISSUE: [&str; 22] = [
    "key", "summary", "status", "type", "priority", "assignee", "reporter", "labels", "created", "updated", "description",
    "attachments", "commentCount", "worklogCount", "links", "subtasks", "fixVersions", "versions", "components",
    "duedate", "resolution", "parent",
];
const INSIDE_AN_ISSUE: [&str; 6] = ["customFields", "accountId", "displayName", "filename", "size", "mimeType"];
const INSIDE_A_PAGE_OF_ISSUES: [&str; 9] = [
    "startAt", "maxResults", "total", "customFields", "accountId", "displayName", "filename", "size", "mimeType",
];
const ONE_ISSUE: Vocab = Vocab { entries: &ISSUE, nested: &INSIDE_AN_ISSUE, ids: true };
const A_PAGE_OF_ISSUES: Vocab = Vocab { entries: &ISSUE, nested: &INSIDE_A_PAGE_OF_ISSUES, ids: false };
const COMMENTS: Vocab = Vocab { entries: &["id", "author", "created", "updated", "body"], nested: &PAGE, ids: false };
const CHANGES: Vocab =
    Vocab { entries: &["author", "created", "changes"], nested: &["startAt", "maxResults", "total", "field", "from", "to"], ids: false };
const WORKLOGS: Vocab = Vocab { entries: &["id", "author", "started", "timeSpent", "seconds", "comment"], nested: &PAGE, ids: false };
const TRANSITIONS: Vocab = Vocab { entries: &["transitions"], nested: &["id", "name", "to"], ids: false };
const PROJECT: Vocab = Vocab {
    entries: &["key", "name", "description", "issueTypes", "versions", "components", "statuses", "priorities", "resolutions"],
    nested: &["id", "name", "subtask", "released"],
    ids: false,
};
const FIELDS: Vocab = Vocab { entries: &["id", "name", "type"], nested: &[], ids: false };

/// The names of every field a read knows about, from whichever key carries
/// them; what a result shows without `--only` needs only those with a value.
fn known_in(full: &Value) -> &Value {
    full.get(KNOWN_FIELDS).filter(|known| known.is_object()).unwrap_or(&full["names"])
}

/// A view cut down to the fields in `only`. `key` and `summary` stay on
/// every issue — without them a row says nothing — and so does the paging.
///
/// A field that is named and exists is there even when it is empty on this
/// issue, as `null`: whether it has a value is then plain to see. Only a
/// name that matches nothing the server knows is an error.
fn restrict(view: Value, only: Option<&Only>, known: &Value, vocab: Vocab) -> Result<Value, Error> {
    let Some(only) = only else { return Ok(view) };
    let names: BTreeMap<String, String> = known.as_object().into_iter().flatten().filter_map(|(id, name)| Some((id.clone(), name.as_str()?.to_string()))).collect();
    let (mut used, mut fields) = (vec![false; only.0.len()], Vec::new());
    for (at, wanted) in only.0.iter().enumerate() {
        let key = vocab.entries.iter().chain(vocab.nested).any(|key| wanted.eq_ignore_ascii_case(key)) || wanted.eq_ignore_ascii_case("customFields");
        match if key { None } else { field_named(wanted, &names) } {
            // A key of the view, or every custom field: nothing to fill in.
            _ if key => used[at] = true,
            // A field the server knows; it is filled in below when this issue leaves it empty.
            Some(id) => {
                used[at] = true;
                fields.push(id);
            }
            None => {}
        }
    }
    let mut restricted = restrict_value(&view, only, &names, &mut used);
    // With nothing to match against — a page without entries and no names — nothing can be unknown.
    let nothing_to_match = names.is_empty()
        && view.as_object().is_some_and(|object| object.values().all(|value| value.as_array().is_none_or(|list| list.is_empty())));
    if !nothing_to_match {
        // What can be named: every key of the view, empty or not, then the custom fields the entries have.
        let mut available: Vec<String> = vocab.entries.iter().chain(vocab.nested).map(|key| (*key).to_string()).collect();
        custom_fields_in(&view, &mut available);
        check(only, &used, available)?;
    }
    fill(&mut restricted, only, &vocab, &names, &fields);
    Ok(restricted)
}

/// The id of the field a selector names, by id or by display name.
fn field_named(wanted: &str, names: &BTreeMap<String, String>) -> Option<String> {
    names.iter().find(|(id, name)| wanted.eq_ignore_ascii_case(id) || name.eq_ignore_ascii_case(wanted)).map(|(id, _)| id.clone())
}

/// Every entry of the view gets the keys that were named and the custom
/// fields that were named, when it does not have them: empty, not missing.
fn fill(value: &mut Value, only: &Only, vocab: &Vocab, names: &BTreeMap<String, String>, fields: &[String]) {
    match value {
        Value::Array(list) => list.iter_mut().for_each(|item| fill(item, only, vocab, names, fields)),
        Value::Object(object) if object.keys().any(|key| vocab.entries.contains(&key.as_str())) => {
            for key in vocab.entries {
                if only.hit(key).is_some() && !object.contains_key(*key) {
                    object.insert((*key).to_string(), Value::Null);
                }
            }
            if !fields.is_empty() {
                let customs = object.entry("customFields").or_insert_with(|| json!({})).as_object_mut().expect("customFields is an object");
                for id in fields {
                    // One this issue has a value for is already there.
                    let label = label(id, names);
                    if !customs.contains_key(&label) {
                        let shown = if vocab.ids { json!({ "id": id, "value": null }) } else { Value::Null };
                        customs.insert(label, shown);
                    }
                }
            }
        }
        // A page, or what wraps a list: only its lists hold entries.
        Value::Object(object) => object.values_mut().filter(|item| item.is_array()).for_each(|list| fill(list, only, vocab, names, fields)),
        _ => {}
    }
}

/// What a custom field is called in a view: its display name, or its id
/// where two fields share the name or it has none.
fn label(id: &str, names: &BTreeMap<String, String>) -> String {
    match names.get(id) {
        Some(name) if names.values().filter(|other| *other == name).count() == 1 => name.clone(),
        _ => id.to_string(),
    }
}

/// A name that matched nothing is an error listing what would have matched:
/// a typo then costs one call, not a wrong answer.
fn check(only: &Only, used: &[bool], available: Vec<String>) -> Result<(), Error> {
    let unknown: Vec<String> = only.0.iter().zip(used).filter(|(_, used)| !**used).map(|(name, _)| format!("'{name}'")).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let mut listed: Vec<String> = Vec::new();
    available.iter().for_each(|name| {
        if !listed.contains(&format!("'{name}'")) {
            listed.push(format!("'{name}'"));
        }
    });
    let more = if listed.len() > 80 { listed.truncate(80); ", …" } else { "" };
    Err(Error::NotFound(match listed.is_empty() {
        true => format!("no field {} here", unknown.join(", ")),
        false => format!("no field {} here; available: {}{more}", unknown.join(", "), listed.join(", ")),
    }))
}

/// The custom fields the issues in `value` have a value for, by what they
/// are called in the view.
fn custom_fields_in(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Array(list) => list.iter().for_each(|item| custom_fields_in(item, out)),
        Value::Object(object) if object.contains_key("customFields") => {
            object["customFields"].as_object().into_iter().flatten().for_each(|(label, _)| out.push(label.clone()))
        }
        // A page, or what wraps a list: only its lists hold entries.
        Value::Object(object) => object.values().filter(|item| item.is_array()).for_each(|list| custom_fields_in(list, out)),
        _ => {}
    }
}

fn restrict_value(value: &Value, only: &Only, names: &BTreeMap<String, String>, used: &mut [bool]) -> Value {
    match value {
        Value::Array(list) => Value::Array(list.iter().map(|item| restrict_value(item, only, names, used)).collect()),
        // An issue.
        Value::Object(object) if object.get("key").is_some_and(Value::is_string) => Value::Object(
            object
                .iter()
                .filter_map(|(key, item)| {
                    if key == "key" || key == "summary" {
                        // Always there, and an answer to their name too.
                        if let Some(at) = only.hit(key) {
                            used[at] = true;
                        }
                        return Some((key.clone(), item.clone()));
                    }
                    if key == "customFields" {
                        let kept = restrict_customs(item, only, names, used);
                        return has_value(&kept).then(|| (key.clone(), kept));
                    }
                    only.hit(key).map(|at| used[at] = true).and_then(|_| Some((key.clone(), item.clone())))
                })
                .collect(),
        ),
        // A page: the paging stays, the entries are cut down.
        Value::Object(object) if object.contains_key("total") => Value::Object(
            object
                .iter()
                .map(|(key, item)| {
                    if let Some(at) = only.hit(key) {
                        used[at] = true;
                    }
                    (key.clone(), if item.is_array() { restrict_value(item, only, names, used) } else { item.clone() })
                })
                .collect(),
        ),
        // Anything else, such as a transition: a key that is named, and what
        // is named below one that is not.
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter_map(|(key, item)| match only.hit(key) {
                    Some(at) => {
                        used[at] = true;
                        Some((key.clone(), item.clone()))
                    }
                    None if item.is_object() || item.is_array() => {
                        let inner = restrict_value(item, only, names, used);
                        has_value(&inner).then(|| (key.clone(), inner))
                    }
                    None => None,
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// Those of the custom fields that were named, by display name or by id —
/// or all of them for `customFields`.
fn restrict_customs(fields: &Value, only: &Only, names: &BTreeMap<String, String>, used: &mut [bool]) -> Value {
    Value::Object(
        fields
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(label, entry)| {
                let by_name = |wanted: &str| {
                    wanted.eq_ignore_ascii_case("customFields")
                        || wanted.eq_ignore_ascii_case(label)
                        || names.iter().any(|(id, name)| name.as_str() == label.as_str() && wanted.eq_ignore_ascii_case(id))
                };
                let hit = only.0.iter().position(|wanted| by_name(wanted));
                hit.inspect(|&at| used[at] = true).map(|_| (label.clone(), entry.clone()))
            })
            .collect(),
    )
}

/// A search page: each issue with what a list is read for, description as
/// Markdown included — a list of issues is often all an agent needed, and
/// fetching each description separately costs more than carrying it.
pub fn search(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let names = &full["names"];
    let schema = &full["schema"];
    let issues = full["issues"].as_array().map(|list| list.iter().map(|issue| list_row(issue, names, schema)).collect()).unwrap_or_default();
    restrict(paged(full, "issues", issues), only, known_in(full), A_PAGE_OF_ISSUES)
}

fn list_row(issue: &Value, names: &Value, schema: &Value) -> Value {
    let fields = &issue["fields"];
    let mut pairs = vec![
        ("key", issue["key"].clone()),
        ("summary", fields["summary"].clone()),
        ("status", reference_name(&fields["status"])),
        ("type", reference_name(&fields["issuetype"])),
        ("priority", reference_name(&fields["priority"])),
        ("assignee", display_name(&fields["assignee"])),
        ("labels", non_empty(fields["labels"].clone())),
        ("created", fields["created"].clone()),
        ("updated", fields["updated"].clone()),
        ("commentCount", comment_count(fields)),
        ("description", markdown(&fields["description"])),
    ];
    pairs.extend(rest(fields));
    pairs.push(("customFields", customs(fields, names, schema, false)));
    keep(pairs)
}

/// The standard fields the typed model does not carry and an issue is read
/// for too: by name, like everything else in the view.
fn rest(fields: &Value) -> Vec<(&'static str, Value)> {
    vec![
        ("fixVersions", named(&fields["fixVersions"])),
        ("versions", named(&fields["versions"])),
        ("components", named(&fields["components"])),
        ("duedate", fields["duedate"].clone()),
        ("resolution", reference_name(&fields["resolution"])),
        ("parent", fields["parent"]["key"].clone()),
    ]
}

/// The custom fields that have a value, by display name (the id where two
/// fields share one, or none is known). A list shows each value; `get_issue`
/// also shows the id, since that is what a write sends.
fn customs(fields: &Value, names: &Value, schema: &Value, detailed: bool) -> Value {
    let Some(fields) = fields.as_object() else {
        return Value::Null;
    };
    let customs: Vec<(&String, &Value)> = fields
        .iter()
        .filter(|(id, value)| id.starts_with("customfield_") && has_value(value) && !internal(&schema[id.as_str()]))
        .collect();
    Value::Object(
        customs
            .iter()
            .map(|(id, value)| {
                let shared = names[id.as_str()].as_str().is_some_and(|name| {
                    customs.iter().filter(|(other, _)| names[other.as_str()].as_str() == Some(name)).count() > 1
                });
                let label = names[id.as_str()].as_str().filter(|_| !shared).map(str::to_string).unwrap_or_else(|| (*id).clone());
                let value = field_value(value, detailed, text(&schema[id.as_str()]));
                (label, if detailed { keep(vec![("id", json!(id)), ("value", value)]) } else { value })
            })
            .filter(|(_, value)| !is_empty(value))
            .collect(),
    )
}

/// One issue. Unlike a search row, the users carry what writing the field
/// back needs (`name` on Data Center, `accountId` on Cloud), the custom
/// fields their ids, the attachments their ids, and the description appears
/// once, as Markdown. It also says what else there is: the counts, and the
/// issues around this one.
pub fn get_issue(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let issue = &full["issue"];
    let fields = &issue["fields"];
    let mut pairs = vec![
        ("key", issue["key"].clone()),
        ("summary", fields["summary"].clone()),
        ("status", reference_name(&fields["status"])),
        ("type", reference_name(&fields["issuetype"])),
        ("priority", reference_name(&fields["priority"])),
        ("assignee", account(&fields["assignee"])),
        ("reporter", account(&fields["reporter"])),
        ("labels", non_empty(fields["labels"].clone())),
        ("created", fields["created"].clone()),
        ("updated", fields["updated"].clone()),
        ("description", full["descriptionMarkdown"].clone()),
        ("attachments", attachments(&fields["attachment"])),
        ("commentCount", comment_count(fields)),
        ("worklogCount", fields["worklog"]["total"].clone()),
        ("links", links(&fields["issuelinks"])),
        ("subtasks", subtasks(&fields["subtasks"])),
    ];
    pairs.extend(rest(fields));
    pairs.push(("customFields", customs(fields, &full["names"], &full["schema"], true)));
    restrict(keep(pairs), only, known_in(full), ONE_ISSUE)
}

/// The comments on an issue, newest first.
pub fn comments(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let list = full["comments"]
        .as_array()
        .map(|page| {
            page.iter()
                .map(|comment| {
                    keep(vec![
                        ("id", comment["id"].clone()),
                        ("author", comment["author"].clone()),
                        ("created", comment["created"].clone()),
                        ("updated", comment["updated"].clone()),
                        ("body", comment["bodyMarkdown"].clone()),
                    ])
                })
                .collect()
        })
        .unwrap_or_default();
    restrict(paged(full, "comments", list), only, &Value::Null, COMMENTS)
}

/// The change history of an issue, newest first: who changed which field
/// from what to what.
pub fn history(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let list = full["history"]
        .as_array()
        .map(|page| {
            page.iter()
                .map(|entry| {
                    keep(vec![
                        ("author", entry["author"].clone()),
                        ("created", entry["created"].clone()),
                        (
                            "changes",
                            non_empty(Value::Array(
                                entry["changes"]
                                    .as_array()
                                    .map(|changes| {
                                        changes
                                            .iter()
                                            .map(|change| {
                                                keep(vec![
                                                    ("field", change["field"].clone()),
                                                    ("from", change["from"].clone()),
                                                    ("to", change["to"].clone()),
                                                ])
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default(),
                            )),
                        ),
                    ])
                })
                .collect()
        })
        .unwrap_or_default();
    restrict(paged(full, "history", list), only, &Value::Null, CHANGES)
}

/// The time booked against an issue, newest first.
pub fn worklog(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let list = full["worklogs"]
        .as_array()
        .map(|page| {
            page.iter()
                .map(|entry| {
                    keep(vec![
                        ("id", entry["id"].clone()),
                        ("author", entry["author"].clone()),
                        ("started", entry["started"].clone()),
                        ("timeSpent", entry["timeSpent"].clone()),
                        ("seconds", entry["timeSpentSeconds"].clone()),
                        ("comment", entry["comment"].clone()),
                    ])
                })
                .collect()
        })
        .unwrap_or_default();
    restrict(paged(full, "worklogs", list), only, &Value::Null, WORKLOGS)
}

pub fn transitions(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let list: Vec<Value> = full["transitions"]
        .as_array()
        .map(|ts| {
            ts.iter()
                .map(|t| {
                    keep(vec![
                        ("id", t["id"].clone()),
                        ("name", t["name"].clone()),
                        ("to", reference_name(&t["to"])),
                    ])
                })
                .collect()
        })
        .unwrap_or_default();
    restrict(json!({ "transitions": list }), only, &Value::Null, TRANSITIONS)
}

/// A project's vocabulary: what its issues can be, and what the fields that
/// are the same for all of them can say.
pub fn project(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let issue_types = full["issueTypes"]
        .as_array()
        .map(|ts| {
            ts.iter()
                .map(|t| {
                    keep(vec![
                        ("id", t["id"].clone()),
                        ("name", t["name"].clone()),
                        ("subtask", t["subtask"].clone()),
                    ])
                })
                .collect()
        })
        .unwrap_or_default();
    let versions = full["versions"]
        .as_array()
        .map(|vs| {
            vs.iter()
                .map(|v| {
                    keep(vec![
                        ("id", v["id"].clone()),
                        ("name", v["name"].clone()),
                        ("released", v["released"].clone()),
                    ])
                })
                .collect()
        })
        .unwrap_or_default();
    restrict(
        keep(vec![
            ("key", full["key"].clone()),
            ("name", full["name"].clone()),
            ("description", full["description"].clone()),
            ("issueTypes", Value::Array(issue_types)),
            ("versions", Value::Array(versions)),
            ("components", named(&full["components"])),
            ("statuses", full["statuses"].clone()),
            ("priorities", named(&full["priorities"])),
            ("resolutions", named(&full["resolutions"])),
        ]),
        only,
        &Value::Null,
        PROJECT,
    )
}

pub fn custom_fields(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let view = Value::Array(
        full.as_array()
            .map(|fields| {
                fields
                    .iter()
                    .map(|f| {
                        keep(vec![
                            ("id", f["id"].clone()),
                            ("name", f["name"].clone()),
                            ("type", field_type(&f["schema"])),
                        ])
                    })
                    .collect()
            })
            .unwrap_or_default(),
    );
    restrict(view, only, &Value::Null, FIELDS)
}

/// How many allowed values a field lists before it says how many there are.
const ALLOWED_SHOWN: usize = 20;

/// Create-metadata: for each field its type, whether it is required, and the
/// values it takes. The fields sit at the top level.
///
/// A field with more than [`ALLOWED_SHOWN`] values says how many instead of
/// listing them: nothing is decided over a list that long. `only` names the
/// fields to decide about — by id or by name — and those list every value.
pub fn issue_type_metadata(full: &Value, only: Option<&Only>) -> Result<Value, Error> {
    let meta = &full["metadata"];
    let (mut fields, mut used, mut available) = (Map::new(), vec![false; only.map_or(0, |only| only.0.len())], Vec::new());
    for (id, field) in meta["fields"].as_object().into_iter().flatten() {
        let name = field["name"].as_str().unwrap_or_default();
        // Listed for the error a wrong name gets, whichever fields are shown.
        available.extend([id.clone(), name.to_string()]);
        if let Some(only) = only {
            match only.hit(id).or_else(|| only.hit(name)) {
                Some(at) => used[at] = true,
                None => continue,
            }
        }
        let allowed = match id.as_str() {
            // The caller chose the project and the issue type.
            "project" | "issuetype" if only.is_none() => Value::Null,
            _ => allowed_values(&field["allowedValues"]),
        };
        let count = allowed.as_array().map(|values| json!(values.len()));
        let long = only.is_none() && allowed.as_array().is_some_and(|values| values.len() > ALLOWED_SHOWN);
        let required = if field["required"].as_bool() == Some(true) { json!(true) } else { Value::Null };
        fields.insert(
            id.clone(),
            keep(vec![
                ("name", field["name"].clone()),
                ("required", required),
                ("type", field_type(&field["schema"])),
                ("allowedValues", if long { Value::Null } else { non_empty(allowed) }),
                ("allowedValuesCount", if long { count.unwrap_or(Value::Null) } else { Value::Null }),
            ]),
        );
    }
    if let Some(only) = only {
        check(only, &used, available)?;
    }
    let mut view = keep(vec![
        ("project", full["project"].clone()),
        ("issueTypeId", full["issueTypeId"].clone()),
        ("issueType", meta["name"].clone()),
    ]);
    view["fields"] = Value::Object(fields);
    Ok(view)
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

/// An object of the `pairs` whose values carry something: `null`, `""`,
/// blank text and
/// `{}` are left out. Lists are the caller's call, since an empty one can be
/// the answer.
fn keep(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .filter(|(_, value)| !is_empty(value))
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    )
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

/// `value`, unless it is an empty list.
fn non_empty(value: Value) -> Value {
    match value.as_array() {
        Some(list) if list.is_empty() => Value::Null,
        _ => value,
    }
}

/// Whether a field says anything: `null`, `""`, blank text, `{}`, `[]` do not.
fn has_value(value: &Value) -> bool {
    !is_empty(value) && !value.as_array().is_some_and(|list| list.is_empty())
}

/// The `name` of an `{id, name}` reference: a status, an issue type, a
/// priority, the status a transition leads to.
fn reference_name(value: &Value) -> Value {
    value.get("name").cloned().unwrap_or(Value::Null)
}

/// A user the way a list shows one.
fn display_name(value: &Value) -> Value {
    value.get("displayName").cloned().unwrap_or(Value::Null)
}

/// A user the way `get_issue` shows one.
fn account(value: &Value) -> Value {
    keep(vec![
        ("name", value["name"].clone()),
        ("accountId", value["accountId"].clone()),
        ("displayName", value["displayName"].clone()),
    ])
}

/// The `name`s of a list of references, such as the fix versions of an issue.
fn named(list: &Value) -> Value {
    non_empty(Value::Array(
        list.as_array().map(|list| list.iter().filter_map(|item| item.get("name").cloned()).collect()).unwrap_or_default(),
    ))
}

/// A custom field's value the way an agent reads it. What is recognised is
/// reduced — an option to its value, a user to the display name, wiki text
/// to Markdown — and anything else is kept, minus its `null`s and the link
/// back to the API. `wiki` says whether its text is wiki markup; `None`
/// leaves it to the text: of several lines, it is, as a description is.
fn field_value(value: &Value, detailed: bool, wiki: Option<bool>) -> Value {
    match value {
        Value::Object(_) => field_object(value, detailed, wiki),
        Value::Array(list) => non_empty(Value::Array(
            list.iter().map(|item| field_value(item, detailed, wiki)).filter(|item| !item.is_null()).collect(),
        )),
        Value::String(text) if wiki == Some(true) || wiki.is_none() && text.contains('\n') => markdown(value),
        _ => value.clone(),
    }
}

/// An object as a custom field's value.
fn field_object(value: &Value, detailed: bool, wiki: Option<bool>) -> Value {
    if value["type"].as_str() == Some("doc") {
        return markdown(value);
    }
    if value.get("displayName").is_some() {
        return if detailed { account(value) } else { display_name(value) };
    }
    // An option together with the second level of a cascading select.
    if let Some(children) = value.get("children").filter(|children| !children.is_null()) {
        return keep(vec![("value", value["value"].clone()), ("children", field_value(children, detailed, wiki))]);
    }
    reference(value).unwrap_or_else(|| pruned(value, detailed, wiki))
}

/// `value`, `name` or `label` of an object that is nothing beyond that with
/// an id and a link — an option, a group — or a version, which adds whether
/// it is released.
fn reference(value: &Value) -> Option<Value> {
    const OF_A_VERSION: [&str; 6] =
        ["archived", "released", "releaseDate", "userReleaseDate", "releaseDateWithMonthName", "projectId"];
    let object = value.as_object()?;
    let (key, named) = ["value", "name", "label"].into_iter().find_map(|key| Some((key, object.get(key).filter(|named| named.is_string())?)))?;
    let plain = |other: &str, item: &Value| {
        other == key || item.is_null() || matches!(other, "id" | "self" | "iconUrl" | "avatarId") || OF_A_VERSION.contains(&other)
    };
    object.iter().all(|(other, item)| plain(other, item)).then(|| named.clone())
}

/// An object of a shape this does not know: as it is, without the API link
/// and the empty values.
fn pruned(value: &Value, detailed: bool, wiki: Option<bool>) -> Value {
    Value::Object(
        value
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| key.as_str() != "self")
            .map(|(key, item)| (key.clone(), field_value(item, detailed, wiki)))
            .filter(|(_, item)| !is_empty(item))
            .collect(),
    )
}

/// The same page as the complete result, with other entries. The entries
/// are there even when there are none; the paging only when there is any.
fn paged(full: &Value, key: &str, list: Vec<Value>) -> Value {
    let mut page = keep(vec![
        ("startAt", full["startAt"].clone()),
        ("maxResults", full["maxResults"].clone()),
        ("total", full["total"].clone()),
    ]);
    page[key] = Value::Array(list);
    page
}

/// The issues this one is linked to, grouped by how Jira words the link:
/// `relates to`, `blocks`, `is blocked by`.
fn links(list: &Value) -> Value {
    let mut grouped: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for link in list.as_array().into_iter().flatten() {
        let (side, other) = if link.get("outwardIssue").is_some() { ("outward", &link["outwardIssue"]) } else { ("inward", &link["inwardIssue"]) };
        if other.get("key").is_none() {
            continue;
        }
        let fields = &other["fields"];
        grouped.entry(link["type"][side].as_str().unwrap_or("relates to")).or_default().push(keep(vec![
            ("key", other["key"].clone()),
            ("summary", fields["summary"].clone()),
            ("status", reference_name(&fields["status"])),
        ]));
    }
    Value::Object(grouped.into_iter().map(|(verb, issues)| (verb.to_string(), Value::Array(issues))).collect())
}

fn subtasks(list: &Value) -> Value {
    non_empty(Value::Array(
        list.as_array()
            .map(|list| {
                list.iter()
                    .map(|subtask| {
                        keep(vec![
                            ("key", subtask["key"].clone()),
                            ("summary", subtask["fields"]["summary"].clone()),
                            ("status", reference_name(&subtask["fields"]["status"])),
                        ])
                    })
                    .collect()
            })
            .unwrap_or_default(),
    ))
}

/// Custom field types whose value is a handle for Jira's own use — a rank, a
/// sprint id — and says nothing to a reader.
const INTERNAL: [&str; 4] = ["gh-global-rank-customfield", "gh-lexo-rank", "gh-sprint-customfield", "gh-epic-status-customfield"];

/// Whether the field's schema marks it as one of those.
fn internal(schema: &Value) -> bool {
    schema["custom"].as_str().is_some_and(|custom| INTERNAL.iter().any(|kind| custom.ends_with(kind)))
}

/// Whether a field's text is wiki markup, when its schema says: a text area
/// is rendered as one, a single-line text field is not.
fn text(schema: &Value) -> Option<bool> {
    match schema["custom"].as_str().unwrap_or_default().rsplit(':').next().unwrap_or_default() {
        "textarea" | "readonlyfield" | "wiki" => Some(true),
        "textfield" => Some(false),
        _ => None,
    }
}

fn markdown(value: &Value) -> Value {
    Value::String(to_markdown(value))
}

fn attachments(list: &Value) -> Value {
    non_empty(Value::Array(
        list.as_array()
            .map(|list| {
                list.iter()
                    .map(|att| {
                        keep(vec![
                            ("id", att["id"].clone()),
                            ("filename", att["filename"].clone()),
                            ("size", att["size"].clone()),
                            ("mimeType", att["mimeType"].clone()),
                        ])
                    })
                    .collect()
            })
            .unwrap_or_default(),
    ))
}

/// Jira reports the number of comments on an issue without their bodies.
fn comment_count(fields: &Value) -> Value {
    let comment = &fields["comment"];
    comment["total"]
        .as_u64()
        .map(|total| json!(total))
        .or_else(|| comment["comments"].as_array().map(|list| json!(list.len())))
        .unwrap_or(Value::Null)
}

/// A field's type, with the element type of a list: `string`, `array[option]`.
fn field_type(schema: &Value) -> Value {
    let kind = schema["type"].as_str().unwrap_or("");
    match schema["items"].as_str().filter(|_| !kind.is_empty()) {
        Some(items) => json!(format!("{kind}[{items}]")),
        None => json!(kind),
    }
}

/// `allowedValues` reduced to what a write needs: wherever Jira accepts an
/// id it also accepts the option's value or the name.
fn allowed_values(allowed: &Value) -> Value {
    match allowed.as_array() {
        Some(list) => Value::Array(list.iter().map(allowed_value).collect()),
        // Not the shape Jira documents: leave it as it is.
        None => allowed.clone(),
    }
}

fn allowed_value(value: &Value) -> Value {
    let Some(object) = value.as_object() else {
        return value.clone();
    };
    match object.get("children").and_then(Value::as_array).filter(|children| !children.is_empty()) {
        // A cascading select: the second level is picked together with the first.
        Some(children) => json!({
            "value": object.get("value").or_else(|| object.get("name")),
            "children": children.iter().map(allowed_value).collect::<Vec<_>>(),
        }),
        None => ["value", "name", "label"]
            .iter()
            .find_map(|key| object.get(*key).filter(|value| value.is_string()))
            .cloned()
            .unwrap_or_else(|| value.clone()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // A read without `--only`, shown as it comes.
    fn search(full: &Value) -> Value { super::search(full, None).unwrap() }
    fn get_issue(full: &Value) -> Value { super::get_issue(full, None).unwrap() }
    fn comments(full: &Value) -> Value { super::comments(full, None).unwrap() }
    fn transitions(full: &Value) -> Value { super::transitions(full, None).unwrap() }
    fn project(full: &Value) -> Value { super::project(full, None).unwrap() }
    fn custom_fields(full: &Value) -> Value { super::custom_fields(full, None).unwrap() }
    fn issue_type_metadata(full: &Value) -> Value { super::issue_type_metadata(full, None).unwrap() }
    fn field_value(value: &Value, detailed: bool) -> Value { super::field_value(value, detailed, None) }

    const CREATED: &str = "2024-05-01T10:00:00.000+0800";
    const UPDATED: &str = "2024-05-03T09:12:00.000+0800";

    fn user(name: Option<&str>, display_name: &str) -> Value {
        json!({
            "accountId": null, "active": true, "displayName": display_name, "emailAddress": "x@example.com",
            "key": name, "name": name, "timeZone": "Asia/Shanghai",
        })
    }

    /// An issue the way `ops` returns it: every field of the model, `null`s included.
    fn issue(key: &str) -> Value {
        json!({
            "id": "10001", "key": key,
            "fields": {
                "assignee": user(Some("zhangsan"), "张三"), "attachment": [], "comment": null, "created": CREATED,
                "description": null, "issuetype": { "id": "1", "name": "Bug" }, "labels": [], "priority": null,
                "reporter": user(None, "李四"), "status": { "id": "1", "name": "Open" }, "summary": "登录偶发 500",
                "updated": UPDATED,
            },
        })
    }

    /// What `ops` puts next to a result: the names of its fields.
    fn with_names(mut full: Value, names: Value) -> Value {
        full["names"] = names;
        full
    }

    #[test]
    fn search_rows_carry_what_a_list_is_read_for() {
        let mut first = issue("PRJ-1");
        first["fields"]["description"] = json!("h1. 标题\n正文 *加粗*");
        first["fields"]["labels"] = json!(["login"]);
        first["fields"]["comment"] = json!({ "comments": [], "maxResults": 20, "startAt": 0, "total": 12 });
        let page = json!({ "issues": [first, issue("PRJ-2")], "maxResults": 20, "startAt": 0, "total": 2 });
        assert_eq!(
            search(&page),
            json!({
                "issues": [
                    {
                        "assignee": "张三", "commentCount": 12, "created": CREATED, "description": "# 标题\n正文 **加粗**",
                        "key": "PRJ-1", "labels": ["login"], "status": "Open", "summary": "登录偶发 500",
                        "type": "Bug", "updated": UPDATED,
                    },
                    {
                        "assignee": "张三", "created": CREATED, "key": "PRJ-2", "status": "Open",
                        "summary": "登录偶发 500", "type": "Bug", "updated": UPDATED,
                    },
                ],
                "maxResults": 20, "startAt": 0, "total": 2,
            })
        );
    }

    #[test]
    fn an_empty_list_still_says_so() {
        let nothing = json!({ "issues": [], "maxResults": 20, "startAt": 0, "total": 0 });
        assert_eq!(search(&nothing), nothing);
        let nothing = json!({ "comments": [], "maxResults": 20, "startAt": 0, "total": 0 });
        assert_eq!(comments(&nothing), nothing);
        assert_eq!(transitions(&json!({ "transitions": [] })), json!({ "transitions": [] }));
        assert_eq!(project(&json!({ "issueTypes": [], "versions": [] })), json!({ "issueTypes": [], "versions": [] }));
    }

    #[test]
    fn an_issue_shows_its_description_once_and_what_a_write_needs() {
        let mut full = json!({ "descriptionMarkdown": "# 标题\n正文 **加粗**", "issue": issue("PRJ-1") });
        full["issue"]["fields"]["description"] = json!("h1. 标题\n正文 *加粗*");
        full["issue"]["fields"]["attachment"] = json!([{
            "author": user(None, "李四"), "content": "https://jira.example.com/secure/attachment/5/a.png", "created": CREATED,
            "filename": "a.png", "id": "5", "mimeType": "image/png", "size": 12,
        }]);
        full["issue"]["fields"]["comment"] = json!({ "comments": [{ "id": "9" }] });
        assert_eq!(
            get_issue(&full),
            json!({
                "assignee": { "displayName": "张三", "name": "zhangsan" },
                "attachments": [{ "filename": "a.png", "id": "5", "mimeType": "image/png", "size": 12 }],
                "commentCount": 1, "created": CREATED,
                "description": "# 标题\n正文 **加粗**", "key": "PRJ-1", "reporter": { "displayName": "李四" },
                "status": "Open", "summary": "登录偶发 500", "type": "Bug", "updated": UPDATED,
            })
        );
    }

    #[test]
    fn a_user_carries_the_account_the_deployment_writes_and_nothing_else() {
        // Cloud identifies a user by accountId, Data Center by name.
        let mut full = json!({ "issue": issue("PRJ-1") });
        full["issue"]["fields"]["assignee"] =
            json!({ "accountId": "5b10a2", "active": true, "displayName": "张三", "emailAddress": "z@example.com" });
        full["issue"]["fields"]["reporter"] = json!({ "active": false, "emailAddress": "l@example.com", "timeZone": "UTC" });
        let view = get_issue(&full);
        assert_eq!(view["assignee"], json!({ "accountId": "5b10a2", "displayName": "张三" }));
        assert!(view.get("reporter").is_none(), "no account to write and no name to show: {view}");
    }

    #[test]
    fn comments_carry_the_author_dates_and_the_markdown_body() {
        let page = json!({
            "comments": [
                { "author": "王五", "bodyMarkdown": "[~zhangsan] 已修复", "created": CREATED, "id": "9", "updated": UPDATED },
                { "author": null, "bodyMarkdown": null, "created": null, "id": "10", "updated": null },
            ],
            "maxResults": 20, "startAt": 0, "total": 2,
        });
        assert_eq!(
            comments(&page),
            json!({
                "comments": [
                    { "author": "王五", "body": "[~zhangsan] 已修复", "created": CREATED, "id": "9", "updated": UPDATED },
                    { "id": "10" },
                ],
                "maxResults": 20, "startAt": 0, "total": 2,
            })
        );
    }

    #[test]
    fn transitions_keep_their_ids_and_name_the_target_status() {
        let full = json!({ "transitions": [{ "id": "11", "name": "Start Progress", "to": { "id": "3", "name": "In Progress" } }] });
        assert_eq!(
            transitions(&full),
            json!({ "transitions": [{ "id": "11", "name": "Start Progress", "to": "In Progress" }] })
        );
    }

    #[test]
    fn a_project_lists_its_types_and_versions_by_id_and_name() {
        let full = json!({
            "issueTypes": [{ "description": "A bug", "id": "1", "name": "Bug", "subtask": false }],
            "key": "PRJ", "name": "电商平台研发",
            "versions": [{ "id": "10000", "name": "2.3.0" }],
        });
        assert_eq!(
            project(&full),
            json!({
                "issueTypes": [{ "id": "1", "name": "Bug", "subtask": false }], "key": "PRJ", "name": "电商平台研发",
                "versions": [{ "id": "10000", "name": "2.3.0" }],
            })
        );
    }

    #[test]
    fn fields_reduce_their_schema_to_a_type() {
        let full = json!([
            { "custom": false, "id": "labels", "name": "Labels", "schema": { "items": "string", "system": "labels", "type": "array" } },
            { "custom": true, "id": "customfield_10100", "name": "需求来源",
              "schema": { "custom": "com.atlassian.jira.plugin.system.customfieldtypes:select", "customId": 10100, "type": "option" } },
        ]);
        assert_eq!(
            custom_fields(&full),
            json!([
                { "id": "labels", "name": "Labels", "type": "array[string]" },
                { "id": "customfield_10100", "name": "需求来源", "type": "option" },
            ])
        );
    }

    #[test]
    fn metadata_shows_what_a_create_has_to_decide() {
        let full = json!({
            "issueTypeId": "1", "project": "PRJ",
            "metadata": {
                "fields": {
                    "customfield_10101": {
                        "allowedValues": [{ "id": "1", "self": "https://jira.example.com/rest/api/2/customFieldOption/1", "value": "订单" },
                                          { "id": "2", "self": "https://jira.example.com/rest/api/2/customFieldOption/2", "value": "支付" }],
                        "name": "所属模块", "required": false, "schema": { "custom": "…:select", "customId": 10101, "type": "option" },
                    },
                    "customfield_10111": {
                        "allowedValues": [{ "id": "1", "value": "全部用户" }], "name": "影响范围", "required": true,
                        "schema": { "custom": "…:multiselect", "customId": 10111, "items": "option", "type": "array" },
                    },
                    "customfield_10112": {
                        "allowedValues": [{ "children": [{ "id": "3", "value": "子模块" }], "id": "2", "value": "模块" }],
                        "name": "级联模块", "required": false, "schema": { "custom": "…:cascadingselect", "customId": 10112, "type": "cascadingselect" },
                    },
                    "issuetype": {
                        "allowedValues": [{ "iconUrl": "…", "id": "1", "name": "Bug", "subtask": false }], "name": "Issue Type", "required": true,
                        "schema": { "system": "issuetype", "type": "issuetype" },
                    },
                    "labels": {
                        "allowedValues": [], "name": "Labels", "required": false, "schema": { "items": "string", "system": "labels", "type": "array" },
                    },
                    "priority": {
                        "allowedValues": [{ "iconUrl": "…", "id": "2", "name": "High" }, { "iconUrl": "…", "id": "3", "name": "Medium" }],
                        "name": "Priority", "required": false, "schema": { "system": "priority", "type": "priority" },
                    },
                    "project": {
                        "allowedValues": [{ "avatarUrls": { "48x48": "…" }, "id": "10000", "key": "PRJ", "name": "电商平台研发" }],
                        "name": "Project", "required": true, "schema": { "system": "project", "type": "project" },
                    },
                    "summary": { "name": "Summary", "required": true, "schema": { "system": "summary", "type": "string" } },
                },
                "id": "1", "name": "Bug", "subtask": false,
            },
        });
        assert_eq!(
            issue_type_metadata(&full),
            json!({
                "fields": {
                    "customfield_10101": { "allowedValues": ["订单", "支付"], "name": "所属模块", "type": "option" },
                    "customfield_10111": { "allowedValues": ["全部用户"], "name": "影响范围", "required": true, "type": "array[option]" },
                    "customfield_10112": { "allowedValues": [{ "children": ["子模块"], "value": "模块" }], "name": "级联模块", "type": "cascadingselect" },
                    "issuetype": { "name": "Issue Type", "required": true, "type": "issuetype" },
                    "labels": { "name": "Labels", "type": "array[string]" },
                    "priority": { "allowedValues": ["High", "Medium"], "name": "Priority", "type": "priority" },
                    "project": { "name": "Project", "required": true, "type": "project" },
                    "summary": { "name": "Summary", "required": true, "type": "string" },
                },
                "issueType": "Bug", "issueTypeId": "1", "project": "PRJ",
            })
        );
    }

    #[test]
    fn custom_fields_show_by_name_and_only_when_they_say_something() {
        let mut full = json!({ "issue": issue("PRJ-1"), "names": {
            "customfield_10800": "测试环境描述", "customfield_10801": "测试步骤", "customfield_10803": "测试结果",
            "customfield_10804": "优先级", "customfield_10900": "负责人", "customfield_10808": "同名", "customfield_10809": "同名",
        } });
        let fields = &mut full["issue"]["fields"];
        fields["customfield_10800"] = json!("预发环境");
        fields["customfield_10801"] = json!("h3. 步骤\n# 输入 *错误密码*");
        fields["customfield_10803"] = json!({ "id": "101", "self": "https://jira.example.com/rest/api/2/customFieldOption/101", "value": "未执行" });
        fields["customfield_10804"] = json!([{ "id": "1", "self": "…", "value": "P0" }, { "id": "2", "self": "…", "value": "P1" }]);
        fields["customfield_10900"] = json!({ "name": "lisi", "displayName": "李四", "active": true });
        fields["customfield_10807"] = json!({ "id": "7", "value": "没有名字" });
        fields["customfield_10808"] = json!("甲");
        fields["customfield_10809"] = json!("乙");
        fields["customfield_10802"] = json!(null);
        fields["customfield_10805"] = json!([]);
        fields["customfield_10806"] = json!("");
        fields["fixVersions"] = json!([{ "id": "1", "name": "2.4.0", "released": true }]);
        assert_eq!(
            get_issue(&full)["customFields"],
            json!({
                "customfield_10807": { "id": "customfield_10807", "value": "没有名字" },
                "customfield_10808": { "id": "customfield_10808", "value": "甲" },
                "customfield_10809": { "id": "customfield_10809", "value": "乙" },
                "优先级": { "id": "customfield_10804", "value": ["P0", "P1"] },
                "测试步骤": { "id": "customfield_10801", "value": "### 步骤\n1. 输入 **错误密码**" },
                "测试环境描述": { "id": "customfield_10800", "value": "预发环境" },
                "测试结果": { "id": "customfield_10803", "value": "未执行" },
                "负责人": { "id": "customfield_10900", "value": { "displayName": "李四", "name": "lisi" } },
            })
        );
        let page = json!({ "issues": [full["issue"].clone()], "names": full["names"].clone() });
        let row = &search(&page)["issues"][0];
        assert_eq!(
            row["customFields"],
            json!({
                "customfield_10807": "没有名字", "customfield_10808": "甲", "customfield_10809": "乙", "优先级": ["P0", "P1"],
                "测试步骤": "### 步骤\n1. 输入 **错误密码**", "测试环境描述": "预发环境", "测试结果": "未执行", "负责人": "李四",
            })
        );
        assert_eq!(row["fixVersions"], json!(["2.4.0"]));
        assert!(get_issue(&with_names(json!({ "issue": issue("PRJ-2") }), json!({}))).get("customFields").is_none());
    }

    #[test]
    fn a_custom_value_loses_only_what_repeats() {
        // A cascading select keeps its second level.
        let cascading = json!({ "id": "1", "self": "…", "value": "模块", "children": { "id": "2", "self": "…", "value": "子模块" } });
        assert_eq!(field_value(&cascading, false), json!({ "children": "子模块", "value": "模块" }));
        assert_eq!(field_value(&json!({ "id": "1", "value": "模块", "children": null }), false), json!("模块"));
        // A version goes by its name; a shape this does not know keeps its content.
        assert_eq!(field_value(&json!({ "id": "1", "name": "2.4.0", "released": true, "archived": false }), false), json!("2.4.0"));
        let steps = json!([{ "index": 1, "step": "打开页面", "data": null, "self": "…" }]);
        assert_eq!(field_value(&steps, false), json!([{ "index": 1, "step": "打开页面" }]));
        // A Cloud document renders as Markdown.
        let doc = json!({ "version": 1, "type": "doc", "content": [{ "type": "paragraph", "content": [{ "text": "正文", "marks": [{ "type": "strong" }] }] }] });
        assert_eq!(field_value(&doc, false), json!("**正文**\n\n"));
    }

    #[test]
    fn only_keeps_what_it_names_and_always_the_key_and_summary() {
        let mut full = with_names(json!({ "issue": issue("PRJ-1") }), json!({ "customfield_10800": "测试环境描述" }));
        full["issue"]["fields"]["customfield_10800"] = json!("预发环境");
        full["issue"]["fields"]["customfield_10801"] = json!("h3. 步骤");
        // Without a schema to say so, one line of text is not taken for wiki markup.
        let only = Only::parse(" status, 测试环境描述 ,customfield_10801,UPDATED").unwrap();
        assert_eq!(
            super::get_issue(&full, Some(&only)).unwrap(),
            json!({
                "key": "PRJ-1", "summary": "登录偶发 500", "status": "Open", "updated": UPDATED,
                "customFields": {
                    "customfield_10801": { "id": "customfield_10801", "value": "h3. 步骤" },
                    "测试环境描述": { "id": "customfield_10800", "value": "预发环境" },
                },
            })
        );
        // A list row is named the same ways; on it a field id resolves through the names.
        let page = json!({ "issues": [full["issue"].clone()], "names": { "customfield_10800": "测试环境描述" } });
        let only = Only::parse("测试环境描述").unwrap();
        assert_eq!(
            super::search(&page, Some(&only)).unwrap(),
            json!({ "issues": [{ "key": "PRJ-1", "summary": "登录偶发 500", "customFields": { "测试环境描述": "预发环境" } }] })
        );
        // `customFields` on its own asks for all of them.
        let all = super::search(&page, Some(&Only::parse("customFields").unwrap())).unwrap();
        assert_eq!(all["issues"][0]["customFields"], json!({ "customfield_10801": "h3. 步骤", "测试环境描述": "预发环境" }));
        // Paging is not a field: naming it is not an error, and it stays anyway — as do the key and the summary.
        let page = json!({ "issues": [full["issue"].clone()], "startAt": 0, "maxResults": 20, "total": 1 });
        assert_eq!(
            super::search(&page, Some(&Only::parse("total").unwrap())).unwrap(),
            json!({ "startAt": 0, "maxResults": 20, "total": 1, "issues": [{ "key": "PRJ-1", "summary": "登录偶发 500" }] })
        );
    }

    #[test]
    fn a_name_that_matches_nothing_is_an_error_naming_what_would() {
        let mut full = with_names(json!({ "issue": issue("PRA-1") }), json!({ "customfield_10800": "测试环境描述" }));
        full["issue"]["fields"]["customfield_10800"] = json!("预发环境");
        let err = super::get_issue(&full, Some(&Only::parse("stauts, 测试环境描述").unwrap())).unwrap_err().to_string();
        assert!(err.contains("'stauts'") && !err.contains("'测试环境描述' here"), "{err}");
        assert!(err.contains("available: ") && err.contains("'status'") && err.contains("'description'") && err.contains("'测试环境描述'"), "{err}");
        // The list says what can be named — every key, and custom fields by what they are called — not only what has a value.
        assert!(err.contains("available: 'key', 'summary', 'status'") && !err.contains("'customfield_10800'"), "{err}");
        // An empty page has nothing to match a name against.
        let empty = json!({ "issues": [], "startAt": 0, "maxResults": 20, "total": 0 });
        assert_eq!(super::search(&empty, Some(&Only::parse("anything").unwrap())).unwrap(), empty);
        assert_eq!(Only::parse(" , "), None, "a blank list asks for nothing special");
    }

    #[test]
    fn an_issue_names_the_issues_around_it_and_how_much_else_there_is() {
        let mut full = json!({ "issue": issue("PRJ-1") });
        let fields = &mut full["issue"]["fields"];
        fields["worklog"] = json!({ "total": 3, "worklogs": [] });
        fields["issuelinks"] = json!([
            { "type": { "outward": "blocks", "inward": "is blocked by" }, "outwardIssue": { "key": "PRJ-9", "fields": { "summary": "被挡住的", "status": { "name": "Open" } } } },
            { "type": { "outward": "blocks", "inward": "is blocked by" }, "inwardIssue": { "key": "PRJ-8", "fields": { "summary": "挡住它的", "status": { "name": "Closed" } } } },
        ]);
        fields["subtasks"] = json!([{ "key": "PRJ-2", "fields": { "summary": "子任务", "status": { "name": "Open" } } }]);
        let view = get_issue(&full);
        assert_eq!(view["worklogCount"], json!(3));
        assert_eq!(
            view["links"],
            json!({
                "blocks": [{ "key": "PRJ-9", "summary": "被挡住的", "status": "Open" }],
                "is blocked by": [{ "key": "PRJ-8", "summary": "挡住它的", "status": "Closed" }],
            })
        );
        assert_eq!(view["subtasks"], json!([{ "key": "PRJ-2", "summary": "子任务", "status": "Open" }]));
        // A list row carries none of it: `get_issue` is where they are read.
        let row = &search(&json!({ "issues": [full["issue"].clone()] }))["issues"][0];
        assert!(row.get("links").is_none() && row.get("subtasks").is_none() && row.get("worklogCount").is_none());
    }

    #[test]
    fn history_and_worklog_are_pages_of_their_own() {
        let full = json!({ "startAt": 0, "maxResults": 20, "total": 2, "history": [
            { "id": "2", "author": "李四", "created": UPDATED, "changes": [{ "field": "status", "from": "1", "to": "3" }] },
            { "id": "1", "author": null, "created": CREATED, "changes": [{ "field": "Attachment", "from": null, "to": "125395" }] },
        ] });
        assert_eq!(
            super::history(&full, None).unwrap(),
            json!({ "startAt": 0, "maxResults": 20, "total": 2, "history": [
                { "author": "李四", "created": UPDATED, "changes": [{ "field": "status", "from": "1", "to": "3" }] },
                { "created": CREATED, "changes": [{ "field": "Attachment", "to": "125395" }] },
            ] })
        );
        let full = json!({ "startAt": 0, "maxResults": 20, "total": 1, "worklogs": [
            { "id": "1", "author": "张三", "started": CREATED, "timeSpent": "2h", "timeSpentSeconds": 7200, "comment": null },
        ] });
        let worklogs = json!([{ "id": "1", "author": "张三", "started": CREATED, "timeSpent": "2h", "seconds": 7200 }]);
        assert_eq!(super::worklog(&full, None).unwrap(), json!({ "startAt": 0, "maxResults": 20, "total": 1, "worklogs": worklogs }));
        // `--only` reaches into the entries.
        let only = Only::parse("started,timeSpent").unwrap();
        let kept = json!([{ "started": CREATED, "timeSpent": "2h" }]);
        assert_eq!(super::worklog(&full, Some(&only)).unwrap(), json!({ "startAt": 0, "maxResults": 20, "total": 1, "worklogs": kept }));
    }

    #[test]
    fn metadata_lists_a_long_set_of_values_only_once_its_field_is_named() {
        let values: Vec<Value> = (1..=25).map(|n| json!({ "id": n.to_string(), "value": format!("选项{n}") })).collect();
        let mut full = json!({ "issueTypeId": "1", "project": "PRJ", "metadata": { "name": "Bug", "fields": {
            "customfield_10100": { "name": "模块", "required": false, "schema": { "type": "option" }, "allowedValues": values },
            "summary": { "name": "Summary", "required": true, "schema": { "type": "string" } },
        } } });
        assert_eq!(issue_type_metadata(&full)["fields"]["customfield_10100"], json!({ "name": "模块", "type": "option", "allowedValuesCount": 25 }));
        // Named — by name or by id — the field lists every value, and nothing else is shown.
        let named = Only::parse("模块").unwrap();
        let every: Vec<String> = (1..=25).map(|n| format!("选项{n}")).collect();
        assert_eq!(
            super::issue_type_metadata(&full, Some(&named)).unwrap(),
            json!({ "project": "PRJ", "issueTypeId": "1", "issueType": "Bug",
                    "fields": { "customfield_10100": { "name": "模块", "type": "option", "allowedValues": every } } })
        );
        assert!(super::issue_type_metadata(&full, Some(&Only::parse("customfield_10100").unwrap())).unwrap()["fields"].get("summary").is_none());
        let err = super::issue_type_metadata(&full, Some(&Only::parse("模块, nosuch").unwrap())).unwrap_err().to_string();
        assert!(err.contains("'nosuch'") && err.contains("'summary'") && err.contains("'Summary'"), "{err}");
        // A set that fits is listed.
        full["metadata"]["fields"]["customfield_10100"]["allowedValues"] = json!(&values[..20]);
        assert!(issue_type_metadata(&full)["fields"]["customfield_10100"].get("allowedValues").is_some());
    }

    #[test]
    fn a_project_shows_the_words_its_fields_can_say() {
        let full = json!({
            "key": "PRJ", "name": "电商平台研发", "issueTypes": [], "versions": [{ "id": "1", "name": "2.4.0", "released": false }],
            "components": [{ "id": "9", "name": "订单" }], "statuses": { "BUG": ["OPEN", "Closed"] },
            "priorities": [{ "id": "1", "name": "High" }], "resolutions": [],
        });
        assert_eq!(
            project(&full),
            json!({
                "key": "PRJ", "name": "电商平台研发", "issueTypes": [], "versions": [{ "id": "1", "name": "2.4.0", "released": false }],
                "components": ["订单"], "statuses": { "BUG": ["OPEN", "Closed"] }, "priorities": ["High"],
            })
        );
        assert_eq!(super::project(&full, Some(&Only::parse("statuses").unwrap())).unwrap(), json!({ "key": "PRJ", "statuses": { "BUG": ["OPEN", "Closed"] } }));
    }

    #[test]
    fn what_says_nothing_is_not_shown() {
        let mut full = with_names(json!({ "issue": issue("PRJ-1") }), json!({ "customfield_10100": "Rank", "customfield_10800": "Test environment" }));
        let fields = &mut full["issue"]["fields"];
        fields["customfield_10100"] = json!("0|i0dfdt:");
        fields["customfield_10800"] = json!("  ");
        full["schema"] = json!({ "customfield_10100": { "type": "any", "custom": "com.pyxis.greenhopper.jira:gh-global-rank-customfield" } });
        assert!(get_issue(&full).get("customFields").is_none(), "a rank is a handle, and blank text is nothing");
    }

    #[test]
    fn a_text_area_is_wiki_markup_even_on_one_line() {
        let area = json!({ "type": "string", "custom": "com.atlassian.jira.plugin.system.customfieldtypes:textarea" });
        let line = json!({ "type": "string", "custom": "com.atlassian.jira.plugin.system.customfieldtypes:textfield" });
        assert_eq!(super::field_value(&json!("*重点*"), false, text(&area)), json!("**重点**"));
        assert_eq!(super::field_value(&json!("*重点*"), false, text(&line)), json!("*重点*"));
    }

    #[test]
    fn a_field_that_is_named_is_there_even_when_it_is_empty() {
        // Nothing but the fields the fixture gives: no description, no Severity.
        let mut full = with_names(json!({ "issue": issue("PRJ-1") }), json!({ "customfield_10500": "Severity", "customfield_10800": "测试环境描述" }));
        full["knownFields"] = full["names"].clone();
        let only = Only::parse("key,description").unwrap();
        assert_eq!(super::get_issue(&full, Some(&only)).unwrap(), json!({ "key": "PRJ-1", "summary": "登录偶发 500", "description": null }));
        // … whatever the case of the name, and a custom field counts by name or by id.
        let only = Only::parse("Description,Assignee,severity,customfield_10800").unwrap();
        assert_eq!(
            super::get_issue(&full, Some(&only)).unwrap(),
            json!({
                "key": "PRJ-1", "summary": "登录偶发 500", "description": null, "assignee": { "displayName": "张三", "name": "zhangsan" },
                "customFields": { "Severity": { "id": "customfield_10500", "value": null }, "测试环境描述": { "id": "customfield_10800", "value": null } },
            })
        );
        // A list row shows a custom field by its value alone.
        let page = json!({ "issues": [full["issue"].clone()], "names": full["names"], "knownFields": full["knownFields"], "total": 1 });
        let only = Only::parse("key,description,Severity").unwrap();
        assert_eq!(
            super::search(&page, Some(&only)).unwrap(),
            json!({ "issues": [{ "key": "PRJ-1", "summary": "登录偶发 500", "description": null, "customFields": { "Severity": null } }], "total": 1 })
        );
        // Without `--only` an empty field is still left out.
        assert!(get_issue(&full).get("description").is_none() && get_issue(&full).get("customFields").is_none());
        // A name that is no key and no field is still an error, on an empty page too.
        let empty = json!({ "issues": [], "total": 0, "knownFields": full["knownFields"] });
        assert!(super::search(&empty, Some(&Only::parse("Severity").unwrap())).is_ok());
        assert!(super::search(&empty, Some(&Only::parse("nosuch").unwrap())).is_err());
    }

    #[test]
    fn a_key_inside_the_entries_can_be_named_without_being_there() {
        // A change from nothing to something has no `from`.
        let full = json!({ "startAt": 0, "maxResults": 20, "total": 1, "history": [{ "author": "李四", "created": CREATED, "changes": [{ "field": "Attachment", "to": "125395" }] }] });
        assert_eq!(
            super::history(&full, Some(&Only::parse("author,from,to").unwrap())).unwrap(),
            json!({ "startAt": 0, "maxResults": 20, "total": 1, "history": [{ "author": "李四", "changes": [{ "to": "125395" }] }] })
        );
        assert!(super::history(&full, Some(&Only::parse("body").unwrap())).is_err(), "a comment's key is not a change's");
    }

    #[test]
    fn the_complete_structure_is_opt_in() {
        assert_eq!(View::resolve(true), Ok(View::Full));
        for setting in [None, Some(""), Some("  "), Some("compact"), Some("Compact")] {
            assert_eq!(View::from_setting(setting), Ok(View::Compact), "{setting:?}");
        }
        assert_eq!(View::from_setting(Some(" Full ")), Ok(View::Full));
        assert!(View::from_setting(Some("everything")).unwrap_err().contains("JIRA_OUTPUT"));
    }
}
