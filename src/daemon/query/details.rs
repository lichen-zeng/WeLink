//! Structured projections of application messages. Never infer a missing ID.
use super::*;

pub(super) fn attach(obj: &mut serde_json::Map<String, Value>, kind: i64, content: &str) {
    if !matches!(kind, 6 | 19 | 57) {
        return;
    }
    let Some(xml) = content
        .find('<')
        .map(|i| content[i..].trim_end_matches('\0'))
    else {
        return;
    };
    let Ok(doc) = Document::parse(xml) else {
        return;
    };
    let root = doc.root_element();
    let app = if root.has_tag_name("appmsg") {
        root
    } else if let Some(a) = xml_child(root, "appmsg") {
        a
    } else {
        return;
    };
    let title = xml_text(xml_child(app, "title"));
    match kind {
        6 => {
            let node = xml_child(app, "appattach");
            let ext = node.and_then(|a| xml_text(xml_child(a, "fileext")));
            let size = node
                .and_then(|a| xml_text(xml_child(a, "totallen")))
                .and_then(|v| v.parse::<u64>().ok());
            obj.insert(
                "file".into(),
                json!({"name":title,"extension":ext,"size_bytes":size}),
            );
        }
        57 => {
            if let Some(r) = xml_child(app, "refermsg") {
                let server = xml_text(xml_child(r, "svrid"))
                    .and_then(|s| s.parse::<i64>().ok())
                    .filter(|id| *id != 0)
                    .map(|id| id.to_string());
                let body =
                    xml_text(xml_child(r, "content")).filter(|s| !s.trim_start().starts_with('<'));
                obj.insert(
                    "quote".into(),
                    json!({
                        "sender": xml_text(xml_child(r, "displayname")),
                        "server_id": server,
                        "content": body
                    }),
                );
            }
        }
        19 => {
            let mut items = record_item_lines(app);
            let count = items.len();
            items.truncate(10);
            obj.insert(
                "forward".into(),
                json!({"title":title,"items":items,"parsed_count":count,"truncated":count>10}),
            );
        }
        _ => {}
    }
}
