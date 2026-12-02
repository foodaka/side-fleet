//! HTML pages an agent shows the user: a mockup, a chart, a report. Claude Code
//! calls the `show_html` tool that `sidefleet` serves over MCP with the path of a
//! file it wrote. The worker reads the file when the call succeeds and sends it up
//! with the tool's result, the control plane keeps it apart from the events, and
//! the page shows it in a sandboxed frame under the tool call.

/// The tool as Claude Code names it: MCP server `sidefleet`, tool `show_html`.
pub const SHOW_HTML_TOOL: &str = "mcp__sidefleet__show_html";

/// Largest page shown. A mockup with its images inlined fits; a page past this
/// is refused with a message telling the agent to make it smaller.
pub const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;

/// Longest title kept, in characters.
pub const MAX_PAGE_TITLE: usize = 200;

/// Whether a path names an HTML file (`.html` or `.htm`, any case).
pub fn is_html_path(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(ext.as_deref(), Some("html" | "htm"))
}

/// The title to show: the one given, trimmed and cut to [`MAX_PAGE_TITLE`], or else
/// the file's name.
pub fn page_title(title: Option<&str>, path: &str) -> String {
    let given = title.map(str::trim).filter(|t| !t.is_empty());
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    given.unwrap_or(name).chars().filter(|c| !c.is_control()).take(MAX_PAGE_TITLE).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_html_files_are_pages() {
        assert!(is_html_path("docs/mockups/plan.html"));
        assert!(is_html_path("/tmp/REPORT.HTM"));
        assert!(!is_html_path("notes.md"));
        assert!(!is_html_path("html"));
        assert!(!is_html_path("page.html.txt"));
    }

    #[test]
    fn titles_fall_back_to_the_file_name() {
        assert_eq!(page_title(Some("  Night shift  "), "a/b.html"), "Night shift");
        assert_eq!(page_title(Some(""), "docs/mockups/plan.html"), "plan.html");
        assert_eq!(page_title(None, "plan.html"), "plan.html");
        assert_eq!(page_title(Some("a\nb"), "x.html"), "ab");
        assert_eq!(page_title(Some(&"x".repeat(500)), "x.html").chars().count(), MAX_PAGE_TITLE);
    }
}
