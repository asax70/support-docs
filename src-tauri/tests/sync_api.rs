use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use localdocs_lib::api::{self, AppState};
use localdocs_lib::index;
use localdocs_lib::sync;
use serde_json::{json, Value};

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

#[test]
fn sync_installs_content_and_prebuilt_index() {
    let td = temp_dir("sync");
    copy_dir(&project_root().join("dist"), &td.join("dist"));
    let manifest = td.join("dist").join("manifest.json");
    let content = td.join("lib").join("content");
    let db = td.join("lib").join("docs.db");

    let manifest_json: Value =
        serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
    let version = manifest_json["contentVersion"].as_str().unwrap().to_string();
    let want_docs = manifest_json["index"]["docs"].as_i64().unwrap();
    let want_sections = manifest_json["index"]["sections"].as_i64().unwrap();
    let want_files = manifest_json["files"].as_array().unwrap().len() as i64;

    let first = sync::sync_manifest(
        manifest.to_str().unwrap(),
        &content,
        false,
        Some(&db),
    )
    .unwrap();
    assert_eq!(first["ok"], true);
    assert_eq!(first["updated"], true);
    assert_eq!(first["indexInstalled"], true, "result: {first}");
    assert_eq!(first["contentVersion"], json!(version));
    assert_eq!(first["files"], want_files);
    assert_eq!(sync::current_version(&content).as_deref(), Some(version.as_str()));
    assert!(content.join("入门").join("getting-started.md").is_file());

    // The installed index is a Python-built prebuilt DB; Rust must open its FTS5 schema.
    let mut conn = index::connect(&db).unwrap();
    let st = index::status(&conn).unwrap();
    assert_eq!(st.docs, want_docs);
    assert_eq!(st.meta.get("index_origin").map(|s| s.as_str()), Some("prebuilt"));
    assert_eq!(st.meta.get("content_version"), Some(&version));
    let res = index::search(&conn, "搜索", 8, 0).unwrap();
    assert!(res["total"].as_i64().unwrap() > 0, "search result: {res}");

    // Startup-style incremental scan must be a no-op and keep prebuilt origin.
    let info = index::index_content(
        &mut conn,
        &content,
        Some(&version),
        Some("local"),
    )
    .unwrap();
    assert_eq!((info.added, info.updated, info.removed), (0, 0, 0));
    let origin: String = conn
        .query_row("SELECT value FROM meta WHERE key='index_origin'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(origin, "prebuilt");
    drop(conn);

    // Second check: up to date, no index action.
    let second = sync::sync_manifest(manifest.to_str().unwrap(), &content, false, Some(&db)).unwrap();
    assert_eq!(second["updated"], false);
    assert_eq!(second["indexInstalled"], false, "result: {second}");

    // Missing DB self-heals from the prebuilt index while content stays untouched.
    fs::remove_file(&db).unwrap();
    let third = sync::sync_manifest(manifest.to_str().unwrap(), &content, false, Some(&db)).unwrap();
    assert_eq!(third["updated"], false);
    assert_eq!(third["indexInstalled"], true, "result: {third}");
    let conn = index::connect(&db).unwrap();
    let st = index::status(&conn).unwrap();
    assert_eq!(st.docs, want_docs);
    assert_eq!(st.meta.get("index_origin").map(|s| s.as_str()), Some("prebuilt"));
    drop(conn);

    let _ = fs::remove_dir_all(&td);
}

#[test]
fn api_flow_update_create_search_reindex() {
    let td = temp_dir("api");
    copy_dir(&project_root().join("dist"), &td.join("dist"));
    let manifest_json: Value =
        serde_json::from_str(&fs::read_to_string(td.join("dist").join("manifest.json")).unwrap()).unwrap();
    let want_version = manifest_json["contentVersion"].as_str().unwrap().to_string();
    let want_docs = manifest_json["index"]["docs"].as_i64().unwrap();
    let want_sections = manifest_json["index"]["sections"].as_i64().unwrap();
    let state = AppState::new(td.clone());
    api::startup(&state);

    let libs = api::handle(&state, "GET", "/api/libraries", None);
    assert_ok(&libs);
    let lib_list = libs["libraries"].as_array().unwrap();
    assert_eq!(lib_list.len(), 2);
    assert_eq!(lib_list[0]["id"], "local-docs");
    assert_eq!(lib_list[0]["docs"], 0);
    assert_eq!(lib_list[0]["manifestConfigured"], true);
    let regulations = lib_list.iter().find(|l| l["id"] == "regulations").unwrap();
    assert_eq!(regulations["name"], "相关规定");
    assert_eq!(regulations["docs"], 0);
    assert_eq!(regulations["manifestConfigured"], true);
    assert!(regulations["manifestSpec"]
        .as_str()
        .unwrap()
        .ends_with("/releases/latest/download/regulations-manifest.json"));

    let upd = api::handle(&state, "POST", "/api/update?library=local-docs", None);
    assert_ok(&upd);
    assert_eq!(upd["updated"], true, "update: {upd}");
    assert_eq!(upd["index"]["source"], "prebuilt", "update: {upd}");
    assert_eq!(upd["index"]["docs"], want_docs);
    assert_eq!(upd["libraryId"], "local-docs");

    let status = api::handle(&state, "GET", "/api/status?library=local-docs", None);
    assert_ok(&status);
    assert_eq!(status["docs"], want_docs);
    assert_eq!(status["sections"], want_sections);
    assert_eq!(status["indexOrigin"], "prebuilt");
    assert_eq!(status["contentVersion"], json!(want_version));
    assert_eq!(status["library"]["name"], "支持文档");

    let docs = api::handle(&state, "GET", "/api/docs?library=local-docs", None);
    assert_ok(&docs);
    assert_eq!(docs["docs"].as_array().unwrap().len() as i64, want_docs);

    let q = url::form_urlencoded::byte_serialize("搜索".as_bytes()).collect::<String>();
    let search = api::handle(
        &state,
        "GET",
        &format!("/api/search?q={q}&limit=8&offset=0&library=local-docs"),
        None,
    );
    assert_ok(&search);
    assert!(search["total"].as_i64().unwrap() > 0, "search: {search}");
    assert_eq!(search["library"], "local-docs");

    let doc_query: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("path", "入门/getting-started.md")
        .append_pair("library", "local-docs")
        .finish();
    let doc = api::handle(&state, "GET", &format!("/api/doc?{doc_query}"), None);
    assert_ok(&doc);
    assert_eq!(doc["library"], "local-docs");
    assert!(doc["html"].as_str().unwrap().contains("<h2"));
    assert!(doc["toc"].as_array().unwrap().iter().any(|t| t["heading"] == "桌面便携版"));

    let created = api::handle(
        &state,
        "POST",
        "/api/libraries",
        Some(json!({"id": "t1", "name": "测试库", "description": "desc", "manifest": ""})),
    );
    assert_ok(&created);
    assert_eq!(created["library"]["id"], "t1");
    assert_eq!(created["library"]["name"], "测试库");
    assert_eq!(created["library"]["docs"], 0);
    assert!(td.join("libraries").join("t1").join("content").is_dir());
    assert!(td.join("libraries").join("t1").join("docs.db").is_file());

    let duplicate = api::handle(
        &state,
        "POST",
        "/api/libraries",
        Some(json!({"id": "T1", "name": "重复"})),
    );
    assert_eq!(duplicate["ok"], false);
    assert!(duplicate["error"].as_str().unwrap().contains("已存在"));

    let bad_id = api::handle(
        &state,
        "POST",
        "/api/libraries",
        Some(json!({"id": "../evil", "name": "x"})),
    );
    assert_eq!(bad_id["ok"], false);

    let no_manifest = api::handle(&state, "POST", "/api/update?library=t1", None);
    assert_eq!(no_manifest["ok"], false);
    assert!(no_manifest["error"].as_str().unwrap().contains("未配置更新源"));

    let libs2 = api::handle(&state, "GET", "/api/libraries", None);
    assert_eq!(libs2["libraries"].as_array().unwrap().len(), 3);
    let ids: Vec<&str> = libs2["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["local-docs", "regulations", "t1"]);

    let reindex = api::handle(&state, "POST", "/api/reindex?library=local-docs", None);
    assert_ok(&reindex);
    assert_eq!(reindex["index"]["source"], "prebuilt", "reindex: {reindex}");
    assert_eq!(reindex["index"]["docs"], want_docs);

    let _ = fs::remove_dir_all(&td);
}

#[test]
fn api_edit_delete_library_and_recover_corrupt_index() {
    let td = temp_dir("manage");
    copy_dir(&project_root().join("dist"), &td.join("dist"));
    let state = AppState::new(td.clone());
    api::startup(&state);

    let created = api::handle(
        &state,
        "POST",
        "/api/libraries",
        Some(json!({"id": "t1", "name": "测试库", "description": "desc", "manifest": ""})),
    );
    assert_ok(&created);
    assert_eq!(created["library"]["manifestSpec"], "");

    let updated = api::handle(
        &state,
        "POST",
        "/api/libraries/update?library=t1",
        Some(json!({"name": "改名后的库", "description": "新描述", "manifest": "https://example.com/docs/manifest.json"})),
    );
    assert_ok(&updated);
    assert_eq!(updated["library"]["name"], "改名后的库");
    assert_eq!(updated["library"]["description"], "新描述");
    assert_eq!(updated["library"]["manifestSpec"], "https://example.com/docs/manifest.json");
    assert_eq!(updated["library"]["manifestConfigured"], true);

    let reg: Value = serde_json::from_str(&fs::read_to_string(td.join("libraries.json")).unwrap()).unwrap();
    let entry = reg["libraries"].as_array().unwrap().iter().find(|l| l["id"] == "t1").unwrap();
    assert_eq!(entry["name"], "改名后的库");
    assert_eq!(entry["manifest"], "https://example.com/docs/manifest.json");

    // Empty relative manifest clears the update source; unsafe paths are rejected.
    let cleared = api::handle(
        &state,
        "POST",
        "/api/libraries/update?library=t1",
        Some(json!({"name": "改名后的库", "description": "", "manifest": ""})),
    );
    assert_ok(&cleared);
    assert_eq!(cleared["library"]["manifestConfigured"], false);
    let bad_manifest = api::handle(
        &state,
        "POST",
        "/api/libraries/update?library=t1",
        Some(json!({"name": "改名后的库", "manifest": "../evil.json"})),
    );
    assert_eq!(bad_manifest["ok"], false);
    let empty_name = api::handle(
        &state,
        "POST",
        "/api/libraries/update?library=t1",
        Some(json!({"name": "  ", "manifest": ""})),
    );
    assert_eq!(empty_name["ok"], false);

    // A corrupt index is reported per-library and does not break GET /api/libraries.
    let t1_db = td.join("libraries").join("t1").join("docs.db");
    fs::write(&t1_db, b"this is not a sqlite database").unwrap();
    let libs = api::handle(&state, "GET", "/api/libraries", None);
    assert_ok(&libs);
    assert_eq!(libs["libraries"].as_array().unwrap().len(), 3);
    let t1_summary = libs["libraries"].as_array().unwrap().iter().find(|l| l["id"] == "t1").unwrap();
    assert!(t1_summary["indexError"].as_str().is_some(), "summary: {t1_summary}");
    assert_eq!(t1_summary["docs"], 0);

    // Rebuild heals the damaged index file.
    let healed = api::handle(&state, "POST", "/api/reindex?library=t1", None);
    assert_ok(&healed);
    assert_eq!(healed["index"]["docs"], 0);
    let libs = api::handle(&state, "GET", "/api/libraries", None);
    let t1_summary = libs["libraries"].as_array().unwrap().iter().find(|l| l["id"] == "t1").unwrap();
    assert!(t1_summary.get("indexError").is_none(), "summary: {t1_summary}");

    // Existing libraries can be deleted together with their data directory.
    let removed = api::handle(&state, "POST", "/api/libraries/delete?library=t1", Some(json!({"library": "t1"})));
    assert_ok(&removed);
    assert_eq!(removed["library"], "t1");
    assert!(!td.join("libraries").join("t1").exists());
    let remaining = api::handle(&state, "GET", "/api/libraries", None);
    assert_eq!(remaining["libraries"].as_array().unwrap().len(), 2);
    let remaining_ids: Vec<&str> = remaining["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert_eq!(remaining_ids, vec!["local-docs", "regulations"]);

    // Optional library can be deleted just like any other library.
    let removed_optional = api::handle(&state, "POST", "/api/libraries/delete?library=regulations", None);
    assert_ok(&removed_optional);
    assert_eq!(removed_optional["library"], "regulations");
    assert!(!td.join("libraries").join("regulations").exists());
    let remaining = api::handle(&state, "GET", "/api/libraries", None);
    assert_eq!(remaining["libraries"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["libraries"][0]["id"], "local-docs");

    // The last remaining library cannot be deleted.
    let last = api::handle(&state, "POST", "/api/libraries/delete?library=local-docs", None);
    assert_eq!(last["ok"], false);
    assert!(last["error"].as_str().unwrap().contains("至少保留一个数据库"));
    assert!(td.join("libraries").join("local-docs").exists());
    let again = api::handle(&state, "POST", "/api/libraries/delete?library=t1", None);
    assert_eq!(again["ok"], false);

    let _ = fs::remove_dir_all(&td);
}

#[test]
fn android_first_run_seed_provides_default_library() {
    let td = temp_dir("seed");
    api::seed_default_library(&td);
    assert!(td.join("dist").join("manifest.json").is_file());
    assert!(td.join("dist").join("docs-bundle.zip").is_file());
    assert!(td.join("dist").join("docs.db").is_file());
    let content = td.join("libraries").join("local-docs").join("content");
    assert!(content.join("入门").join("getting-started.md").is_file());
    assert!(content.join("入门").join("writing.md").is_file());
    assert!(content.join("assets").join("rendering-pipeline.svg").is_file());
    assert!(content.join(".content-version").is_file());

    let state = AppState::new(td.clone());
    api::startup(&state);
    let libs = api::handle(&state, "GET", "/api/libraries", None);
    assert_ok(&libs);
    let lib_list = libs["libraries"].as_array().unwrap();
    assert_eq!(lib_list.len(), 2);
    let local = lib_list.iter().find(|l| l["id"] == "local-docs").unwrap();
    assert_eq!(local["name"], "支持文档");
    assert_eq!(local["docs"], 7);
    assert_eq!(local["indexOrigin"], "prebuilt");
    let regulations = lib_list.iter().find(|l| l["id"] == "regulations").unwrap();
    assert_eq!(regulations["name"], "相关规定");
    assert_eq!(regulations["docs"], 0);
    assert_eq!(regulations["manifestConfigured"], true);
    assert!(regulations["manifestSpec"]
        .as_str()
        .unwrap()
        .ends_with("/releases/latest/download/regulations-manifest.json"));
    assert!(td.join("libraries").join("regulations").join("content").is_dir());

    let search = api::handle(&state, "GET", "/api/search?library=local-docs&q=便携版&limit=10", None);
    assert_ok(&search);
    assert!(search["total"].as_i64().unwrap() >= 1, "search: {search}");

    let update = api::handle(&state, "POST", "/api/update?library=local-docs", None);
    assert_ok(&update);
    assert_eq!(update["updated"], false, "update: {update}");

    // A second launch must not overwrite local user edits.
    let sentinel = content.join("sentinel.txt");
    fs::write(&sentinel, "keep").unwrap();
    api::seed_default_library(&td);
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "keep");

    let _ = fs::remove_dir_all(&td);
}