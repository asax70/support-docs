use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use localdocs_lib::api::{self, AppState};
use localdocs_lib::render;
use serde_json::{json, Value};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

fn project_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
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

fn get(state: &AppState, endpoint: &str, params: &[(&str, &str)]) -> Value {
    let query: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params.iter().copied())
        .finish();
    api::handle(state, "GET", &format!("{endpoint}?{query}"), None)
}

#[test]
fn rich_markdown_matches_python_golden_fixture() {
    let md = fs::read_to_string(fixtures().join("rich.md")).unwrap();
    let expected = fs::read_to_string(fixtures().join("rich.html"))
        .unwrap()
        .replace("\r\n", "\n");
    let expected = expected.trim_end_matches('\n');
    let actual = render::render_markdown_for(&md, "guide/intro.md");
    assert_eq!(actual, expected, "rich markdown rendering mismatch");

    let parsed = render::parse_document("guide/intro.md", &md);
    let anchors: Vec<&str> = parsed.sections.iter().map(|s| s.anchor.as_str()).collect();
    assert_eq!(anchors, vec!["重复标题", "重复标题-1"]);
    assert!(actual.contains("id=\"sec-重复标题\""));
    assert!(actual.contains("id=\"sec-重复标题-1\""));
}

#[test]
fn asset_api_serves_local_images_and_blocks_unsafe_paths() {
    let td = temp_dir("asset-api");
    copy_dir(&project_root().join("dist"), &td.join("dist"));
    let state = AppState::new(td.clone());
    api::startup(&state);

    let created = api::handle(
        &state,
        "POST",
        "/api/libraries",
        Some(json!({"id": "asset-test", "name": "资源测试库", "description": "", "manifest": ""})),
    );
    assert_eq!(created["ok"], json!(true), "create library: {created}");
    let content = td.join("libraries").join("asset-test").join("content");
    fs::create_dir_all(content.join("assets")).unwrap();
    fs::write(content.join("assets").join("pic.png"), b"hello-image").unwrap();
    fs::write(content.join("secret.txt"), b"secret").unwrap();
    fs::create_dir_all(content.join("guide")).unwrap();
    fs::write(
        content.join("guide").join("doc.md"),
        "---\ntitle: 图片文档\ncategory: 测试\n---\n\n# 图片文档\n\n![图](../assets/pic.png)\n",
    )
    .unwrap();

    let reindex = api::handle(&state, "POST", "/api/reindex?library=asset-test", None);
    assert_eq!(reindex["ok"], json!(true), "reindex: {reindex}");
    let doc = get(&state, "/api/doc", &[("library", "asset-test"), ("path", "guide/doc.md")]);
    assert_eq!(doc["ok"], json!(true), "doc: {doc}");
    let html = doc["html"].as_str().unwrap();
    assert!(html.contains("data-asset-path=\"assets/pic.png\""), "html: {html}");

    let asset = get(&state, "/api/asset", &[("library", "asset-test"), ("path", "assets/pic.png")]);
    assert_eq!(asset["ok"], json!(true), "asset: {asset}");
    assert_eq!(asset["mime"], json!("image/png"));
    assert_eq!(asset["size"], json!(11));
    assert!(!asset["base64"].as_str().unwrap().is_empty());

    let traversal = get(&state, "/api/asset", &[("library", "asset-test"), ("path", "../libraries.json")]);
    assert_eq!(traversal["ok"], json!(false));
    let wrong_type = get(&state, "/api/asset", &[("library", "asset-test"), ("path", "secret.txt")]);
    assert_eq!(wrong_type["ok"], json!(false));
    let missing = get(&state, "/api/asset", &[("library", "asset-test"), ("path", "assets/none.png")]);
    assert_eq!(missing["ok"], json!(false));
    let _ = fs::remove_dir_all(&td);
}