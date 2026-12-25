//! Viewing files from an attempt's worktree in a browser tab.
//!
//! `GET /files/{*path}` serves a file by its path relative to the workspace
//! root (the directory holding one worktree per repo). HTML is served as is,
//! so its relative CSS, scripts and images load from the same route; Markdown
//! is rendered to an HTML page unless `?raw` is given; other text is shown as
//! plain text. Every response carries a CSP `sandbox`, which gives the page an
//! opaque origin: the API rejects requests with `Origin: null`, so an
//! agent-written page can't call it. See `docs/design/file-viewer.md`.
//!
//! `GET /view-file?path=` takes a path as an agent writes it (relative to its
//! working directory, or absolute) and redirects to `/files/...`.
//!
//! `GET /file-search?q=` lists worktree files for the quick-open box.

use std::path::{Component, Path, PathBuf};

use axum::{
    Extension,
    body::Body,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Json as ResponseJson, Response},
};
use db::models::workspace::Workspace;
use deployment::Deployment;
use ignore::WalkBuilder;
use serde::Deserialize;
use services::services::container::ContainerService;
use utils::response::ApiResponse;
use uuid::Uuid;

use crate::{DeploymentImpl, error::ApiError};

/// Larger files are refused rather than read into memory.
const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
/// How many entries the quick-open search walks before giving up.
const MAX_SEARCH_WALK: usize = 50_000;
const MAX_SEARCH_RESULTS: usize = 50;

const SANDBOX_CSP: &str = "sandbox allow-scripts allow-forms allow-modals allow-popups \
     allow-popups-to-escape-sandbox allow-downloads";

#[derive(Debug, Deserialize)]
pub struct FileQuery {
    /// Present (with any value) to get Markdown as text instead of rendered.
    pub raw: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ViewFileQuery {
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct FileSearchQuery {
    pub q: String,
}

/// Serve a file from the workspace, for a browser tab.
pub async fn serve_file(
    axum::extract::Path((id, path)): axum::extract::Path<(Uuid, String)>,
    Query(query): Query<FileQuery>,
    Extension(workspace): Extension<Workspace>,
    State(deployment): State<DeploymentImpl>,
) -> Result<Response, ApiError> {
    let root = PathBuf::from(
        deployment
            .container()
            .ensure_container_exists(&workspace)
            .await?,
    );
    let Some(full_path) = resolve_in_root(&root, &path).await else {
        return Ok(not_found(&path));
    };

    let metadata = tokio::fs::metadata(&full_path).await?;
    let full_path = if metadata.is_dir() {
        // Directories open their index.html, like a static web server. Without
        // the trailing slash the page's relative links would resolve one level up.
        if !path.ends_with('/') {
            let location = format!("/api/task-attempts/{id}/files/{}/", encode_path(&path));
            return Ok(redirect(&location));
        }
        let index = full_path.join("index.html");
        if !tokio::fs::metadata(&index).await.is_ok_and(|m| m.is_file()) {
            return Ok(not_found(&path));
        }
        index
    } else {
        full_path
    };

    let size = tokio::fs::metadata(&full_path).await?.len();
    if size > MAX_FILE_BYTES {
        return Ok(plain_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("{path} is too large to view ({size} bytes)"),
        ));
    }
    let bytes = tokio::fs::read(&full_path).await?;

    let (content_type, body) = if is_markdown(&full_path) && query.raw.is_none() {
        let text = String::from_utf8_lossy(&bytes);
        (
            "text/html; charset=utf-8".to_string(),
            render_markdown_page(&path, &text).into_bytes(),
        )
    } else {
        (content_type_for(&full_path, &bytes), bytes)
    };

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, &content_type)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        // Agents rewrite these files while you look at them.
        .header(header::CACHE_CONTROL, "no-cache");
    // Chrome's PDF viewer refuses to run in a sandboxed document, and a PDF
    // can't reach the API anyway.
    if content_type != "application/pdf" {
        builder = builder.header(header::CONTENT_SECURITY_POLICY, SANDBOX_CSP);
    }
    builder
        .body(Body::from(body))
        .map_err(|e| ApiError::BadRequest(e.to_string()))
}

/// Redirect a path as an agent wrote it to the `/files/` URL that serves it.
pub async fn view_file(
    Extension(workspace): Extension<Workspace>,
    State(deployment): State<DeploymentImpl>,
    Query(query): Query<ViewFileQuery>,
) -> Result<Response, ApiError> {
    let root = PathBuf::from(
        deployment
            .container()
            .ensure_container_exists(&workspace)
            .await?,
    );
    let canonical_root = tokio::fs::canonicalize(&root).await.ok();
    let agent_dir = workspace.agent_working_dir.as_deref().unwrap_or("");
    match root_relative_path(&root, canonical_root.as_deref(), agent_dir, &query.path) {
        Some(rel) => Ok(redirect(&format!(
            "/api/task-attempts/{}/files/{}",
            workspace.id,
            encode_path(&rel)
        ))),
        None => Ok(not_found(&query.path)),
    }
}

/// Files in the workspace whose path contains every word of the query.
pub async fn search_files(
    Extension(workspace): Extension<Workspace>,
    Query(query): Query<FileSearchQuery>,
) -> Result<ResponseJson<ApiResponse<Vec<String>>>, ApiError> {
    let Some(root) = workspace.container_ref.filter(|r| !r.is_empty()) else {
        return Ok(ResponseJson(ApiResponse::success(vec![])));
    };
    let results = tokio::task::spawn_blocking(move || search_workspace(Path::new(&root), &query.q))
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    Ok(ResponseJson(ApiResponse::success(results)))
}

/// Join a root-relative URL path onto `root`, refusing anything that ends up
/// outside it (`..`, or a symlink pointing elsewhere). `None` if it doesn't
/// exist either.
async fn resolve_in_root(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim_matches('/');
    if rel.split('/').any(|seg| seg == "..") {
        return None;
    }
    let canonical_root = tokio::fs::canonicalize(root).await.ok()?;
    let canonical = tokio::fs::canonicalize(root.join(rel)).await.ok()?;
    canonical.starts_with(&canonical_root).then_some(canonical)
}

/// Turn a path an agent wrote (relative to its working directory, or absolute)
/// into one relative to the workspace root, with `/` separators. `None` if it
/// points outside the workspace.
fn root_relative_path(
    root: &Path,
    canonical_root: Option<&Path>,
    agent_dir: &str,
    written: &str,
) -> Option<String> {
    let written = written.trim();
    let written = written.strip_prefix("file://").unwrap_or(written);
    if written.is_empty() {
        return None;
    }
    let written = Path::new(written);
    let joined = if written.is_absolute() {
        let rest = written
            .strip_prefix(root)
            .ok()
            .or_else(|| canonical_root.and_then(|c| written.strip_prefix(c).ok()))?;
        rest.to_path_buf()
    } else {
        Path::new(agent_dir).join(written)
    };

    let mut parts: Vec<String> = Vec::new();
    for component in joined.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn search_workspace(root: &Path, query: &str) -> Vec<String> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return vec![];
    }
    let mut matches: Vec<String> = WalkBuilder::new(root)
        // Worktrees are git checkouts; honour .gitignore even where the
        // workspace root itself isn't one.
        .require_git(false)
        .build()
        .take(MAX_SEARCH_WALK)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|entry| {
            let rel = entry.path().strip_prefix(root).ok()?;
            let rel = rel.to_string_lossy().replace('\\', "/");
            let lower = rel.to_lowercase();
            words.iter().all(|w| lower.contains(w)).then_some(rel)
        })
        .collect();
    let last_word = words.last().cloned().unwrap_or_default();
    // Hits on the file name before hits on a directory, then shorter paths.
    matches.sort_by_key(|rel| {
        let name = rel.rsplit('/').next().unwrap_or(rel).to_lowercase();
        (!name.contains(&last_word), rel.len(), rel.clone())
    });
    matches.truncate(MAX_SEARCH_RESULTS);
    matches
}

fn is_markdown(path: &Path) -> bool {
    matches!(extension(path).as_deref(), Some("md" | "markdown"))
}

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
}

/// Content type for serving `path`: web formats by extension, anything else
/// that looks like text as plain text (so source files show rather than
/// download), and the rest as a download.
fn content_type_for(path: &Path, bytes: &[u8]) -> String {
    let ext = extension(path).unwrap_or_default();
    // mime_guess calls these MPEG transport streams.
    let typescript = matches!(ext.as_str(), "ts" | "tsx" | "mts" | "cts");
    if !typescript && let Some(mime) = mime_guess::from_path(path).first() {
        let essence = mime.essence_str();
        let web = matches!(mime.type_().as_str(), "image" | "audio" | "video" | "font")
            || matches!(
                essence,
                "text/html"
                    | "text/css"
                    | "text/javascript"
                    | "application/javascript"
                    | "application/json"
                    | "application/pdf"
                    | "application/wasm"
                    | "application/xml"
                    | "text/xml"
                    | "application/xhtml+xml"
            );
        if web {
            return if mime.type_() == "text"
                || essence.ends_with("json")
                || essence.ends_with("javascript")
            {
                format!("{essence}; charset=utf-8")
            } else {
                essence.to_string()
            };
        }
    }
    let head = &bytes[..bytes.len().min(8000)];
    if head.contains(&0) {
        "application/octet-stream".to_string()
    } else {
        "text/plain; charset=utf-8".to_string()
    }
}

fn render_markdown_page(path: &str, markdown: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};

    let parser = Parser::new_ext(
        markdown,
        Options::ENABLE_GFM
            | Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS,
    );
    let mut body = String::new();
    html::push_html(&mut body, parser);

    let name = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path);
    format!(
        r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>{MARKDOWN_CSS}</style>
</head>
<body>
<header><span>{path}</span><a href="?raw">raw</a></header>
<main>
{body}
</main>
</body>
</html>
"#,
        title = escape_html(name),
        path = escape_html(path),
    )
}

const MARKDOWN_CSS: &str = r#"
:root { color-scheme: light dark; --fg: #1f2328; --muted: #59636e; --border: #d1d9e0; --code-bg: #f6f8fa; --link: #0969da; }
@media (prefers-color-scheme: dark) { :root { --fg: #e6edf3; --muted: #9198a1; --border: #3d444d; --code-bg: #151b23; --link: #4493f8; } body { background: #0d1117; } }
body { margin: 0; color: var(--fg); font: 16px/1.6 -apple-system, BlinkMacSystemFont, "Segoe UI", Helvetica, Arial, sans-serif; }
header { display: flex; justify-content: space-between; gap: 1rem; padding: .5rem 1rem; border-bottom: 1px solid var(--border); color: var(--muted); font: 13px ui-monospace, SFMono-Regular, Menlo, monospace; }
main { max-width: 900px; margin: 0 auto; padding: 1.5rem 1rem 4rem; overflow-wrap: break-word; }
a { color: var(--link); }
h1, h2 { border-bottom: 1px solid var(--border); padding-bottom: .3em; }
h1, h2, h3, h4, h5, h6 { margin: 1.5em 0 .75em; line-height: 1.25; }
code, pre { font: 85% ui-monospace, SFMono-Regular, Menlo, monospace; background: var(--code-bg); border-radius: 6px; }
code { padding: .2em .4em; }
pre { padding: 1em; overflow: auto; line-height: 1.45; }
pre code { padding: 0; background: none; font-size: 100%; }
blockquote { margin: 0; padding: 0 1em; color: var(--muted); border-left: .25em solid var(--border); }
table { border-collapse: collapse; display: block; overflow: auto; }
th, td { border: 1px solid var(--border); padding: 6px 13px; }
img { max-width: 100%; }
hr { border: 0; border-top: 1px solid var(--border); }
li.task-list-item, li:has(> input[type=checkbox]) { list-style: none; }
"#;

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Percent-encode each segment of a `/`-separated path for a URL.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn redirect(location: &str) -> Response {
    (
        StatusCode::FOUND,
        [(header::LOCATION, location.to_string())],
    )
        .into_response()
}

fn not_found(path: &str) -> Response {
    plain_response(
        StatusCode::NOT_FOUND,
        format!("{path}: no such file in this attempt's workspace"),
    )
}

fn plain_response(status: StatusCode, text: String) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        text,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_resolve_from_the_agent_working_dir() {
        let root = Path::new("/ws");
        assert_eq!(
            root_relative_path(root, None, "repo", "docs/a.md").as_deref(),
            Some("repo/docs/a.md")
        );
        assert_eq!(
            root_relative_path(root, None, "repo", "./docs/../b.html").as_deref(),
            Some("repo/b.html")
        );
        assert_eq!(
            root_relative_path(root, None, "", "a.md").as_deref(),
            Some("a.md")
        );
        // Going up into the sibling repo of a multi-repo workspace is fine...
        assert_eq!(
            root_relative_path(root, None, "repo", "../other/x.md").as_deref(),
            Some("other/x.md")
        );
        // ...but not out of the workspace.
        assert_eq!(
            root_relative_path(root, None, "repo", "../../etc/passwd"),
            None
        );
        assert_eq!(root_relative_path(root, None, "repo", "  "), None);
    }

    #[test]
    fn absolute_paths_must_be_inside_the_workspace() {
        let root = Path::new("/var/tmp/ws");
        let canonical = Path::new("/private/var/tmp/ws");
        assert_eq!(
            root_relative_path(root, Some(canonical), "repo", "/var/tmp/ws/repo/a.md").as_deref(),
            Some("repo/a.md")
        );
        assert_eq!(
            root_relative_path(
                root,
                Some(canonical),
                "repo",
                "file:///private/var/tmp/ws/repo/a.md"
            )
            .as_deref(),
            Some("repo/a.md")
        );
        assert_eq!(
            root_relative_path(root, Some(canonical), "repo", "/etc/passwd"),
            None
        );
        assert_eq!(
            root_relative_path(root, Some(canonical), "repo", "/var/tmp/ws2/a.md"),
            None
        );
    }

    #[tokio::test]
    async fn resolve_refuses_to_leave_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        std::fs::create_dir_all(root.join("repo")).unwrap();
        std::fs::write(root.join("repo/a.md"), "# a").unwrap();
        std::fs::write(dir.path().join("secret.txt"), "s").unwrap();

        assert!(resolve_in_root(&root, "repo/a.md").await.is_some());
        assert!(resolve_in_root(&root, "repo/missing.md").await.is_none());
        assert!(resolve_in_root(&root, "../secret.txt").await.is_none());
        assert!(
            resolve_in_root(&root, "repo/../../secret.txt")
                .await
                .is_none()
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("repo/link"))
                .unwrap();
            assert!(resolve_in_root(&root, "repo/link").await.is_none());
        }
    }

    #[test]
    fn content_types() {
        let ct = |name: &str, bytes: &[u8]| content_type_for(Path::new(name), bytes);
        assert_eq!(ct("a.html", b"<p>"), "text/html; charset=utf-8");
        assert_eq!(ct("a.css", b""), "text/css; charset=utf-8");
        assert_eq!(ct("a.png", b"\x89PNG\0"), "image/png");
        assert_eq!(ct("a.svg", b"<svg/>"), "image/svg+xml");
        assert_eq!(ct("a.pdf", b"%PDF"), "application/pdf");
        // Source files show as text, TypeScript included.
        assert_eq!(ct("a.ts", b"let x = 1"), "text/plain; charset=utf-8");
        assert_eq!(ct("a.rs", b"fn main() {}"), "text/plain; charset=utf-8");
        assert_eq!(ct("Makefile", b"all:"), "text/plain; charset=utf-8");
        assert_eq!(ct("a.bin", b"\0\x01"), "application/octet-stream");
    }

    #[test]
    fn markdown_renders_gfm_and_escapes_the_path() {
        let page = render_markdown_page(
            "repo/<x>.md",
            "# Title\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- [x] done\n\n![img](pic.png)",
        );
        assert!(page.contains("<h1>Title</h1>"));
        assert!(page.contains("<table>"));
        assert!(page.contains("type=\"checkbox\""));
        assert!(page.contains("<img src=\"pic.png\""));
        assert!(page.contains("<title>&lt;x&gt;.md</title>"));
        assert!(!page.contains("<x>"));
    }

    #[test]
    fn search_matches_all_words_and_prefers_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for p in [
            "repo/docs/report.md",
            "repo/report/index.html",
            "repo/src/main.rs",
        ] {
            std::fs::create_dir_all(root.join(p).parent().unwrap()).unwrap();
            std::fs::write(root.join(p), "x").unwrap();
        }
        std::fs::write(root.join("repo/.gitignore"), "ignored/\n").unwrap();
        std::fs::create_dir_all(root.join("repo/ignored")).unwrap();
        std::fs::write(root.join("repo/ignored/report.md"), "x").unwrap();

        assert_eq!(
            search_workspace(root, "report"),
            vec!["repo/docs/report.md", "repo/report/index.html"]
        );
        assert_eq!(
            search_workspace(root, "REPORT html"),
            vec!["repo/report/index.html"]
        );
        assert!(search_workspace(root, "  ").is_empty());
    }

    #[test]
    fn encode_path_keeps_slashes() {
        assert_eq!(encode_path("repo/my file#1.md"), "repo/my%20file%231.md");
    }
}
