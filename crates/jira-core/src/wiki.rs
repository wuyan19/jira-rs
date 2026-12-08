//! Wiki markup ↔ Markdown bridge for the Jira v2 REST API.
//!
//! Server/DC (and legacy Cloud) v2 stores description/comment bodies as
//! wiki markup strings; ADF is a Cloud v3 concept. All writes send wiki
//! markup via [`markdown_to_wiki`]; reads dispatch in
//! [`crate::adf::to_markdown`] — string bodies come here, object (ADF)
//! bodies keep the ADF renderer.
//!
//! Conversion covers the common constructs; anything unrecognized passes
//! through verbatim rather than being mangled.

use std::sync::OnceLock;

use regex::Regex;

fn re_attach() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"!([^\s!|]+)(\|[^!]*)?!").unwrap())
}

fn re_link() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[([^\]|]+)\|([^\]]+)\]").unwrap())
}

fn re_inline_code() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{([^}]+)\}\}").unwrap())
}

/// wiki `*bold*` → md `**bold**`; requires a non-space right after the
/// opening star so `* item` list bullets stay untouched.
fn re_wiki_bold() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\*([^*\s][^*]*?)\*").unwrap())
}

fn re_md_bold() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\*\*([^*]+)\*\*").unwrap())
}

fn re_md_link() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[([^\]]+)\]\(([^)]+)\)").unwrap())
}

fn re_md_heading() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(#{1,6})\s+(.*)$").unwrap())
}

fn re_wiki_heading() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^h([1-6])\.\s+(.*)$").unwrap())
}

/// Render a wiki markup body as Markdown.
///
/// Headings, numbered lists, tables and code blocks carry over as
/// themselves. Nothing is touched inside a `{code}` / `{noformat}` block: a
/// `# comment` in a shell script is not a list item.
pub fn wiki_to_markdown(wiki: &str) -> String {
    let text = wiki.replace("\r\n", "\n");
    let mut out = String::with_capacity(text.len());
    let (mut in_code, mut in_table) = (false, false);
    for (n, line) in text.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        if !in_code {
            in_table &= line.trim_start().starts_with('|');
            if let Some(cells) = table_row(line).filter(|_| code_marker(line).is_none()) {
                out.push_str(&md_table_row(&cells));
                if !in_table {
                    // Markdown needs a header; a wiki table's first row is it.
                    out.push_str(&format!("\n|{}|", vec!["---"; cells.len()].join("|")));
                    in_table = true;
                }
                continue;
            }
            in_table = false;
        }
        let mut rest = line;
        while !rest.is_empty() {
            let prose = |part: &str| if part.len() == line.len() { prose_line(part) } else { inline(part) };
            match code_marker(rest) {
                // Verbatim inside a block, up to the marker that closes it.
                Some((start, end)) if in_code => {
                    out.push_str(&rest[..start]);
                    out.push_str("```");
                    rest = &rest[end..];
                    in_code = false;
                }
                // Prose up to the marker that opens a block.
                Some((start, end)) => {
                    out.push_str(&prose(&rest[..start]));
                    out.push_str("```");
                    rest = &rest[end..];
                    in_code = true;
                }
                None => {
                    out.push_str(&if in_code { rest.to_string() } else { prose(rest) });
                    rest = "";
                }
            }
        }
    }
    out
}

/// The next `{code}` / `{noformat}` marker in `text`. One inside `{{…}}`
/// does not count: `{{code}}` is inline code, and its inner `{code}` must
/// not be taken for a block.
fn code_marker(text: &str) -> Option<(usize, usize)> {
    re_wiki_token()
        .captures_iter(text)
        .find(|found| found.get(1).is_none())
        .and_then(|found| found.get(0))
        .map(|whole| (whole.start(), whole.end()))
}

fn re_wiki_token() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{([^}]+)\}\}|\{code(:[^}]*)?\}|\{noformat\}").unwrap())
}

/// A line of prose: a heading or a list item by its first word, inline
/// markup either way.
fn prose_line(line: &str) -> String {
    let trimmed = line.trim_start();
    if let Some(c) = re_wiki_heading().captures(trimmed) {
        let level: usize = c[1].parse().unwrap_or(1);
        return format!("{} {}", "#".repeat(level), inline(&c[2]));
    }
    if let Some(c) = re_wiki_list().captures(trimmed) {
        // `#` numbers, `*` bullets, and either nests under either.
        let nest = c[1].len().saturating_sub(1);
        let marker = if c[1].ends_with('#') { "1." } else { "*" };
        return format!("{}{marker} {}", "    ".repeat(nest), inline(&c[2]));
    }
    inline(line)
}

fn re_wiki_list() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^([#*]+)\s+(.*)$").unwrap())
}

/// Inline wiki markup as Markdown: an attachment, a link, `{{code}}`, *bold*.
fn inline(text: &str) -> String {
    let text = re_attach().replace_all(text, "[attachment:$1]");
    let text = re_link().replace_all(&text, "[$1]($2)");
    let text = re_inline_code().replace_all(&text, "`$1`");
    re_wiki_bold().replace_all(&text, "**$1**").into_owned()
}

/// The cells of a wiki table row, `||a||b||` or `|a|b|`; `None` for a line
/// that is not closed like one. An escaped pipe, `\|`, belongs to its cell.
fn table_row(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    let header = line.starts_with("||");
    let bar = if header { 2 } else { 1 };
    if !line.starts_with('|') || !line.ends_with('|') || line.len() < bar * 2 {
        return None;
    }
    let (mut cells, mut cell, mut rest) = (Vec::new(), String::new(), &line[bar..line.len() - bar]);
    loop {
        let Some(at) = cell_end(rest) else {
            cell.push_str(rest);
            cells.push(cell);
            return Some(cells);
        };
        cell.push_str(&rest[..at]);
        cells.push(std::mem::take(&mut cell));
        rest = &rest[at + 1..];
        if header {
            rest = rest.strip_prefix('|').unwrap_or(rest);
        }
    }
}

/// Where the rest of a wiki table row's cell ends: its first `|` that is not
/// escaped as `\|`.
fn cell_end(rest: &str) -> Option<usize> {
    rest.char_indices().find(|(at, c)| *c == '|' && !rest[..*at].ends_with('\\')).map(|(at, _)| at)
}

fn md_table_row(cells: &[String]) -> String {
    let cells: Vec<String> = cells.iter().map(|cell| inline(cell.trim()).replace('\n', " ")).collect();
    format!("| {} |", cells.join(" | "))
}

/// Convert Markdown to the wiki markup Jira v2 expects on writes.
pub fn markdown_to_wiki(md: &str) -> String {
    let md = md.replace("\r\n", "\n");
    let lines: Vec<&str> = md.split('\n').collect();
    let mut out = String::with_capacity(md.len());
    let (mut in_code, mut i) = (false, 0);
    while let Some(line) = lines.get(i) {
        if i > 0 {
            out.push('\n');
        }
        if line.starts_with("```") {
            let lang = line.trim_start_matches('`').trim();
            out.push_str(&if lang.is_empty() { "{code}".to_string() } else { format!("{{code:{lang}}}") });
            in_code = !in_code;
            i += 1;
            continue;
        }
        if in_code {
            // verbatim inside code blocks
            out.push_str(line);
            i += 1;
            continue;
        }
        // A table: a header row, a rule, the rows.
        if let Some(cells) = md_cells(line).filter(|_| lines.get(i + 1).is_some_and(|next| is_md_rule(next))) {
            out.push_str(&wiki_row(&cells, true));
            i += 2;
            while let Some(cells) = lines.get(i).copied().filter(|row| row.contains('|')).and_then(md_cells) {
                out.push('\n');
                out.push_str(&wiki_row(&cells, false));
                i += 1;
            }
            continue;
        }
        out.push_str(&md_line(line));
        i += 1;
    }
    // drop the trailing newline of the last line unless the input ended with one
    if !md.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out
}

/// A line of Markdown outside a code block.
fn md_line(line: &str) -> String {
    let trimmed = line.trim_start();
    if let Some(c) = re_md_heading().captures(trimmed) {
        return format!("h{}. {}", c[1].len(), md_inline(&c[2]));
    }
    if let Some(c) = re_md_ordered().captures(line) {
        // `#` is a numbered item in wiki markup, one more per level of nesting.
        return format!("{}# {}", "#".repeat(c[1].len() / 4), md_inline(&c[2]));
    }
    md_inline(line)
}

fn re_md_ordered() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(\s*)\d+\.\s+(.*)$").unwrap())
}

/// Inline Markdown as wiki markup: a link, `code`, **bold**.
fn md_inline(text: &str) -> String {
    let text = re_md_link().replace_all(text, "[$1|$2]");
    let text = re_inline_md_code(&text);
    re_md_bold().replace_all(&text, "*$1*").into_owned()
}

/// The cells of a Markdown table row, leading and trailing pipes optional.
fn md_cells(row: &str) -> Option<Vec<String>> {
    let row = row.trim();
    if !row.starts_with('|') && !row.ends_with('|') {
        return None;
    }
    let inner = row.strip_prefix('|').unwrap_or(row);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let (mut cells, mut cell, mut rest) = (Vec::new(), String::new(), inner);
    loop {
        let Some(at) = rest.find('|') else {
            cell.push_str(rest);
            cells.push(cell);
            return Some(cells);
        };
        cell.push_str(&rest[..at]);
        if rest[..at].ends_with('\\') {
            cell.push('|');
        } else {
            cells.push(std::mem::take(&mut cell));
        }
        rest = &rest[at + 1..];
    }
}

/// Whether a line is a Markdown table's rule, the `|---|---|` under its header.
fn is_md_rule(line: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$").unwrap()).is_match(line)
}

fn wiki_row(cells: &[String], header: bool) -> String {
    let bar = if header { "||" } else { "|" };
    let cells: Vec<String> = cells.iter().map(|cell| md_inline(cell.trim())).collect();
    format!("{bar}{}{bar}", cells.join(bar))
}

fn re_inline_md_code_md() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"`([^`]+)`").unwrap())
}

fn re_inline_md_code(s: &str) -> String {
    re_inline_md_code_md().replace_all(s, "{{$1}}").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiki_to_md_images_links_code() {
        let out = wiki_to_markdown(" !image.png|thumbnail! and [百度|https://baidu.com] done");
        assert!(out.contains("[attachment:image.png]"), "{out}");
        assert!(out.contains("[百度](https://baidu.com)"), "{out}");
    }

    #[test]
    fn wiki_to_md_bold_but_not_bullets() {
        assert_eq!(wiki_to_markdown("this is *bold* ok"), "this is **bold** ok");
        // list bullets keep working
        assert_eq!(wiki_to_markdown("* item one\n* item two"), "* item one\n* item two");
    }

    #[test]
    fn wiki_to_md_headings_and_code() {
        let out = wiki_to_markdown("h2. Title\r\n{code:java}\nx=1{code}\n{{inline}}");
        assert!(out.contains("## Title"), "{out}");
        assert!(out.contains("```\nx=1```"), "{out}");
        assert!(out.contains("`inline`"), "{out}");
    }

    #[test]
    fn md_to_wiki_roundset() {
        let out = markdown_to_wiki("# T\n\n**b** and `c` and [l](http://u.co)");
        assert!(out.contains("h1. T"), "{out}");
        assert!(out.contains("*b*"), "{out}");
        assert!(out.contains("{{c}}"), "{out}");
        assert!(out.contains("[l|http://u.co]"), "{out}");
    }

    #[test]
    fn md_to_wiki_fenced_code() {
        let out = markdown_to_wiki("```rust\nfn x() {}\n```");
        assert_eq!(out, "{code:rust}\nfn x() {}\n{code}");
    }

    #[test]
    fn inline_code_not_eaten_by_code_block() {
        // regression: re_code_block used to run first and matched the inner
        // `{code}` of `{{code}}`, producing `{```}`.
        assert_eq!(wiki_to_markdown("a {{code}} b"), "a `code` b");
        assert_eq!(wiki_to_markdown("{code}
x{code}"), "```
x```");
    }

    #[test]
    fn bullet_lists_pass_through() {
        assert_eq!(markdown_to_wiki("- a\n- b"), "- a\n- b");
    }

    #[test]
    fn numbered_lists_are_lists_not_headings() {
        // A `#` line is an item of a numbered list; left alone it reads as a heading.
        assert_eq!(wiki_to_markdown("# 打开登录页\n# 输入密码\n## 子步骤"), "1. 打开登录页\n1. 输入密码\n    1. 子步骤");
        // `#` and `*` mix when one nests under the other.
        assert_eq!(wiki_to_markdown("#* 注意\n*# 再注意"), "    * 注意\n    1. 再注意");
        assert_eq!(markdown_to_wiki("1. 打开登录页\n2. 输入密码\n    1. 子步骤"), "# 打开登录页\n# 输入密码\n## 子步骤");
    }

    #[test]
    fn nothing_changes_inside_a_code_block() {
        let wiki = "{code:bash}\n# a comment, not a list\nh1. nor a heading\n||a||b||\n[not|a link]\n{code}\n# a list item";
        assert_eq!(wiki_to_markdown(wiki), "```\n# a comment, not a list\nh1. nor a heading\n||a||b||\n[not|a link]\n```\n1. a list item");
        assert_eq!(wiki_to_markdown("{noformat}{{x}}{noformat}"), "```{{x}}```");
        assert_eq!(markdown_to_wiki("```\n1. a\n# b\n```"), "{code}\n1. a\n# b\n{code}");
    }

    #[test]
    fn tables_carry_over_both_ways() {
        let wiki = "||步骤||操作||预期||\n|1|登录|成功|\n|2|输入 {{a\\|b}}|通过|";
        assert_eq!(wiki_to_markdown(wiki), "| 步骤 | 操作 | 预期 |\n|---|---|---|\n| 1 | 登录 | 成功 |\n| 2 | 输入 `a\\|b` | 通过 |");
        assert_eq!(markdown_to_wiki("| 步骤 | 操作 |\n|---|---|\n| 1 | **登录** |"), "||步骤||操作||\n|1|*登录*|");
        // A pipe that only opens a line is not a table.
        assert_eq!(wiki_to_markdown("|not a table"), "|not a table");
    }

    #[test]
    fn a_document_survives_the_round_trip() {
        let wiki = "h2. 标题\n# 一\n* 二\n||a||b||\n|1|2|\n{code}\n# x\n{code}\n*粗体*";
        assert_eq!(markdown_to_wiki(&wiki_to_markdown(wiki)), wiki);
    }
}
