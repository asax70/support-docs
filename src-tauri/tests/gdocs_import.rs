use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use localdocs_lib::api::{self, AppState};
use localdocs_lib::sync;
use serde_json::{json, Value};

const DOC_OK: &str = "1AbCdEfGhIjKlMnOpQrStUvWxYz0001";
const DOC_PRIVATE: &str = "1AbCdEfGhIjKlMnOpQrStUvWxYz0002";

fn project_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("localdocs-test-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let p = entry.path();
        if p.is_dir() {
            copy_dir(&p, &dst.join(entry.file_name()));
        } else {
            fs::copy(&p, dst.join(entry.file_name())).unwrap();
        }
    }
}

fn assert_ok(v: &Value) -> &Value {
    assert_eq!(v["ok"], json!(true), "expected ok, got: {v}");
    v
}

fn start_mock_gdocs() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_for_thread = hits.clone();
    thread::spawn(move || {
        for stream in listener.incoming().take(32) {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first_line = req.lines().next().unwrap_or("");
            let path = first_line.split_whitespace().nth(1).unwrap_or("");
            let (status, ctype, disposition, body): (u16, &str, Option<&str>, String) =
                if path.contains(DOC_PRIVATE) {
                    (
                        200,
                        "text/html; charset=utf-8",
                        None,
                        "<!DOCTYPE html><html><body>Sign in - Google Accounts</body></html>".to_string(),
                    )
                } else if path.contains(DOC_OK) {
                    let count = hits_for_thread.fetch_add(1, Ordering::SeqCst);
                    let body = match count {
                        0 => "# 测试文档\n\n第一版：苹果橘子\n\n![][image1]\n\n[image1]: <data:image/png;base64,AAAA>\n",
                        1 => "# 测试文档\n\n第二版：钢琴月亮\n",
                        _ => "# 测试文档\n\n合并测试：银河隧道\n",
                    };
                    (
                        200,
                        "text/markdown; charset=utf-8",
                        Some("attachment; filename*=UTF-8''%E6%B5%8B%E8%AF%95%E6%96%87%E6%A1%A3.md"),
                        body.to_string(),
                    )
                } else {
                    (404, "text/plain; charset=utf-8", None, "not found".to_string())
                };
            let reason = match status {
                200 => "OK",
                404 => "Not Found",
                _ => "Error",
            };
            let mut head = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            if let Some(d) = disposition {
                head.push_str(&format!("Content-Disposition: {d}\r\n"));
            }
            head.push_str("\r\n");
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body.as_bytes());
        }
    });
    (format!("http://{addr}/document/d"), hits)
}

fn search(state: &AppState, lib: &str, q: &str) -> Value {
    let query: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", q)
        .append_pair("limit", "10")
        .append_pair("offset", "0")
        .append_pair("library", lib)
        .finish();
    api::handle(state, "GET", &format!("/api/search?{query}"), None)
}

#[test]
fn gdocs_client_import_and_manifest_preservation() {
    let td = temp_dir("gdocs");
    copy_dir(&project_root().join("dist"), &td.join("dist"));
    let manifest_json: Value =
        serde_json::from_str(&fs::read_to_string(td.join("dist").join("manifest.json")).unwrap()).unwrap();
    let want_docs = manifest_json["index"]["docs"].as_i64().unwrap();
    assert!(manifest_json["index"]["sections"].as_i64().unwrap() > 0);

    let (mock_base, _hits) = start_mock_gdocs();
    std::env::set_var("SUPPORTDOCS_GDOCS_EXPORT_BASE", &mock_base);

    let state = AppState::new(td.clone());
    api::startup(&state);

    // 1) Create an empty library without a manifest and import a public Google Doc.
    let created = api::handle(
        &state,
        "POST",
        "/api/libraries",
        Some(json!({"id": "t-imports", "name": "导入测试库", "description": "", "manifest": ""})),
    );
    assert_ok(&created);

    let imported = api::handle(
        &state,
        "POST",
        "/api/import/gdocs?library=t-imports",
        Some(json!({
            "url": format!("https://docs.google.com/document/u/0/d/{DOC_OK}/edit?usp=sharing"),
            "category": "",
            "title": ""
        })),
    );
    assert_ok(&imported);
    assert_eq!(imported["updated"], false);
    assert_eq!(imported["doc"]["title"], "测试文档");
    assert_eq!(imported["doc"]["path"], "导入/测试文档.md");
    assert_eq!(imported["doc"]["category"], "导入");
    assert_eq!(imported["doc"]["sourceId"], DOC_OK);
    assert_eq!(imported["index"]["docs"], 1);
    let doc_file = td.join("libraries").join("t-imports").join("content").join("导入").join("测试文档.md");
    let saved = fs::read_to_string(&doc_file).unwrap();
    assert!(saved.contains("title: \"测试文档\""), "saved: {saved}");
    assert!(saved.contains("source: \"gdocs\""), "saved: {saved}");
    assert!(saved.contains(&format!("source_id: \"{DOC_OK}\"")), "saved: {saved}");
    assert!(saved.contains(&format!("source_url: \"https://docs.google.com/document/d/{DOC_OK}/edit\"")), "saved: {saved}");
    assert!(saved.contains("*[图片]*"));
    assert!(!saved.contains("data:image"));

    let found = search(&state, "t-imports", "苹果橘子");
    assert_ok(&found);
    assert!(found["total"].as_i64().unwrap() > 0, "search result: {found}");

    let doc_query: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("path", "导入/测试文档.md")
        .append_pair("library", "t-imports")
        .finish();
    let doc = api::handle(&state, "GET", &format!("/api/doc?{doc_query}"), None);
    assert_ok(&doc);
    assert!(doc["html"].as_str().unwrap().contains("<h1"));
    assert!(doc["html"].as_str().unwrap().contains("苹果橘子"));

    // 2) Re-importing the same document updates the same file and index entry.
    let reimported = api::handle(
        &state,
        "POST",
        "/api/import/gdocs?library=t-imports",
        Some(json!({"url": DOC_OK})),
    );
    assert_ok(&reimported);
    assert_eq!(reimported["updated"], true);
    assert_eq!(reimported["doc"]["path"], "导入/测试文档.md");
    assert_eq!(reimported["index"]["docs"], 1);
    let saved2 = fs::read_to_string(&doc_file).unwrap();
    assert!(saved2.contains("钢琴月亮"));
    assert!(!saved2.contains("苹果橘子"));
    assert!(search(&state, "t-imports", "钢琴月亮")["total"].as_i64().unwrap() > 0);
    assert_eq!(search(&state, "t-imports", "苹果橘子")["total"], 0);

    // 3) Private / HTML-only docs and non-Google links fail with readable errors.
    let private = api::handle(
        &state,
        "POST",
        "/api/import/gdocs?library=t-imports",
        Some(json!({"url": format!("https://docs.google.com/document/d/{DOC_PRIVATE}/edit")})),
    );
    assert_eq!(private["ok"], false);
    assert!(private["error"].as_str().unwrap().contains("知道链接的任何人可查看"), "private: {private}");
    let bad_link = api::handle(
        &state,
        "POST",
        "/api/import/gdocs?library=t-imports",
        Some(json!({"url": "https://example.com/document/d/abcdefghijklmnop"})),
    );
    assert_eq!(bad_link["ok"], false);
    assert!(bad_link["error"].as_str().unwrap().contains("不是 Google 文档"), "bad link: {bad_link}");
    let missing = api::handle(&state, "POST", "/api/import/gdocs?library=no-such-lib", Some(json!({"url": DOC_OK})));
    assert_eq!(missing["ok"], false);

    // 4) Manifest-backed library: update to install the prebuilt index, then import.
    let upd = api::handle(&state, "POST", "/api/update?library=local-docs", None);
    assert_ok(&upd);
    assert_eq!(upd["updated"], true);
    let imported_local = api::handle(
        &state,
        "POST",
        "/api/import/gdocs?library=local-docs",
        Some(json!({"url": DOC_OK, "category": "抓取文档"})),
    );
    assert_ok(&imported_local);
    assert_eq!(imported_local["doc"]["path"], "抓取文档/测试文档.md");
    assert_eq!(imported_local["index"]["docs"], want_docs + 1);
    let status = api::handle(&state, "GET", "/api/status?library=local-docs", None);
    assert_eq!(status["docs"], want_docs + 1);
    assert_eq!(status["sections"], imported_local["index"]["sections"]);
    assert!(search(&state, "local-docs", "银河隧道")["total"].as_i64().unwrap() > 0);

    // Checking update again must keep the locally imported doc indexed, not drop it.
    let upd2 = api::handle(&state, "POST", "/api/update?library=local-docs", None);
    assert_ok(&upd2);
    let content_dir = td.join("libraries").join("local-docs").join("content");
    let local_rel = content_dir.join("抓取文档").join("测试文档.md");
    assert!(local_rel.is_file());
    assert!(content_dir.join(".client-imports.json").is_file());
    assert!(search(&state, "local-docs", "银河隧道")["total"].as_i64().unwrap() > 0, "upd2: {upd2}");
    let status2 = api::handle(&state, "GET", "/api/status?library=local-docs", None);
    assert_eq!(status2["docs"], want_docs + 1, "status after update: {status2}");

    // A forced manifest reinstall must also preserve the local import file + registry.
    let db_path = td.join("libraries").join("local-docs").join("docs.db");
    let forced = sync::sync_manifest(
        td.join("dist").join("manifest.json").to_str().unwrap(),
        &content_dir,
        true,
        Some(&db_path),
    )
    .unwrap();
    assert_eq!(forced["updated"], true);
    assert!(local_rel.is_file(), "local import lost after forced manifest sync");
    assert!(content_dir.join(".client-imports.json").is_file());
    let reindexed = api::handle(&state, "POST", "/api/reindex?library=local-docs", None);
    assert_ok(&reindexed);
    assert_eq!(reindexed["index"]["docs"], want_docs + 1);
    assert!(search(&state, "local-docs", "银河隧道")["total"].as_i64().unwrap() > 0);

    let _ = fs::remove_dir_all(&td);
}