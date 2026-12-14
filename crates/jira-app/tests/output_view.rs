//! What `jira` does, end to end: what it prints for a read — the compact
//! view by default, the complete structure with `--full` or `JIRA_OUTPUT=full`
//! — and what it sends for a write.
//!
//! The Jira behind it is a fake on 127.0.0.1 and the configuration comes from
//! the environment alone, so no real server is reached and no real config
//! file is read.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex},
};

use serde_json::{json, Value};

/// An issue as Jira returns it, with only the fields the checks look at.
/// Asked for with `expand=names`, Jira adds the display name of each field.
fn issue() -> Value {
    json!({
        "id": "1", "key": "X-1",
        "names": { "customfield_10800": "测试环境描述", "summary": "Summary" },
        "fields": {
            "attachment": [{ "filename": "a.png", "id": "5", "mimeType": "image/png", "size": 12 }],
            "customfield_10800": "预发环境", "customfield_10801": null,
            "description": "h1. 标题\n正文 *加粗*",
            "status": { "id": "1", "name": "Open" },
            "summary": "中文标题",
        },
    })
}

#[test]
fn a_read_shows_the_compact_view_unless_asked_for_the_complete_structure() {
    let base = fake_jira(vec![("/rest/api/2/issue/X-1?expand=names,schema", issue().to_string())]);

    let compact = jira(&base, None, &["get", "X-1"]);
    assert_eq!(
        stdout(&compact, &["get", "X-1"]),
        json!({
            "attachments": [{ "filename": "a.png", "id": "5", "mimeType": "image/png", "size": 12 }],
            "customFields": { "测试环境描述": { "id": "customfield_10800", "value": "预发环境" } },
            "description": "# 标题\n正文 **加粗**", "key": "X-1", "status": "Open", "summary": "中文标题",
        })
    );
    assert_eq!(lines(&compact), 1, "the compact view is one line");

    // `--full` is what jira 0.1 printed — every field of the model, indented —
    // and since 0.2 the fields the model does not name, with their names.
    let flag = jira(&base, None, &["get", "X-1", "--full"]);
    assert_eq!(
        stdout(&flag, &["get", "X-1", "--full"]),
        json!({
            "descriptionMarkdown": "# 标题\n正文 **加粗**",
            "issue": {
                "fields": {
                    "assignee": null,
                    "attachment": [{ "author": null, "content": null, "created": null, "filename": "a.png", "id": "5", "mimeType": "image/png", "size": 12 }],
                    "comment": null, "created": null, "description": "h1. 标题\n正文 *加粗*", "issuetype": null,
                    "labels": [], "priority": null, "reporter": null, "status": { "id": "1", "name": "Open" },
                    "summary": "中文标题", "updated": null, "customfield_10800": "预发环境",
                },
                "id": "1", "key": "X-1",
            },
            "names": { "customfield_10800": "测试环境描述" },
        })
    );
    assert_eq!(lines(&flag), 1, "into a pipe, the complete structure is on one line as well");

    let setting = jira(&base, Some("full"), &["get", "X-1"]);
    assert_eq!(setting.stdout, flag.stdout, "JIRA_OUTPUT=full is the same as --full");
    let setting = jira(&base, Some("compact"), &["get", "X-1"]);
    assert_eq!(stdout(&setting, &["get", "X-1"]), stdout(&compact, &["get", "X-1"]));

    let bad = jira(&base, Some("everything"), &["get", "X-1"]);
    assert_eq!(bad.status.code(), Some(1), "an unknown view is a config error");
    assert!(bad.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("JIRA_OUTPUT"), "{}", String::from_utf8_lossy(&bad.stderr));
}

#[test]
fn a_search_without_hits_still_lists_its_issues() {
    let page = r#"{"startAt":0,"maxResults":20,"total":0,"issues":[]}"#;
    let base = fake_jira(vec![("/rest/api/2/search", page.to_string())]);
    assert_eq!(
        stdout(&jira(&base, None, &["search", "project = X"]), &["search", "project = X"]),
        json!({ "issues": [], "maxResults": 20, "startAt": 0, "total": 0 })
    );
}

/// A server that does not answer `expand=names` must not leave custom fields
/// nameless: their names are looked up among all fields instead.
#[test]
fn without_names_in_the_response_the_field_names_are_looked_up() {
    let mut bare = issue();
    bare.as_object_mut().unwrap().remove("names");
    let base = fake_jira(vec![
        ("/rest/api/2/issue/X-1?expand=names,schema", bare.to_string()),
        ("/rest/api/2/field", r#"[{"id":"summary","name":"Summary","custom":false,"schema":{"type":"string"}},{"id":"customfield_10800","name":"测试环境描述","custom":true,"schema":{"type":"string"}}]"#.to_string()),
    ]);
    let out = jira(&base, None, &["get", "X-1"]);
    assert_eq!(
        stdout(&out, &["get", "X-1"])["customFields"],
        json!({ "测试环境描述": { "id": "customfield_10800", "value": "预发环境" } })
    );
}

/// `--only` names what is shown, by view key, display name or field id. A
/// name that matches nothing says so, and so does `--only` next to `--full`.
#[test]
fn only_shows_the_fields_it_names() {
    let base = fake_jira(vec![("/rest/api/2/issue/X-1?expand=names,schema", issue().to_string())]);
    let args = ["get", "X-1", "--only", "key,summary,测试环境描述"];
    let out = jira(&base, None, &args);
    assert_eq!(
        stdout(&out, &args),
        json!({ "key": "X-1", "summary": "中文标题", "customFields": { "测试环境描述": { "id": "customfield_10800", "value": "预发环境" } } })
    );
    assert_eq!(lines(&out), 1, "still one line");

    let out = jira(&base, None, &["get", "X-1", "--only", "nosuch"]);
    assert_eq!(out.status.code(), Some(4), "a name that matches nothing is a not-found");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("'nosuch'") && err.contains("available: ") && err.contains("'测试环境描述'"), "{err}");

    let out = jira(&base, None, &["get", "X-1", "--only", "key", "--full"]);
    assert_eq!(out.status.code(), Some(2), "--only and --full exclude each other");
}

/// Comments, history and worklog come a page at a time, newest first,
/// wherever in that page Jira itself would have put them.
#[test]
fn comments_history_and_worklog_are_pages_newest_first() {
    let day = |n: u8| format!("2026-01-0{n}T08:00:00.000+0800");
    let user = |name: &str| json!({ "displayName": name });
    let comments = json!({ "startAt": 0, "maxResults": 50, "total": 3, "comments": [
        { "id": "1", "author": user("李四"), "body": "最早 *的一条*", "created": day(1), "updated": day(1) },
        { "id": "2", "author": user("王五"), "body": "中间", "created": day(2), "updated": day(2) },
        { "id": "3", "author": user("李四"), "body": "# 最新\n一条", "created": day(3), "updated": day(3) },
    ] })
    .to_string();
    // `history` asks for the issue with `expand=changelog`; that is a different request from `get`'s.
    let history = json!({ "id": "9", "key": "X-9", "fields": { "summary": "s" }, "changelog": { "startAt": 0, "maxResults": 3, "total": 3, "histories": [
        { "id": "1", "author": user("李四"), "created": day(1), "items": [{ "field": "status", "fromString": "Open", "toString": "In progress" }] },
        { "id": "2", "author": user("王五"), "created": day(3), "items": [{ "field": "Attachment", "to": "125395", "toString": "截图.jpg" }] },
        { "id": "3", "author": user("李四"), "created": day(2), "items": [{ "field": "assignee", "fromString": "李四", "toString": "王五" }] },
    ] } })
    .to_string();
    let worklog = json!({ "startAt": 0, "maxResults": 1000, "total": 1, "worklogs": [
        { "id": "7", "author": user("王五"), "created": day(5), "updated": day(5), "started": day(5), "timeSpent": "2h", "timeSpentSeconds": 7200 },
    ] })
    .to_string();
    let base = fake_jira(vec![
        ("/rest/api/2/issue/X-9/comment", comments),
        ("/rest/api/2/issue/X-9?expand=changelog", history),
        ("/rest/api/2/issue/X-9/worklog", worklog),
    ]);
    let args = ["comments", "X-9"];
    assert_eq!(
        stdout(&jira(&base, None, &args), &args),
        json!({ "startAt": 0, "maxResults": 20, "total": 3, "comments": [
            { "id": "3", "author": "李四", "created": day(3), "updated": day(3), "body": "1. 最新\n一条" },
            { "id": "2", "author": "王五", "created": day(2), "updated": day(2), "body": "中间" },
            { "id": "1", "author": "李四", "created": day(1), "updated": day(1), "body": "最早 **的一条**" },
        ] })
    );
    let args = ["comments", "X-9", "-n", "1", "--start-at", "1"];
    assert_eq!(stdout(&jira(&base, None, &args), &args)["comments"][0]["id"], json!("2"));
    let args = ["history", "X-9"];
    assert_eq!(
        stdout(&jira(&base, None, &args), &args),
        json!({ "startAt": 0, "maxResults": 20, "total": 3, "history": [
            { "author": "王五", "created": day(3), "changes": [{ "field": "Attachment", "to": "截图.jpg" }] },
            { "author": "李四", "created": day(2), "changes": [{ "field": "assignee", "from": "李四", "to": "王五" }] },
            { "author": "李四", "created": day(1), "changes": [{ "field": "status", "from": "Open", "to": "In progress" }] },
        ] })
    );
    let args = ["history", "X-9", "-n", "1", "--start-at", "1"];
    assert_eq!(
        stdout(&jira(&base, None, &args), &args),
        json!({ "startAt": 1, "maxResults": 1, "total": 3, "history": [
            { "author": "李四", "created": day(2), "changes": [{ "field": "assignee", "from": "李四", "to": "王五" }] },
        ] })
    );
    let args = ["worklog", "X-9", "--only", "started,timeSpent"];
    assert_eq!(
        stdout(&jira(&base, None, &args), &args),
        json!({ "startAt": 0, "maxResults": 20, "total": 1, "worklogs": [{ "started": day(5), "timeSpent": "2h" }] })
    );
}

/// `jira fields QUERY` keeps the fields whose id or name contains QUERY.
#[test]
fn fields_are_narrowed_to_a_query() {
    let all = json!([
        { "id": "summary", "name": "Summary", "custom": false, "schema": { "type": "string" } },
        { "id": "customfield_10800", "name": "测试环境描述", "custom": true,
          "schema": { "type": "string", "custom": "com.atlassian.jira.plugin.system.customfieldtypes:textarea" } },
    ])
    .to_string();
    let base = fake_jira(vec![("/rest/api/2/field", all)]);
    assert_eq!(stdout(&jira(&base, None, &["fields"]), &["fields"]).as_array().map(Vec::len), Some(2));
    assert_eq!(
        stdout(&jira(&base, None, &["fields", "环境"]), &["fields", "环境"]),
        json!([{ "id": "customfield_10800", "name": "测试环境描述", "type": "string" }])
    );
}

/// An issue with neither a description nor a test result, on a server that
/// knows those fields all the same.
fn bare_issue() -> Value {
    json!({
        "id": "2", "key": "X-2",
        "names": { "customfield_10800": "测试环境描述", "customfield_10803": "测试结果", "description": "Description", "summary": "Summary" },
        "fields": { "summary": "没有描述的工单", "status": { "id": "1", "name": "Open" } },
    })
}

/// A field that `--only` names is shown even where it is empty: that it has
/// no value is then an answer, not an error.
#[test]
fn a_named_field_that_is_empty_is_shown_as_empty() {
    let base = fake_jira(vec![("/rest/api/2/issue/X-2?expand=names,schema", bare_issue().to_string())]);
    let args = ["get", "X-2", "--only", "key,description"];
    assert_eq!(
        stdout(&jira(&base, None, &args), &args),
        json!({ "key": "X-2", "summary": "没有描述的工单", "description": null })
    );
    let args = ["get", "X-2", "--only", "key,description,测试结果"];
    assert_eq!(
        stdout(&jira(&base, None, &args), &args),
        json!({
            "key": "X-2", "summary": "没有描述的工单", "description": null,
            "customFields": { "测试结果": { "id": "customfield_10803", "value": null } },
        })
    );
    // Without `--only` the empty ones are still left out.
    let args = ["get", "X-2"];
    assert_eq!(stdout(&jira(&base, None, &args), &args), json!({ "key": "X-2", "status": "Open", "summary": "没有描述的工单" }));
    // A name that is no field at all is still an error.
    let out = jira(&base, None, &["get", "X-2", "--only", "descripton"]);
    assert_eq!(out.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&out.stderr).contains("'descripton'"));
}

/// The layout follows where the output goes; `JIRA_OUTPUT_FORMAT` overrides
/// it, and is checked before anything is requested.
#[test]
fn the_layout_is_decided_by_the_destination_unless_set() {
    let base = fake_jira(vec![("/rest/api/2/issue/X-1?expand=names,schema", issue().to_string())]);
    let args = ["get", "X-1"];
    // These tests read the output through a pipe, as a program or a model would.
    assert_eq!(lines(&jira(&base, None, &args)), 1);
    let pretty = jira_in(&base, None, Some("pretty"), &args);
    assert!(lines(&pretty) > 10, "indented for whoever asks for it");
    assert_eq!(stdout(&pretty, &args), stdout(&jira(&base, None, &args), &args), "the same JSON either way");
    assert_eq!(lines(&jira_in(&base, None, Some("compact"), &args)), 1);
    // A setting that names neither layout is a config error, and is so before Jira is asked.
    let out = jira_in("http://127.0.0.1:9", None, Some("everything"), &args);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("config error") && err.contains("JIRA_OUTPUT_FORMAT"), "{err}");
}

/// A Jira that answers each request with the body of the route its path (and
/// query string) begins with, and nothing else.
fn fake_jira(routes: Vec<(&'static str, String)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let target = request_target(stream.try_clone().unwrap());
            let (status, body) = routes
                .iter()
                // A route begins with its path; what follows tells requests apart.
                .find(|(route, _)| target.starts_with(*route))
                .map(|(_, body)| ("200 OK", body.clone()))
                .unwrap_or_else(|| ("404 Not Found", r#"{"errorMessages":["no such route"]}"#.to_string()));
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    base
}

/// What was asked for on `stream`: the path, and the query string after it.
fn request_target(mut stream: TcpStream) -> String {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    String::from_utf8_lossy(&head)
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_string()
}

/// Run `jira` with `args` against the Jira at `base`, `JIRA_OUTPUT` set to
/// `setting`.
fn jira(base: &str, setting: Option<&str>, args: &[&str]) -> Output {
    jira_in(base, setting, None, args)
}

/// `jira` with `JIRA_OUTPUT_FORMAT` set to `format` as well.
fn jira_in(base: &str, setting: Option<&str>, format: Option<&str>, args: &[&str]) -> Output {
    let mut cmd = jira_command(base);
    cmd.args(args);
    match setting {
        Some(setting) => cmd.env("JIRA_OUTPUT", setting),
        None => cmd.env_remove("JIRA_OUTPUT"),
    };
    // Whatever the terminal running the tests is set to is not a test's business.
    match format {
        Some(format) => cmd.env("JIRA_OUTPUT_FORMAT", format),
        None => cmd.env_remove("JIRA_OUTPUT_FORMAT"),
    };
    cmd.output().unwrap()
}

/// stdout as JSON. A run that failed, or printed anything else, fails here.
fn stdout(out: &Output, args: &[&str]) -> Value {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let args = args.join(" ");
    assert!(out.status.success(), "`jira {args}` exited with {}: {}", out.status, String::from_utf8_lossy(&out.stderr));
    serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("`jira {args}` did not print JSON ({e}): {stdout}"))
}

fn lines(out: &Output) -> usize {
    String::from_utf8_lossy(&out.stdout).lines().count()
}

/// `jira` set up to talk to the Jira at `base` and to nothing else.
fn jira_command(base: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_jira"));
    cmd.env("JIRA_URL", base)
        .env("JIRA_USER", "tester")
        .env("JIRA_API_TOKEN", "secret")
        .env("JIRA_TIMEOUT_SECS", "30")
        // The environment alone configures the client. Should that ever
        // change, the file it falls back to is one that does not exist.
        .env("JIRA_CONFIG_FILE", std::env::temp_dir().join(format!("jira-output-view-{}/config.toml", std::process::id())))
        .env_remove("JIRA_EMAIL")
        .env_remove("JIRA_AUTH_TYPE");
    cmd
}

/// A Jira that notes down every request it gets — method, target, body — and
/// answers each the way a write is answered.
fn recording_jira() -> (String, Arc<Mutex<Vec<(String, String, String)>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::clone(&log);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            seen.lock().unwrap().push(read_request(stream.try_clone().unwrap()));
            let body = r#"{"id":"1","key":"X-9"}"#;
            let _ = stream.write_all(
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes(),
            );
        }
    });
    (base, log)
}

/// One HTTP request as it arrives: its method, its target, its body.
fn read_request(mut stream: TcpStream) -> (String, String, String) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8; 1];
        match stream.read(&mut byte) {
            Ok(0) | Err(_) => break,
            Ok(_) => head.push(byte[0]),
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut words = head.split_whitespace();
    let (method, target) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or_default().to_string());
    let length = head
        .lines()
        .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|length| length.trim().parse::<usize>().unwrap_or(0)))
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    let _ = stream.read_exact(&mut body);
    (method, target, String::from_utf8_lossy(&body).into_owned())
}

/// What `jira mcp` answers to `messages` over stdio, by their id.
fn talk_mcp(base: &str, messages: Vec<Value>) -> BTreeMap<u64, Value> {
    let mut server = jira_command(base).arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let input = messages.iter().map(|message| format!("{message}\n")).collect::<String>();
    // Closing stdin is what ends the server.
    server.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let mut out = Vec::new();
    server.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|message| message["id"].as_u64().map(|id| (id, message)))
        .collect()
}

/// The `fields` of a write reach the request however an MCP client passed
/// them; what is no object at all is refused, never dropped.
#[test]
fn the_fields_of_a_write_are_sent_not_dropped() {
    let (base, requests) = recording_jira();
    let call = |id: u64, name: &str, arguments: Value| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let replies = talk_mcp(
        &base,
        vec![
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            call(2, "update_issue", json!({"key": "X-1", "fields": {"labels": ["x"]}})),
            call(3, "update_issue", json!({"key": "X-1", "fields": "{\"labels\":[\"y\"]}"})),
            call(4, "create_issue", json!({"project": "X", "issue_type": "1", "summary": "s", "fields": {"fields": {"labels": ["z"]}}})),
            call(5, "update_issue", json!({"key": "X-1", "fields": [{"name": "labels", "value": ["w"]}]})),
            call(6, "create_issue", json!({"project": "X", "issue_type": "1", "summary": "s", "fields": "labels"})),
        ],
    );
    // The server takes the calls as they come, so the order of arrival is nobody's to rely on.
    let sent = requests.lock().unwrap().clone();
    assert_eq!(sent.len(), 3, "nothing goes out for what is refused: {sent:?}");
    let fields = |request: &(String, String, String)| serde_json::from_str::<Value>(&request.2).unwrap()["fields"].clone();
    let mut updates: Vec<Value> = sent.iter().filter(|request| request.0 == "PUT").map(|request| fields(request)).collect();
    updates.sort_by(|a, b| a.to_string().cmp(&b.to_string()));
    assert_eq!(updates, vec![json!({"labels": ["x"]}), json!({"labels": ["y"]})], "the second sent as a string of JSON");
    assert!(sent.iter().filter(|request| request.0 == "PUT").all(|request| request.1 == "/rest/api/2/issue/X-1"));
    let created = sent.iter().find(|request| request.0 == "POST").expect("the create went out");
    assert_eq!((&fields(created)["labels"], &fields(created)["summary"]), (&json!(["z"]), &json!("s")), "wrapped the way Jira's API takes it");
    for id in [5, 6] {
        let reply = &replies[&id];
        let text = reply["result"]["content"][0]["text"].as_str().unwrap_or_default();
        assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
        assert!(text.contains("expected a JSON object"), "{text}");
    }
    // The CLI refuses the same shapes before anything is requested; a dry run sends nothing.
    let out = jira(&base, None, &["update", "X-1", "--fields", "[\"labels\"]", "--dry-run"]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("invalid input") && err.contains("not an array"), "{err}");
    let args = ["update", "X-1", "--fields", "{\"labels\":[\"x\"]}", "--dry-run"];
    assert_eq!(stdout(&jira(&base, None, &args), &args)["body"]["fields"], json!({"labels": ["x"]}));
    assert_eq!(requests.lock().unwrap().len(), 3);
}
