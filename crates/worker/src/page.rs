//! The `show_html` tool: how an agent puts an HTML page it made (a mockup, a
//! chart, a report) in front of the user. `sidefleet approval-mcp` serves the tool
//! to Claude Code and checks the file there, so the agent hears at once about a
//! wrong path or a page that is too big. When the call succeeds, [`Pages`] reads
//! the same file and sends it up with the tool's result for the page to show.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sidefleet_core::page::{is_html_path, page_title};
use sidefleet_core::{NewEvent, MAX_PAGE_BYTES, SHOW_HTML_TOOL};

/// The tool's name on the `sidefleet` MCP server.
pub const TOOL: &str = "show_html";

/// What the agent is told the tool is for.
const DESCRIPTION: &str = "Show an HTML page (a mockup, a chart, a report) to the user on their Sidefleet page. \
It appears under this tool call in a sandboxed frame they can open full screen, at desktop, tablet or phone width. \
It only reads the file and changes nothing, so it is fine to use in plan mode and read-only sessions. \
Write the page to a file first. Keep it self-contained: inline its CSS, scripts and images, or load them over https. \
The frame cannot make network requests (fetch, XHR, WebSocket) or submit forms. \
Call it again after changing the file to show the new version.";

/// The tool as `tools/list` lists it.
pub fn tool_spec() -> Value {
    json!({
        "name": TOOL,
        "title": "Show HTML",
        "description": DESCRIPTION,
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "The .html file to show, absolute or relative to the working directory."},
                "title": {"type": "string", "description": "A short title for the page. Defaults to the file's name."},
            },
            "required": ["path"],
        },
        "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false},
    })
}

/// Read a page: `path` (relative to `cwd`) must be an HTML file of at most
/// [`MAX_PAGE_BYTES`] in UTF-8. The error is a sentence for the agent.
pub fn read_page(cwd: &Path, path: &str) -> Result<String, String> {
    if path.trim().is_empty() {
        return Err("Give the path of the .html file to show.".into());
    }
    if !is_html_path(path) {
        return Err(format!("{path} is not an .html file. Write the page to an .html file and show that."));
    }
    let full = resolve(cwd, path);
    let meta = std::fs::metadata(&full).map_err(|e| format!("Could not read {path}: {e}."))?;
    if !meta.is_file() {
        return Err(format!("{path} is not a file."));
    }
    if meta.len() > MAX_PAGE_BYTES as u64 {
        return Err(format!(
            "{path} is {} KB; pages are limited to {} KB. Make it smaller, for example by linking large images over https instead of inlining them.",
            meta.len() / 1024,
            MAX_PAGE_BYTES / 1024
        ));
    }
    let bytes = std::fs::read(&full).map_err(|e| format!("Could not read {path}: {e}."))?;
    String::from_utf8(bytes).map_err(|_| format!("{path} is not UTF-8 text."))
}

fn resolve(cwd: &Path, path: &str) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) }
}

/// A `tools/call` of `show_html` in the MCP server, whose working directory is the agent's.
pub fn call(args: &Value) -> Value {
    let path = args.get("path").and_then(Value::as_str).unwrap_or("");
    let cwd = std::env::current_dir().unwrap_or_default();
    match read_page(&cwd, path) {
        Ok(_) => {
            let title = page_title(args.get("title").and_then(Value::as_str), path);
            json!({"content": [{"type": "text", "text": format!("Shown on the user's Sidefleet page as \"{title}\". There's no need to describe it again.")}]})
        }
        Err(msg) => json!({"content": [{"type": "text", "text": msg}], "isError": true}),
    }
}

/// Puts each page the agent shows into its tool result. A `show_html` call's
/// `tool_use` event carries `show: {path, title}`, which is taken out here; when
/// its result comes back without an error the file is read and the result gets
/// `page: {title, html}`, which the control plane stores apart from the events.
pub struct Pages {
    cwd: PathBuf,
    pending: HashMap<String, (String, String)>,
}

impl Pages {
    pub fn new(cwd: PathBuf) -> Self {
        Self { cwd, pending: HashMap::new() }
    }

    pub fn observe(&mut self, ev: &mut NewEvent) {
        match ev.kind.as_str() {
            "tool_use" => {
                let Some(show) = ev.payload.as_object_mut().and_then(|o| o.remove("show")) else { return };
                let (Some(id), Some(path)) = (ev.payload["id"].as_str(), show["path"].as_str()) else { return };
                if ev.payload["name"].as_str() == Some(SHOW_HTML_TOOL) {
                    let title = page_title(show["title"].as_str(), path);
                    self.pending.insert(id.to_string(), (path.to_string(), title));
                }
            }
            "tool_result" => {
                let Some(id) = ev.payload["tool_use_id"].as_str() else { return };
                let Some((path, title)) = self.pending.remove(id) else { return };
                if ev.payload["is_error"].as_bool() == Some(true) {
                    return;
                }
                match read_page(&self.cwd, &path) {
                    Ok(html) => ev.payload["page"] = json!({"title": title, "html": html}),
                    // The tool checked it a moment ago; the agent changed it since.
                    Err(e) => tracing::warn!(path, error = e, "the page to show could not be read"),
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str, payload: Value) -> NewEvent {
        NewEvent { kind: kind.into(), payload }
    }

    #[test]
    fn a_shown_page_rides_on_its_result() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        std::fs::write(dir.path().join("docs/plan.html"), "<h1>Plan</h1>").unwrap();
        let mut pages = Pages::new(dir.path().to_path_buf());

        let mut call = ev("tool_use", json!({"id": "tu1", "name": SHOW_HTML_TOOL, "summary": "docs/plan.html", "show": {"path": "docs/plan.html", "title": null}}));
        pages.observe(&mut call);
        assert!(call.payload.get("show").is_none(), "the path is not sent up twice");

        let mut other = ev("tool_result", json!({"tool_use_id": "tu0", "is_error": false, "content": "ok"}));
        pages.observe(&mut other);
        assert!(other.payload.get("page").is_none());

        let mut done = ev("tool_result", json!({"tool_use_id": "tu1", "is_error": false, "content": "Shown"}));
        pages.observe(&mut done);
        assert_eq!(done.payload["page"], json!({"title": "plan.html", "html": "<h1>Plan</h1>"}));
    }

    #[test]
    fn a_failed_call_shows_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.html"), "<p>a</p>").unwrap();
        let mut pages = Pages::new(dir.path().to_path_buf());
        pages.observe(&mut ev("tool_use", json!({"id": "tu1", "name": SHOW_HTML_TOOL, "show": {"path": "a.html", "title": "A"}})));
        let mut denied = ev("tool_result", json!({"tool_use_id": "tu1", "is_error": true, "content": "denied"}));
        pages.observe(&mut denied);
        assert!(denied.payload.get("page").is_none());
    }

    #[test]
    fn the_tool_checks_the_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.md"), "# hi").unwrap();
        std::fs::write(dir.path().join("big.html"), vec![b'x'; MAX_PAGE_BYTES + 1]).unwrap();
        std::fs::write(dir.path().join("bin.html"), [0xff, 0xfe, 0x00]).unwrap();
        std::fs::write(dir.path().join("ok.html"), "<p>ok</p>").unwrap();
        assert!(read_page(dir.path(), "notes.md").unwrap_err().contains("not an .html file"));
        assert!(read_page(dir.path(), "missing.html").unwrap_err().contains("Could not read"));
        assert!(read_page(dir.path(), "big.html").unwrap_err().contains("limited to 2048 KB"));
        assert!(read_page(dir.path(), "bin.html").unwrap_err().contains("not UTF-8"));
        assert_eq!(read_page(dir.path(), "ok.html").unwrap(), "<p>ok</p>");
        let abs = dir.path().join("ok.html");
        assert_eq!(read_page(Path::new("/"), abs.to_str().unwrap()).unwrap(), "<p>ok</p>");
    }
}
