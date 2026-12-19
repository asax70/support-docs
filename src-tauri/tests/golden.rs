use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use localdocs_lib::index;
use localdocs_lib::render;
use localdocs_lib::tokenizer;
use serde_json::{json, Value};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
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

#[test]
fn golden_tokenizer_render_parse() {
    let golden: Value = serde_json::from_str(
        &fs::read_to_string(fixtures().join("golden.json")).unwrap(),
    )
    .unwrap();

    assert_eq!(
        json!(tokenizer::tokenize("搜索中文 support_docs 2026 单字")),
        golden["tokens"],
        "tokenizer mismatch"
    );

    let raw = fs::read_to_string(fixtures().join("sample.md")).unwrap();
    let (meta, body) = render::parse_frontmatter(&raw);
    let meta_json: Value = serde_json::to_value(&meta).unwrap();
    assert_eq!(meta_json, golden["meta"], "frontmatter mismatch");

    assert_eq!(
        render::markdown_to_plain(&body),
        golden["plain"].as_str().unwrap(),
        "markdown_to_plain mismatch"
    );
    assert_eq!(
        render::render_markdown(&body),
        golden["render"].as_str().unwrap(),
        "render_markdown mismatch"
    );

    let parsed = render::parse_document("sample.md", &raw);
    let sections: Vec<Value> = parsed
        .sections
        .iter()
        .map(|s| {
            json!({
                "anchor": s.anchor,
                "heading": s.heading,
                "level": s.level,
                "ordinal": s.ordinal,
                "text": s.text,
                "title_tokens": s.title_tokens,
                "heading_tokens": s.heading_tokens,
                "body_tokens": s.body_tokens,
            })
        })
        .collect();
    let parsed_json = json!({
        "path": parsed.path,
        "title": parsed.title,
        "description": parsed.description,
        "category": parsed.category,
        "updated": parsed.updated,
        "body": parsed.body,
        "sections": sections,
    });
    assert_eq!(parsed_json, golden["parsed"], "parse_document mismatch");

    let slugs = json!([
        render::slugify("中文 标题!", 0),
        render::slugify("Hello World", 1),
        render::slugify("!!!", 4),
    ]);
    assert_eq!(slugs, golden["slugify"], "slugify mismatch");

    let hl = &golden["highlights"];
    let text = hl["text"].as_str().unwrap();
    let tokens: Vec<String> = serde_json::from_value(hl["tokens"].clone()).unwrap();
    assert_eq!(
        render::highlight_html(text, &tokens, 170, 46),
        hl["result"].as_str().unwrap(),
        "highlight result mismatch"
    );
    assert_eq!(
        render::highlight_html(text, &["missing".to_string()], 170, 46),
        hl["none"].as_str().unwrap(),
        "highlight none mismatch"
    );
    let long_text = format!("{}目标词", "测试 ".repeat(80));
    assert_eq!(
        render::highlight_html(&long_text, &["目标词".to_string()], 170, 46),
        hl["long"].as_str().unwrap(),
        "highlight long mismatch"
    );
}

#[test]
fn golden_index_search_docs() {
    let golden: Value = serde_json::from_str(
        &fs::read_to_string(fixtures().join("golden.json")).unwrap(),
    )
    .unwrap();
    let td = temp_dir("index");
    let content = td.join("content");
    copy_dir(&fixtures().join("content"), &content);
    let mut conn = index::connect(&td.join("docs.db")).unwrap();
    let info = index::index_content(&mut conn, &content, Some("v1"), Some("local")).unwrap();
    assert_eq!(info.added, 2);
    assert_eq!(info.docs, 2);

    let docs = Value::Array(index::list_docs(&conn).unwrap());
    assert_eq!(docs, golden["docs"], "list_docs mismatch");

    let doc = index::get_doc(&conn, "dev.md").unwrap().unwrap();
    assert_eq!(doc, golden["doc"], "get_doc mismatch");

    let st = index::status(&conn).unwrap();
    assert_eq!(st.docs, golden["status"]["docs"].as_i64().unwrap());
    assert_eq!(st.sections, golden["status"]["sections"].as_i64().unwrap());
    let mut keys: Vec<String> = st.meta.keys().cloned().collect();
    keys.sort();
    assert_eq!(json!(keys), golden["status"]["meta_keys"], "meta keys mismatch");

    let searches = golden["searches"].as_object().unwrap();
    for (key, expected) in searches {
        let parts: Vec<&str> = key.split('|').collect();
        let query = parts[0];
        let limit: i64 = parts[1].parse().unwrap();
        let offset: i64 = parts[2].parse().unwrap();
        let mut actual = index::search(&conn, query, limit, offset).unwrap();
        actual.as_object_mut().unwrap().remove("elapsedMs");
        assert_eq!(
            actual,
            *expected,
            "search mismatch for query={query:?} limit={limit} offset={offset}"
        );
    }

    drop(conn);
    let _ = fs::remove_dir_all(&td);
}

#[test]
fn incremental_reindex_and_removal() {
    let td = temp_dir("incremental");
    let content = td.join("content");
    copy_dir(&fixtures().join("content"), &content);
    let mut conn = index::connect(&td.join("docs.db")).unwrap();
    let first = index::index_content(&mut conn, &content, Some("v1"), Some("local")).unwrap();
    assert_eq!(first.added, 2);
    let second = index::index_content(&mut conn, &content, Some("v1"), Some("local")).unwrap();
    assert_eq!((second.added, second.updated, second.removed), (0, 0, 0));

    fs::remove_file(content.join("dev.md")).unwrap();
    let third = index::index_content(&mut conn, &content, Some("v1"), Some("local")).unwrap();
    assert_eq!((third.added, third.updated, third.removed), (0, 0, 1));
    assert_eq!(third.docs, 1);
    let result = index::search(&conn, "BM25", 10, 0).unwrap();
    assert_eq!(result["total"], 0);

    drop(conn);
    let _ = fs::remove_dir_all(&td);
}